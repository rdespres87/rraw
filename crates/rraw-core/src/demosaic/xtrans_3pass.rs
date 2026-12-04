#![forbid(unsafe_code)]

//! Markesteijn 3-Pass demosaicing for Fujifilm 6x6 X-Trans CFA sensors.

use rayon::prelude::*;

use crate::{CfaColor, CfaPattern, CoreError};

fn pass1_xtrans_green(
    width: usize,
    height: usize,
    cfa_lut: &[[CfaColor; 6]; 6],
    samples: &[f32],
) -> Vec<f32> {
    let mut green = vec![0.0_f32; width * height];
    green
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            let iy = y as isize;
            for (x, out_g) in row.iter_mut().enumerate() {
                let ix = x as isize;
                let idx = y * width + x;
                if cfa_lut[y % 6][x % 6] == CfaColor::Green {
                    *out_g = samples[idx];
                    continue;
                }
                let sample_at = |sx: isize, sy: isize| -> f32 {
                    let cx = sx.clamp(0, width as isize - 1) as usize;
                    let cy = sy.clamp(0, height as isize - 1) as usize;
                    samples[cy * width + cx]
                };
                let dirs: [(isize, isize); 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];
                let mut w_sum = 0.0_f32;
                let mut g_sum = 0.0_f32;
                for &(dx, dy) in &dirs {
                    let mut g_pos: Option<f32> = None;
                    let mut g_neg: Option<f32> = None;
                    for step in 1..=2 {
                        let px = ix + dx * step;
                        let py = iy + dy * step;
                        if px >= 0 && px < width as isize && py >= 0 && py < height as isize {
                            let c = cfa_lut[(py as usize) % 6][(px as usize) % 6];
                            if c == CfaColor::Green {
                                g_pos = Some(sample_at(px, py));
                                break;
                            }
                        }
                    }
                    for step in 1..=2 {
                        let nx = ix - dx * step;
                        let ny = iy - dy * step;
                        if nx >= 0 && nx < width as isize && ny >= 0 && ny < height as isize {
                            let c = cfa_lut[(ny as usize) % 6][(nx as usize) % 6];
                            if c == CfaColor::Green {
                                g_neg = Some(sample_at(nx, ny));
                                break;
                            }
                        }
                    }
                    let g_dir = match (g_pos, g_neg) {
                        (Some(a), Some(b)) => (a + b) * 0.5,
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => continue,
                    };
                    let grad = (sample_at(ix + dx, iy + dy) - sample_at(ix - dx, iy - dy)).abs()
                        + 0.5
                            * (2.0 * samples[idx]
                                - sample_at(ix + 2 * dx, iy + 2 * dy)
                                - sample_at(ix - 2 * dx, iy - 2 * dy))
                            .abs();
                    let w = 1.0 / (1e-6 + grad * grad);
                    w_sum += w;
                    g_sum += w * g_dir;
                }
                *out_g = if w_sum > 0.0 {
                    g_sum / w_sum
                } else {
                    samples[idx]
                };
            }
        });
    green
}

fn refine_xtrans_green(
    width: usize,
    height: usize,
    cfa_lut: &[[CfaColor; 6]; 6],
    samples: &[f32],
    g1: &[f32],
) -> Vec<f32> {
    let mut g2 = g1.to_vec();
    g2.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        for (x, out_g) in row.iter_mut().enumerate() {
            let idx = y * width + x;
            if cfa_lut[y % 6][x % 6] == CfaColor::Green {
                *out_g = samples[idx];
                continue;
            }
            let mut w_sum = 0.0_f32;
            let mut g_sum = 0.0_f32;
            for dy in -1_isize..=1 {
                for dx in -1_isize..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = (x as isize + dx).clamp(0, width as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, height as isize - 1) as usize;
                    let nidx = ny * width + nx;
                    let w = 1.0 / (1e-5 + (g1[nidx] - g1[idx]).abs());
                    w_sum += w;
                    g_sum += w * g1[nidx];
                }
            }
            *out_g = if w_sum > 0.0 { g_sum / w_sum } else { g1[idx] };
        }
    });
    g2
}

/// Demosaics a 6x6 Fujifilm X-Trans CFA mosaic using 3-pass Markesteijn reconstruction.
pub(super) fn demosaic_xtrans_markesteijn_3pass(
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    samples: &[f32],
) -> Result<Vec<[f32; 3]>, CoreError> {
    let mut lut = [[CfaColor::Green; 6]; 6];
    for (ly, row_lut) in lut.iter_mut().enumerate() {
        for (lx, cell) in row_lut.iter_mut().enumerate() {
            *cell = pattern.color_at(lx, ly);
        }
    }
    let g1 = pass1_xtrans_green(width, height, &lut, samples);
    let g2 = refine_xtrans_green(width, height, &lut, samples, &g1);

    let mut out_rgb = vec![[0.0_f32; 3]; width * height];
    out_rgb
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, out_px) in row.iter_mut().enumerate() {
                let idx = y * width + x;
                let c = lut[y % 6][x % 6];
                let g = g2[idx];

                let interp_channel = |target: CfaColor| -> f32 {
                    if c == target {
                        return samples[idx];
                    }
                    let mut w_sum = 0.0_f32;
                    let mut diff_sum = 0.0_f32;
                    for dy in -2_isize..=2 {
                        for dx in -2_isize..=2 {
                            let nx = (x as isize + dx).clamp(0, width as isize - 1) as usize;
                            let ny = (y as isize + dy).clamp(0, height as isize - 1) as usize;
                            let nidx = ny * width + nx;
                            if lut[ny % 6][nx % 6] == target {
                                let w = 1.0
                                    / (1e-5
                                        + (g2[nidx] - g).abs()
                                        + (dx * dx + dy * dy) as f32 * 0.25);
                                w_sum += w;
                                diff_sum += w * (samples[nidx] - g2[nidx]);
                            }
                        }
                    }
                    if w_sum > 0.0 {
                        g + diff_sum / w_sum
                    } else {
                        g
                    }
                };

                *out_px = [
                    interp_channel(CfaColor::Red),
                    g,
                    interp_channel(CfaColor::Blue),
                ];
            }
        });

    Ok(out_rgb)
}
