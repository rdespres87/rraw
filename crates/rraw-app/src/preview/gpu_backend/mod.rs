#![forbid(unsafe_code)]

//! Live WGPU interactive preview backend (`Stage5` → `Stage6` → `Stage7`) with automatic CPU/Rayon fallback.

use rraw_color::DisplayTransform;
use rraw_core::{ExecutionBackend, PipelineStageId, PipelineTiming, StageTimer};
use rraw_gpu::{
    FusedPreviewRequest, GpuContext, GpuError, SemanticMaskPass, SpotParams, SpotPipeline,
    Stage5Params, Stage5Pipeline, Stage6Params, Stage6Pipeline, Stage7Params, Stage7Pipeline,
};

use super::pipeline::render_preview_from_base_profiled;
use super::types::BaseRgbPreview;
use crate::state::{DarkroomGradingState, HistogramData, LocalMaskKind};

/// Execution backend that produced the active interactive preview frame.
mod post_process;
use post_process::{
    build_interleaved_semantic_rgba, build_pre_stage5_linear_rgb, finalize_post_drt_display,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewBackendKind {
    /// Executed on live WGPU compute pipelines (Metal/Vulkan/DX12).
    GpuWgpu,
    /// Executed on CPU via Rayon parallel iterators (automatic fallback or user toggle).
    #[default]
    CpuRayon,
}

impl PreviewBackendKind {
    /// Returns `true` if this frame was rendered through the live WGPU backend.
    #[inline]
    #[must_use]
    pub const fn is_gpu(self) -> bool {
        matches!(self, Self::GpuWgpu)
    }
}

/// Evaluates why the active frame cannot use the GPU Stages 5→7 fast path, returning `None`
/// when it is eligible for live WGPU execution.
#[must_use]
pub fn gpu_fallback_reason(
    base: &BaseRgbPreview,
    grading: &DarkroomGradingState,
) -> Option<&'static str> {
    if base.width == 0
        || base.height == 0
        || base.samples_rgb.len() != base.width.saturating_mul(base.height)
        || u32::try_from(base.width).is_err()
        || u32::try_from(base.height).is_err()
    {
        return Some("invalid preview dimensions");
    }

    if grading.color.display_transform != DisplayTransform::AgX {
        return Some("OpenDRT display transform");
    }

    if grading.soft_proof.enabled || grading.soft_proof.show_gamut_warning {
        return Some("ICC soft proofing");
    }

    if grading.denoise_sharpen.ane_neural_denoise
        && grading.denoise_sharpen.ane_denoise_strength > 1e-4
    {
        return Some("ANE neural denoise");
    }

    if grading.denoise_sharpen.ane_neural_sharpen
        && grading.denoise_sharpen.ane_sharpen_strength > 1e-4
    {
        return Some("ANE neural sharpen");
    }

    if grading.denoise_sharpen.classical_denoise_enabled
        && (grading.denoise_sharpen.capture_sharpening_amount - 0.5).max(0.0) > 1e-4
    {
        return Some("Richardson-Lucy sharpening");
    }

    if grading.optics.defringe_purple_amount > 1e-4
        || grading.optics.defringe_green_amount > 1e-4
        || grading.optics.defringe_preview_mask
    {
        return Some("optical defringe");
    }

    let local_masks_compatible = grading
        .masks
        .local_masks
        .iter()
        .filter(|m| m.enabled)
        .all(|m| {
            matches!(
                m.kind,
                LocalMaskKind::LinearGradient { .. }
                    | LocalMaskKind::RadialGradient { .. }
                    | LocalMaskKind::RangeMask
            )
        });
    if !local_masks_compatible {
        return Some("freehand brush mask");
    }

    None
}

/// Evaluates whether the active `BaseRgbPreview` and `DarkroomGradingState` can execute
/// through the live WGPU Stages 5→7 fast path while maintaining strict colorimetric parity
/// ($\Delta E_{00} < 1.0$) with the CPU reference pipeline.
#[must_use]
pub fn can_use_gpu_fast_path(base: &BaseRgbPreview, grading: &DarkroomGradingState) -> bool {
    let resolved = grading.resolved_for_render();
    gpu_fallback_reason(base, resolved.as_ref()).is_none()
}

struct CachedGpuPipelines {
    ctx: GpuContext,
    adapter_name: String,
    spot: SpotPipeline,
    stage5: Stage5Pipeline,
    stage6: Stage6Pipeline,
    stage7: Stage7Pipeline,
    workspace: rraw_gpu::FusedWorkspace,
}

enum GpuEngineState {
    Uninitialized,
    Ready(Box<CachedGpuPipelines>),
    Unavailable,
}

