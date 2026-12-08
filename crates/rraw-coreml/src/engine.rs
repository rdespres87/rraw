#![deny(unsafe_code)]

//! CoreML inference engine orchestrator managing compute unit allocation,
//! ANE concurrency bounds, `.mlmodelc` dispatch, and multi-scale À-Trous fallback.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use rayon::prelude::*;
use rraw_ai::{
    plan_phase_preserving_tiles, CoreMlPersonSegmenter, CoreMlSamSegmenter,
    CoreMlSemanticSegmenter, PersonMaskSet, PersonSegmenter, SamMaskResult, SamSegmenter,
    SemanticMaskSet, SemanticSegmenter, TileBlender, TileRegion, TileSlicer,
};
use rraw_core::{AiError, BayerOrigin, CfaPattern, TileGeometry};

use crate::descriptor::CoreMlError;
use crate::hardware::{CoreMlComputeUnits, CoreMlHardwareCapabilities};
use crate::macos_ffi;
use crate::registry::{CoreMlModelKind, CoreMlModelRegistry, ModelLoadStatus};

/// Default maximum concurrent ANE dispatches to prevent thermal throttling.
pub const MAX_CONCURRENT_ANE_TASKS: usize = 2;

/// Bounded concurrency limiter for Apple Neural Engine inference.
#[derive(Debug)]
pub struct AneConcurrencyLimiter {
    max_concurrent: usize,
    active: AtomicUsize,
}

impl Default for AneConcurrencyLimiter {
    fn default() -> Self {
        Self::new(MAX_CONCURRENT_ANE_TASKS)
    }
}

impl AneConcurrencyLimiter {
    /// Creates a new limiter capping concurrent ANE tasks.
    #[must_use]
    pub const fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: if max_concurrent == 0 {
                1
            } else {
                max_concurrent
            },
            active: AtomicUsize::new(0),
        }
    }

    /// Attempts to acquire a concurrency permit without blocking.
    #[must_use]
    pub fn try_acquire(&self) -> Option<AnePermit<'_>> {
        let mut cur = self.active.load(Ordering::Acquire);
        loop {
            if cur >= self.max_concurrent {
                return None;
            }
            match self.active.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(AnePermit { limiter: self }),
                Err(next) => cur = next,
            }
        }
    }
}

/// RAII permit releasing an ANE concurrency slot on drop.
#[derive(Debug)]
pub struct AnePermit<'a> {
    limiter: &'a AneConcurrencyLimiter,
}

impl Drop for AnePermit<'_> {
    fn drop(&mut self) {
        self.limiter.active.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) fn global_ane_limiter() -> &'static AneConcurrencyLimiter {
    static LIMITER: OnceLock<AneConcurrencyLimiter> = OnceLock::new();
    LIMITER.get_or_init(AneConcurrencyLimiter::default)
}

fn cached_default_registry() -> CoreMlModelRegistry {
    static REGISTRY: OnceLock<CoreMlModelRegistry> = OnceLock::new();
    REGISTRY
        .get_or_init(CoreMlModelRegistry::discover_default)
        .clone()
}

/// Unified Apple CoreML / Neural Engine execution engine.
#[derive(Debug, Clone)]
pub struct CoreMlEngine {
    capabilities: CoreMlHardwareCapabilities,
    compute_units: CoreMlComputeUnits,
    compiled_model_path: Option<PathBuf>,
    registry: CoreMlModelRegistry,
}

impl Default for CoreMlEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreMlEngine {
    /// Creates a new CoreML engine automatically tuned to the host hardware and default model registry.
    #[must_use]
    pub fn new() -> Self {
        let caps = CoreMlHardwareCapabilities::detect();
        let compute_units = caps.recommended_compute_units;
        Self {
            capabilities: caps,
            compute_units,
            compiled_model_path: None,
            registry: cached_default_registry(),
        }
    }

