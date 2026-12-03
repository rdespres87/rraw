#![forbid(unsafe_code)]

use egui::Color32;
use rayon::prelude::*;

use super::super::masks;
use super::super::pipeline::{FrameGeometry, PreparedGradingFrame};
use super::super::types::BaseRgbPreview;
use crate::state::{DarkroomGradingState, HistogramData};

pub(super) fn build_pre_stage5_linear_rgb(
    base: &BaseRgbPreview,
    grading: &DarkroomGradingState,
) -> (Vec<f32>, FrameGeometry) {
    let frame = PreparedGradingFrame::prepare_with_options(base, grading, false, false);
    let geom = *frame.geometry();
    let preview_w = frame.preview_w();
    let preview_h = frame.preview_h();
    let mut flat = vec![0.0_f32; preview_w.saturating_mul(preview_h).saturating_mul(3)];
    flat.par_chunks_exact_mut(preview_w.saturating_mul(3))
        .enumerate()
        .for_each(|(py, row_dst)| {
            for (px, dst) in row_dst.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *dst = frame.evaluate_pre_stage5_linear(px, py);
            }
        });
    (flat, geom)
}

pub(super) fn build_interleaved_semantic_rgba(
    sem: &rraw_ai::SemanticMaskSet,
) -> Option<(Vec<f32>, u32, u32)> {
    let sw = u32::try_from(sem.width).ok()?;
    let sh = u32::try_from(sem.height).ok()?;
    let n = sem.width.checked_mul(sem.height)?;
    if n == 0
        || sem.subject.len() != n
        || sem.sky.len() != n
        || sem.background.len() != n
        || sem.portrait.len() != n
    {
        return None;
    }
    let mut rgba = Vec::with_capacity(n.saturating_mul(4));
    for i in 0..n {
        rgba.push(sem.subject[i]);
        rgba.push(sem.sky[i]);
        rgba.push(sem.background[i]);
        rgba.push(sem.portrait[i]);
    }
    Some((rgba, sw, sh))
}

struct RowHist {
    r: [u32; 256],
    g: [u32; 256],
    b: [u32; 256],
    lum: [u32; 256],
    vs: Vec<u32>,
    sc: u32,
    hc: u32,
}

/// Parameters for creative vignette shaping.
#[derive(Clone, Copy)]
struct CreativeVignetteParams {
    cx: f32,
    cy: f32,
    amount: f32,
    midpoint: f32,
    feather: f32,
    roundness: f32,
}

/// Applies creative vignette attenuation/boost to a linear post-DRT pixel.
fn apply_creative_vignette(
    rgb: &mut [f32; 3],
    px: usize,
    py: usize,
    params: CreativeVignetteParams,
) {
    let fx = px as f32;
    let fy = py as f32;
    let u_rel = (fx - params.cx) / params.cx.max(1.0);
    let v_rel = (fy - params.cy) / params.cy.max(1.0);
    let r_ellip = (u_rel * u_rel + v_rel * v_rel).sqrt();
    let r_circ = ((fx - params.cx).powi(2) + (fy - params.cy).powi(2)).sqrt()
        / params.cx.min(params.cy).max(1.0);
    let r_rect = u_rel.abs().max(v_rel.abs());
    let r_dist = if params.roundness > 0.0 {
        r_ellip * (1.0 - params.roundness) + r_circ * params.roundness
    } else {
        r_ellip * (1.0 + params.roundness) + r_rect * (-params.roundness)
    };
    let t = ((r_dist - params.midpoint) / (params.feather.max(0.05) * 1.2)).clamp(0.0, 1.0);
    let smooth_t = t * t * (3.0 - 2.0 * t);
    let cv_mult = (1.0 + params.amount * smooth_t).max(0.0);
    rgb[0] *= cv_mult;
    rgb[1] *= cv_mult;
    rgb[2] *= cv_mult;
}

/// Sources passed into per-pixel mask overlay blending.
struct MaskOverlaySources<'a> {
    semantic_masks: &'a rraw_ai::SemanticMaskSet,
    person_masks: Option<&'a rraw_ai::PersonMaskSet>,
    lasso_grids: &'a [Option<masks::PrecomputedLassoGrid>],
}

