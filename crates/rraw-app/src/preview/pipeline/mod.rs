#![forbid(unsafe_code)]

//! Unified color rendering pipeline, LUT evaluation, tone curves, and export rasterization.

use super::masks::PrecomputedLassoGrid;
use super::types::BaseRgbPreview;
use crate::state::*;

pub use super::render::{
    generate_preview_image, render_export_image, render_export_image_with_depth,
    render_preview_from_base, render_preview_from_base_profiled, ExportRasterBuffer,
};

mod ane_cache;
mod eval;
mod lighting;
mod profiles;
#[cfg(test)]
mod tests;

pub use profiles::resolve_effective_stage5_clut;

use lighting::{compute_smart_lighting_map, preprocess_base_samples};

/// Precomputed frame dimensions, optical distortion, lens vignetting, and geometric warp state.
#[derive(Debug, Clone, Copy)]
pub struct FrameGeometry {
    pub preview_w: usize,
    pub preview_h: usize,
    pub cx: f32,
    pub cy: f32,
    pub max_radius_sq: f32,
    pub k_dist: f32,
    pub v_gain: f32,
    pub cos_rot: f32,
    pub sin_rot: f32,
    pub flip_x: f32,
    pub flip_y: f32,
    pub keystone_v: f32,
    pub keystone_h: f32,
    pub auto_zoom: f32,
    pub is_identity_geom_base: bool,
}

impl FrameGeometry {
    /// Inverse-maps output pixel coordinates `(orig_x, orig_y)` to `(kx, ky, src_x, src_y)` in unwarped source pixel space.
    #[inline]
    #[must_use]
    pub fn map_output_xy_to_source_xy(&self, orig_x: f32, orig_y: f32) -> (f32, f32, f32, f32) {
        let raw_dx = (orig_x - self.cx) * self.flip_x;
        let raw_dy = (orig_y - self.cy) * self.flip_y;
        let rx = raw_dx * self.cos_rot + raw_dy * self.sin_rot;
        let ry = -raw_dx * self.sin_rot + raw_dy * self.cos_rot;
        let v_scale = (1.0 + self.keystone_v * (ry / self.cy)).max(0.1);
        let kx = (rx / v_scale) / self.auto_zoom;
        let h_scale = (1.0 + self.keystone_h * (kx / self.cx)).max(0.1);
        let ky = (ry / h_scale) / self.auto_zoom;

        let warp = if self.k_dist.abs() > 1e-5 {
            let r2 = (kx * kx + ky * ky) / self.max_radius_sq;
            1.0 + self.k_dist * r2
        } else {
            1.0
        };
        (kx, ky, self.cx + kx * warp, self.cy + ky * warp)
    }

    /// Inverse-maps normalized output coordinates `(u_norm, v_norm)` to normalized unwarped source coordinates `(src_u, src_v)`.
    #[inline]
    #[must_use]
    pub fn map_output_uv_to_source_uv(&self, u_norm: f32, v_norm: f32) -> (f32, f32) {
        if self.is_identity_geom_base {
            return (u_norm.clamp(0.0, 1.0), v_norm.clamp(0.0, 1.0));
        }
        let orig_x = u_norm * self.preview_w as f32;
        let orig_y = v_norm * self.preview_h as f32;
        let (_, _, src_x, src_y) = self.map_output_xy_to_source_xy(orig_x, orig_y);
        (
            (src_x / (self.preview_w.max(1) as f32)).clamp(0.0, 1.0),
            (src_y / (self.preview_h.max(1) as f32)).clamp(0.0, 1.0),
        )
    }
}

