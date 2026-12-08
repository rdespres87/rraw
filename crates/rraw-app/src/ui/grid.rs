#![forbid(unsafe_code)]

//! Virtualized Lighttable Grid view (`W3`) with rating, pick, and color-label filtering.

use std::path::{Path, PathBuf};

use egui::{Color32, Sense, Vec2};

use crate::app::RrawApp;
use crate::i18n::tc;
use crate::state::AppViewMode;
use crate::ui::filmstrip::context_menu::{self, CardContextActions, ContextMenuParams};
use crate::ui::filmstrip::{badges, thumbnail};

#[derive(Default)]
struct GridFrameActions {
    thumbs_to_request: Vec<PathBuf>,
    star_change: Option<(PathBuf, u8)>,
    file_to_open: Option<PathBuf>,
    switch_to_develop: bool,
    context: CardContextActions,
}

/// Bundled layout and identity arguments for rendering a single library grid card.
struct GridCardParams<'a> {
    filtered_indices: &'a [usize],
    grid_pos_hint: usize,
    dir_idx: usize,
    entry: &'a Path,
    active_path: Option<&'a Path>,
    card_w: f32,
    card_h: f32,
    thumb_h: f32,
}

impl RrawApp {
    /// Applies trackpad pinch or `Cmd`/`Ctrl`/`Alt` + mouse wheel zoom to grid thumbnail size.
    pub(super) fn handle_grid_thumb_zoom(&mut self, ui: &egui::Ui) {
        let (pinch, mod_wheel) = ui.input(|i| {
            let pinch = i.zoom_delta();
            let wheel = if i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt {
                i.smooth_scroll_delta.y
            } else {
                0.0
            };
            (pinch, wheel)
        });
        if (pinch - 1.0).abs() > 0.001 {
            self.library.grid.grid_thumb_size =
                (self.library.grid.grid_thumb_size * pinch).clamp(130.0, 280.0);
            self.layout_config.workspace.grid_thumb_size = Some(self.library.grid.grid_thumb_size);
        } else if mod_wheel.abs() > 0.1 {
            self.library.grid.grid_thumb_size =
                (self.library.grid.grid_thumb_size + mod_wheel * 0.4).clamp(130.0, 280.0);
            self.layout_config.workspace.grid_thumb_size = Some(self.library.grid.grid_thumb_size);
        }
    }

