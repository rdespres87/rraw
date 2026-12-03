//! Linear ACEScg HDR bracketing merge (sub-pixel alignment + temporal anti-ghosting)
//! and multi-tile panorama homography stitching with edge feathering.

use glam::Mat3;
use rraw_core::CoreError;

use crate::ColorError;

/// Single exposure-bracketed linear `ACEScg` frame for HDR merge.
#[derive(Debug, Clone, Copy)]
pub struct HdrBracketFrame<'a> {
    pub width: usize,
    pub height: usize,
    pub ev_offset: f32,
    pub acescg_rgb: &'a [f32],
}

/// Configuration for HDR bracketing alignment, exposure weighting, and anti-ghosting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrMergeConfig {
    pub ghost_threshold: f32,
    pub align_radius: usize,
}

impl Default for HdrMergeConfig {
    fn default() -> Self {
        Self {
            ghost_threshold: 0.35,
            align_radius: 8,
        }
    }
}

/// Output of linear `ACEScg` HDR bracketing merge.
#[derive(Debug, Clone, PartialEq)]
pub struct HdrMergeResult {
    pub width: usize,
    pub height: usize,
    pub acescg_rgb: Vec<f32>,
    pub aligned_offsets: Vec<[f32; 2]>,
    pub ghost_ratio: f32,
}

/// Single linear `ACEScg` tile for panorama stitching.
#[derive(Debug, Clone, Copy)]
pub struct PanoTile<'a> {
    pub width: usize,
    pub height: usize,
    pub acescg_rgb: &'a [f32],
    /// Row-major 3x3 homography mapping tile coordinates `(tx, ty, 1)` to canvas `(cx, cy, w)`.
    pub homography_to_canvas: [f32; 9],
}

/// Configuration for panorama homography stitching and seam blending.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanoStitchConfig {
    pub canvas_width: usize,
    pub canvas_height: usize,
    pub feather_px: f32,
}

/// Computes `ACEScg` (`AP1`) relative luminance for a linear RGB triplet.
#[must_use]
#[inline]
pub fn luma_acescg(rgb: [f32; 3]) -> f32 {
    0.272_228_7 * rgb[0] + 0.674_081_8 * rgb[1] + 0.053_689_5 * rgb[2]
}

fn compute_normalized_luma_plane(rgb: &[f32], w: usize, h: usize, ev_offset: f32) -> Vec<f32> {
    let scale = 2.0_f32.powf(-ev_offset);
    let mut out = Vec::with_capacity(w * h);
    for px in rgb.as_chunks::<3>().0 {
        out.push(luma_acescg([px[0], px[1], px[2]]) * scale);
    }
    out
}

#[derive(Clone, Copy)]
struct SadWindow {
    w: usize,
    h: usize,
    margin: usize,
    stride: usize,
}

fn sad_at_offset(ref_luma: &[f32], src_luma: &[f32], win: SadWindow, dx: i32, dy: i32) -> f32 {
    let mut sum = 0.0_f32;
    let mut count = 0_usize;
    let y_start = win.margin.min(win.h);
    let y_end = win.h.saturating_sub(win.margin);
    let x_start = win.margin.min(win.w);
    let x_end = win.w.saturating_sub(win.margin);
    let step = win.stride.max(1);
    for y in (y_start..y_end).step_by(step) {
        for x in (x_start..x_end).step_by(step) {
            let sx = x as i32 + dx;
            let sy = y as i32 + dy;
            if sx >= 0 && sy >= 0 && (sx as usize) < win.w && (sy as usize) < win.h {
                let ref_idx = y * win.w + x;
                let src_idx = (sy as usize) * win.w + (sx as usize);
                sum += (ref_luma[ref_idx] - src_luma[src_idx]).abs();
                count += 1;
            }
        }
    }
    if count > 0 {
        sum / count as f32
    } else {
        f32::MAX
    }
}

