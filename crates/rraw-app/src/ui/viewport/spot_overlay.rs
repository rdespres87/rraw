#![forbid(unsafe_code)]

//! Interactive viewport overlay for non-destructive spot removal and healing.

use egui::{Color32, Pos2, Response, Stroke, Ui};

/// Output flags emitted by the spot viewport overlay.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SpotOverlayOut {
    pub needs_preview_update: bool,
    pub save_sidecar: bool,
}

/// Renders target/source spot rings and handles click-to-add and drag-to-reposition.
pub fn handle_spot_overlay(
    ui: &Ui,
    resp: &Response,
    painter: &egui::Painter,
    viewport_ctx: &super::brush_overlay::BrushViewportContext,
    geometry: &crate::grading::GeometryGradingParams,
    spots: &mut Vec<rraw_core::SpotPatch>,
    active_spot_idx: &mut Option<usize>,
) -> SpotOverlayOut {
    let preview_rect = viewport_ctx.preview_rect;
    let is_cropped_view = viewport_ctx.is_cropped_view;
    let mut out = SpotOverlayOut::default();
    let pw = preview_rect.width();
    let ph = preview_rect.height();
    if pw <= 1.0 || ph <= 1.0 {
        return out;
    }
    let full_pw = if is_cropped_view {
        pw / (geometry.crop_right - geometry.crop_left).max(1e-5)
    } else {
        pw
    };

    let uv_to_pos = |uv: [f32; 2]| -> Pos2 {
        crate::view_tools::image_uv_to_viewport_pos(uv, preview_rect, geometry, is_cropped_view)
    };
    let pos_to_uv = |pos: Pos2| -> [f32; 2] {
        crate::view_tools::viewport_pos_to_image_uv(pos, preview_rect, geometry, is_cropped_view)
    };

    for (idx, spot) in spots.iter().enumerate() {
        if !spot.enabled {
            continue;
        }
        let t_pos = uv_to_pos(spot.target_uv);
        let s_pos = uv_to_pos(spot.source_uv);
        let r_px = (spot.radius * full_pw).max(6.0);
        let is_active = Some(idx) == *active_spot_idx;

        painter.line_segment(
            [t_pos, s_pos],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(180, 220, 255, 140)),
        );
        painter.circle_stroke(
            t_pos,
            r_px,
            Stroke::new(
                1.5,
                if is_active {
                    Color32::from_rgb(90, 195, 255)
                } else {
                    Color32::WHITE
                },
            ),
        );
        painter.circle_stroke(
            s_pos,
            r_px,
            Stroke::new(1.2, Color32::from_rgba_unmultiplied(180, 220, 255, 190)),
        );
    }

    let drag_id = ui.make_persistent_id("rraw_spot_drag_kind");

    if resp.drag_started() {
        if let Some(p) = resp.interact_pointer_pos() {
            let mut best: Option<(usize, bool, f32)> = None;
            for (i, spot) in spots.iter().enumerate() {
                if !spot.enabled {
                    continue;
                }
                let r = (spot.radius * pw).max(14.0);
                for (uv, is_src) in [(spot.source_uv, true), (spot.target_uv, false)] {
                    let c = uv_to_pos(uv);
                    let d = (p - c).length();
                    if d < r && best.as_ref().is_none_or(|(_, _, bd)| d < *bd) {
                        best = Some((i, is_src, d));
                    }
                }
            }
            if let Some((idx, is_source, _)) = best {
                ui.data_mut(|d| d.insert_temp(drag_id, Some((idx, is_source))));
                *active_spot_idx = Some(idx);
            }
        }
    }

    if resp.dragged() {
        if let Some((idx, is_source)) = ui
            .data(|d| d.get_temp::<Option<(usize, bool)>>(drag_id))
            .flatten()
        {
            if let Some(spot) = spots.get_mut(idx) {
                if let Some(p) = resp.interact_pointer_pos() {
                    let uv = pos_to_uv(p);
                    if is_source {
                        spot.source_uv = uv;
                    } else {
                        spot.target_uv = uv;
                    }
                    out.needs_preview_update = true;
                }
            }
        }
    }

    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<Option<(usize, bool)>>(drag_id));
        out.save_sidecar = true;
    }

    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            if preview_rect.contains(p) {
                let uv = pos_to_uv(p);
                let src_uv = [(uv[0] + 0.08).min(0.95), (uv[1] - 0.05).max(0.05)];
                spots.push(rraw_core::SpotPatch::new(
                    format!("spot_{}", spots.len() + 1),
                    uv,
                    src_uv,
                    0.025,
                ));
                *active_spot_idx = Some(spots.len() - 1);
                out.needs_preview_update = true;
                out.save_sidecar = true;
            }
        }
    }

    out
}
