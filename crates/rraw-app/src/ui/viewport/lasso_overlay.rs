#![forbid(unsafe_code)]

//! Interactive viewport canvas lasso polygon drawing and SAM point prompt overlay.

use egui::{Color32, CursorIcon, Key, PointerButton, Pos2, Rect, Shape, Stroke};
use rraw_core::SamPointPrompt;

use super::brush_overlay::BrushViewportContext;
use super::hud;
use crate::grading::GeometryGradingParams;
use crate::i18n::Language;
use crate::state::LassoMaskLayer;

const TEMP_STROKE_ID: &str = "rraw_lasso_scratch_stroke";
const MAX_SIMPLIFIED_VERTICES: usize = 160;
const MIN_SCREEN_STEP_PX: f32 = 6.0;
const PROMPT_HIT_RADIUS_PX: f32 = 11.0;

/// Context bundled for interactive canvas lasso & SAM editing.
pub struct LassoOverlayContext<'a> {
    pub viewport: &'a BrushViewportContext,
    pub geometry: &'a GeometryGradingParams,
    pub has_mask_overlay: bool,
    pub zoom_level: f32,
    pub language: Language,
}

/// Output flags from lasso overlay interaction.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LassoOverlayOutput {
    pub needs_preview_update: bool,
    pub save_sidecar: bool,
    pub finished: bool,
}

/// Simplifies a freehand lasso stroke, clamping coordinates to `[0.0, 1.0]^2`
/// and smoothing jagged mouse jitter cleanly while preserving closed shape contours.
#[must_use]
pub fn simplify_lasso_stroke(points: &[[f32; 2]], max_points: usize) -> Vec<[f32; 2]> {
    if max_points < 3 {
        return Vec::new();
    }
    let mut deduped: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for &[x, y] in points {
        let p = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
        let far_enough = deduped.last().is_none_or(|last| {
            let dx = p[0] - last[0];
            let dy = p[1] - last[1];
            dx * dx + dy * dy >= 1e-6
        });
        if far_enough {
            deduped.push(p);
        }
    }
    if let (Some(&first), Some(&last)) = (deduped.first(), deduped.last()) {
        if deduped.len() > 3 {
            let dx = first[0] - last[0];
            let dy = first[1] - last[1];
            if dx * dx + dy * dy < 1e-6 {
                deduped.pop();
            }
        }
    }
    if deduped.len() < 3 {
        return Vec::new();
    }

    let thinned = if deduped.len() > max_points {
        downsample_evenly(&deduped, max_points)
    } else {
        deduped
    };
    if thinned.len() < 6 || thinned.len() * 2 > max_points {
        return thinned;
    }

    let n = thinned.len();
    let mut smoothed = Vec::with_capacity(n * 2);
    for i in 0..n {
        let curr = thinned[i];
        let next = thinned[(i + 1) % n];
        smoothed.push([
            (curr[0] * 0.75 + next[0] * 0.25).clamp(0.0, 1.0),
            (curr[1] * 0.75 + next[1] * 0.25).clamp(0.0, 1.0),
        ]);
        smoothed.push([
            (curr[0] * 0.25 + next[0] * 0.75).clamp(0.0, 1.0),
            (curr[1] * 0.25 + next[1] * 0.75).clamp(0.0, 1.0),
        ]);
    }
    smoothed
}

fn downsample_evenly(points: &[[f32; 2]], max_points: usize) -> Vec<[f32; 2]> {
    let n = points.len();
    if n <= max_points || max_points < 3 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(max_points);
    for i in 0..max_points {
        let idx = ((i * n) / max_points).min(n - 1);
        out.push(points[idx]);
    }
    out
}