/// Blends semantic, person, lasso, and local mask visualization overlays onto an 8-bit RGB pixel.
fn apply_mask_overlays(
    rgb: &mut [u8; 3],
    sources: &MaskOverlaySources<'_>,
    grading: &DarkroomGradingState,
    u_norm: f32,
    v_norm: f32,
) {
    let blend_overlay = |px: &mut [u8; 3], mask_w: f32| {
        if mask_w > 1e-3 {
            px[0] = ((px[0] as f32) * (1.0 - mask_w) + 255.0 * mask_w).clamp(0.0, 255.0) as u8;
            px[1] = ((px[1] as f32) * (1.0 - mask_w) + 40.0 * mask_w).clamp(0.0, 255.0) as u8;
            px[2] = ((px[2] as f32) * (1.0 - mask_w) + 115.0 * mask_w).clamp(0.0, 255.0) as u8;
        }
    };

    if let Some(overlay_cat) = grading.masks.show_semantic_mask_overlay {
        let (inv, fth) = grading
            .masks
            .semantic_masks
            .iter()
            .find(|m| m.category == overlay_cat)
            .map_or((false, 0.35), |m| (m.invert, m.feather));
        let mask_w = sources
            .semantic_masks
            .sample_bilinear(overlay_cat, u_norm, v_norm, inv, fth)
            * 0.65;
        blend_overlay(rgb, mask_w);
    }

    if let Some(region) = grading.masks.show_person_mask_overlay {
        if let Some(pmasks) = sources.person_masks {
            let (inv, fth) = grading
                .masks
                .person_masks
                .iter()
                .find(|m| m.region == region)
                .map_or((false, 0.35), |m| (m.invert, m.feather));
            let mask_w = pmasks.sample_bilinear(region, u_norm, v_norm, inv, fth) * 0.65;
            blend_overlay(rgb, mask_w);
        }
    }

    if let Some(lasso_idx) = grading.masks.show_lasso_mask_overlay {
        let raw_w = if let Some(Some(grid)) = sources.lasso_grids.get(lasso_idx) {
            grid.sample(u_norm, v_norm)
        } else if let Some(m) = grading.masks.lasso_masks.get(lasso_idx) {
            masks::sample_lasso_cached(&m.points, u_norm, v_norm, m.feather, m.invert)
        } else {
            0.0
        };
        blend_overlay(rgb, raw_w * 0.65);
    }

    if let Some(mask_idx) = grading.masks.show_local_mask_overlay {
        if let Some(m) = grading.masks.local_masks.get(mask_idx) {
            let base_w = m.evaluate_weight(u_norm, v_norm);
            let r = rgb[0] as f32 / 255.0;
            let g = rgb[1] as f32 / 255.0;
            let b = rgb[2] as f32 / 255.0;
            let mask_w = m.parametric.combine_weight(base_w, r, g, b) * 0.65;
            blend_overlay(rgb, mask_w);
        }
    }
}

/// Reduces per-row histogram buckets into a single frame `HistogramData`.
fn merge_row_histograms(row_hists: Vec<RowHist>) -> HistogramData {
    let mut hist_r = [0_u32; 256];
    let mut hist_g = [0_u32; 256];
    let mut hist_b = [0_u32; 256];
    let mut hist_lum = [0_u32; 256];
    let mut vectorscope = vec![0_u32; 4096];
    let mut shadow_clipped = 0_u32;
    let mut highlight_clipped = 0_u32;
    for row in row_hists {
        for i in 0..256 {
            hist_r[i] += row.r[i];
            hist_g[i] += row.g[i];
            hist_b[i] += row.b[i];
            hist_lum[i] += row.lum[i];
        }
        for (dst, src) in vectorscope.iter_mut().zip(row.vs.iter()) {
            *dst = dst.saturating_add(*src);
        }
        shadow_clipped += row.sc;
        highlight_clipped += row.hc;
    }

    let max_count = hist_lum[1..255].iter().copied().max().unwrap_or(1).max(1);
    HistogramData {
        r: hist_r,
        g: hist_g,
        b: hist_b,
        lum: hist_lum,
        max_count,
        shadow_clipped,
        highlight_clipped,
        out_of_gamut_count: 0,
        vectorscope,
    }
}

