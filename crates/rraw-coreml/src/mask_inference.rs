#![deny(unsafe_code)]

//! CoreML / ANE neural inference helpers for 4-class semantic segmentation and interactive SAM masks.

use std::path::Path;

use rraw_ai::{sample_lasso_polygon, SamMaskResult, SemanticMaskSet};
use rraw_core::{SamPointPrompt, Stage0Token};

use crate::engine::global_ane_limiter;
use crate::hardware::CoreMlComputeUnits;
use crate::macos_ffi;

/// Fixed spatial resolution expected by CoreML segmentation and SAM models.
pub(crate) const SEG_MODEL_SIZE: usize = 256;

/// Bundled input parameters for ANE interactive SAM segmentation (`too_many_arguments` compliant).
pub(crate) struct SamInferenceInput<'a> {
    pub rgb: &'a [[f32; 3]],
    pub width: usize,
    pub height: usize,
    pub prompts: &'a [SamPointPrompt],
    pub lasso_points: &'a [[f32; 2]],
    pub token: Stage0Token,
}

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn resample_rgb_nchw(rgb: &[[f32; 3]], width: usize, height: usize, dst_size: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; 3 * dst_size * dst_size];
    if width == 0 || height == 0 || dst_size == 0 {
        return out;
    }
    let plane_size = dst_size * dst_size;
    for c in 0..3 {
        let plane = &mut out[c * plane_size..(c + 1) * plane_size];
        for dy in 0..dst_size {
            let fy = if height > 1 {
                ((dy as f32 + 0.5) * (height as f32) / (dst_size as f32) - 0.5)
                    .clamp(0.0, (height - 1) as f32)
            } else {
                0.0
            };
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(height - 1);
            let wy = fy - y0 as f32;
            for dx in 0..dst_size {
                let fx = if width > 1 {
                    ((dx as f32 + 0.5) * (width as f32) / (dst_size as f32) - 0.5)
                        .clamp(0.0, (width - 1) as f32)
                } else {
                    0.0
                };
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(width - 1);
                let wx = fx - x0 as f32;
                let top = rgb[y0 * width + x0][c] * (1.0 - wx) + rgb[y0 * width + x1][c] * wx;
                let bot = rgb[y1 * width + x0][c] * (1.0 - wx) + rgb[y1 * width + x1][c] * wx;
                plane[dy * dst_size + dx] = sanitize_unit(top * (1.0 - wy) + bot * wy);
            }
        }
    }
    out
}

fn upsample_plane(src: &[f32], src_size: usize, dst_w: usize, dst_h: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; dst_w * dst_h];
    if src_size == 0 || dst_w == 0 || dst_h == 0 || src.len() < src_size {
        return out;
    }
    let src_h = (src.len() / src_size).max(1);
    for dy in 0..dst_h {
        let fy = if src_h > 1 {
            ((dy as f32 + 0.5) * (src_h as f32) / (dst_h as f32) - 0.5)
                .clamp(0.0, (src_h - 1) as f32)
        } else {
            0.0
        };
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = fy - y0 as f32;
        for dx in 0..dst_w {
            let fx = if src_size > 1 {
                ((dx as f32 + 0.5) * (src_size as f32) / (dst_w as f32) - 0.5)
                    .clamp(0.0, (src_size - 1) as f32)
            } else {
                0.0
            };
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_size - 1);
            let wx = fx - x0 as f32;
            let top = src[y0 * src_size + x0] * (1.0 - wx) + src[y0 * src_size + x1] * wx;
            let bot = src[y1 * src_size + x0] * (1.0 - wx) + src[y1 * src_size + x1] * wx;
            out[dy * dst_w + dx] = sanitize_unit(top * (1.0 - wy) + bot * wy);
        }
    }
    out
}

fn refine_edge_guided(mask: &mut [f32], rgb: &[[f32; 3]], width: usize, height: usize) {
    if width == 0 || height == 0 || mask.len() != width * height || rgb.len() != width * height {
        return;
    }
    let sigma_luma: f32 = 0.03;
    let inv_2sigma_sq = 1.0 / (2.0 * sigma_luma * sigma_luma);
    let luma: Vec<f32> = rgb
        .iter()
        .map(|&[r, g, b]| {
            0.2126 * sanitize_unit(r) + 0.7152 * sanitize_unit(g) + 0.0722 * sanitize_unit(b)
        })
        .collect();
    let mut refined = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let center = y * width + x;
            let center_luma = luma[center];
            let mut weight_sum = 0.0f32;
            let mut val_sum = 0.0f32;
            for dy in -1isize..=1isize {
                let ny = y as isize + dy;
                if ny < 0 || ny >= height as isize {
                    continue;
                }
                for dx in -1isize..=1isize {
                    let nx = x as isize + dx;
                    if nx < 0 || nx >= width as isize {
                        continue;
                    }
                    let ni = ny as usize * width + nx as usize;
                    let dl = luma[ni] - center_luma;
                    let spatial_d2 = (dx * dx + dy * dy) as f32;
                    let weight = (-(dl * dl * inv_2sigma_sq + 0.5 * spatial_d2)).exp();
                    weight_sum += weight;
                    val_sum += weight * mask[ni];
                }
            }
            refined[center] = if weight_sum > 1e-6 {
                sanitize_unit(val_sum / weight_sum)
            } else {
                sanitize_unit(mask[center])
            };
        }
    }
    mask.copy_from_slice(&refined);
}