/// Handles canvas lasso drawing (drag to trace), crop/zoom-accurate UV mapping,
/// interactive SAM `+`/`-` point prompts, dot removal, and visual HUD feedback.
pub fn handle_lasso_overlay(
    ui: &egui::Ui,
    resp: &egui::Response,
    painter: &egui::Painter,
    ctx: &LassoOverlayContext<'_>,
    lasso_masks: &mut [LassoMaskLayer],
    active_idx: &mut Option<usize>,
) -> LassoOverlayOutput {
    let mut out = LassoOverlayOutput::default();
    let preview_rect = ctx.viewport.preview_rect;
    let available_rect = ctx.viewport.available_rect;
    let is_cropped = ctx.viewport.is_cropped_view;

    let Some(idx) = *active_idx else {
        return out;
    };
    let Some(layer) = lasso_masks.get_mut(idx) else {
        *active_idx = None;
        return out;
    };
    if preview_rect.width() <= 1.0 || preview_rect.height() <= 1.0 {
        return out;
    }

    let stroke_id = ui.make_persistent_id((TEMP_STROKE_ID, idx));
    let mut temp_stroke: Vec<[f32; 2]> = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Vec<[f32; 2]>>(stroke_id))
        .unwrap_or_default();

    let hit_rect = preview_rect.intersect(available_rect);
    let to_uv = |pos: Pos2| -> [f32; 2] {
        crate::view_tools::viewport_pos_to_image_uv(pos, preview_rect, ctx.geometry, is_cropped)
    };
    let to_pos = |uv: [f32; 2]| -> Pos2 {
        crate::view_tools::image_uv_to_viewport_pos(uv, preview_rect, ctx.geometry, is_cropped)
    };

    if resp.hovered() && !ctx.viewport.is_panning_override {
        ui.ctx().set_cursor_icon(if temp_stroke.is_empty() {
            CursorIcon::Crosshair
        } else {
            CursorIcon::Grabbing
        });
    }

    if !ui.ctx().egui_wants_keyboard_input() {
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let back_del = ui.input(|i| i.key_pressed(Key::Backspace) || i.key_pressed(Key::Delete));
        if enter {
            temp_stroke.clear();
            ui.ctx().data_mut(|d| d.remove::<Vec<[f32; 2]>>(stroke_id));
            *active_idx = None;
            out.finished = true;
            return out;
        }
        if back_del && !layer.prompts.is_empty() {
            layer.prompts.pop();
            out.needs_preview_update = true;
            out.save_sidecar = true;
        }
    }

    if resp.secondary_clicked() {
        temp_stroke.clear();
        ui.ctx().data_mut(|d| d.remove::<Vec<[f32; 2]>>(stroke_id));
        *active_idx = None;
        out.finished = true;
        return out;
    }

    if hit_rect.is_positive() && !ctx.viewport.is_panning_override {
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(pos) = resp.interact_pointer_pos() {
                if hit_rect.contains(pos) {
                    temp_stroke.clear();
                    temp_stroke.push(to_uv(pos));
                }
            }
        }

        if resp.dragged_by(PointerButton::Primary) && !temp_stroke.is_empty() {
            if let Some(raw_pos) = resp.interact_pointer_pos() {
                let clamped_pos = clamp_pos_to_rect(raw_pos, hit_rect);
                let append = temp_stroke.last().is_none_or(|&last_uv| {
                    let last_pos = to_pos(last_uv);
                    last_pos.distance(clamped_pos) >= MIN_SCREEN_STEP_PX
                });
                if append {
                    temp_stroke.push(to_uv(clamped_pos));
                }
            }
        }

        if resp.drag_stopped() && !temp_stroke.is_empty() {
            let simplified = simplify_lasso_stroke(&temp_stroke, MAX_SIMPLIFIED_VERTICES);
            temp_stroke.clear();
            if simplified.len() >= 3 {
                layer.points = simplified;
                out.needs_preview_update = true;
                out.save_sidecar = true;
            }
        }

        if resp.clicked() && !resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if hit_rect.contains(pos) {
                    let hit_prompt = layer
                        .prompts
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let da = to_pos([a.x, a.y]).distance(pos);
                            let db = to_pos([b.x, b.y]).distance(pos);
                            da.total_cmp(&db)
                        })
                        .and_then(|(p_idx, p)| {
                            (to_pos([p.x, p.y]).distance(pos) <= PROMPT_HIT_RADIUS_PX)
                                .then_some(p_idx)
                        });

                    let shift = ui.input(|i| i.modifiers.shift);
                    if let Some(rem_idx) = hit_prompt {
                        layer.prompts.remove(rem_idx);
                    } else {
                        let uv = to_uv(pos);
                        layer.prompts.push(SamPointPrompt {
                            x: uv[0],
                            y: uv[1],
                            positive: !shift,
                        });
                    }
                    out.needs_preview_update = true;
                    out.save_sidecar = true;
                }
            }
        }
    }

    let is_drawing_temp = !temp_stroke.is_empty();
    let active_pts = if is_drawing_temp {
        &temp_stroke
    } else {
        &layer.points
    };

    if active_pts.len() >= 2 {
        let pts: Vec<Pos2> = active_pts.iter().copied().map(to_pos).collect();
        let outer_stroke = Stroke::new(3.6, Color32::from_rgba_unmultiplied(12, 16, 22, 195));
        let inner_stroke = Stroke::new(1.8, Color32::from_rgb(255, 80, 155));

        if is_drawing_temp {
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                painter.line_segment(
                    [last, first],
                    Stroke::new(1.3, Color32::from_rgba_unmultiplied(255, 160, 200, 130)),
                );
            }
            painter.add(Shape::line(pts.clone(), outer_stroke));
            painter.add(Shape::line(pts.clone(), inner_stroke));
            if let Some(&start) = pts.first() {
                painter.circle_filled(start, 4.5, Color32::from_rgb(255, 220, 90));
                painter.circle_stroke(start, 5.5, Stroke::new(1.2, Color32::BLACK));
            }
        } else {
            painter.add(Shape::closed_line(pts.clone(), outer_stroke));
            painter.add(Shape::closed_line(pts, inner_stroke));
        }
    }

    let hover_pos = resp.hover_pos();
    for p in &layer.prompts {
        let pos = to_pos([p.x, p.y]);
        let hovered = hover_pos.is_some_and(|hp| hp.distance(pos) <= PROMPT_HIT_RADIUS_PX);
        let fill = if p.positive {
            Color32::from_rgb(75, 220, 110)
        } else {
            Color32::from_rgb(235, 75, 85)
        };
        if hovered {
            painter.circle_stroke(pos, 8.5, Stroke::new(1.8, Color32::WHITE));
        }
        painter.circle_filled(pos, 5.5, fill);
        painter.circle_stroke(pos, 5.5, Stroke::new(1.4, Color32::WHITE));
        let mark_col = Color32::from_rgb(15, 20, 24);
        painter.line_segment(
            [Pos2::new(pos.x - 2.4, pos.y), Pos2::new(pos.x + 2.4, pos.y)],
            Stroke::new(1.5, mark_col),
        );
        if p.positive {
            painter.line_segment(
                [Pos2::new(pos.x, pos.y - 2.4), Pos2::new(pos.x, pos.y + 2.4)],
                Stroke::new(1.5, mark_col),
            );
        }
    }

    if temp_stroke.is_empty() {
        ui.ctx().data_mut(|d| d.remove::<Vec<[f32; 2]>>(stroke_id));
    } else {
        ui.ctx().data_mut(|d| d.insert_temp(stroke_id, temp_stroke));
    }

    hud::render_lasso_hud(
        painter,
        available_rect,
        layer,
        ctx.has_mask_overlay,
        ctx.zoom_level,
        ctx.language,
    );

    out
}

fn clamp_pos_to_rect(pos: Pos2, rect: Rect) -> Pos2 {
    Pos2::new(
        pos.x.clamp(rect.left(), rect.right()),
        pos.y.clamp(rect.top(), rect.bottom()),
    )
}
