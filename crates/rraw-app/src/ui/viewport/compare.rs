#![forbid(unsafe_code)]

//! Synchronized 2-Up / 4-Up multi-image comparison and culling viewport.

use crate::app::RrawApp;
use crate::controllers::CompareLayoutMode;
use crate::state::AppViewMode;
use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};
use std::path::PathBuf;

impl RrawApp {
    /// Renders the synchronized 2-Up / 4-Up comparison viewport inside `CentralPanel`.
    pub fn render_compare_viewport(&mut self, ui: &mut Ui) {
        let filtered_entries: Vec<PathBuf> = self
            .library
            .directory_entries
            .iter()
            .filter(|p| self.matches_active_filter(p))
            .cloned()
            .collect();
        let slots_stale = self
            .compare
            .slots
            .iter()
            .flatten()
            .any(|p| !filtered_entries.contains(p));
        if self.compare.slots.iter().all(Option::is_none) || slots_stale {
            let selected: Vec<PathBuf> = self
                .library
                .selection
                .selected_photos
                .iter()
                .filter(|p| filtered_entries.contains(p))
                .cloned()
                .collect();
            let active = self
                .session
                .loaded_photo
                .as_ref()
                .map(|p| &p.path)
                .filter(|p| filtered_entries.contains(p));
            self.compare
                .populate_slots(&selected, &filtered_entries, active);
        }

        let lang = self.lang();
        ui.horizontal(|ui| {
            if ui
                .selectable_label(self.compare.layout == CompareLayoutMode::TwoUp, "2-Up")
                .clicked()
            {
                self.compare.set_layout(CompareLayoutMode::TwoUp);
                self.sync_compare_layout_config();
            }
            if ui
                .selectable_label(self.compare.layout == CompareLayoutMode::FourUp, "4-Up")
                .clicked()
            {
                self.compare.set_layout(CompareLayoutMode::FourUp);
                self.sync_compare_layout_config();
            }
            ui.checkbox(
                &mut self.compare.sync_pan_zoom,
                crate::i18n::tc(lang, "Compare.Sync"),
            )
            .on_hover_text(crate::i18n::tc(lang, "Compare.SyncTooltip"));
            if ui
                .button(crate::i18n::tc(lang, "Compare.Align"))
                .on_hover_text(crate::i18n::tc(lang, "Compare.AlignTooltip"))
                .clicked()
            {
                self.compare.align_to_active_slot();
            }
            if ui.button("100%").clicked() {
                self.compare.reset_view();
            }
            let active_zoom = self.compare.slot_camera(self.compare.active_slot).0;
            ui.label(format!("{:.0}%", active_zoom * 100.0));
            ui.separator();
            ui.label(format!("Slot {}", self.compare.active_slot + 1));
            if !filtered_entries.is_empty() {
                let step = if ui.button("◀").clicked() {
                    -1_isize
                } else if ui.button("▶").clicked() {
                    1_isize
                } else {
                    0_isize
                };
                if step != 0 {
                    let slot = self.compare.active_slot.min(3);
                    let cur = self.compare.slots[slot]
                        .as_ref()
                        .and_then(|p| filtered_entries.iter().position(|e| e == p))
                        .unwrap_or(0) as isize;
                    let next = (cur + step).rem_euclid(filtered_entries.len() as isize) as usize;
                    self.compare.slots[slot] = Some(filtered_entries[next].clone());
                    self.sync_compare_layout_config();
                }
            }
        });

        let avail = ui.available_rect_before_wrap();
        let count = self.compare.layout.slot_count();
        let cols = 2;
        let rows = (count / 2).max(1);
        let gap = 4.0;
        let slot_w = ((avail.width() - gap * (cols as f32 - 1.0)) / cols as f32).max(1.0);
        let slot_h = ((avail.height() - gap * (rows as f32 - 1.0)) / rows as f32).max(1.0);

        for idx in 0..count {
            let row = idx / cols;
            let col = idx % cols;
            let x = avail.min.x + col as f32 * (slot_w + gap);
            let y = avail.min.y + row as f32 * (slot_h + gap);
            let slot_rect = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + slot_w, y + slot_h));
            let resp = ui.allocate_rect(slot_rect, Sense::click_and_drag());

            if resp.clicked() {
                self.compare.set_active_slot(idx);
            }
            if resp.dragged() {
                self.compare.apply_pan_slot(idx, resp.drag_delta());
            }
            if resp.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll.abs() > 0.1 {
                    self.compare
                        .apply_zoom_slot(idx, (1.0 + scroll * 0.002).clamp(0.5, 2.0));
                }
            }

            let painter = ui.painter();
            painter.rect_filled(slot_rect, 0.0, Color32::from_rgb(20, 22, 26));

            if let Some(path) = self.compare.slots[idx].clone() {
                if resp.double_clicked() {
                    self.open_raw_file(&path);
                    self.set_view_mode(AppViewMode::Develop);
                    return;
                }

                let tex_opt = if self
                    .session
                    .loaded_photo
                    .as_ref()
                    .is_some_and(|p| p.path == path)
                {
                    self.session.preview_texture.clone()
                } else {
                    self.workers.thumbnail_textures.get(&path).cloned()
                };
                if tex_opt.is_none() {
                    self.request_thumbnail(path.clone());
                }

                if let Some(tex) = tex_opt {
                    let tex_size = tex.size_vec2();
                    if tex_size.x > 0.0 && tex_size.y > 0.0 {
                        let (slot_zoom, slot_pan) = self.compare.slot_camera(idx);
                        let fit = (slot_rect.width() / tex_size.x)
                            .min(slot_rect.height() / tex_size.y)
                            * slot_zoom;
                        let img_rect = Rect::from_center_size(
                            slot_rect.center() + slot_pan,
                            Vec2::new(tex_size.x * fit, tex_size.y * fit),
                        );
                        painter.with_clip_rect(slot_rect).image(
                            tex.id(),
                            img_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }

                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let rating = self.library.photo_ratings.get(&path).copied().unwrap_or(0);
                let pick = self
                    .library
                    .photo_picks
                    .get(&path)
                    .copied()
                    .unwrap_or_default();
                let mut label = name.to_string();
                if rating > 0 {
                    label.push(' ');
                    label.push_str(&"★".repeat(rating as usize));
                }
                match pick {
                    rraw_core::PickStatus::Pick => label.push_str(" [P]"),
                    rraw_core::PickStatus::Reject => label.push_str(" [X]"),
                    rraw_core::PickStatus::Unflagged => {}
                }
                painter.text(
                    Pos2::new(slot_rect.min.x + 6.0, slot_rect.max.y - 6.0),
                    egui::Align2::LEFT_BOTTOM,
                    &label,
                    egui::FontId::proportional(12.0),
                    Color32::WHITE,
                );
            }

            let (border_color, border_width) = if idx == self.compare.active_slot {
                (Color32::from_rgb(65, 140, 235), 2.0)
            } else {
                (Color32::from_rgb(48, 52, 60), 1.0)
            };
            painter.rect_stroke(
                slot_rect,
                0.0,
                egui::Stroke::new(border_width, border_color),
                egui::StrokeKind::Inside,
            );
        }
    }
}