/// Estimates sub-pixel translation `[dx, dy]` aligning `src_luma` onto `ref_luma`.
#[must_use]
pub fn estimate_subpixel_shift(
    ref_luma: &[f32],
    src_luma: &[f32],
    w: usize,
    h: usize,
    radius: usize,
) -> [f32; 2] {
    if w == 0 || h == 0 {
        return [0.0, 0.0];
    }
    let r = radius.min(w / 3).min(h / 3) as i32;
    let win = SadWindow {
        w,
        h,
        margin: r as usize,
        stride: (w.max(h) / 256).max(1),
    };
    let mut best_dx = 0_i32;
    let mut best_dy = 0_i32;
    let mut best_sad = f32::MAX;
    for dy in -r..=r {
        for dx in -r..=r {
            let sad = sad_at_offset(ref_luma, src_luma, win, dx, dy)
                + 1e-5_f32 * ((dx * dx + dy * dy) as f32);
            if sad < best_sad {
                best_sad = sad;
                best_dx = dx;
                best_dy = dy;
            }
        }
    }
    let mut shift_x = best_dx as f32;
    let mut shift_y = best_dy as f32;
    let sad_left = sad_at_offset(ref_luma, src_luma, win, best_dx - 1, best_dy);
    let sad_right = sad_at_offset(ref_luma, src_luma, win, best_dx + 1, best_dy);
    let denom_x = sad_left - 2.0 * best_sad + sad_right;
    if denom_x.abs() > 1e-6 {
        shift_x += ((sad_left - sad_right) / (2.0 * denom_x)).clamp(-0.5, 0.5);
    }
    let sad_up = sad_at_offset(ref_luma, src_luma, win, best_dx, best_dy - 1);
    let sad_down = sad_at_offset(ref_luma, src_luma, win, best_dx, best_dy + 1);
    let denom_y = sad_up - 2.0 * best_sad + sad_down;
    if denom_y.abs() > 1e-6 {
        shift_y += ((sad_up - sad_down) / (2.0 * denom_y)).clamp(-0.5, 0.5);
    }
    [shift_x, shift_y]
}

/// Samples a linear RGB buffer bilinearly with clamped edges.
#[must_use]
pub fn sample_bilinear_rgb(rgb: &[f32], width: usize, height: usize, x: f32, y: f32) -> [f32; 3] {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let max_x = width.saturating_sub(1) as i32;
    let max_y = height.saturating_sub(1) as i32;
    let x0c = x0.clamp(0, max_x) as usize;
    let y0c = y0.clamp(0, max_y) as usize;
    let x1c = (x0 + 1).clamp(0, max_x) as usize;
    let y1c = (y0 + 1).clamp(0, max_y) as usize;

    let mut out = [0.0_f32; 3];
    for c in 0..3 {
        let v00 = rgb[(y0c * width + x0c) * 3 + c];
        let v10 = rgb[(y0c * width + x1c) * 3 + c];
        let v01 = rgb[(y1c * width + x0c) * 3 + c];
        let v11 = rgb[(y1c * width + x1c) * 3 + c];
        let top = v00 * (1.0 - fx) + v10 * fx;
        let bot = v01 * (1.0 - fx) + v11 * fx;
        out[c] = top * (1.0 - fy) + bot * fy;
    }
    out
}

/// Inverts a row-major 3x3 homography matrix.
#[must_use]
pub fn invert_homography_3x3(h: &[f32; 9]) -> [f32; 9] {
    let m = Mat3::from_cols_array_2d(&[[h[0], h[3], h[6]], [h[1], h[4], h[7]], [h[2], h[5], h[8]]]);
    let inv = m.inverse();
    [
        inv.x_axis.x,
        inv.y_axis.x,
        inv.z_axis.x,
        inv.x_axis.y,
        inv.y_axis.y,
        inv.z_axis.y,
        inv.x_axis.z,
        inv.y_axis.z,
        inv.z_axis.z,
    ]
}