/// Prevents magenta/violet color casts in clipped sensor highlights when white-balance
/// multipliers exceed the green channel (e.g. R=2.2, G=1.0, B=1.8).
///
/// Non-clipped pixels (`max(r, g, b) < 0.99`) and unclipped HDR float pixels (`> 1.30`)
/// are returned unchanged. Saturated sensor highlights (`0.99..=1.30`, covering sensors
/// whose ADC max exceeds nominal white level such as `4095 / 3800 = 1.08`) are smoothly
/// clamped to the minimum WB channel ceiling so clipped whites stay achromatic white.
#[inline]
#[must_use]
pub fn clip_saturated_sensor_highlights(rgb: [f32; 3], eff_wb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let peak = r.max(g).max(b);
    if !(0.99..=1.30).contains(&peak) {
        return rgb;
    }
    let min_wb = eff_wb[0].min(eff_wb[1]).min(eff_wb[2]);
    if !min_wb.is_finite() || min_wb <= 0.0 {
        return rgb;
    }
    let clamp_ch = |val: f32, wb: f32| -> f32 {
        if wb > 0.0 && val > 0.0 {
            let max_raw = min_wb / wb;
            val.min(max_raw)
        } else {
            val
        }
    };
    let t = ((peak - 0.99) / 0.01).clamp(0.0, 1.0);
    let cr = clamp_ch(r, eff_wb[0]);
    let cg = clamp_ch(g, eff_wb[1]);
    let cb = clamp_ch(b, eff_wb[2]);
    [r + (cr - r) * t, g + (cg - g) * t, b + (cb - b) * t]
}

/// Precomputed scalar/matrix grading uniforms shared across every pixel in a frame.
#[derive(Debug, Clone, Copy)]
pub struct GradingUniformPayload {
    pub combined_mat: [f32; 9],
    pub eff_wb: [f32; 3],
    pub has_tonal_adjustment: bool,
    pub has_curves: bool,
    pub base_contrast_factor: f32,
    pub base_vibrance: f32,
    pub user_vibrance: f32,
    pub user_sat: f32,
    pub has_creative_vignette: bool,
    pub cv_amt: f32,
    pub cv_mid: f32,
    pub cv_feather: f32,
    pub cv_round: f32,
}

/// Heap-allocated precomputed pixel, gain-map, curve-LUT, and spatial brush/lasso grid buffers.
pub struct FramePrecomputedBuffers {
    pub processed_samples: Option<Vec<[f32; 3]>>,
    pub smart_lighting_map: Option<Vec<f32>>,
    pub curves_lut: Box<[[f32; 4]; 1024]>,
    pub brush_grids: Vec<Option<PrecomputedBrushGrid>>,
    pub lasso_grids: Vec<Option<PrecomputedLassoGrid>>,
}

/// Single-slot thread-local cache for `LensfunDatabase::find_lens` + `interpolate_model`
/// results, keyed by `(override_name, focal_bits, aperture_bits)`.
struct CachedLensOverride {
    override_name: String,
    focal_bits: u32,
    aperture_bits: Option<u32>,
    kv: Option<(f32, f32)>,
}

thread_local! {
    static LENS_OVERRIDE_CACHE: std::cell::RefCell<Option<CachedLensOverride>> =
        const { std::cell::RefCell::new(None) };
}

/// Resolves `(distortion_k1, vignette_v1)` for a named lens override without
/// allocating a `MatchedLens` or re-scanning `LensfunDatabase` on repeated frames.
fn resolve_lens_override_kv(
    override_name: &str,
    focal: f32,
    aperture: Option<f32>,
) -> Option<(f32, f32)> {
    let focal_bits = focal.to_bits();
    let aperture_bits = aperture.map(f32::to_bits);

    let hit = LENS_OVERRIDE_CACHE.with_borrow(|c| {
        c.as_ref()
            .filter(|e| {
                e.override_name == override_name
                    && e.focal_bits == focal_bits
                    && e.aperture_bits == aperture_bits
            })
            .map(|e| e.kv)
    });
    if let Some(kv) = hit {
        return kv;
    }

    let db = rraw_optics::LensfunDatabase::global();
    let kv = db.find_lens(override_name).map(|lens| {
        let model = db.interpolate_model(lens, focal, aperture);
        (model.distortion.k1, model.vignette.v1)
    });

    let entry = CachedLensOverride {
        override_name: override_name.to_string(),
        focal_bits,
        aperture_bits,
        kv,
    };
    LENS_OVERRIDE_CACHE.with_borrow_mut(|c| *c = Some(entry));
    kv
}