    /// Creates a CoreML engine backed by an explicit model registry.
    #[must_use]
    pub fn with_registry(registry: CoreMlModelRegistry) -> Self {
        let caps = CoreMlHardwareCapabilities::detect();
        let compute_units = caps.recommended_compute_units;
        Self {
            capabilities: caps,
            compute_units,
            compiled_model_path: None,
            registry,
        }
    }

    /// Creates an engine with an explicit compute units preference.
    #[must_use]
    pub fn with_compute_units(mut self, units: CoreMlComputeUnits) -> Self {
        self.compute_units = units;
        self
    }

    /// Attaches an optional compiled CoreML model bundle (`.mlmodelc`).
    pub fn load_compiled_model(&mut self, path: impl AsRef<Path>) -> Result<(), CoreMlError> {
        let path_ref = path.as_ref();
        if !path_ref.exists() {
            return Err(CoreMlError::ModelNotFound(path_ref.display().to_string()));
        }
        macos_ffi::verify_model_loadable(path_ref, self.compute_units)?;
        self.compiled_model_path = Some(path_ref.to_path_buf());
        Ok(())
    }

    /// Returns host hardware capabilities.
    #[must_use]
    pub fn hardware_capabilities(&self) -> &CoreMlHardwareCapabilities {
        &self.capabilities
    }

    /// Returns the currently active compute units.
    #[must_use]
    pub fn compute_units(&self) -> CoreMlComputeUnits {
        self.compute_units
    }

    /// Returns the load status for a given model role.
    #[must_use]
    pub fn model_status(&self, kind: CoreMlModelKind) -> &ModelLoadStatus {
        self.registry.status(kind)
    }

    /// Returns `true` when a real `.mlmodelc` bundle is loaded for `kind`.
    #[must_use]
    pub fn has_loaded_model(&self, kind: CoreMlModelKind) -> bool {
        self.registry.loaded_path(kind).is_some() || self.compiled_model_path.is_some()
    }

    /// Returns the resolved `.mlmodelc` path for `kind`, preferring an explicit override.
    #[must_use]
    pub(crate) fn model_path(&self, kind: CoreMlModelKind) -> Option<&Path> {
        self.compiled_model_path
            .as_deref()
            .or_else(|| self.registry.loaded_path(kind))
    }

    /// Indicates whether execution is accelerated via Apple Neural Engine (ANE).
    #[must_use]
    pub fn is_ane_accelerated(&self) -> bool {
        self.capabilities.has_ane
            && matches!(
                self.compute_units,
                CoreMlComputeUnits::All | CoreMlComputeUnits::CpuAndNeuralEngine
            )
    }

    /// Returns the optional path to the explicitly attached compiled model bundle.
    #[must_use]
    pub fn compiled_model_path(&self) -> Option<&Path> {
        self.compiled_model_path.as_deref()
    }

    /// Executes neural tile denoising on a 2D stabilized tile, dispatching to a loaded
    /// `.mlmodelc` on ANE when available, or falling back to multi-scale 3-octave À-Trous filtering.
    pub fn run_tile_denoise(
        &self,
        stabilized_tile: &[f32],
        width: usize,
        height: usize,
    ) -> Result<Vec<f32>, AiError> {
        let expected_len = width
            .checked_mul(height)
            .ok_or_else(|| AiError::InvalidInput("tile dimensions overflow usize".to_string()))?;
        if width == 0 || height == 0 || stabilized_tile.len() != expected_len {
            return Err(AiError::InvalidInput(format!(
                "tile dimension mismatch: expected {width}x{height}={expected_len}, got {}",
                stabilized_tile.len()
            )));
        }

        if let Some(model_path) = self
            .compiled_model_path
            .as_deref()
            .or_else(|| self.registry.loaded_path(CoreMlModelKind::DenoiseCfa))
        {
            if width == TileGeometry::TILE_SIZE && height == TileGeometry::TILE_SIZE {
                if let Some(_permit) = global_ane_limiter().try_acquire() {
                    if let Ok(pred) = macos_ffi::predict_f32_tensor(
                        model_path,
                        self.compute_units,
                        "input",
                        "output",
                        &[1, 1, height, width],
                        stabilized_tile,
                    ) {
                        if pred.len() == expected_len && pred.iter().all(|v| v.is_finite()) {
                            return Ok(pred);
                        }
                    }
                }
            } else if let Some(tiled) =
                self.run_tiled_1ch_ane(model_path, stabilized_tile, width, height)
            {
                return Ok(tiled);
            }
        }

        Ok(run_multiscale_atrous_denoise(
            stabilized_tile,
            width,
            height,
        ))
    }

