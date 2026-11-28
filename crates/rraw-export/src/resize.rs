#![forbid(unsafe_code)]

//! Resize utilities for RRAW export: dimension computation and bilinear RGB resampling.

/// Output resize policy for exported raster images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExportResizeConfig {
    /// Keep original decoded/cropped dimensions.
    #[default]
    Original,
    /// Constrain the longest edge to `u32` pixels (never upscales).
    LongEdge(u32),
    /// Scale both axes by `u8` percent (`1..=100`, never upscales).
    Percentage(u8),
}

impl ExportResizeConfig {
    /// Computes `(dst_width, dst_height)` for a source image of `(src_width, src_height)`.
    #[must_use]
    pub fn target_dimensions(self, src_width: usize, src_height: usize) -> (usize, usize) {
        let w = src_width.max(1);
        let h = src_height.max(1);
        match self {
            Self::Original => (w, h),
            Self::Percentage(pct) => {
                let p = u128::from(pct.clamp(1, 100));
                let dw = ((w as u128 * p) / 100).max(1) as usize;
                let dh = ((h as u128 * p) / 100).max(1) as usize;
                (dw, dh)
            }
            Self::LongEdge(edge) => {
                let e = (edge.max(1) as usize).max(1);
                if w >= h {
                    let dw = e.min(w).max(1);
                    let dh = ((dw as u128 * h as u128) / w as u128).max(1) as usize;
                    (dw, dh)
                } else {
                    let dh = e.min(h).max(1);
                    let dw = ((dh as u128 * w as u128) / h as u128).max(1) as usize;
                    (dw, dh)
                }
            }
        }
    }

    /// Computes only the target width for a source image of `(src_width, src_height)`.
    #[must_use]
    pub fn target_width(self, src_width: usize, src_height: usize) -> usize {
        self.target_dimensions(src_width, src_height).0
    }
}

/// Resizes an interleaved RGB `f32` buffer using bilinear interpolation.
#[must_use]
pub fn resize_rgb_bilinear(
    rgb: &[f32],
    src_width: usize,
    src_height: usize,
    dst_width: usize,
    dst_height: usize,
) -> Vec<f32> {
    let Some(src_len) = src_width
        .checked_mul(src_height)
        .and_then(|n| n.checked_mul(3))
    else {
        return Vec::new();
    };
    if src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0 || rgb.len() < src_len
    {
        return Vec::new();
    }
    if dst_width == src_width && dst_height == src_height {
        return rgb[..src_len].to_vec();
    }

    let Some(dst_len) = dst_width
        .checked_mul(dst_height)
        .and_then(|n| n.checked_mul(3))
    else {
        return Vec::new();
    };
    let mut out = vec![0.0_f32; dst_len];
    let sx = src_width as f32 / dst_width as f32;
    let sy = src_height as f32 / dst_height as f32;

    for dy in 0..dst_height {
        let fy = (dy as f32 + 0.5) * sy - 0.5;
        let y0 = fy.floor() as isize;
        let ty = fy - y0 as f32;
        let y0c = y0.clamp(0, src_height as isize - 1) as usize;
        let y1c = (y0 + 1).clamp(0, src_height as isize - 1) as usize;

        for dx in 0..dst_width {
            let fx = (dx as f32 + 0.5) * sx - 0.5;
            let x0 = fx.floor() as isize;
            let tx = fx - x0 as f32;
            let x0c = x0.clamp(0, src_width as isize - 1) as usize;
            let x1c = (x0 + 1).clamp(0, src_width as isize - 1) as usize;

            let i00 = (y0c * src_width + x0c) * 3;
            let i10 = (y0c * src_width + x1c) * 3;
            let i01 = (y1c * src_width + x0c) * 3;
            let i11 = (y1c * src_width + x1c) * 3;
            let dst_idx = (dy * dst_width + dx) * 3;

            for c in 0..3 {
                let v00 = rgb.get(i00 + c).copied().unwrap_or(0.0);
                let v10 = rgb.get(i10 + c).copied().unwrap_or(0.0);
                let v01 = rgb.get(i01 + c).copied().unwrap_or(0.0);
                let v11 = rgb.get(i11 + c).copied().unwrap_or(0.0);
                let top = v00 + (v10 - v00) * tx;
                let bot = v01 + (v11 - v01) * tx;
                if let Some(slot) = out.get_mut(dst_idx + c) {
                    *slot = top + (bot - top) * ty;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_preserves_dimensions() {
        assert_eq!(
            ExportResizeConfig::Original.target_dimensions(1920, 1080),
            (1920, 1080)
        );
        assert_eq!(ExportResizeConfig::Original.target_width(1920, 1080), 1920);
    }

    #[test]
    fn percentage_clamps_and_scales() {
        assert_eq!(
            ExportResizeConfig::Percentage(0).target_dimensions(4000, 3000),
            (40, 30)
        );
        assert_eq!(
            ExportResizeConfig::Percentage(200).target_dimensions(4000, 3000),
            (4000, 3000)
        );
        assert_eq!(
            ExportResizeConfig::Percentage(50).target_dimensions(4000, 3000),
            (2000, 1500)
        );
    }

    #[test]
    fn long_edge_landscape_portrait_and_no_upscale() {
        assert_eq!(
            ExportResizeConfig::LongEdge(2048).target_dimensions(6000, 4000),
            (2048, 1365)
        );
        assert_eq!(
            ExportResizeConfig::LongEdge(2048).target_dimensions(4000, 6000),
            (1365, 2048)
        );
        assert_eq!(
            ExportResizeConfig::LongEdge(2048).target_dimensions(1000, 800),
            (1000, 800)
        );
    }

    #[test]
    fn bilinear_constant_and_gradient() {
        let rgb = vec![0.5_f32; 4 * 4 * 3];
        let out = resize_rgb_bilinear(&rgb, 4, 4, 8, 8);
        assert_eq!(out.len(), 8 * 8 * 3);
        assert!(out.iter().all(|&v| (v - 0.5).abs() < 1e-6));

        let mut grad = Vec::with_capacity(2 * 2 * 3);
        for y in 0..2 {
            for x in 0..2 {
                grad.extend_from_slice(&[x as f32, y as f32, 0.25]);
            }
        }
        let down = resize_rgb_bilinear(&grad, 2, 2, 1, 1);
        assert_eq!(down.len(), 3);
        assert!((down[0] - 0.5).abs() < 1e-6);
        assert!((down[1] - 0.5).abs() < 1e-6);
        assert!((down[2] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn bilinear_zero_input_returns_empty() {
        assert!(resize_rgb_bilinear(&[], 0, 0, 10, 10).is_empty());
    }
}
