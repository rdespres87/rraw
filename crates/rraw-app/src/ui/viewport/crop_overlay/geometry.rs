#![forbid(unsafe_code)]

use egui::{Pos2, Rect};

use crate::grading::GeometryGradingParams;
use crate::state::CropDragHandle;

/// Hit-tests `pos` against the crop rectangle corners, edges, and interior within `margin` pixels.
#[must_use]
pub fn hit_test_crop_handle(pos: Pos2, crop_screen_rect: Rect, margin: f32) -> CropDragHandle {
    let near_left = (pos.x - crop_screen_rect.min.x).abs() < margin;
    let near_right = (pos.x - crop_screen_rect.max.x).abs() < margin;
    let near_top = (pos.y - crop_screen_rect.min.y).abs() < margin;
    let near_bottom = (pos.y - crop_screen_rect.max.y).abs() < margin;
    let in_x_range =
        pos.x >= crop_screen_rect.min.x - margin && pos.x <= crop_screen_rect.max.x + margin;
    let in_y_range =
        pos.y >= crop_screen_rect.min.y - margin && pos.y <= crop_screen_rect.max.y + margin;

    if near_top && near_left {
        CropDragHandle::TopLeft
    } else if near_top && near_right {
        CropDragHandle::TopRight
    } else if near_bottom && near_left {
        CropDragHandle::BottomLeft
    } else if near_bottom && near_right {
        CropDragHandle::BottomRight
    } else if near_top && in_x_range {
        CropDragHandle::Top
    } else if near_bottom && in_x_range {
        CropDragHandle::Bottom
    } else if near_left && in_y_range {
        CropDragHandle::Left
    } else if near_right && in_y_range {
        CropDragHandle::Right
    } else if crop_screen_rect.contains(pos) {
        CropDragHandle::Center
    } else {
        CropDragHandle::None
    }
}

pub(super) fn fit_corner_with_aspect(
    target_w: f32,
    target_h: f32,
    max_w: f32,
    max_h: f32,
    aspect_scale: f32,
    r: f32,
    prefer_h: bool,
) -> (f32, f32) {
    let max_w = max_w.max(0.05);
    let max_h = max_h.max(0.05);
    if !r.is_finite()
        || r <= f32::EPSILON
        || !aspect_scale.is_finite()
        || aspect_scale <= f32::EPSILON
    {
        return (target_w.clamp(0.05, max_w), target_h.clamp(0.05, max_h));
    }
    if prefer_h {
        let mut h = target_h.clamp(0.05, max_h);
        let mut w = h * r / aspect_scale;
        if w > max_w {
            w = max_w;
            h = (w * aspect_scale / r).clamp(0.05, max_h);
        }
        if w < 0.05 {
            w = 0.05_f32.min(max_w);
            h = (w * aspect_scale / r).clamp(0.05, max_h);
        }
        (w, h)
    } else {
        let mut w = target_w.clamp(0.05, max_w);
        let mut h = w * aspect_scale / r;
        if h > max_h {
            h = max_h;
            w = (h * r / aspect_scale).clamp(0.05, max_w);
        }
        if h < 0.05 {
            h = 0.05_f32.min(max_h);
            w = (h * r / aspect_scale).clamp(0.05, max_w);
        }
        (w, h)
    }
}

