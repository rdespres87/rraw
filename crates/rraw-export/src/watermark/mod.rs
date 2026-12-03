#![forbid(unsafe_code)]

//! Watermark compositing utilities for RRAW export.

pub mod image;
pub mod text;

use std::path::Path;

use crate::ExportError;

/// Position of a watermark within the output image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum WatermarkAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    Center,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Specification describing how a watermark should be rendered.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum WatermarkSpec {
    Text {
        text: String,
        opacity: f32,
        scale: f32,
        anchor: WatermarkAnchor,
        margin_px: u32,
        color_rgb: [u8; 3],
    },
    Image {
        path: std::path::PathBuf,
        opacity: f32,
        scale: f32,
        anchor: WatermarkAnchor,
        margin_px: u32,
    },
}

/// Computes the top-left origin of an overlay given its anchor, clamping so the
/// overlay stays within the image bounds.
pub(crate) fn compute_anchor_origin(
    img_w: u32,
    img_h: u32,
    ov_w: u32,
    ov_h: u32,
    anchor: WatermarkAnchor,
    margin_px: u32,
) -> (u32, u32) {
    let m = margin_px;
    let (x, y) = match anchor {
        WatermarkAnchor::TopLeft => (m, m),
        WatermarkAnchor::TopCenter => (img_w.saturating_sub(ov_w) / 2, m),
        WatermarkAnchor::TopRight => (img_w.saturating_sub(ov_w.saturating_add(m)), m),
        WatermarkAnchor::Center => (
            img_w.saturating_sub(ov_w) / 2,
            img_h.saturating_sub(ov_h) / 2,
        ),
        WatermarkAnchor::BottomLeft => (m, img_h.saturating_sub(ov_h.saturating_add(m))),
        WatermarkAnchor::BottomCenter => (
            img_w.saturating_sub(ov_w) / 2,
            img_h.saturating_sub(ov_h.saturating_add(m)),
        ),
        WatermarkAnchor::BottomRight => (
            img_w.saturating_sub(ov_w.saturating_add(m)),
            img_h.saturating_sub(ov_h.saturating_add(m)),
        ),
    };
    (
        x.min(img_w.saturating_sub(ov_w)),
        y.min(img_h.saturating_sub(ov_h)),
    )
}

fn validate_composite_buffers(
    dst_len: usize,
    img_w: u32,
    img_h: u32,
    overlay_len: usize,
    ov_w: u32,
    ov_h: u32,
) -> Result<(), ExportError> {
    let expected_dst = (img_w as usize)
        .saturating_mul(img_h as usize)
        .saturating_mul(3);
    if dst_len != expected_dst {
        return Err(ExportError::BufferLengthMismatch {
            expected: expected_dst,
            actual: dst_len,
        });
    }
    let expected_ov = (ov_w as usize)
        .saturating_mul(ov_h as usize)
        .saturating_mul(4);
    if overlay_len != expected_ov {
        return Err(ExportError::BufferLengthMismatch {
            expected: expected_ov,
            actual: overlay_len,
        });
    }
    Ok(())
}