pub(super) fn finalize_post_drt_display(
    semantic_masks: &rraw_ai::SemanticMaskSet,
    person_masks: Option<&rraw_ai::PersonMaskSet>,
    lasso_grids: &[Option<masks::PrecomputedLassoGrid>],
    drt_rgb: &[f32],
    preview_w: usize,
    preview_h: usize,
    grading: &DarkroomGradingState,
) -> (egui::ColorImage, HistogramData) {
    let base_contrast_factor = (1.0 + (grading.tone.contrast / 100.0).clamp(-0.8, 2.0)).max(0.05);
    let base_vibrance = 0.10_f32;
    let user_vibrance = grading.tone.vibrance / 100.0;
    let user_sat = grading.tone.saturation / 100.0;
    let is_mono = grading.color.is_monochrome;

    let has_post_drt_mask_adj = grading
        .masks
        .local_masks
        .iter()
        .any(|m| m.enabled && (m.contrast.abs() > 1e-4 || m.saturation.abs() > 1e-4))
        || grading
            .masks
            .semantic_masks
            .iter()
            .any(|m| m.enabled && (m.contrast.abs() > 1e-4 || m.saturation.abs() > 1e-4))
        || grading
            .masks
            .person_masks
            .iter()
            .any(|m| m.enabled && (m.contrast.abs() > 1e-4 || m.saturation.abs() > 1e-4))
        || grading
            .masks
            .lasso_masks
            .iter()
            .any(|m| m.enabled && (m.contrast.abs() > 1e-4 || m.saturation.abs() > 1e-4));
    let has_overlay = grading.masks.show_semantic_mask_overlay.is_some()
        || grading.masks.show_person_mask_overlay.is_some()
        || grading.masks.show_lasso_mask_overlay.is_some()
        || grading.masks.show_local_mask_overlay.is_some();
    let inv_w = 1.0 / preview_w.max(1) as f32;
    let inv_h = 1.0 / preview_h.max(1) as f32;

    let has_cv =
        grading.effects.vignette_enabled && grading.effects.creative_vignette_amount.abs() > 0.1;
    let cv_amt = grading.effects.creative_vignette_amount / 100.0;
    let cv_mid = (grading.effects.creative_vignette_midpoint / 100.0).clamp(0.05, 0.95);
    let cv_feather = (grading.effects.creative_vignette_feather / 100.0).clamp(0.05, 0.95);
    let cv_round = (grading.effects.creative_vignette_roundness / 100.0).clamp(-1.0, 1.0);
    let cx = preview_w as f32 * 0.5;
    let cy = preview_h as f32 * 0.5;

    let mut color_pixels = vec![Color32::TRANSPARENT; preview_w.saturating_mul(preview_h)];
    let row_hists: Vec<RowHist> = color_pixels
        .par_chunks_exact_mut(preview_w)
        .zip(drt_rgb.par_chunks_exact(preview_w.saturating_mul(3)))
        .enumerate()
        .map(|(py, (row_out, row_in))| {
            let mut hr = [0_u32; 256];
            let mut hg = [0_u32; 256];
            let mut hb = [0_u32; 256];
            let mut hl = [0_u32; 256];
            let mut vs = vec![0_u32; 4096];
            let mut sc = 0_u32;
            let mut hc = 0_u32;
            let v_norm = ((py as f32 + 0.5) * inv_h).clamp(0.0, 1.0);

            for (px, (out_px, in_rgb)) in row_out
                .iter_mut()
                .zip(row_in.as_chunks::<3>().0)
                .enumerate()
            {
                let u_norm = if has_post_drt_mask_adj || has_overlay {
                    ((px as f32 + 0.5) * inv_w).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (sem_contrast, sem_sat) = if has_post_drt_mask_adj {
                    let mask_inputs = masks::MaskEvalInputs {
                        semantic_masks,
                        person_masks,
                        semantic_layers: &grading.masks.semantic_masks,
                        person_layers: &grading.masks.person_masks,
                        lasso_layers: &grading.masks.lasso_masks,
                        local_masks: &grading.masks.local_masks,
                        brush_grids: &[],
                        lasso_grids,
                    };
                    let (_, c, s, _) = masks::eval_all_mask_adjustments_full(
                        &mask_inputs,
                        (u_norm, v_norm),
                        (u_norm, v_norm),
                        [in_rgb[0], in_rgb[1], in_rgb[2]],
                    );
                    (c, s)
                } else {
                    (0.0, 0.0)
                };

                let contrast_factor = (base_contrast_factor
                    * (1.0 + (sem_contrast / 100.0).clamp(-0.8, 2.0)))
                .max(0.05);
                let r_c = ((in_rgb[0] - 0.18) * contrast_factor + 0.18).max(0.0);
                let g_c = ((in_rgb[1] - 0.18) * contrast_factor + 0.18).max(0.0);
                let b_c = ((in_rgb[2] - 0.18) * contrast_factor + 0.18).max(0.0);

                let lum_c = 0.2126 * r_c + 0.7152 * g_c + 0.0722 * b_c;
                let max_v = r_c.max(g_c).max(b_c);
                let min_v = r_c.min(g_c).min(b_c);
                let cur_sat = if max_v > 1e-4 {
                    (max_v - min_v) / max_v
                } else {
                    0.0
                };
                let vib_w = (1.0 - cur_sat).clamp(0.0, 1.0);
                let eff_sat = ((1.0 + user_sat + (sem_sat / 100.0))
                    * (1.0 + (base_vibrance + user_vibrance) * vib_w))
                    .max(0.0);

                let mut rgb_s = [
                    lum_c + (r_c - lum_c) * eff_sat,
                    lum_c + (g_c - lum_c) * eff_sat,
                    lum_c + (b_c - lum_c) * eff_sat,
                ];

                if has_cv {
                    apply_creative_vignette(
                        &mut rgb_s,
                        px,
                        py,
                        CreativeVignetteParams {
                            cx,
                            cy,
                            amount: cv_amt,
                            midpoint: cv_mid,
                            feather: cv_feather,
                            roundness: cv_round,
                        },
                    );
                }

                let ur = PreparedGradingFrame::to_u8_fast(rgb_s[0].max(0.0));
                let ug = PreparedGradingFrame::to_u8_fast(rgb_s[1].max(0.0));
                let ub = PreparedGradingFrame::to_u8_fast(rgb_s[2].max(0.0));
                let mut u8_rgb = if is_mono {
                    let lv = ((ur as u32 * 54 + ug as u32 * 183 + ub as u32 * 19) >> 8) as u8;
                    [lv, lv, lv]
                } else {
                    [ur, ug, ub]
                };

                if has_overlay {
                    let overlay_sources = MaskOverlaySources {
                        semantic_masks,
                        person_masks,
                        lasso_grids,
                    };
                    apply_mask_overlays(&mut u8_rgb, &overlay_sources, grading, u_norm, v_norm);
                }

                hr[u8_rgb[0] as usize] += 1;
                hg[u8_rgb[1] as usize] += 1;
                hb[u8_rgb[2] as usize] += 1;
                HistogramData::accumulate_vectorscope_bin(
                    &mut vs,
                    u8_rgb[0] as f32 / 255.0,
                    u8_rgb[1] as f32 / 255.0,
                    u8_rgb[2] as f32 / 255.0,
                );
                let lum =
                    (((u8_rgb[0] as u32 * 54) + (u8_rgb[1] as u32 * 183) + (u8_rgb[2] as u32 * 19))
                        >> 8)
                        .min(255) as usize;
                hl[lum] += 1;
                if lum <= 1 {
                    sc += 1;
                }
                if lum >= 250 || u8_rgb[0] >= 253 || u8_rgb[1] >= 253 || u8_rgb[2] >= 253 {
                    hc += 1;
                }
                *out_px = Color32::from_rgb(u8_rgb[0], u8_rgb[1], u8_rgb[2]);
            }

            RowHist {
                r: hr,
                g: hg,
                b: hb,
                lum: hl,
                vs,
                sc,
                hc,
            }
        })
        .collect();

    let hist_data = merge_row_histograms(row_hists);
    (
        egui::ColorImage::new([preview_w, preview_h], color_pixels),
        hist_data,
    )
}