pub(super) fn apply_corner_resize(
    geometry: &mut GeometryGradingParams,
    handle: CropDragHandle,
    dx: f32,
    dy: f32,
    aspect_scale: f32,
    target_aspect: Option<f32>,
) {
    let prefer_h = dy.abs() > dx.abs();
    match handle {
        CropDragHandle::BottomRight => {
            let target_w = geometry.crop_right + dx - geometry.crop_left;
            let target_h = geometry.crop_bottom + dy - geometry.crop_top;
            let max_w = (1.0 - geometry.crop_left).max(0.05);
            let max_h = (1.0 - geometry.crop_top).max(0.05);
            let (w, h) = match target_aspect {
                Some(r) => fit_corner_with_aspect(
                    target_w,
                    target_h,
                    max_w,
                    max_h,
                    aspect_scale,
                    r,
                    prefer_h,
                ),
                None => (target_w.clamp(0.05, max_w), target_h.clamp(0.05, max_h)),
            };
            geometry.crop_right = (geometry.crop_left + w).min(1.0);
            geometry.crop_bottom = (geometry.crop_top + h).min(1.0);
        }
        CropDragHandle::BottomLeft => {
            let target_w = geometry.crop_right - (geometry.crop_left + dx);
            let target_h = geometry.crop_bottom + dy - geometry.crop_top;
            let max_w = geometry.crop_right.max(0.05);
            let max_h = (1.0 - geometry.crop_top).max(0.05);
            let (w, h) = match target_aspect {
                Some(r) => fit_corner_with_aspect(
                    target_w,
                    target_h,
                    max_w,
                    max_h,
                    aspect_scale,
                    r,
                    prefer_h,
                ),
                None => (target_w.clamp(0.05, max_w), target_h.clamp(0.05, max_h)),
            };
            geometry.crop_left = (geometry.crop_right - w).max(0.0);
            geometry.crop_bottom = (geometry.crop_top + h).min(1.0);
        }
        CropDragHandle::TopRight => {
            let target_w = geometry.crop_right + dx - geometry.crop_left;
            let target_h = geometry.crop_bottom - (geometry.crop_top + dy);
            let max_w = (1.0 - geometry.crop_left).max(0.05);
            let max_h = geometry.crop_bottom.max(0.05);
            let (w, h) = match target_aspect {
                Some(r) => fit_corner_with_aspect(
                    target_w,
                    target_h,
                    max_w,
                    max_h,
                    aspect_scale,
                    r,
                    prefer_h,
                ),
                None => (target_w.clamp(0.05, max_w), target_h.clamp(0.05, max_h)),
            };
            geometry.crop_right = (geometry.crop_left + w).min(1.0);
            geometry.crop_top = (geometry.crop_bottom - h).max(0.0);
        }
        CropDragHandle::TopLeft => {
            let target_w = geometry.crop_right - (geometry.crop_left + dx);
            let target_h = geometry.crop_bottom - (geometry.crop_top + dy);
            let max_w = geometry.crop_right.max(0.05);
            let max_h = geometry.crop_bottom.max(0.05);
            let (w, h) = match target_aspect {
                Some(r) => fit_corner_with_aspect(
                    target_w,
                    target_h,
                    max_w,
                    max_h,
                    aspect_scale,
                    r,
                    prefer_h,
                ),
                None => (target_w.clamp(0.05, max_w), target_h.clamp(0.05, max_h)),
            };
            geometry.crop_left = (geometry.crop_right - w).max(0.0);
            geometry.crop_top = (geometry.crop_bottom - h).max(0.0);
        }
        _ => {}
    }
}

pub(super) fn apply_edge_resize(
    geometry: &mut GeometryGradingParams,
    handle: CropDragHandle,
    dx: f32,
    dy: f32,
    aspect_scale: f32,
    target_aspect: Option<f32>,
) {
    let valid_aspect = target_aspect.filter(|&r| {
        r.is_finite() && r > f32::EPSILON && aspect_scale.is_finite() && aspect_scale > f32::EPSILON
    });

    match handle {
        CropDragHandle::Right | CropDragHandle::Left => {
            let max_w = valid_aspect.map(|r| (r / aspect_scale).clamp(0.05, 1.0));
            if handle == CropDragHandle::Right {
                let min_r = (geometry.crop_left + 0.05).min(1.0);
                let max_r = max_w
                    .map_or(1.0, |w| (geometry.crop_left + w).min(1.0))
                    .max(min_r);
                geometry.crop_right = (geometry.crop_right + dx).clamp(min_r, max_r);
            } else {
                let max_l = (geometry.crop_right - 0.05).max(0.0);
                let min_l = max_w
                    .map_or(0.0, |w| (geometry.crop_right - w).max(0.0))
                    .min(max_l);
                geometry.crop_left = (geometry.crop_left + dx).clamp(min_l, max_l);
            }
            if let Some(r) = valid_aspect {
                let h_norm = ((geometry.crop_right - geometry.crop_left) * aspect_scale / r)
                    .clamp(0.05, 1.0);
                let center_y = (geometry.crop_top + geometry.crop_bottom) * 0.5;
                geometry.crop_top = (center_y - h_norm * 0.5).clamp(0.0, (1.0 - h_norm).max(0.0));
                geometry.crop_bottom = (geometry.crop_top + h_norm).min(1.0);
            }
        }
        CropDragHandle::Bottom | CropDragHandle::Top => {
            let max_h = valid_aspect.map(|r| (aspect_scale / r).clamp(0.05, 1.0));
            if handle == CropDragHandle::Bottom {
                let min_b = (geometry.crop_top + 0.05).min(1.0);
                let max_b = max_h
                    .map_or(1.0, |h| (geometry.crop_top + h).min(1.0))
                    .max(min_b);
                geometry.crop_bottom = (geometry.crop_bottom + dy).clamp(min_b, max_b);
            } else {
                let max_t = (geometry.crop_bottom - 0.05).max(0.0);
                let min_t = max_h
                    .map_or(0.0, |h| (geometry.crop_bottom - h).max(0.0))
                    .min(max_t);
                geometry.crop_top = (geometry.crop_top + dy).clamp(min_t, max_t);
            }
            if let Some(r) = valid_aspect {
                let w_norm = ((geometry.crop_bottom - geometry.crop_top) / aspect_scale * r)
                    .clamp(0.05, 1.0);
                let center_x = (geometry.crop_left + geometry.crop_right) * 0.5;
                geometry.crop_left = (center_x - w_norm * 0.5).clamp(0.0, (1.0 - w_norm).max(0.0));
                geometry.crop_right = (geometry.crop_left + w_norm).min(1.0);
            }
        }
        _ => {}
    }
}

