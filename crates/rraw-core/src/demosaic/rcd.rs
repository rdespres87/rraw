#![forbid(unsafe_code)]

//! Ratio Corrected Demosaicing (RCD) for Bayer CFA sensors.

use rayon::prelude::*;

use crate::{BayerOrigin, CoreError};

fn bayer_offsets(origin: BayerOrigin) -> (usize, usize, usize, usize) {
    match origin {
        BayerOrigin::Rggb => (0, 0, 1, 1),
        BayerOrigin::Grbg => (1, 0, 0, 1),
        BayerOrigin::Gbrg => (0, 1, 1, 0),
        BayerOrigin::Bggr => (1, 1, 0, 0),
    }
}

fn reconstruct_rcd_green(
    width: usize,
    height: usize,
    origin: BayerOrigin,
    samples: &[f32],
) -> Vec<f32> {
    let (red_x, red_y, blue_x, blue_y) = bayer_offsets(origin);
    let sample_at = |x: isize, y: isize| -> f32 {
        let cx = x.clamp(0, (width - 1) as isize) as usize;
        let cy = y.clamp(0, (height - 1) as isize) as usize;
        samples[cy * width + cx]
    };

    (0..height)
        .into_par_iter()
        .flat_map_iter(|y| {
            (0..width).map(move |x| {
                let is_red = x % 2 == red_x && y % 2 == red_y;
                let is_blue = x % 2 == blue_x && y % 2 == blue_y;
                if !is_red && !is_blue {
                    samples[y * width + x]
                } else {
                    let ix = x as isize;
                    let iy = y as isize;
                    let c = samples[y * width + x];
                    let g_h = 0.5 * (sample_at(ix - 1, iy) + sample_at(ix + 1, iy))
                        + 0.25 * (2.0 * c - sample_at(ix - 2, iy) - sample_at(ix + 2, iy));
                    let g_v = 0.5 * (sample_at(ix, iy - 1) + sample_at(ix, iy + 1))
                        + 0.25 * (2.0 * c - sample_at(ix, iy - 2) - sample_at(ix, iy + 2));
                    let grad_h = (sample_at(ix - 1, iy) - sample_at(ix + 1, iy)).abs()
                        + (2.0 * c - sample_at(ix - 2, iy) - sample_at(ix + 2, iy)).abs()
                        + 0.5 * (sample_at(ix - 1, iy - 1) - sample_at(ix + 1, iy - 1)).abs()
                        + 0.5 * (sample_at(ix - 1, iy + 1) - sample_at(ix + 1, iy + 1)).abs();
                    let grad_v = (sample_at(ix, iy - 1) - sample_at(ix, iy + 1)).abs()
                        + (2.0 * c - sample_at(ix, iy - 2) - sample_at(ix, iy + 2)).abs()
                        + 0.5 * (sample_at(ix - 1, iy - 1) - sample_at(ix - 1, iy + 1)).abs()
                        + 0.5 * (sample_at(ix + 1, iy - 1) - sample_at(ix + 1, iy + 1)).abs();
                    let w_h = 1.0 / (1e-6 + grad_h * grad_h);
                    let w_v = 1.0 / (1e-6 + grad_v * grad_v);
                    (w_h * g_h + w_v * g_v) / (w_h + w_v)
                }
            })
        })
        .collect()
}

/// Demosaics a Bayer CFA mosaic using Ratio Corrected Demosaicing (RCD).
pub(super) fn demosaic_bayer_rcd(
    width: usize,
    height: usize,
    origin: BayerOrigin,
    samples: &[f32],
) -> Result<Vec<[f32; 3]>, CoreError> {
    let (red_x, red_y, blue_x, blue_y) = bayer_offsets(origin);
    let green = reconstruct_rcd_green(width, height, origin, samples);
    let green_slice = green.as_slice();

    let diff_at = |x: isize, y: isize| -> f32 {
        let cx = x.clamp(0, width as isize - 1) as usize;
        let cy = y.clamp(0, height as isize - 1) as usize;
        samples[cy * width + cx] - green_slice[cy * width + cx]
    };

    let result = (0..height)
        .into_par_iter()
        .flat_map_iter(|y| {
            (0..width).map(move |x| {
                let idx = y * width + x;
                let ix = x as isize;
                let iy = y as isize;

                if x % 2 == red_x && y % 2 == red_y {
                    let r = samples[idx];
                    let g = green_slice[idx];
                    let nw = diff_at(ix - 1, iy - 1);
                    let se = diff_at(ix + 1, iy + 1);
                    let ne = diff_at(ix + 1, iy - 1);
                    let sw = diff_at(ix - 1, iy + 1);
                    let g1 = (nw - se).abs() + 1e-6;
                    let g2 = (ne - sw).abs() + 1e-6;
                    let w1 = 1.0 / (g1 * g1);
                    let w2 = 1.0 / (g2 * g2);
                    let b = g + (w1 * 0.5 * (nw + se) + w2 * 0.5 * (ne + sw)) / (w1 + w2);
                    [r, g, b]
                } else if x % 2 == blue_x && y % 2 == blue_y {
                    let b = samples[idx];
                    let g = green_slice[idx];
                    let nw = diff_at(ix - 1, iy - 1);
                    let se = diff_at(ix + 1, iy + 1);
                    let ne = diff_at(ix + 1, iy - 1);
                    let sw = diff_at(ix - 1, iy + 1);
                    let g1 = (nw - se).abs() + 1e-6;
                    let g2 = (ne - sw).abs() + 1e-6;
                    let w1 = 1.0 / (g1 * g1);
                    let w2 = 1.0 / (g2 * g2);
                    let r = g + (w1 * 0.5 * (nw + se) + w2 * 0.5 * (ne + sw)) / (w1 + w2);
                    [r, g, b]
                } else {
                    let g = samples[idx];
                    if y % 2 == red_y {
                        let r = g + 0.5 * (diff_at(ix - 1, iy) + diff_at(ix + 1, iy));
                        let b = g + 0.5 * (diff_at(ix, iy - 1) + diff_at(ix, iy + 1));
                        [r, g, b]
                    } else {
                        let b = g + 0.5 * (diff_at(ix - 1, iy) + diff_at(ix + 1, iy));
                        let r = g + 0.5 * (diff_at(ix, iy - 1) + diff_at(ix, iy + 1));
                        [r, g, b]
                    }
                }
            })
        })
        .collect::<Vec<[f32; 3]>>();

    Ok(result)
}
