#![forbid(unsafe_code)]

//! Contextual fill on a `504x504` ROI patch with `cos^2` edge feathering.

use rraw_core::{AiError, SpotPatch, Stage0Token};

/// Fixed tile dimension used for contextual AI inpainting inference.
pub const INPAINT_PATCH_SIZE: usize = 504;

/// Trait for contextual AI patch inpainting.
pub trait ContextualInpainter {
    /// Applies contextual inpainting to `spot` within `rgb` (`width x height`).
    fn inpaint_patch(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        spot: &SpotPatch,
        token: Stage0Token,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<[f32; 3]>, AiError>;
}

/// CPU/CoreML-compatible contextual inpainter with directional ring interpolation and `cos^2` feathering.
#[derive(Debug, Clone, Copy, Default)]
pub struct CoreMlContextualInpainter;

impl CoreMlContextualInpainter {
    /// Creates a new contextual inpainter instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ContextualInpainter for CoreMlContextualInpainter {
    fn inpaint_patch(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        spot: &SpotPatch,
        token: Stage0Token,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<[f32; 3]>, AiError> {
        if width == 0 || height == 0 {
            return Err(AiError::InvalidDimensions { width, height });
        }
        if rgb.len() != width * height {
            return Err(AiError::InvalidInput(format!(
                "rgb length {} != {}x{}",
                rgb.len(),
                width,
                height
            )));
        }
        if is_cancelled() {
            return Err(AiError::Cancelled(token));
        }

        let aspect = width as f32 / (height as f32).max(1.0);
        let r_px = (spot.radius * width as f32).ceil() as isize;
        let max_half = (INPAINT_PATCH_SIZE / 2) as isize;
        let half = r_px.min(max_half);
        let cx = (spot.target_uv[0] * width as f32) as isize;
        let cy = (spot.target_uv[1] * height as f32) as isize;
        let x0 = (cx - half).max(0);
        let y0 = (cy - half).max(0);
        let x1 = (cx + half).min((width as isize) - 1);
        let y1 = (cy + half).min((height as isize) - 1);

        let r_ring = (spot.radius * 1.25).min(0.49);
        let mut ring_target = [[0.0_f32; 3]; 16];
        let mut ring_source = [[0.0_f32; 3]; 16];
        let mut src_has = false;
        for i in 0..16 {
            let a = (i as f32 / 16.0) * std::f32::consts::TAU;
            let su = spot.target_uv[0] + (a.cos() * r_ring) / aspect;
            let sv = spot.target_uv[1] + a.sin() * r_ring;
            ring_target[i] = sample_bilinear(rgb, width, height, su, sv);
            if spot.source_uv != spot.target_uv {
                let ssu = spot.source_uv[0] + (a.cos() * r_ring) / aspect;
                let ssv = spot.source_uv[1] + a.sin() * r_ring;
                ring_source[i] = sample_bilinear(rgb, width, height, ssu, ssv);
                src_has = true;
            }
        }

        let mut src_mean = [0.0_f32; 3];
        if src_has {
            for (c, mean_c) in src_mean.iter_mut().enumerate() {
                let s: f32 = ring_source.iter().map(|px| px[c]).sum();
                *mean_c = s / 16.0;
            }
        }

        let mut out = rgb.to_vec();
        let r_inner = spot.radius * (1.0 - spot.feather.clamp(0.0, 1.0));
        let denom = (spot.radius - r_inner).max(1e-5);

        for y in y0..=y1 {
            for x in x0..=x1 {
                let u = (x as f32 + 0.5) / width as f32;
                let v = (y as f32 + 0.5) / height as f32;
                let dx = (u - spot.target_uv[0]) * aspect;
                let dy = v - spot.target_uv[1];
                let dist = dx.hypot(dy);
                if dist < spot.radius && spot.radius > 1e-5 {
                    let w = if dist <= r_inner {
                        1.0
                    } else {
                        let t = ((dist - r_inner) / denom).clamp(0.0, 1.0);
                        (t * std::f32::consts::FRAC_PI_2).cos().powi(2)
                    };
                    let mut fill = [0.0_f32; 3];
                    let mut wsum = 0.0_f32;
                    for (i, ring_px) in ring_target.iter().enumerate() {
                        let a = (i as f32 / 16.0) * std::f32::consts::TAU;
                        let rx = a.cos() * r_ring;
                        let ry = a.sin() * r_ring;
                        let d = (dx - rx).hypot(dy - ry).max(1e-5);
                        let iw = 1.0 / (d * d);
                        wsum += iw;
                        for c in 0..3 {
                            fill[c] += ring_px[c] * iw;
                        }
                    }
                    if wsum > 1e-8 {
                        for fill_c in &mut fill {
                            *fill_c /= wsum;
                        }
                    }
                    if src_has {
                        let su = spot.source_uv[0] + (u - spot.target_uv[0]);
                        let sv = spot.source_uv[1] + (v - spot.target_uv[1]);
                        let smp = sample_bilinear(rgb, width, height, su, sv);
                        for c in 0..3 {
                            let detail = smp[c] - src_mean[c];
                            fill[c] = fill[c] * 0.75 + detail * 0.25;
                        }
                    }
                    let idx = (y as usize) * width + (x as usize);
                    for c in 0..3 {
                        out[idx][c] = out[idx][c] * (1.0 - w) + fill[c] * w;
                    }
                }
            }
        }
        Ok(out)
    }
}

fn sample_bilinear(rgb: &[[f32; 3]], width: usize, height: usize, u: f32, v: f32) -> [f32; 3] {
    let u = u.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let fx = u * width as f32 - 0.5;
    let fy = v * height as f32 - 0.5;
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let mut out = [0.0_f32; 3];
    for (c, out_c) in out.iter_mut().enumerate() {
        let mut val = 0.0_f32;
        for (dy, wy) in [(0isize, 1.0 - ty), (1isize, ty)] {
            for (dx, wx) in [(0isize, 1.0 - tx), (1isize, tx)] {
                let px = (x0 + dx).clamp(0, width as isize - 1) as usize;
                let py = (y0 + dy).clamp(0, height as isize - 1) as usize;
                val += rgb[py * width + px][c] * wx * wy;
            }
        }
        *out_c = val;
    }
    out
}