/// Lazily initialized WGPU interactive preview engine caching compiled Stages 5–7 compute pipelines.
pub struct GpuPreviewEngine {
    state: GpuEngineState,
    last_fallback_reason: Option<&'static str>,
    last_gpu_clipping: bool,
}

impl Default for GpuPreviewEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuPreviewEngine {
    /// Creates an uninitialized engine; GPU adapter and pipelines are compiled lazily on first GPU frame.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: GpuEngineState::Uninitialized,
            last_fallback_reason: None,
            last_gpu_clipping: false,
        }
    }

    /// Returns whether the last GPU Stage 7 pass detected highlight clipping above display headroom.
    #[must_use]
    pub const fn last_gpu_clipping(&self) -> bool {
        self.last_gpu_clipping
    }

    /// Returns the active GPU adapter name once initialized, or `None` if unavailable/uninitialized.
    #[must_use]
    pub fn adapter_name(&self) -> Option<&str> {
        match &self.state {
            GpuEngineState::Ready(pipes) => Some(pipes.adapter_name.as_str()),
            GpuEngineState::Uninitialized | GpuEngineState::Unavailable => None,
        }
    }

    /// Returns the human-readable reason why the last frame fell back to CPU, if any.
    #[must_use]
    pub const fn last_fallback_reason(&self) -> Option<&'static str> {
        self.last_fallback_reason
    }

    /// Attempts lazy initialization and returns whether a live WGPU backend is available.
    pub fn ensure_initialized(&mut self) -> bool {
        if matches!(self.state, GpuEngineState::Uninitialized) {
            self.state = match init_cached_pipelines() {
                Ok(pipes) => GpuEngineState::Ready(Box::new(pipes)),
                Err(_) => GpuEngineState::Unavailable,
            };
        }
        matches!(self.state, GpuEngineState::Ready(_))
    }

    /// Renders the interactive preview and histogram with explicit display headroom (`1.0` for SDR,
    /// `> 1.0` for EDR), using the fused live WGPU backend when eligible and available.
    #[must_use]
    pub fn render_preview_profiled_with_headroom(
        &mut self,
        base: &BaseRgbPreview,
        grading: &DarkroomGradingState,
        gpu_enabled: bool,
        headroom: f32,
    ) -> (
        egui::ColorImage,
        HistogramData,
        PipelineTiming,
        PreviewBackendKind,
    ) {
        let resolved = grading.resolved_for_render();
        let grading = resolved.as_ref();
        if !gpu_enabled {
            self.last_fallback_reason = Some("disabled by user");
            self.last_gpu_clipping = false;
            let (img, hist, timing) = render_preview_from_base_profiled(base, grading);
            return (img, hist, timing, PreviewBackendKind::CpuRayon);
        }

        if let Some(reason) = gpu_fallback_reason(base, grading) {
            self.last_fallback_reason = Some(reason);
            self.last_gpu_clipping = false;
            let (img, hist, timing) = render_preview_from_base_profiled(base, grading);
            return (img, hist, timing, PreviewBackendKind::CpuRayon);
        }

        if !self.ensure_initialized() {
            self.last_fallback_reason = Some("no WGPU adapter available");
            self.last_gpu_clipping = false;
            let (img, hist, timing) = render_preview_from_base_profiled(base, grading);
            return (img, hist, timing, PreviewBackendKind::CpuRayon);
        }

        if let GpuEngineState::Ready(pipes) = &mut self.state {
            if let Ok((img, hist, timing, has_clipping)) =
                execute_gpu_preview_stages(pipes, base, grading, headroom)
            {
                self.last_fallback_reason = None;
                self.last_gpu_clipping = has_clipping;
                return (img, hist, timing, PreviewBackendKind::GpuWgpu);
            }
        }

        self.last_fallback_reason = Some("GPU stage execution error");
        self.last_gpu_clipping = false;
        let (img, hist, timing) = render_preview_from_base_profiled(base, grading);
        (img, hist, timing, PreviewBackendKind::CpuRayon)
    }

    /// Renders the interactive preview and histogram in SDR headroom (`1.0`), using the live WGPU
    /// backend when `gpu_enabled` is true, the grading qualifies for the GPU fast path, and an
    /// adapter is available. Automatically falls back to the CPU/Rayon pipeline otherwise.
    #[must_use]
    pub fn render_preview_profiled(
        &mut self,
        base: &BaseRgbPreview,
        grading: &DarkroomGradingState,
        gpu_enabled: bool,
    ) -> (
        egui::ColorImage,
        HistogramData,
        PipelineTiming,
        PreviewBackendKind,
    ) {
        self.render_preview_profiled_with_headroom(base, grading, gpu_enabled, 1.0)
    }
}

