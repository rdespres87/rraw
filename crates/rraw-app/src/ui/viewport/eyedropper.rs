#![forbid(unsafe_code)]

//! Interactive viewport ACEScg L/C/h eyedropper for mask parametric qualifiers.

use crate::preview::{BaseRgbPreview, PreparedGradingFrame};
use crate::state::DarkroomGradingState;

/// Output flags emitted by the ACEScg parametric eyedropper overlay.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EyedropperOut {
    pub sampled: bool,
    pub cancelled: bool,
}

/// Handles viewport hover cursor, click-to-sample ACEScg L/C/h, and cancelation.
pub fn handle_parametric_eyedropper(
    ui: &egui::Ui,
    resp: &egui::Response,
    preview_rect: egui::Rect,
    is_cropped_view: bool,
    base_preview: Option<&BaseRgbPreview>,
    grading: &mut DarkroomGradingState,
) -> EyedropperOut {
    let mut out = EyedropperOut::default();

    let Some(idx) = grading.masks.active_parametric_picker else {
        return out;
    };
    if preview_rect.width() <= 1.0 || preview_rect.height() <= 1.0 {
        return out;
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if resp.secondary_clicked() || escape {
        grading.masks.active_parametric_picker = None;
        out.cancelled = true;
        return out;
    }

    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if preview_rect.contains(pos) {
                let [u_norm, v_norm] = crate::view_tools::viewport_pos_to_image_uv(
                    pos,
                    preview_rect,
                    &grading.geometry,
                    is_cropped_view,
                );

                if let Some(base) = base_preview {
                    let resolved = grading.resolved_for_render();
                    let frame = PreparedGradingFrame::prepare_with_options(
                        base,
                        resolved.as_ref(),
                        false,
                        false,
                    );
                    let [r, g, b] = frame.sample_pre_stage6_acescg(u_norm, v_norm);

                    if let Some(mask) = grading.masks.local_masks.get_mut(idx) {
                        mask.parametric.populate_from_acescg(r, g, b);
                    }

                    grading.masks.active_parametric_picker = None;
                    out.sampled = true;
                }
            }
        }
    }

    out
}

/// Handles viewport hover cursor, click-to-sample ACEScg RGB for Point Color, and cancelation.
pub fn handle_point_color_eyedropper(
    ui: &egui::Ui,
    resp: &egui::Response,
    preview_rect: egui::Rect,
    is_cropped_view: bool,
    base_preview: Option<&BaseRgbPreview>,
    grading: &mut DarkroomGradingState,
    picker_active: &mut bool,
) -> EyedropperOut {
    let mut out = EyedropperOut::default();
    if !*picker_active || preview_rect.width() <= 1.0 || preview_rect.height() <= 1.0 {
        return out;
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if resp.secondary_clicked() || escape {
        *picker_active = false;
        out.cancelled = true;
        return out;
    }

    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if preview_rect.contains(pos) {
                let [u_norm, v_norm] = crate::view_tools::viewport_pos_to_image_uv(
                    pos,
                    preview_rect,
                    &grading.geometry,
                    is_cropped_view,
                );
                if let Some(base) = base_preview {
                    let resolved = grading.resolved_for_render();
                    let frame = PreparedGradingFrame::prepare_with_options(
                        base,
                        resolved.as_ref(),
                        false,
                        false,
                    );
                    let rgb = frame.sample_pre_stage6_acescg(u_norm, v_norm);
                    grading
                        .color
                        .hsl_color
                        .point_color
                        .populate_from_acescg(rgb);
                    *picker_active = false;
                    out.sampled = true;
                }
            }
        }
    }

    out
}