/// Runs CoreML 4-class semantic segmentation (`[1, 3, 256, 256] -> [1, 4, 256, 256]`).
pub(crate) fn try_ane_semantic_segmentation(
    model_path: &Path,
    units: CoreMlComputeUnits,
    rgb: &[[f32; 3]],
    width: usize,
    height: usize,
) -> Option<SemanticMaskSet> {
    if !(width > 0 && height > 0 && rgb.len() == width.saturating_mul(height)) {
        return None;
    }
    let nchw = resample_rgb_nchw(rgb, width, height, SEG_MODEL_SIZE);
    let _permit = global_ane_limiter().try_acquire()?;
    let pred = macos_ffi::predict_f32_tensor_shaped(&macos_ffi::TensorPredictRequest {
        path: model_path,
        units,
        input_name: "input",
        output_name: "output",
        input_shape: &[1, 3, SEG_MODEL_SIZE, SEG_MODEL_SIZE],
        output_shape: &[1, 4, SEG_MODEL_SIZE, SEG_MODEL_SIZE],
        input_data: &nchw,
    })
    .ok()?;
    let plane_len = SEG_MODEL_SIZE * SEG_MODEL_SIZE;
    if pred.len() != 4 * plane_len || !pred.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut subject = upsample_plane(&pred[0..plane_len], SEG_MODEL_SIZE, width, height);
    let mut sky = upsample_plane(
        &pred[plane_len..2 * plane_len],
        SEG_MODEL_SIZE,
        width,
        height,
    );
    let mut background = upsample_plane(
        &pred[2 * plane_len..3 * plane_len],
        SEG_MODEL_SIZE,
        width,
        height,
    );
    let mut portrait = upsample_plane(
        &pred[3 * plane_len..4 * plane_len],
        SEG_MODEL_SIZE,
        width,
        height,
    );
    refine_edge_guided(&mut subject, rgb, width, height);
    refine_edge_guided(&mut subject, rgb, width, height);
    refine_edge_guided(&mut sky, rgb, width, height);
    refine_edge_guided(&mut sky, rgb, width, height);
    refine_edge_guided(&mut background, rgb, width, height);
    refine_edge_guided(&mut portrait, rgb, width, height);
    for (s, bg) in subject.iter_mut().zip(background.iter_mut()) {
        let clamped = s.clamp(0.0, 1.0);
        *s = clamped;
        *bg = (1.0 - clamped).clamp(0.0, 1.0);
    }
    Some(SemanticMaskSet {
        width,
        height,
        subject,
        sky,
        background,
        portrait,
    })
}

/// Runs CoreML interactive SAM point/lasso segmentation (`[1, 5, 256, 256] -> [1, 1, 256, 256]`).
pub(crate) fn try_ane_sam_segmentation(
    model_path: &Path,
    units: CoreMlComputeUnits,
    req: &SamInferenceInput<'_>,
) -> Option<SamMaskResult> {
    if !(req.width > 0 && req.height > 0 && req.rgb.len() == req.width.saturating_mul(req.height)) {
        return None;
    }
    let plane_len = SEG_MODEL_SIZE * SEG_MODEL_SIZE;
    let mut nchw = vec![0.0f32; 5 * plane_len];
    let rgb_nchw = resample_rgb_nchw(req.rgb, req.width, req.height, SEG_MODEL_SIZE);
    nchw[..3 * plane_len].copy_from_slice(&rgb_nchw);
    let sigma2 = 2.0 * 0.055 * 0.055;
    for idx in 0..plane_len {
        let row = idx / SEG_MODEL_SIZE;
        let col = idx % SEG_MODEL_SIZE;
        let u = (col as f32 + 0.5) / SEG_MODEL_SIZE as f32;
        let v = (row as f32 + 0.5) / SEG_MODEL_SIZE as f32;
        let mut pos_val = sample_lasso_polygon(req.lasso_points, u, v, 0.03, false);
        let mut neg_val = if req.prompts.is_empty() && req.lasso_points.len() >= 3 {
            (1.0 - sample_lasso_polygon(req.lasso_points, u, v, 0.08, false)).clamp(0.0, 1.0)
        } else {
            0.0f32
        };
        for prompt in req.prompts {
            let du = u - prompt.x.clamp(0.0, 1.0);
            let dv = v - prompt.y.clamp(0.0, 1.0);
            let g = (-(du * du + dv * dv) / sigma2).exp();
            if prompt.positive {
                pos_val = pos_val.max(g);
            } else {
                neg_val = neg_val.max(g);
            }
        }
        nchw[3 * plane_len + idx] = sanitize_unit(pos_val);
        nchw[4 * plane_len + idx] = sanitize_unit(neg_val);
    }
    let _permit = global_ane_limiter().try_acquire()?;
    let pred = macos_ffi::predict_f32_tensor_shaped(&macos_ffi::TensorPredictRequest {
        path: model_path,
        units,
        input_name: "input",
        output_name: "output",
        input_shape: &[1, 5, SEG_MODEL_SIZE, SEG_MODEL_SIZE],
        output_shape: &[1, 1, SEG_MODEL_SIZE, SEG_MODEL_SIZE],
        input_data: &nchw,
    })
    .ok()?;
    if pred.len() != plane_len || !pred.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut probabilities = upsample_plane(&pred, SEG_MODEL_SIZE, req.width, req.height);
    refine_edge_guided(&mut probabilities, req.rgb, req.width, req.height);
    refine_edge_guided(&mut probabilities, req.rgb, req.width, req.height);
    refine_edge_guided(&mut probabilities, req.rgb, req.width, req.height);
    Some(SamMaskResult {
        width: req.width,
        height: req.height,
        probabilities,
        token: req.token,
    })
}
