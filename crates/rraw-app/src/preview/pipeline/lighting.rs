use crate::state::*;

use super::super::types::BaseRgbPreview;
use super::ane_cache::{apply_ane_neural_denoise_rgb, apply_ane_neural_sharpen_rgb};
use super::clip_saturated_sensor_highlights;

pub(super) fn preprocess_base_samples(
    base: &BaseRgbPreview,
    grading: &DarkroomGradingState,
    eff_wb: [f32; 3],
    allow_defringe_mask: bool,
) -> Option<Vec<[f32; 3]>> {
    let preview_w = base.width;
    let preview_h = base.height;
    let classical_on = grading.denoise_sharpen.classical_denoise_enabled;
    let denoise_cfg = if classical_on {
        rraw_core::DenoiseConfig {
            chroma_amount: (grading.denoise_sharpen.color_denoise / 100.0).clamp(0.0, 1.0),
            luma_amount: (grading.denoise_sharpen.luma_denoise / 100.0).clamp(0.0, 1.0),
        }
    } else {
        rraw_core::DenoiseConfig {
            chroma_amount: 0.0,
            luma_amount: 0.0,
        }
    };
    let defringe_cfg = rraw_optics::DefringeConfig {
        purple_amount: (grading.optics.defringe_purple_amount / 100.0).clamp(0.0, 1.0),
        green_amount: (grading.optics.defringe_green_amount / 100.0).clamp(0.0, 1.0),
        threshold: grading.optics.defringe_threshold.clamp(0.01, 0.50),
    };
    let need_ane = grading.denoise_sharpen.ane_neural_denoise
        && grading.denoise_sharpen.ane_denoise_strength > 1e-4;
    let need_denoise =
        denoise_cfg.chroma_amount > 1e-4 || denoise_cfg.luma_amount > 1e-4 || need_ane;
    let need_defringe = defringe_cfg.purple_amount > 1e-4 || defringe_cfg.green_amount > 1e-4;
    let show_defringe_mask = allow_defringe_mask && grading.optics.defringe_preview_mask;
    let sharpen_excess = (grading.denoise_sharpen.capture_sharpening_amount - 0.5).max(0.0);
    let need_sharpen = !show_defringe_mask && sharpen_excess > 1e-4;
    let need_ane_sharpen = !show_defringe_mask
        && grading.denoise_sharpen.ane_neural_sharpen
        && grading.denoise_sharpen.ane_sharpen_strength > 1e-4;

    if !(need_denoise || need_defringe || show_defringe_mask || need_sharpen || need_ane_sharpen) {
        return None;
    }

    let mut s = base.samples_rgb.to_vec();
    if need_denoise {
        rraw_core::denoise_rgb_with_wb(&mut s, preview_w, preview_h, &denoise_cfg, Some(eff_wb));
        if need_ane {
            let str_f = (grading.denoise_sharpen.ane_denoise_strength / 100.0).clamp(0.0, 1.0);
            apply_ane_neural_denoise_rgb(&mut s, preview_w, preview_h, str_f);
        }
    }
    if need_sharpen && preview_w > 0 && preview_h > 0 {
        if let (Ok(w_u32), Ok(h_u32), Ok(noise_profile)) = (
            u32::try_from(preview_w),
            u32::try_from(preview_h),
            rraw_core::NoiseProfile::new(
                [0.0002; 3],
                [0.00005; 3],
                rraw_core::NoiseProfileSource::WaveletMadFallback,
            ),
        ) {
            let rl_params = rraw_optics::RichardsonLucyParams {
                iterations: if sharpen_excess >= 1.0 { 2 } else { 1 },
                epsilon: 1e-4,
                base_psf_sigma: (0.45 + sharpen_excess * 0.45).clamp(0.35, 1.25),
                deringing_threshold: 0.08,
                noise_profile,
            };
            let mut flat_rgb = Vec::with_capacity(s.len().saturating_mul(3));
            for px in &s {
                flat_rgb.extend_from_slice(px);
            }
            let deconvolved =
                rraw_optics::execute_richardson_lucy(&flat_rgb, w_u32, h_u32, &rl_params);
            let blend = sharpen_excess.clamp(0.0, 1.0);
            if deconvolved.len() == s.len().saturating_mul(3) {
                for (i, px) in s.iter_mut().enumerate() {
                    px[0] = px[0] * (1.0 - blend) + deconvolved[i * 3] * blend;
                    px[1] = px[1] * (1.0 - blend) + deconvolved[i * 3 + 1] * blend;
                    px[2] = px[2] * (1.0 - blend) + deconvolved[i * 3 + 2] * blend;
                }
            }
        }
    }
    if need_ane_sharpen && preview_w > 0 && preview_h > 0 {
        let str_f = (grading.denoise_sharpen.ane_sharpen_strength / 100.0).clamp(0.0, 1.0);
        apply_ane_neural_sharpen_rgb(&mut s, preview_w, preview_h, str_f);
    }
    if show_defringe_mask {
        rraw_optics::defringe_mask_rgb(&mut s, preview_w, preview_h, &defringe_cfg);
    } else if need_defringe {
        rraw_optics::defringe_rgb(&mut s, preview_w, preview_h, &defringe_cfg);
    }
    Some(s)
}

pub(super) fn compute_smart_lighting_map(
    effective_samples: &[[f32; 3]],
    preview_w: usize,
    preview_h: usize,
    eff_wb: [f32; 3],
    combined_mat: &[f32; 9],
    smart_lighting: &rraw_core::SmartLightingParams,
) -> Option<Vec<f32>> {
    if !smart_lighting.is_active() {
        return None;
    }
    let n_pix = preview_w * preview_h;
    let mut rgb_linear = Vec::with_capacity(n_pix);
    for s in effective_samples.iter().take(n_pix) {
        let [r, g, b] = clip_saturated_sensor_highlights(*s, eff_wb);
        let r_scaled = (combined_mat[0] * r + combined_mat[1] * g + combined_mat[2] * b).max(0.0);
        let g_scaled = (combined_mat[3] * r + combined_mat[4] * g + combined_mat[5] * b).max(0.0);
        let b_scaled = (combined_mat[6] * r + combined_mat[7] * g + combined_mat[8] * b).max(0.0);
        rgb_linear.push([r_scaled, g_scaled, b_scaled]);
    }
    if rgb_linear.len() != n_pix {
        return None;
    }
    let orig_lumas: Vec<f32> = rgb_linear
        .iter()
        .map(|rgb| rraw_color::smart_lighting::aces_cg_luminance(*rgb).max(0.0))
        .collect();
    rraw_color::smart_lighting::apply_smart_lighting_acescg(
        &mut rgb_linear,
        preview_w,
        preview_h,
        smart_lighting,
    )
    .ok()?;
    let gains = rgb_linear
        .iter()
        .enumerate()
        .map(|(i, mapped)| {
            let orig_y = orig_lumas[i];
            let mapped_y = rraw_color::smart_lighting::aces_cg_luminance(*mapped).max(0.0);
            if orig_y > 1e-7 {
                mapped_y / orig_y
            } else {
                1.0
            }
        })
        .collect();
    Some(gains)
}