    /// Renders the responsive virtualized Lighttable Grid in the central panel.
    pub fn render_lighttable_grid(&mut self, ui: &mut egui::Ui) {
        if self.library.grid.federated_mode {
            self.render_library_grid(ui);
            return;
        }
        let lang = self.lang();

        let filtered_indices: Vec<usize> = self
            .library
            .directory_entries
            .iter()
            .enumerate()
            .filter_map(|(idx, p)| self.matches_active_filter(p).then_some(idx))
            .collect();
        let base_total = self.active_base_total();

        ui.horizontal_wrapped(|ui| {
            self.render_grid_source_switch(ui, lang);
            ui.separator();
            self.render_library_filters(ui, lang);
            ui.separator();
            ui.add(
                egui::Slider::new(&mut self.library.grid.grid_thumb_size, 130.0..=280.0)
                    .show_value(false),
            )
            .on_hover_text(tc(lang, "Grid.ThumbSize"));
            ui.label(
                egui::RichText::new(format!("{}/{base_total}", filtered_indices.len()))
                    .size(11.5)
                    .color(Color32::from_rgb(165, 172, 188)),
            );
        });
        ui.separator();

        self.handle_grid_thumb_zoom(ui);

        if filtered_indices.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(tc(lang, "Grid.Empty"))
                        .size(13.0)
                        .color(Color32::from_rgb(145, 152, 168)),
                );
            });
            return;
        }

        let active_path = self
            .session
            .loaded_photo
            .as_ref()
            .map(|p| p.path.clone())
            .or_else(|| self.layout_config.explorer.last_open_photo.clone());
        let mut actions = GridFrameActions::default();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let card_w = self.library.grid.grid_thumb_size;
                let thumb_h = (card_w - 10.0) * 0.68;
                let card_h = thumb_h + 44.0;
                let spacing = 10.0;
                let cols = ((ui.available_width() + spacing) / (card_w + spacing))
                    .floor()
                    .max(1.0) as usize;
                self.library.grid.grid_cols = cols;
                let total_rows = filtered_indices.len().div_ceil(cols);
                let row_stride = card_h + spacing;

                if self.library.grid.scroll_grid_to_active {
                    if let Some(ap) = active_path.as_deref() {
                        if let Some(active_grid_idx) = filtered_indices
                            .iter()
                            .position(|&dir_idx| self.library.directory_entries[dir_idx] == ap)
                        {
                            let row = active_grid_idx / cols;
                            let col = active_grid_idx % cols;
                            let origin = ui.cursor().min;
                            let card_min = origin
                                + Vec2::new(
                                    col as f32 * (card_w + spacing),
                                    row as f32 * row_stride,
                                );
                            let target_rect =
                                egui::Rect::from_min_size(card_min, Vec2::new(card_w, card_h));
                            ui.scroll_to_rect(target_rect, None);
                        }
                    }
                    self.library.grid.scroll_grid_to_active = false;
                }

                let first_row = ((viewport.min.y / row_stride).floor() as isize)
                    .saturating_sub(1)
                    .max(0) as usize;
                let last_row =
                    (((viewport.max.y / row_stride).ceil() as usize) + 1).min(total_rows);

                if first_row > 0 {
                    ui.allocate_space(Vec2::new(0.0, first_row as f32 * row_stride));
                }

                for row in first_row..last_row {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        let start = row * cols;
                        let end = (start + cols).min(filtered_indices.len());
                        for &dir_idx in &filtered_indices[start..end] {
                            let entry = self.library.directory_entries[dir_idx].clone();
                            self.render_grid_card(
                                ui,
                                GridCardParams {
                                    filtered_indices: &filtered_indices,
                                    grid_pos_hint: start,
                                    dir_idx,
                                    entry: &entry,
                                    active_path: active_path.as_deref(),
                                    card_w,
                                    card_h,
                                    thumb_h,
                                },
                                &mut actions,
                            );
                        }
                    });
                    ui.add_space(spacing);
                }

                if last_row < total_rows {
                    ui.allocate_space(Vec2::new(0.0, (total_rows - last_row) as f32 * row_stride));
                }
            });

        for p in actions.thumbs_to_request {
            self.request_thumbnail(p);
        }
        self.apply_card_context_actions(ui.ctx(), actions.context);
        if let Some((path, r)) = actions.star_change {
            self.set_photo_rating_for_path(&path, r);
            self.prune_selection_to_active_filter();
        }
        if let Some(path) = actions.file_to_open {
            self.open_raw_file(&path);
            if actions.switch_to_develop {
                self.library.grid.view_mode = AppViewMode::Develop;
            }
        }
    }

    fn render_grid_card(
        &mut self,
        ui: &mut egui::Ui,
        params: GridCardParams<'_>,
        actions: &mut GridFrameActions,
    ) {
        let GridCardParams {
            filtered_indices,
            grid_pos_hint,
            dir_idx,
            entry,
            active_path,
            card_w,
            card_h,
            thumb_h,
        } = params;
        let rating = self.library.photo_ratings.get(entry).copied().unwrap_or(0);
        let pick = self
            .library
            .photo_picks
            .get(entry)
            .copied()
            .unwrap_or_default();
        let label = self
            .library
            .photo_labels
            .get(entry)
            .copied()
            .unwrap_or_default();
        let is_active = active_path == Some(entry);
        let is_selected = self.library.selection.selected_photos.contains(entry);
        let file_name = entry
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo");
        let ext = entry
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("RAW")
            .to_uppercase();

        let (rect, response) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());

        let lang = self.lang();
        let clipboard_summary = self
            .library
            .selection
            .recipe_clipboard
            .as_ref()
            .map(|c| c.summary(lang));
        let menu_params = ContextMenuParams {
            entry,
            lang,
            is_in_selection: is_selected,
            selection_len: self.library.selection.selected_photos.len(),
            has_clipboard: self.library.selection.recipe_clipboard.is_some(),
            clipboard_summary: clipboard_summary.as_deref(),
            rating,
            pick,
            label,
            is_generated_merge: crate::merge::is_generated_merge_dng(entry),
        };
        context_menu::attach_card_context_menu(&response, &menu_params, &mut actions.context);

        let painter = ui.painter_at(rect);

        let bg = if is_selected {
            Color32::from_rgb(38, 56, 86)
        } else {
            Color32::from_rgb(28, 31, 37)
        };
        let stroke = if is_active {
            egui::Stroke::new(2.0, Color32::from_rgb(80, 150, 255))
        } else {
            egui::Stroke::new(1.0, Color32::from_rgb(54, 58, 68))
        };
        painter.rect_filled(rect, 5.0, bg);
        painter.rect_stroke(rect, 5.0, stroke, egui::StrokeKind::Inside);

        let thumb_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(5.0, 5.0),
            egui::vec2(card_w - 10.0, thumb_h),
        );
        let tex = self.workers.thumbnail_textures.get_and_touch(entry);
        if thumbnail::paint_thumbnail_frame(&painter, thumb_rect, tex, &ext) {
            actions.thumbs_to_request.push(entry.to_path_buf());
        }
        if pick == rraw_core::PickStatus::Reject {
            // Dim rejected photos so culling decisions stay readable at a glance.
            painter.rect_filled(
                thumb_rect,
                0.0,
                Color32::from_rgba_premultiplied(0, 0, 0, 140),
            );
        }

        badges::paint_format_badge(&painter, thumb_rect, &ext);
        badges::paint_pick_badge(&painter, thumb_rect, pick);
        badges::paint_color_label_dot(&painter, thumb_rect, label);
        let clicked_chk =
            badges::paint_selection_checkbox(ui, &painter, &response, thumb_rect, is_selected);

        painter.text(
            egui::pos2(rect.center().x, thumb_rect.max.y + 4.0),
            egui::Align2::CENTER_TOP,
            badges::truncate_card_filename(file_name),
            egui::FontId::proportional(11.0),
            if is_active {
                Color32::WHITE
            } else {
                Color32::from_rgb(200, 205, 215)
            },
        );

        let star_card_rect =
            egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - 104.0), rect.max);
        let clicked_star =
            badges::paint_star_rating_row(ui, &painter, &response, star_card_rect, rating);
        if let Some(new_r) = clicked_star {
            actions.star_change = Some((entry.to_path_buf(), new_r));
        }

        let grid_idx = filtered_indices[grid_pos_hint..]
            .iter()
            .position(|&i| i == dir_idx)
            .map_or(0, |off| grid_pos_hint + off);

        let mut toggle = clicked_chk;
        if response.double_clicked() {
            actions.file_to_open = Some(entry.to_path_buf());
            actions.switch_to_develop = true;
        } else if response.clicked() && clicked_star.is_none() && !clicked_chk {
            if ui.input(|i| i.modifiers.shift) {
                let anchor = self.library.selection.last_selected_index.unwrap_or(0);
                let (lo, hi) = (anchor.min(grid_idx), anchor.max(grid_idx));
                for &idx in &filtered_indices[lo..=hi.min(filtered_indices.len().saturating_sub(1))]
                {
                    if let Some(p) = self.library.directory_entries.get(idx) {
                        self.library.selection.selected_photos.insert(p.clone());
                    }
                }
                actions.file_to_open = Some(entry.to_path_buf());
            } else if ui.input(|i| i.modifiers.command || i.modifiers.ctrl) {
                toggle = true;
            } else {
                self.library.selection.selected_photos.clear();
                self.library.selection.last_selected_index = Some(grid_idx);
                actions.file_to_open = Some(entry.to_path_buf());
            }
        }

        if toggle {
            if self.library.selection.selected_photos.contains(entry) {
                self.library.selection.selected_photos.remove(entry);
            } else {
                self.library
                    .selection
                    .selected_photos
                    .insert(entry.to_path_buf());
            }
            self.library.selection.last_selected_index = Some(grid_idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Key;

    #[test]
    fn grid_arrow_up_and_down_navigate_by_row_and_clamp() {
        let mut app = RrawApp::new_headless();
        app.library.grid.view_mode = AppViewMode::Grid;
        app.library.grid.grid_thumb_size = 180.0;
        let dir = PathBuf::from("/tmp/rraw_grid_nav_test");
        app.library.current_directory = Some(dir.clone());
        app.library.directory_entries = (0..10)
            .map(|i| dir.join(format!("photo_{i}.dng")))
            .collect();
        app.layout_config.explorer.last_open_photo = Some(app.library.directory_entries[1].clone());

        let ctx = egui::Context::default();
        let run_frame = |app: &mut RrawApp, ctx: &egui::Context, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                app.handle_global_keyboard_shortcuts(ui);
                app.render_lighttable_grid(ui);
            });
            out.textures_delta.clear();
        };

        run_frame(&mut app, &ctx, vec![]);
        assert!(app.library.grid.grid_cols >= 2);
        let cols = app.library.grid.grid_cols;

        let down = vec![egui::Event::Key {
            key: Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        run_frame(&mut app, &ctx, down);
        assert_eq!(
            app.layout_config.explorer.last_open_photo.as_ref(),
            Some(&app.library.directory_entries[1 + cols])
        );

        let up = vec![egui::Event::Key {
            key: Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        run_frame(&mut app, &ctx, up.clone());
        assert_eq!(
            app.layout_config.explorer.last_open_photo.as_ref(),
            Some(&app.library.directory_entries[1])
        );

        run_frame(&mut app, &ctx, up);
        assert_eq!(
            app.layout_config.explorer.last_open_photo.as_ref(),
            Some(&app.library.directory_entries[1])
        );

        let enter = vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        run_frame(&mut app, &ctx, enter);
        assert_eq!(app.library.grid.view_mode, AppViewMode::Develop);
        assert_eq!(app.layout_config.workspace.view_mode, AppViewMode::Develop);
    }
}