/// Computes effective `(k_dist, v_gain)` for the current frame without cloning `MatchedLens`.
fn resolve_optical_distortion_and_vignette(
    base: &BaseRgbPreview,
    grading: &DarkroomGradingState,
) -> (f32, f32) {
    match grading.optics.optical_tab {
        OpticalCorrectionTab::Profile => {
            if !grading.optics.lens_profile_auto {
                return (0.0, 0.0);
            }
            let base_kv = if grading.optics.lcp_profile_enabled {
                grading
                    .optics
                    .lcp_profile_path
                    .as_deref()
                    .and_then(profiles::load_cached_lcp)
                    .map(|lcp| {
                        let m = lcp.interpolate_model(base.focal_length_mm);
                        (m.distortion.k1, m.vignette.v1)
                    })
            } else {
                None
            }
            .or_else(|| {
                if let Some(override_name) = &grading.optics.lens_profile_override {
                    resolve_lens_override_kv(
                        override_name,
                        base.focal_length_mm.unwrap_or(50.0),
                        base.aperture_f_number,
                    )
                    .or_else(|| {
                        base.matched_lens
                            .as_ref()
                            .map(|m| (m.model.distortion.k1, m.model.vignette.v1))
                    })
                } else {
                    base.matched_lens
                        .as_ref()
                        .map(|m| (m.model.distortion.k1, m.model.vignette.v1))
                }
            });
            if let Some((k1, v1)) = base_kv {
                let dist_scale = (grading.optics.lens_distortion_strength / 100.0).max(0.0);
                let vig_scale = (grading.optics.lens_vignette_strength / 100.0).max(0.0);
                (k1 * dist_scale, v1 * vig_scale)
            } else {
                (0.0, 0.0)
            }
        }
        OpticalCorrectionTab::Manual => {
            let kd = if grading.optics.distortion_correction {
                (grading.optics.distortion_amount / 100.0) * 0.15
            } else {
                0.0
            };
            let vg = if grading.optics.vignette_correction {
                (grading.optics.vignette_amount / 100.0) * 0.65
            } else {
                0.0
            };
            (kd, vg)
        }
    }
}

/// Shared precomputed frame state for per-pixel evaluation across both interactive preview and export.
///
/// Guarantees 100% mathematical parity between `render_preview_from_base_profiled` and
/// `render_export_image_with_depth` while eliminating ~450 lines of duplicated pixel math.
pub struct PreparedGradingFrame<'a> {
    base: &'a BaseRgbPreview,
    grading: &'a DarkroomGradingState,
    geometry: FrameGeometry,
    uniforms: GradingUniformPayload,
    buffers: FramePrecomputedBuffers,
    person_masks: Option<std::sync::Arc<rraw_ai::PersonMaskSet>>,
    effective_clut: Option<(std::sync::Arc<rraw_color::ColorLut3d>, f32)>,
}

impl<'a> PreparedGradingFrame<'a> {
    /// Precomputes all frame-level matrices, LUTs, denoise/defringe buffers, AABB brush grids,
    /// AI person segmentation maps, lasso/SAM probability grids, and smart lighting gain maps.
    #[must_use]
    pub fn prepare(
        base: &'a BaseRgbPreview,
        grading: &'a DarkroomGradingState,
        allow_defringe_mask: bool,
    ) -> Self {
        Self::prepare_with_options(base, grading, allow_defringe_mask, true)
    }