/// Merges exposure-bracketed linear `ACEScg` frames into a single 32-bit HDR buffer.
pub fn merge_hdr_brackets(
    frames: &[HdrBracketFrame<'_>],
    config: &HdrMergeConfig,
) -> Result<HdrMergeResult, ColorError> {
    let Some(first) = frames.first() else {
        return Err(CoreError::InvalidDimensions {
            width: 0,
            height: 0,
        }
        .into());
    };
    let w = first.width;
    let h = first.height;
    if w == 0 || h == 0 {
        return Err(CoreError::InvalidDimensions {
            width: w,
            height: h,
        }
        .into());
    }
    let expected =
        w.checked_mul(h)
            .and_then(|px| px.checked_mul(3))
            .ok_or(CoreError::InvalidDimensions {
                width: w,
                height: h,
            })?;
    for f in frames {
        if f.width != w || f.height != h {
            return Err(CoreError::InvalidDimensions {
                width: f.width,
                height: f.height,
            }
            .into());
        }
        if f.acescg_rgb.len() != expected {
            return Err(CoreError::BufferLengthMismatch {
                expected,
                actual: f.acescg_rgb.len(),
            }
            .into());
        }
    }

    let ref_idx = frames
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.ev_offset.abs().total_cmp(&b.1.ev_offset.abs()))
        .map_or(0, |(i, _)| i);
    let min_ev = frames
        .iter()
        .map(|f| f.ev_offset)
        .min_by(f32::total_cmp)
        .unwrap_or(0.0);
    let max_ev = frames
        .iter()
        .map(|f| f.ev_offset)
        .max_by(f32::total_cmp)
        .unwrap_or(0.0);

    let ref_luma =
        compute_normalized_luma_plane(frames[ref_idx].acescg_rgb, w, h, frames[ref_idx].ev_offset);
    let mut aligned_offsets = Vec::with_capacity(frames.len());
    for (fi, f) in frames.iter().enumerate() {
        if fi == ref_idx {
            aligned_offsets.push([0.0, 0.0]);
        } else {
            let norm_luma = compute_normalized_luma_plane(f.acescg_rgb, w, h, f.ev_offset);
            aligned_offsets.push(estimate_subpixel_shift(
                &ref_luma,
                &norm_luma,
                w,
                h,
                config.align_radius,
            ));
        }
    }

    let mut out_rgb = vec![0.0_f32; expected];
    let mut ghost_count = 0_usize;
    let total_pixels = w * h;
    let ref_scale = 2.0_f32.powf(-frames[ref_idx].ev_offset);
    let ref_raw_rgb = frames[ref_idx].acescg_rgb;

    for py in 0..h {
        for px in 0..w {
            let pidx = py * w + px;
            let ref_norm = ref_luma[pidx];
            let r_base = pidx * 3;
            let ref_raw_luma = luma_acescg([
                ref_raw_rgb[r_base],
                ref_raw_rgb[r_base + 1],
                ref_raw_rgb[r_base + 2],
            ]);
            let mut acc = [0.0_f32; 3];
            let mut total_w = 0.0_f32;

            for (fi, f) in frames.iter().enumerate() {
                let shift = aligned_offsets[fi];
                let sampled = sample_bilinear_rgb(
                    f.acescg_rgb,
                    w,
                    h,
                    px as f32 + shift[0],
                    py as f32 + shift[1],
                );
                let scale = 2.0_f32.powf(-f.ev_offset);
                let raw_luma = luma_acescg(sampled);
                let norm_luma = raw_luma * scale;

                let mut weight = (-((raw_luma.clamp(0.0, 2.0) - 0.5) / 0.42).powi(2)).exp();
                let is_darkest = (f.ev_offset - min_ev).abs() < 1e-5;
                let is_brightest = (f.ev_offset - max_ev).abs() < 1e-5;
                if raw_luma > 0.96 && !is_darkest {
                    weight *= 1e-5;
                }
                if raw_luma < 0.01 && !is_brightest {
                    weight *= 0.05;
                }

                if fi != ref_idx && ref_raw_luma > 0.02 && ref_raw_luma < 0.92 && raw_luma < 0.92 {
                    let diff = (norm_luma - ref_norm).abs() / ref_norm.max(0.02);
                    let lo = config.ghost_threshold * 0.75;
                    let hi = config.ghost_threshold * 1.5;
                    if diff > lo {
                        let t = ((diff - lo) / (hi - lo).max(1e-5)).clamp(0.0, 1.0);
                        let smooth = t * t * (3.0 - 2.0 * t);
                        weight *= 1.0 - smooth;
                    }
                    if diff > config.ghost_threshold {
                        ghost_count += 1;
                    }
                }

                total_w += weight;
                acc[0] += weight * sampled[0] * scale;
                acc[1] += weight * sampled[1] * scale;
                acc[2] += weight * sampled[2] * scale;
            }

            let ridx = pidx * 3;
            if total_w <= 1e-8 {
                let ref_rgb = frames[ref_idx].acescg_rgb;
                out_rgb[ridx] = ref_rgb[ridx] * ref_scale;
                out_rgb[ridx + 1] = ref_rgb[ridx + 1] * ref_scale;
                out_rgb[ridx + 2] = ref_rgb[ridx + 2] * ref_scale;
            } else {
                out_rgb[ridx] = acc[0] / total_w;
                out_rgb[ridx + 1] = acc[1] / total_w;
                out_rgb[ridx + 2] = acc[2] / total_w;
            }
        }
    }

    let denom = (total_pixels * frames.len().saturating_sub(1)).max(1) as f32;
    Ok(HdrMergeResult {
        width: w,
        height: h,
        acescg_rgb: out_rgb,
        aligned_offsets,
        ghost_ratio: ghost_count as f32 / denom,
    })
}

