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

/// Mutable RGB target buffer and dimensions for watermark compositing.
pub struct RgbTarget<'a, T> {
    pub pixels: &'a mut [T],
    pub width: u32,
    pub height: u32,
}

/// Immutable RGBA8 overlay buffer with placement and opacity.
pub struct RgbaOverlay<'a> {
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub origin: (u32, u32),
    pub opacity: f32,
}

trait ChannelSample: Copy {
    const OVERLAY_SCALE: f32;
    fn to_f32(self) -> f32;
    fn from_f32(value: f32) -> Self;
}

impl ChannelSample for u8 {
    const OVERLAY_SCALE: f32 = 1.0;

    #[inline]
    fn to_f32(self) -> f32 {
        self as f32
    }

    #[inline]
    fn from_f32(value: f32) -> Self {
        value.round().clamp(0.0, 255.0) as u8
    }
}

impl ChannelSample for u16 {
    const OVERLAY_SCALE: f32 = 65535.0 / 255.0;

    #[inline]
    fn to_f32(self) -> f32 {
        self as f32
    }

    #[inline]
    fn from_f32(value: f32) -> Self {
        value.round().clamp(0.0, 65535.0) as u16
    }
}

fn composite_rgba_over_rgb<C: ChannelSample>(
    target: &mut RgbTarget<'_, C>,
    overlay: &RgbaOverlay<'_>,
) -> Result<(), ExportError> {
    validate_composite_buffers(
        target.pixels.len(),
        target.width,
        target.height,
        overlay.pixels.len(),
        overlay.width,
        overlay.height,
    )?;
    if overlay.width == 0 || overlay.height == 0 {
        return Ok(());
    }
    let alpha_scale = overlay.opacity.clamp(0.0, 1.0);
    let (ox, oy) = overlay.origin;
    let img_w = target.width as usize;
    let ov_w = overlay.width as usize;

    for y in 0..overlay.height {
        let Some(dy) = oy.checked_add(y).filter(|&dy| dy < target.height) else {
            break;
        };
        let o_row = (y as usize).saturating_mul(ov_w);
        let d_row = (dy as usize).saturating_mul(img_w);
        for x in 0..overlay.width {
            let Some(dx) = ox.checked_add(x).filter(|&dx| dx < target.width) else {
                break;
            };
            let oi = o_row.saturating_add(x as usize).saturating_mul(4);
            let di = d_row.saturating_add(dx as usize).saturating_mul(3);
            let a = (overlay.pixels[oi + 3] as f32 / 255.0) * alpha_scale;
            let inv = 1.0 - a;
            for c in 0..3 {
                let d = target.pixels[di + c].to_f32();
                let o = (overlay.pixels[oi + c] as f32) * C::OVERLAY_SCALE;
                target.pixels[di + c] = C::from_f32(d * inv + o * a);
            }
        }
    }
    Ok(())
}

/// Composites an RGBA8 overlay onto an RGB8 destination buffer using Porter-Duff source-over.
pub fn composite_rgba_over_rgb8(
    target: &mut RgbTarget<'_, u8>,
    overlay: &RgbaOverlay<'_>,
) -> Result<(), ExportError> {
    composite_rgba_over_rgb(target, overlay)
}

/// Composites an RGBA8 overlay onto an RGB16 destination buffer using Porter-Duff source-over.
pub fn composite_rgba_over_rgb16(
    target: &mut RgbTarget<'_, u16>,
    overlay: &RgbaOverlay<'_>,
) -> Result<(), ExportError> {
    composite_rgba_over_rgb(target, overlay)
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
    let mut target = RgbTarget {
        pixels: dst,
        width: img_w,
        height: img_h,
    };
    let overlay = RgbaOverlay {
        pixels: &ov.rgba,
        width: ov.width,
        height: ov.height,
        origin,
        opacity: ov.opacity,
    };
    composite_rgba_over_rgb8(&mut target, &overlay)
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
    let mut target = RgbTarget {
        pixels: dst,
        width: img_w,
        height: img_h,
    };
    let overlay = RgbaOverlay {
        pixels: &ov.rgba,
        width: ov.width,
        height: ov.height,
        origin,
        opacity: ov.opacity,
    };
    composite_rgba_over_rgb16(&mut target, &overlay)
}