    /// Precomputes frame state, skipping AI person/lasso inference when `precompute_ai_masks` is `false`
    /// (for pre-Stage-5 GPU prep and interactive eyedropper pixel sampling).
    #[must_use]
    pub fn prepare_with_options(
        base: &'a BaseRgbPreview,
        grading: &'a DarkroomGradingState,
        allow_defringe_mask: bool,
        precompute_ai_masks: bool,
    ) -> Self {
        let preview_w = base.width;
        let preview_h = base.height;

        let exposure_gain = 2.0_f32.powf(grading.tone.exposure_ev);
        let kelvin_ratio = (grading.color.kelvin / 5500.0).clamp(0.4, 2.5);
        let r_temp_scale = kelvin_ratio.powf(0.85);
        let b_temp_scale = (1.0 / kelvin_ratio).powf(0.85);
        let tint_scale = 1.0 - (grading.color.tint / 100.0);

        let eff_wb_r = base.as_shot_wb[0] * r_temp_scale;
        let eff_wb_g = base.as_shot_wb[1] * tint_scale;
        let eff_wb_b = base.as_shot_wb[2] * b_temp_scale;

        let mat = base.cam_to_srgb;
        let cx = preview_w as f32 * 0.5;
        let cy = preview_h as f32 * 0.5;
        let max_radius_sq = (cx * cx + cy * cy).max(1.0);

        let (k_dist, v_gain) = resolve_optical_distortion_and_vignette(base, grading);

        let rot_deg = grading.geometry.rotation_degrees;
        let rot_rad = rot_deg.to_radians();
        let cos_rot = rot_rad.cos();
        let sin_rot = rot_rad.sin();

        let flip_x = if grading.geometry.flip_horizontal {
            -1.0
        } else {
            1.0
        };
        let flip_y = if grading.geometry.flip_vertical {
            -1.0
        } else {
            1.0
        };

        let (keystone_v, keystone_h) = if grading.geometry.geometry_enabled {
            (
                grading.geometry.keystone_vertical / 100.0,
                grading.geometry.keystone_horizontal / 100.0,
            )
        } else {
            (0.0, 0.0)
        };

        let processed_samples = preprocess_base_samples(
            base,
            grading,
            [eff_wb_r, eff_wb_g, eff_wb_b],
            allow_defringe_mask,
        );

        let has_creative_vignette = grading.effects.vignette_enabled
            && grading.effects.creative_vignette_amount.abs() > 0.1;
        let cv_amt = grading.effects.creative_vignette_amount / 100.0;
        let cv_mid = (grading.effects.creative_vignette_midpoint / 100.0).clamp(0.05, 0.95);
        let cv_feather = (grading.effects.creative_vignette_feather / 100.0).clamp(0.05, 0.95);
        let cv_round = (grading.effects.creative_vignette_roundness / 100.0).clamp(-1.0, 1.0);

        let curves_lut = rraw_color::curves::generate_1d_lut_1024(&grading.tone_curves);
        let has_curves = !grading.tone_curves.is_identity();
        let brush_grids: Vec<Option<PrecomputedBrushGrid>> = grading
            .masks
            .local_masks
            .iter()
            .map(PrecomputedBrushGrid::from_layer)
            .collect();

        let opt_zoom = if k_dist > 1e-5 {
            let mut z = 1.0 + k_dist * 0.8;
            for _ in 0..4 {
                let f = z * z * z - z * z - k_dist;
                let fp = 3.0 * z * z - 2.0 * z;
                if fp.abs() > 1e-6 {
                    z -= f / fp;
                }
            }
            z.max(1.0)
        } else if k_dist < -1e-5 {
            let min_warp = 1.0 + k_dist * (cx * cx / max_radius_sq);
            (1.0 / min_warp.max(0.1)).max(1.0)
        } else {
            1.0
        };

        let geom_zoom = if grading.geometry.geometry_enabled && grading.geometry.auto_crop_geometry
        {
            let abs_rot = rot_deg.abs().to_radians();
            let rot_zoom = abs_rot.cos() + abs_rot.sin() * (cy / cx.max(1.0));
            let k_zoom = 1.0
                + (grading
                    .geometry
                    .keystone_vertical
                    .abs()
                    .max(grading.geometry.keystone_horizontal.abs())
                    / 100.0)
                    * 0.5;
            (rot_zoom * k_zoom).max(1.0)
        } else {
            1.0
        };
        let auto_zoom = geom_zoom * opt_zoom;

        let is_identity_geom_base = rot_deg.abs() < 1e-4
            && k_dist.abs() < 1e-5
            && keystone_v.abs() < 1e-5
            && keystone_h.abs() < 1e-5
            && flip_x > 0.0
            && flip_y > 0.0
            && (auto_zoom - 1.0).abs() < 1e-4;

        let has_tonal_adjustment = grading.tone.shadows.abs() > 0.01
            || grading.tone.highlights.abs() > 0.01
            || grading.tone.blacks.abs() > 0.01;

        let combined_mat = [
            mat[0] * eff_wb_r * exposure_gain,
            mat[1] * eff_wb_g * exposure_gain,
            mat[2] * eff_wb_b * exposure_gain,
            mat[3] * eff_wb_r * exposure_gain,
            mat[4] * eff_wb_g * exposure_gain,
            mat[5] * eff_wb_b * exposure_gain,
            mat[6] * eff_wb_r * exposure_gain,
            mat[7] * eff_wb_g * exposure_gain,
            mat[8] * eff_wb_b * exposure_gain,
        ];

        let base_contrast_factor = 1.0 + (grading.tone.contrast / 100.0).clamp(-0.8, 2.0);
        let base_vibrance = 0.10_f32;
        let user_vibrance = grading.tone.vibrance / 100.0;
        let user_sat = grading.tone.saturation / 100.0;

        let effective_samples = processed_samples.as_deref().unwrap_or(&base.samples_rgb);
        let smart_lighting_map = compute_smart_lighting_map(
            effective_samples,
            preview_w,
            preview_h,
            [eff_wb_r, eff_wb_g, eff_wb_b],
            &combined_mat,
            &grading.smart_lighting,
        );

        let has_active_person = grading.masks.person_masks.iter().any(|m| !m.is_neutral());
        let person_masks = (precompute_ai_masks
            && (has_active_person || grading.masks.show_person_mask_overlay.is_some()))
        .then(|| {
            super::masks::infer_preview_person_masks(
                &base.samples_rgb,
                base.width,
                base.height,
                base.as_shot_wb,
                base.cam_to_srgb,
            )
        });

        let lasso_grids: Vec<Option<PrecomputedLassoGrid>> = if precompute_ai_masks {
            grading
                .masks
                .lasso_masks
                .iter()
                .enumerate()
                .map(|(idx, layer)| {
                    PrecomputedLassoGrid::from_layer(
                        Some(base),
                        layer,
                        grading.masks.show_lasso_mask_overlay == Some(idx),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

        Self {
            base,
            grading,
            geometry: FrameGeometry {
                preview_w,
                preview_h,
                cx,
                cy,
                max_radius_sq,
                k_dist,
                v_gain,
                cos_rot,
                sin_rot,
                flip_x,
                flip_y,
                keystone_v,
                keystone_h,
                auto_zoom,
                is_identity_geom_base,
            },
            uniforms: GradingUniformPayload {
                combined_mat,
                eff_wb: [eff_wb_r, eff_wb_g, eff_wb_b],
                has_tonal_adjustment,
                has_curves,
                base_contrast_factor,
                base_vibrance,
                user_vibrance,
                user_sat,
                has_creative_vignette,
                cv_amt,
                cv_mid,
                cv_feather,
                cv_round,
            },
            buffers: FramePrecomputedBuffers {
                processed_samples,
                smart_lighting_map,
                curves_lut,
                brush_grids,
                lasso_grids,
            },
            person_masks,
            effective_clut: resolve_effective_stage5_clut(grading),
        }
    }

    /// Returns the precomputed frame geometry and optical warp parameters.
    #[inline]
    #[must_use]
    pub const fn geometry(&self) -> &FrameGeometry {
        &self.geometry
    }

    /// Returns the precomputed scalar/matrix grading uniforms for this frame.
    #[inline]
    #[must_use]
    pub const fn uniforms(&self) -> &GradingUniformPayload {
        &self.uniforms
    }

    /// Returns the precomputed spatial brush acceleration grids.
    #[inline]
    #[must_use]
    pub fn brush_grids(&self) -> &[Option<PrecomputedBrushGrid>] {
        &self.buffers.brush_grids
    }

    /// Returns the precomputed spatial lasso / SAM probability grids.
    #[inline]
    #[must_use]
    pub fn lasso_grids(&self) -> &[Option<PrecomputedLassoGrid>] {
        &self.buffers.lasso_grids
    }

    /// Returns the inferred 5-class CoreML AI person segmentation map if active.
    #[inline]
    #[must_use]
    pub fn person_masks(&self) -> Option<&rraw_ai::PersonMaskSet> {
        self.person_masks.as_deref()
    }

    /// Returns the effective linear RGB samples (after optional denoise/defringe pre-processing).
    #[inline]
    #[must_use]
    pub fn effective_samples(&self) -> &[[f32; 3]] {
        self.buffers
            .processed_samples
            .as_deref()
            .unwrap_or(&self.base.samples_rgb)
    }

    /// Returns the precomputed Smart Lighting per-pixel luminance gain map, if active.
    #[inline]
    #[must_use]
    pub fn smart_lighting_map(&self) -> Option<&[f32]> {
        self.buffers.smart_lighting_map.as_deref()
    }
}