pub(super) fn maybe_auto_invert_orientation(
    geometry: &mut GeometryGradingParams,
    handle: CropDragHandle,
    dx: f32,
    dy: f32,
    pw: f32,
    ph: f32,
    pointer_norm: Option<(f32, f32)>,
) {
    if matches!(handle, CropDragHandle::None | CropDragHandle::Center) {
        return;
    }
    let Some(base_r) = geometry.crop_aspect.ratio(pw, ph) else {
        return;
    };
    if (base_r - 1.0).abs() <= 1e-4 {
        return;
    }
    let raw_w = match handle {
        CropDragHandle::Left | CropDragHandle::TopLeft | CropDragHandle::BottomLeft => {
            let target_left = pointer_norm.map_or(geometry.crop_left + dx, |(px, _)| px);
            geometry.crop_right - target_left
        }
        CropDragHandle::Right | CropDragHandle::TopRight | CropDragHandle::BottomRight => {
            let target_right = pointer_norm.map_or(geometry.crop_right + dx, |(px, _)| px);
            target_right - geometry.crop_left
        }
        CropDragHandle::Top
        | CropDragHandle::Bottom
        | CropDragHandle::None
        | CropDragHandle::Center => geometry.crop_right - geometry.crop_left,
    };
    let raw_h = match handle {
        CropDragHandle::Top | CropDragHandle::TopLeft | CropDragHandle::TopRight => {
            let target_top = pointer_norm.map_or(geometry.crop_top + dy, |(_, py)| py);
            geometry.crop_bottom - target_top
        }
        CropDragHandle::Bottom | CropDragHandle::BottomLeft | CropDragHandle::BottomRight => {
            let target_bottom = pointer_norm.map_or(geometry.crop_bottom + dy, |(_, py)| py);
            target_bottom - geometry.crop_top
        }
        CropDragHandle::Left
        | CropDragHandle::Right
        | CropDragHandle::None
        | CropDragHandle::Center => geometry.crop_bottom - geometry.crop_top,
    };
    let raw_pw = raw_w.max(0.01) * pw;
    let raw_ph = raw_h.max(0.01) * ph;
    let currently_landscape = geometry.effective_crop_aspect(pw, ph).unwrap_or(base_r) >= 1.0;
    if (currently_landscape && raw_ph > raw_pw * 1.08)
        || (!currently_landscape && raw_pw > raw_ph * 1.08)
    {
        geometry.crop_aspect_inverted = !geometry.crop_aspect_inverted;
    }
}

#[cfg(test)]
pub(super) fn apply_crop_drag_delta(
    geometry: &mut GeometryGradingParams,
    handle: CropDragHandle,
    dx: f32,
    dy: f32,
    pw: f32,
    ph: f32,
) {
    apply_crop_drag_delta_with_pointer(geometry, handle, dx, dy, pw, ph, None);
}

pub(super) fn apply_crop_drag_delta_with_pointer(
    geometry: &mut GeometryGradingParams,
    handle: CropDragHandle,
    dx: f32,
    dy: f32,
    pw: f32,
    ph: f32,
    pointer_norm: Option<(f32, f32)>,
) {
    if pw <= f32::EPSILON || ph <= f32::EPSILON {
        return;
    }
    maybe_auto_invert_orientation(geometry, handle, dx, dy, pw, ph, pointer_norm);
    let target_aspect = geometry.effective_crop_aspect(pw, ph);
    let aspect_scale = pw / ph;

    match handle {
        CropDragHandle::Center => {
            let w = (geometry.crop_right - geometry.crop_left).max(0.0);
            let h = (geometry.crop_bottom - geometry.crop_top).max(0.0);
            let new_left = (geometry.crop_left + dx).clamp(0.0, (1.0 - w).max(0.0));
            let new_top = (geometry.crop_top + dy).clamp(0.0, (1.0 - h).max(0.0));
            geometry.crop_left = new_left;
            geometry.crop_right = (new_left + w).min(1.0);
            geometry.crop_top = new_top;
            geometry.crop_bottom = (new_top + h).min(1.0);
        }
        CropDragHandle::TopLeft
        | CropDragHandle::TopRight
        | CropDragHandle::BottomLeft
        | CropDragHandle::BottomRight => {
            apply_corner_resize(geometry, handle, dx, dy, aspect_scale, target_aspect);
        }
        CropDragHandle::Top
        | CropDragHandle::Bottom
        | CropDragHandle::Left
        | CropDragHandle::Right => {
            apply_edge_resize(geometry, handle, dx, dy, aspect_scale, target_aspect);
        }
        CropDragHandle::None => {}
    }
}