fn init_cached_pipelines() -> Result<CachedGpuPipelines, GpuError> {
    let ctx = GpuContext::new_headless()?;
    let adapter_name = ctx.adapter().get_info().name;
    let spot = SpotPipeline::new(&ctx)?;
    let stage5 = Stage5Pipeline::new(&ctx)?;
    let stage6 = Stage6Pipeline::new(&ctx)?;
    let stage7 = Stage7Pipeline::new(&ctx)?;
    Ok(CachedGpuPipelines {
        ctx,
        adapter_name,
        spot,
        stage5,
        stage6,
        stage7,
        workspace: rraw_gpu::FusedWorkspace::new(),
    })
}

fn execute_gpu_preview_stages(
    pipes: &mut CachedGpuPipelines,
    base: &BaseRgbPreview,
    grading: &DarkroomGradingState,
    headroom: f32,
) -> Result<(egui::ColorImage, HistogramData, PipelineTiming, bool), GpuError> {
    let preview_w = base.width;
    let preview_h = base.height;
    let width_u32 = u32::try_from(preview_w).map_err(|_| GpuError::BufferLengthMismatch {
        expected: usize::MAX,
        actual: preview_w,
    })?;
    let height_u32 = u32::try_from(preview_h).map_err(|_| GpuError::BufferLengthMismatch {
        expected: usize::MAX,
        actual: preview_h,
    })?;
    let num_pixels = preview_w.saturating_mul(preview_h);
    let mut timing = PipelineTiming::new();

    // Pre-Stage-5: camera matrix + WB + exposure + shadows/highlights/blacks into flat linear RGB.
    let t_s5 = StageTimer::start(
        PipelineStageId::Stage5Optics,
        ExecutionBackend::GpuMetal,
        num_pixels,
    );
    let (linear_rgb, frame_geom) = build_pre_stage5_linear_rgb(base, grading);
    let warped_sem = super::masks::warp_semantic_masks(&base.semantic_masks, &frame_geom);

    let effective_clut = super::pipeline::resolve_effective_stage5_clut(grading);
    let has_curves = !grading.tone_curves.is_identity();
    let has_clut = effective_clut.is_some();
    let has_color_balance = !grading.color.color_balance.is_neutral();
    let has_hsl_color = !grading.color.hsl_color.is_neutral();
    let has_local_detail = !grading.tone.local_detail.is_neutral();
    let has_tone_equalizer = !grading.tone.tone_equalizer.is_neutral();
    let has_grain_halation = !grading.effects.grain_halation.is_neutral();
    let s5_params = if has_curves
        || has_clut
        || has_color_balance
        || has_hsl_color
        || has_local_detail
        || has_tone_equalizer
        || has_grain_halation
    {
        let mut params = Stage5Params::new(width_u32, height_u32, 0, 0, 0.0);
        if has_tone_equalizer {
            params = params.with_tone_equalizer(grading.tone.tone_equalizer);
        }
        if has_color_balance {
            params = params.with_color_balance(grading.color.color_balance);
        }
        if has_hsl_color {
            params = params.with_hsl_color(grading.color.hsl_color);
        }
        if has_local_detail {
            params = params.with_local_detail(grading.tone.local_detail);
        }
        if has_grain_halation {
            let mut gh = grading.effects.grain_halation;
            if gh.seed == 0 {
                gh.seed = rraw_color::pcg_hash(
                    (base.width as u32)
                        ^ ((base.height as u32) << 16)
                        ^ base.as_shot_wb[0].to_bits(),
                );
            }
            params = params.with_grain_halation(gh);
        }
        if has_curves {
            let lut = rraw_color::curves::generate_1d_lut_1024(&grading.tone_curves);
            params = params.with_tone_curves(lut);
        }
        if let Some((lut, strength)) = effective_clut {
            params = params.with_clut_3d_arc(lut, strength);
        }
        Some(params)
    } else {
        None
    };
    t_s5.finish_and_record(&mut timing);

    let t_s6 = StageTimer::start(
        PipelineStageId::Stage6TonalGrading,
        ExecutionBackend::GpuMetal,
        num_pixels,
    );
    let stage6_masks = grading.to_stage6_masks_params();
    let s6_params = if !stage6_masks.masks.is_empty() {
        Some(Stage6Params {
            width: width_u32,
            height: height_u32,
            masks: stage6_masks,
        })
    } else {
        None
    };
    let sem_rgba = if s6_params.is_some() {
        build_interleaved_semantic_rgba(warped_sem.as_ref())
    } else {
        None
    };
    let sem_pass = sem_rgba.as_ref().map(|(buf, sw, sh)| SemanticMaskPass {
        rgba_probabilities: buf.as_slice(),
        width: *sw,
        height: *sh,
    });
    t_s6.finish_and_record(&mut timing);

    // Fused single-submit GPU execution across active Stages 5 → 6 → 7 (zero intermediate readbacks).
    let t_s7 = StageTimer::start(
        PipelineStageId::Stage7EdrDisplay,
        ExecutionBackend::GpuMetal,
        num_pixels,
    );
    let safe_headroom = if headroom.is_finite() {
        headroom.clamp(1.0, 16.0)
    } else {
        1.0
    };
    let s7_params = Stage7Params {
        width: width_u32,
        height: height_u32,
        headroom: safe_headroom,
    };
    let spot_params = grading
        .masks
        .spots
        .iter()
        .any(|s| s.enabled)
        .then(|| SpotParams {
            width: width_u32,
            height: height_u32,
            spots: grading.masks.spots.clone(),
        });
    let fused_req = FusedPreviewRequest {
        linear_rgb: &linear_rgb,
        stage_spots: spot_params.as_ref().map(|p| (&pipes.spot, p)),
        stage5: s5_params.as_ref(),
        stage6: s6_params.as_ref().map(|p| (p, sem_pass)),
        stage7: s7_params,
    };
    let has_active_person = grading.masks.person_masks.iter().any(|m| !m.is_neutral());
    let person_masks_opt = (has_active_person || grading.masks.show_person_mask_overlay.is_some())
        .then(|| {
            super::masks::infer_preview_person_masks(
                &base.samples_rgb,
                base.width,
                base.height,
                base.as_shot_wb,
                base.cam_to_srgb,
            )
        });
    let warped_person = person_masks_opt
        .as_deref()
        .map(|pm| super::masks::warp_person_masks(pm, &frame_geom));
    let person_planes = if has_active_person {
        warped_person.as_deref().and_then(|pm| {
            let pw = u32::try_from(pm.width).ok()?;
            let ph = u32::try_from(pm.height).ok()?;
            let n = pm.width.checked_mul(pm.height)?;
            if n == 0 {
                return None;
            }
            let mut planes = Vec::with_capacity(n.saturating_mul(5));
            planes.extend_from_slice(&pm.face);
            planes.extend_from_slice(&pm.skin);
            planes.extend_from_slice(&pm.eyes);
            planes.extend_from_slice(&pm.hair);
            planes.extend_from_slice(&pm.clothing);
            Some((planes, pw, ph))
        })
    } else {
        None
    };
    let lasso_grids: Vec<Option<super::masks::PrecomputedLassoGrid>> = grading
        .masks
        .lasso_masks
        .iter()
        .enumerate()
        .map(|(idx, layer)| {
            super::masks::PrecomputedLassoGrid::from_layer(
                Some(base),
                layer,
                grading.masks.show_lasso_mask_overlay == Some(idx),
            )
        })
        .collect();
    let precomputed_lasso_planes: Vec<Option<rraw_gpu::PrecomputedLassoPlane<'_>>> = grading
        .masks
        .lasso_masks
        .iter()
        .zip(lasso_grids.iter())
        .filter(|(layer, _)| layer.is_stage6_renderable())
        .map(|(_, grid_opt)| {
            grid_opt.as_ref().and_then(|g| {
                Some(rraw_gpu::PrecomputedLassoPlane {
                    weights: g.weights.as_slice(),
                    width: u32::try_from(g.width).ok()?,
                    height: u32::try_from(g.height).ok()?,
                })
            })
        })
        .collect();
    let extra_pass = person_planes
        .as_ref()
        .map(|(buf, pw, ph)| rraw_gpu::ExtraMaskPass {
            planes: buf.as_slice(),
            width: *pw,
            height: *ph,
            plane_count: 5,
        });
    let fused_out = rraw_gpu::execute_stages5_to_7_fused_with_lasso(
        &mut pipes.workspace,
        &pipes.ctx,
        &pipes.stage5,
        &pipes.stage6,
        &pipes.stage7,
        &fused_req,
        rraw_gpu::Stage6MaskPasses {
            extra: extra_pass,
            precomputed_lasso: &precomputed_lasso_planes,
        },
    )?;
    let (color_image, hist_data) = finalize_post_drt_display(
        warped_sem.as_ref(),
        warped_person.as_deref(),
        &lasso_grids,
        &fused_out.drt_rgb,
        preview_w,
        preview_h,
        grading,
    );
    t_s7.finish_and_record(&mut timing);

    Ok((color_image, hist_data, timing, fused_out.has_clipping))
}