/// Stitches multiple linear `ACEScg` tiles onto a panorama canvas using homographies and edge feathering.
pub fn stitch_panorama_tiles(
    tiles: &[PanoTile<'_>],
    config: &PanoStitchConfig,
) -> Result<Vec<f32>, ColorError> {
    let w = config.canvas_width;
    let h = config.canvas_height;
    if tiles.is_empty() || w == 0 || h == 0 {
        return Err(CoreError::InvalidDimensions {
            width: w,
            height: h,
        }
        .into());
    }
    for tile in tiles {
        if tile.width == 0 || tile.height == 0 {
            return Err(CoreError::InvalidDimensions {
                width: tile.width,
                height: tile.height,
            }
            .into());
        }
        let expected = tile.width * tile.height * 3;
        if tile.acescg_rgb.len() != expected {
            return Err(CoreError::BufferLengthMismatch {
                expected,
                actual: tile.acescg_rgb.len(),
            }
            .into());
        }
    }

    let pixel_count = w * h;
    let mut acc_r = vec![0.0_f32; pixel_count];
    let mut acc_g = vec![0.0_f32; pixel_count];
    let mut acc_b = vec![0.0_f32; pixel_count];
    let mut acc_w = vec![0.0_f32; pixel_count];

    let inv_feather = 1.0 / config.feather_px.max(1.0);
    for tile in tiles {
        let inv = invert_homography_3x3(&tile.homography_to_canvas);
        let max_tx = (tile.width - 1) as f32;
        let max_ty = (tile.height - 1) as f32;
        for cy in 0..h {
            let cy_f = cy as f32;
            for cx in 0..w {
                let cx_f = cx as f32;
                let w_h = inv[6] * cx_f + inv[7] * cy_f + inv[8];
                if w_h.abs() > 1e-6 {
                    let tx = (inv[0] * cx_f + inv[1] * cy_f + inv[2]) / w_h;
                    let ty = (inv[3] * cx_f + inv[4] * cy_f + inv[5]) / w_h;
                    if tx >= 0.0 && tx <= max_tx && ty >= 0.0 && ty <= max_ty {
                        let rgb =
                            sample_bilinear_rgb(tile.acescg_rgb, tile.width, tile.height, tx, ty);
                        let d = tx.min(max_tx - tx).min(ty).min(max_ty - ty);
                        let weight = (d * inv_feather).clamp(0.01, 1.0);
                        let idx = cy * w + cx;
                        acc_r[idx] += rgb[0] * weight;
                        acc_g[idx] += rgb[1] * weight;
                        acc_b[idx] += rgb[2] * weight;
                        acc_w[idx] += weight;
                    }
                }
            }
        }
    }

    let mut out = Vec::with_capacity(pixel_count * 3);
    for i in 0..pixel_count {
        let total_w = acc_w[i];
        if total_w > 1e-6 {
            out.push(acc_r[i] / total_w);
            out.push(acc_g[i] / total_w);
            out.push(acc_b[i] / total_w);
        } else {
            out.extend_from_slice(&[0.0, 0.0, 0.0]);
        }
    }
    Ok(out)
}