/// Composites an RGBA8 overlay onto an RGB8 destination buffer using Porter-Duff source-over.
#[allow(clippy::too_many_arguments)]
pub fn composite_rgba_over_rgb8(
    dst: &mut [u8],
    img_w: u32,
    img_h: u32,
    overlay: &[u8],
    ov_w: u32,
    ov_h: u32,
    origin: (u32, u32),
    opacity: f32,
) -> Result<(), ExportError> {
    validate_composite_buffers(dst.len(), img_w, img_h, overlay.len(), ov_w, ov_h)?;
    if ov_w == 0 || ov_h == 0 {
        return Ok(());
    }
    let alpha_scale = opacity.clamp(0.0, 1.0);
    let (ox, oy) = origin;
    for y in 0..ov_h {
        let dy = oy + y;
        if dy >= img_h {
            break;
        }
        for x in 0..ov_w {
            let dx = ox + x;
            if dx >= img_w {
                break;
            }
            let oi = ((y as usize) * ov_w as usize + x as usize) * 4;
            let di = ((dy as usize) * img_w as usize + dx as usize) * 3;
            let a = (overlay[oi + 3] as f32 / 255.0) * alpha_scale;
            let inv = 1.0 - a;
            for c in 0..3 {
                let d = dst[di + c] as f32;
                let o = overlay[oi + c] as f32;
                dst[di + c] = (d * inv + o * a).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(())
}

/// Composites an RGBA8 overlay onto an RGB16 destination buffer using Porter-Duff source-over.
#[allow(clippy::too_many_arguments)]
pub fn composite_rgba_over_rgb16(
    dst: &mut [u16],
    img_w: u32,
    img_h: u32,
    overlay: &[u8],
    ov_w: u32,
    ov_h: u32,
    origin: (u32, u32),
    opacity: f32,
) -> Result<(), ExportError> {
    validate_composite_buffers(dst.len(), img_w, img_h, overlay.len(), ov_w, ov_h)?;
    if ov_w == 0 || ov_h == 0 {
        return Ok(());
    }
    let alpha_scale = opacity.clamp(0.0, 1.0);
    let (ox, oy) = origin;
    for y in 0..ov_h {
        let dy = oy + y;
        if dy >= img_h {
            break;
        }
        for x in 0..ov_w {
            let dx = ox + x;
            if dx >= img_w {
                break;
            }
            let oi = ((y as usize) * ov_w as usize + x as usize) * 4;
            let di = ((dy as usize) * img_w as usize + dx as usize) * 3;
            let a = (overlay[oi + 3] as f32 / 255.0) * alpha_scale;
            let inv = 1.0 - a;
            for c in 0..3 {
                let d = dst[di + c] as f32;
                let o = (overlay[oi + c] as f32) * (65535.0 / 255.0);
                dst[di + c] = (d * inv + o * a).round().clamp(0.0, 65535.0) as u16;
            }
        }
    }
    Ok(())
}

struct PreparedOverlay {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    opacity: f32,
    anchor: WatermarkAnchor,
    margin_px: u32,
}

fn prepare_watermark_overlay(
    img_w: u32,
    spec: &WatermarkSpec,
    allowed_root: Option<&Path>,
) -> Result<PreparedOverlay, ExportError> {
    match spec {
        WatermarkSpec::Text {
            text,
            opacity,
            scale,
            anchor,
            margin_px,
            color_rgb,
        } => {
            let (width, height, rgba) =
                text::rasterize_watermark_text(text, *color_rgb, img_w, *scale);
            Ok(PreparedOverlay {
                width,
                height,
                rgba,
                opacity: *opacity,
                anchor: *anchor,
                margin_px: *margin_px,
            })
        }
        WatermarkSpec::Image {
            path,
            opacity,
            scale,
            anchor,
            margin_px,
        } => {
            let (width, height, rgba) =
                image::load_watermark_rgba(path, img_w, *scale, allowed_root)?;
            Ok(PreparedOverlay {
                width,
                height,
                rgba,
                opacity: *opacity,
                anchor: *anchor,
                margin_px: *margin_px,
            })
        }
    }
}

/// Applies a watermark specification to an RGB8 image buffer.
pub fn apply_watermark_rgb8(
    dst: &mut [u8],
    img_w: u32,
    img_h: u32,
    spec: &WatermarkSpec,
    allowed_root: Option<&Path>,
) -> Result<(), ExportError> {
    let ov = prepare_watermark_overlay(img_w, spec, allowed_root)?;
    let origin = compute_anchor_origin(img_w, img_h, ov.width, ov.height, ov.anchor, ov.margin_px);
    composite_rgba_over_rgb8(
        dst, img_w, img_h, &ov.rgba, ov.width, ov.height, origin, ov.opacity,
    )
}

/// Applies a watermark specification to an RGB16 image buffer.
pub fn apply_watermark_rgb16(
    dst: &mut [u16],
    img_w: u32,
    img_h: u32,
    spec: &WatermarkSpec,
    allowed_root: Option<&Path>,
) -> Result<(), ExportError> {
    let ov = prepare_watermark_overlay(img_w, spec, allowed_root)?;
    let origin = compute_anchor_origin(img_w, img_h, ov.width, ov.height, ov.anchor, ov.margin_px);
    composite_rgba_over_rgb16(
        dst, img_w, img_h, &ov.rgba, ov.width, ov.height, origin, ov.opacity,
    )
}