    /// Executes 3-channel RGB neural denoising (`[1, 3, 504, 504]`, e.g. NAFNet/Restormer)
    /// with automatic `504x504` (`stride=456`, `48px` `cos^2` overlap) tiling across arbitrary
    /// resolutions, or falls back to per-channel multi-scale À-Trous filtering.
    pub fn run_rgb_denoise(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<Vec<[f32; 3]>, AiError> {
        let total = width
            .checked_mul(height)
            .ok_or_else(|| AiError::InvalidInput("RGB dimensions overflow usize".to_string()))?;
        if width == 0 || height == 0 || rgb.len() != total {
            return Err(AiError::InvalidInput(format!(
                "RGB dimension mismatch: expected {width}x{height}={total}, got {}",
                rgb.len()
            )));
        }

        if let Some(model_path) = self.registry.loaded_path(CoreMlModelKind::DenoiseRgb) {
            if let Some(out) = self.run_tiled_rgb_ane(model_path, rgb, width, height) {
                return Ok(out);
            }
        }

        let (r, g, b) = split_rgb_planes(rgb);
        let dr = run_multiscale_atrous_denoise(&r, width, height);
        let dg = run_multiscale_atrous_denoise(&g, width, height);
        let db = run_multiscale_atrous_denoise(&b, width, height);
        Ok(merge_rgb_planes(&dr, &dg, &db))
    }

    /// Executes 3-channel RGB neural sharpening/deblurring (`[1, 3, 504, 504]`, e.g. NAFNet-REDS/Restormer)
    /// with automatic `504x504` (`stride=456`, `48px` `cos^2` overlap) tiling across arbitrary
    /// resolutions, or falls back to luminance-preserving unsharp residual sharpening.
    pub fn run_rgb_sharpen(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<Vec<[f32; 3]>, AiError> {
        let total = width
            .checked_mul(height)
            .ok_or_else(|| AiError::InvalidInput("RGB dimensions overflow usize".to_string()))?;
        if width == 0 || height == 0 || rgb.len() != total {
            return Err(AiError::InvalidInput(format!(
                "RGB dimension mismatch: expected {width}x{height}={total}, got {}",
                rgb.len()
            )));
        }

        if let Some(model_path) = self.registry.loaded_path(CoreMlModelKind::SharpenRgb) {
            if let Some(out) = self.run_tiled_rgb_ane(model_path, rgb, width, height) {
                return Ok(out);
            }
        }

        Ok(run_luma_unsharp_fallback(rgb, width, height))
    }

    fn run_tiled_1ch_ane(
        &self,
        model_path: &Path,
        input: &[f32],
        width: usize,
        height: usize,
    ) -> Option<Vec<f32>> {
        let geom = TileGeometry::default();
        let tiles =
            plan_phase_preserving_tiles(width, height, &CfaPattern::Bayer(BayerOrigin::Rggb), geom)
                .ok()?;
        let slicer = TileSlicer::new(geom);
        let mut blender = TileBlender::new(width, height, geom);
        let tile_len = geom.tile_size.saturating_mul(geom.tile_size);

        for region in &tiles {
            let tile = slicer.extract_tile(input, width, height, region);
            if tile.len() != tile_len {
                return None;
            }
            let _permit = global_ane_limiter().try_acquire()?;
            let pred = macos_ffi::predict_f32_tensor(
                model_path,
                self.compute_units,
                "input",
                "output",
                &[1, 1, geom.tile_size, geom.tile_size],
                &tile,
            )
            .ok()?;
            if pred.len() != tile_len || !pred.iter().all(|v| v.is_finite()) {
                return None;
            }
            blender.accumulate_tile(&pred, region);
        }

        Some(blender.finalize())
    }

    fn run_tiled_rgb_ane(
        &self,
        model_path: &Path,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Option<Vec<[f32; 3]>> {
        let geom = TileGeometry::default();
        let tiles = plan_rgb_tiles(width, height, geom);
        let (r, g, b) = split_rgb_planes(rgb);
        let mut blender_r = TileBlender::new(width, height, geom);
        let mut blender_g = TileBlender::new(width, height, geom);
        let mut blender_b = TileBlender::new(width, height, geom);
        let tile_len = geom.tile_size.saturating_mul(geom.tile_size);
        let mut nchw = Vec::with_capacity(3 * tile_len);

        for region in &tiles {
            let tr = extract_rgb_tile_clamped(&r, width, height, region, geom.tile_size);
            let tg = extract_rgb_tile_clamped(&g, width, height, region, geom.tile_size);
            let tb = extract_rgb_tile_clamped(&b, width, height, region, geom.tile_size);
            if tr.len() != tile_len || tg.len() != tile_len || tb.len() != tile_len {
                return None;
            }
            nchw.clear();
            nchw.extend_from_slice(&tr);
            nchw.extend_from_slice(&tg);
            nchw.extend_from_slice(&tb);

            let _permit = global_ane_limiter().try_acquire()?;
            let pred = macos_ffi::predict_f32_tensor(
                model_path,
                self.compute_units,
                "input",
                "output",
                &[1, 3, geom.tile_size, geom.tile_size],
                &nchw,
            )
            .ok()?;
            if pred.len() != 3 * tile_len || !pred.iter().all(|v| v.is_finite()) {
                return None;
            }
            blender_r.accumulate_tile(&pred[0..tile_len], region);
            blender_g.accumulate_tile(&pred[tile_len..2 * tile_len], region);
            blender_b.accumulate_tile(&pred[2 * tile_len..3 * tile_len], region);
        }

        let fr = blender_r.finalize();
        let fg = blender_g.finalize();
        let fb = blender_b.finalize();
        Some(merge_rgb_planes(&fr, &fg, &fb))
    }

    /// Executes 4-class semantic segmentation mask inference, preferring a loaded
    /// `semantic_segmenter.mlmodelc` on ANE with deterministic CPU fallback.
    pub fn run_segmentation(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<SemanticMaskSet, AiError> {
        if let Some(model_path) = self
            .registry
            .loaded_path(CoreMlModelKind::SemanticSegmenter)
        {
            if let Some(ane_out) = crate::mask_inference::try_ane_semantic_segmentation(
                model_path,
                self.compute_units,
                rgb,
                width,
                height,
            ) {
                return Ok(ane_out);
            }
        }
        let segmenter = CoreMlSemanticSegmenter::new();
        segmenter.segment_rgb(rgb, width, height)
    }

    /// Executes 5-class granular person segmentation (`Face`, `Skin`, `Eyes`, `Hair`, `Clothing`).
    pub fn run_person_segmentation(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<PersonMaskSet, AiError> {
        let segmenter = CoreMlPersonSegmenter::new();
        segmenter.segment_person_rgb(rgb, width, height)
    }

    /// Executes interactive SAM point/lasso segmentation inference, preferring a loaded
    /// `sam_segmenter.mlmodelc` on ANE with deterministic CPU fallback.
    pub fn run_sam_segmentation(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        prompts: &[rraw_core::SamPointPrompt],
        lasso_points: &[[f32; 2]],
        token: rraw_core::Stage0Token,
    ) -> Result<SamMaskResult, AiError> {
        if let Some(model_path) = self.registry.loaded_path(CoreMlModelKind::SamSegmenter) {
            let req = crate::mask_inference::SamInferenceInput {
                rgb,
                width,
                height,
                prompts,
                lasso_points,
                token,
            };
            if let Some(ane_out) = crate::mask_inference::try_ane_sam_segmentation(
                model_path,
                self.compute_units,
                &req,
            ) {
                return Ok(ane_out);
            }
        }
        let segmenter = CoreMlSamSegmenter::new();
        segmenter.segment_prompts(rgb, width, height, prompts, lasso_points, token)
    }

    /// Executes contextual AI inpainting on a `504x504` patch with `cos^2` feathering.
    pub fn run_contextual_inpaint(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        spot: &rraw_core::SpotPatch,
        token: rraw_core::Stage0Token,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<[f32; 3]>, AiError> {
        use rraw_ai::{ContextualInpainter, CoreMlContextualInpainter};
        let inpainter = CoreMlContextualInpainter::new();
        inpainter.inpaint_patch(rgb, width, height, spot, token, is_cancelled)
    }
}

fn split_rgb_planes(rgb: &[[f32; 3]]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut r = Vec::with_capacity(rgb.len());
    let mut g = Vec::with_capacity(rgb.len());
    let mut b = Vec::with_capacity(rgb.len());
    for &[rv, gv, bv] in rgb {
        r.push(rv);
        g.push(gv);
        b.push(bv);
    }
    (r, g, b)
}

fn merge_rgb_planes(r: &[f32], g: &[f32], b: &[f32]) -> Vec<[f32; 3]> {
    r.iter()
        .zip(g.iter())
        .zip(b.iter())
        .map(|((&rv, &gv), &bv)| [rv, gv, bv])
        .collect()
}

/// 2-octave edge-preserving À-Trous wavelet bilateral denoiser (steps 1, 2).
/// Tuned for linear scene-referred [0, 1] values to remove noise without smearing edges.
fn run_multiscale_atrous_denoise(src: &[f32], width: usize, height: usize) -> Vec<f32> {
    const KERNEL_WEIGHTS: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];
    const OCTAVES: [(isize, f32); 2] = [(1, 12_000.0), (2, 24_000.0)];

    let mut current = src.to_vec();
    let mut next = vec![0.0_f32; src.len()];

    for (step, range_inv_var) in OCTAVES {
        next.par_chunks_exact_mut(width)
            .enumerate()
            .for_each(|(y, row)| {
                let y_i = y as isize;
                let h_max = (height - 1) as isize;
                let w_max = (width - 1) as isize;
                for (x, dst) in row.iter_mut().enumerate() {
                    let x_i = x as isize;
                    let center = current[y * width + x];
                    let c_val = if center.is_finite() { center } else { 0.0 };
                    let mut sum_val = 0.0_f32;
                    let mut sum_w = 0.0_f32;

                    for (ky_idx, &ky_w) in KERNEL_WEIGHTS.iter().enumerate() {
                        let ny = (y_i + (ky_idx as isize - 2) * step).clamp(0, h_max) as usize;
                        let row_off = ny * width;
                        for (kx_idx, &kx_w) in KERNEL_WEIGHTS.iter().enumerate() {
                            let nx = (x_i + (kx_idx as isize - 2) * step).clamp(0, w_max) as usize;
                            let n_val = current[row_off + nx];
                            if !n_val.is_finite() {
                                continue;
                            }
                            let diff = n_val - c_val;
                            let range_w = (-0.5 * diff * diff * range_inv_var).exp();
                            let w = ky_w * kx_w * range_w;
                            sum_val += n_val * w;
                            sum_w += w;
                        }
                    }
                    *dst = if sum_w > 1e-6 { sum_val / sum_w } else { c_val };
                }
            });
        std::mem::swap(&mut current, &mut next);
    }

    current
}

fn run_luma_unsharp_fallback(rgb: &[[f32; 3]], width: usize, height: usize) -> Vec<[f32; 3]> {
    let total = width.saturating_mul(height);
    let y: Vec<f32> = rgb
        .iter()
        .map(|px| {
            let r = if px[0].is_finite() {
                px[0].max(0.0)
            } else {
                0.0
            };
            let g = if px[1].is_finite() {
                px[1].max(0.0)
            } else {
                0.0
            };
            let b = if px[2].is_finite() {
                px[2].max(0.0)
            } else {
                0.0
            };
            0.2126 * r + 0.7152 * g + 0.0722 * b
        })
        .collect();

    let mut blur_y = vec![0.0_f32; total];
    blur_y
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(row, dst_row)| {
            for (col, dst) in dst_row.iter_mut().enumerate() {
                let mut sum = 0.0_f32;
                for dy in -1_isize..=1 {
                    for dx in -1_isize..=1 {
                        let ny = (row as isize + dy).clamp(0, height as isize - 1) as usize;
                        let nx = (col as isize + dx).clamp(0, width as isize - 1) as usize;
                        let w = match (dy, dx) {
                            (0, 0) => 4.0,
                            (0, _) | (_, 0) => 2.0,
                            _ => 1.0,
                        };
                        sum += w * y[ny * width + nx];
                    }
                }
                *dst = sum / 16.0;
            }
        });

    rgb.iter()
        .enumerate()
        .map(|(idx, px)| {
            let delta = 0.55 * (y[idx] - blur_y[idx]);
            let san = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
            [
                (san(px[0]) + delta).max(0.0),
                (san(px[1]) + delta).max(0.0),
                (san(px[2]) + delta).max(0.0),
            ]
        })
        .collect()
}

/// Plans full-coverage `tile_size x tile_size` regions for demosaiced RGB images.
///
/// When `width >= tile_size` / `height >= tile_size`, the final tile snaps to
/// `dim - tile_size` so every tile contains 100% real pixels with zero synthetic padding.
#[must_use]
pub fn plan_rgb_tiles(width: usize, height: usize, geometry: TileGeometry) -> Vec<TileRegion> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let xs = axis_origins(width, geometry.tile_size, geometry.stride());
    let ys = axis_origins(height, geometry.tile_size, geometry.stride());
    ys.iter()
        .flat_map(|&(oy, vy, py)| {
            xs.iter().map(move |&(ox, vx, px)| TileRegion {
                origin_x: ox,
                origin_y: oy,
                valid_width: vx,
                valid_height: vy,
                pad_right: px,
                pad_bottom: py,
            })
        })
        .collect()
}

fn axis_origins(dim: usize, tile_size: usize, stride: usize) -> Vec<(usize, usize, usize)> {
    if dim <= tile_size {
        return vec![(0, dim, tile_size - dim)];
    }
    let mut out = Vec::new();
    let mut pos = 0_usize;
    while pos.saturating_add(tile_size) < dim {
        out.push((pos, tile_size, 0));
        pos = pos.saturating_add(stride.max(1));
    }
    out.push((dim - tile_size, tile_size, 0));
    out
}

fn extract_rgb_tile_clamped(
    plane: &[f32],
    width: usize,
    height: usize,
    region: &TileRegion,
    tile_size: usize,
) -> Vec<f32> {
    let mut tile = vec![0.0_f32; tile_size.saturating_mul(tile_size)];
    if region.origin_x.saturating_add(tile_size) <= width
        && region.origin_y.saturating_add(tile_size) <= height
    {
        for ty in 0..tile_size {
            let src = (region.origin_y + ty) * width + region.origin_x;
            tile[ty * tile_size..(ty + 1) * tile_size]
                .copy_from_slice(&plane[src..src + tile_size]);
        }
    } else {
        for ty in 0..tile_size {
            let py = (region.origin_y + ty).min(height.saturating_sub(1));
            for tx in 0..tile_size {
                let px = (region.origin_x + tx).min(width.saturating_sub(1));
                tile[ty * tile_size + tx] = plane[py * width + px];
            }
        }
    }
    tile
}
