#![deny(unsafe_code)]

//! CoreML inference engine orchestrator managing compute unit allocation,
//! ANE concurrency bounds, `.mlmodelc` dispatch, and multi-scale À-Trous fallback.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use rayon::prelude::*;
use rraw_ai::{
    CoreMlPersonSegmenter, CoreMlSamSegmenter, CoreMlSemanticSegmenter, PersonMaskSet,
    PersonSegmenter, SamMaskResult, SamSegmenter, SemanticMaskSet, SemanticSegmenter,
};
use rraw_core::AiError;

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

fn global_ane_limiter() -> &'static AneConcurrencyLimiter {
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
        }

        Ok(run_multiscale_atrous_denoise(
            stabilized_tile,
            width,
            height,
        ))
    }

    /// Executes 4-class semantic segmentation mask inference.
    pub fn run_segmentation(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<SemanticMaskSet, AiError> {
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

    /// Executes interactive SAM point/lasso segmentation inference.
    pub fn run_sam_segmentation(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        prompts: &[rraw_core::SamPointPrompt],
        lasso_points: &[[f32; 2]],
        token: rraw_core::Stage0Token,
    ) -> Result<SamMaskResult, AiError> {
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

/// 2-octave edge-preserving À-Trous wavelet bilateral denoiser (steps 1, 2).
/// Tuned for linear scene-referred [0, 1] values to remove noise without smearing edges.
fn run_multiscale_atrous_denoise(src: &[f32], width: usize, height: usize) -> Vec<f32> {
    const KERNEL_WEIGHTS: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];
    const OCTAVES: [(isize, f32); 2] = [(1, 1800.0), (2, 3200.0)];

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
