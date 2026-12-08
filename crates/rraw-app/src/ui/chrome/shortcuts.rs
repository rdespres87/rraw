#![forbid(unsafe_code)]

//! Global keyboard shortcuts for navigation, clipboard/undo, tabs, selection, and ratings.

use crate::app::RrawApp;
use crate::state::*;

impl RrawApp {
    /// Handles global keyboard shortcuts (navigation, undo/redo, recipe clipboard, modal dialogs, ratings).
    pub fn handle_global_keyboard_shortcuts(&mut self, ui: &mut egui::Ui) {
        let wants_keyboard = ui.ctx().egui_wants_keyboard_input()
            || self.library.selection.show_selective_paste_dialog;

        if !wants_keyboard {
            self.handle_navigation_shortcuts(ui);
        }

        self.handle_clipboard_and_undo_shortcuts(ui, wants_keyboard);

        // Global Escape key handling:
        // - If a modal/dialog is open (shortcuts guide, export window), Escape always dismisses it, even if a child widget has focus.
        // - If no dialog is open and a text field has focus, Escape is left for egui to unfocus the active input.
        // - If no text field is focused, Escape hierarchically cancels the active tool or batch selection.
        if ui.input(|i| i.key_pressed(egui::Key::Escape))
            && (self.export.show_shortcuts_dialog
                || self.export.show_export_dialog
                || self.export.show_about_dialog
                || self.export.show_models_dialog
                || self.library.selection.show_selective_paste_dialog
                || !wants_keyboard)
        {
            if self.library.selection.show_selective_paste_dialog {
                self.library.selection.show_selective_paste_dialog = false;
                self.library.selection.selective_paste_target = None;
            } else {
                self.handle_escape_key();
            }
        }

        // Classical keyboard selection shortcuts: Cmd/Ctrl+A, Cmd/Ctrl+D, Space (when no text field focused)
        if !wants_keyboard {
            self.handle_file_and_tab_shortcuts(ui);
            self.handle_selection_and_compare_shortcuts(ui);
            self.handle_viewport_and_rating_shortcuts(ui);
        }
    }

    fn handle_navigation_shortcuts(&mut self, ui: &mut egui::Ui) {
        let (nav_prev, nav_next, nav_up, nav_down, nav_home, nav_end, shift) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
                i.modifiers.shift,
            )
        });

        if nav_prev {
            self.navigate_relative_with_shift(-1, shift);
        } else if nav_next {
            self.navigate_relative_with_shift(1, shift);
        } else if nav_up && self.library.grid.view_mode == AppViewMode::Grid {
            self.navigate_grid_vertical(-1, shift);
        } else if nav_down && self.library.grid.view_mode == AppViewMode::Grid {
            self.navigate_grid_vertical(1, shift);
        } else if nav_home {
            self.navigate_to_filtered_index(0, shift);
        } else if nav_end {
            self.navigate_to_filtered_index(usize::MAX, shift);
        }
    }

    fn handle_clipboard_and_undo_shortcuts(&mut self, ui: &mut egui::Ui, wants_keyboard: bool) {
        // Batch Recipe Clipboard & Undo/Redo shortcuts (when no text field has keyboard focus):
        // - Cmd/Ctrl + Z: Undo
        // - Cmd/Ctrl + Y (or Cmd/Ctrl + Shift + Z): Redo
        // - Cmd/Ctrl + C (or Cmd/Ctrl + Shift + C / egui::Event::Copy): Copy recipe
        // - Cmd/Ctrl + V (or Cmd/Ctrl + Shift + V / egui::Event::Paste): Paste recipe
        let (undo_cmd, redo_cmd, copy_recipe, paste_recipe, paste_selective) = ui.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let has_copy_event = i.events.iter().any(|ev| matches!(ev, egui::Event::Copy));
            let has_paste_event = i
                .events
                .iter()
                .any(|ev| matches!(ev, egui::Event::Paste(_)));
            (
                !wants_keyboard && cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                !wants_keyboard
                    && cmd
                    && (i.key_pressed(egui::Key::Y)
                        || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                !wants_keyboard && ((cmd && i.key_pressed(egui::Key::C)) || has_copy_event),
                !wants_keyboard
                    && !i.modifiers.shift
                    && ((cmd && i.key_pressed(egui::Key::V)) || has_paste_event),
                !wants_keyboard && cmd && i.modifiers.shift && i.key_pressed(egui::Key::V),
            )
        });
        if undo_cmd {
            if self.undo_grading() {
                ui.ctx().request_repaint();
            }
        } else if redo_cmd {
            if self.redo_grading() {
                ui.ctx().request_repaint();
            }
        } else if copy_recipe {
            self.copy_active_recipe();
        } else if paste_selective {
            self.open_selective_paste_dialog(None);
        } else if paste_recipe {
            let ctx = ui.ctx().clone();
            self.paste_recipe_to_selection(&ctx);
        }
    }

    fn handle_file_and_tab_shortcuts(&mut self, ui: &mut egui::Ui) {
        // Top-level file & dialog shortcuts (Cmd/Ctrl + O / Shift+O / E / 1 / 2 / 3 / 4)
        let (
            cmd_open_file,
            cmd_open_folder,
            cmd_export,
            switch_tab_1,
            switch_tab_2,
            switch_tab_3,
            switch_tab_4,
        ) = ui.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let mut tab1 = false;
            let mut tab2 = false;
            let mut tab3 = false;
            let mut tab4 = false;

            if cmd {
                if i.key_pressed(egui::Key::Num1) {
                    tab1 = true;
                }
                if i.key_pressed(egui::Key::Num2) {
                    tab2 = true;
                }
                if i.key_pressed(egui::Key::Num3) {
                    tab3 = true;
                }
                if i.key_pressed(egui::Key::Num4) {
                    tab4 = true;
                }

                // Inspect events to support both physical keys (AZERTY Mac) and logical keys (QWERTY)
                for event in &i.events {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    {
                        if modifiers.command || modifiers.ctrl {
                            if *key == egui::Key::Num1 || *physical_key == Some(egui::Key::Num1) {
                                tab1 = true;
                            }
                            if *key == egui::Key::Num2 || *physical_key == Some(egui::Key::Num2) {
                                tab2 = true;
                            }
                            if *key == egui::Key::Num3 || *physical_key == Some(egui::Key::Num3) {
                                tab3 = true;
                            }
                            if *key == egui::Key::Num4 || *physical_key == Some(egui::Key::Num4) {
                                tab4 = true;
                            }
                        }
                    }
                }
            }

            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::O),
                cmd && i.modifiers.shift && i.key_pressed(egui::Key::O),
                cmd && i.key_pressed(egui::Key::E),
                tab1,
                tab2,
                tab3,
                tab4,
            )
        });

        if cmd_open_file {
            self.open_image_dialog();
        } else if cmd_open_folder {
            self.open_folder_dialog();
        } else if cmd_export {
            self.export
                .open_dialog(crate::controllers::export::ActiveModalDialog::Export);
            self.export.stats.status = None;
        } else if switch_tab_1 {
            self.set_left_panel_tab(LeftPanelTab::Explorer);
            self.layout_config.save();
            ui.ctx().request_repaint();
        } else if switch_tab_2 {
            self.set_left_panel_tab(LeftPanelTab::Presets);
            self.layout_config.save();
            ui.ctx().request_repaint();
        } else if switch_tab_3 {
            self.set_left_panel_tab(LeftPanelTab::Exif);
            self.layout_config.save();
            ui.ctx().request_repaint();
        } else if switch_tab_4 {
            self.set_left_panel_tab(LeftPanelTab::History);
            self.layout_config.save();
            ui.ctx().request_repaint();
        }
    }

    fn handle_selection_and_compare_shortcuts(&mut self, ui: &mut egui::Ui) {
        let wants_kb = ui.ctx().egui_wants_keyboard_input();
        ui.input(|i| {
            if (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(egui::Key::A) {
                for entry in &self.library.directory_entries {
                    if self.matches_active_filter(entry) {
                        self.library.selection.selected_photos.insert(entry.clone());
                    }
                }
                let sel_count = self
                    .library
                    .selection
                    .selected_photos
                    .iter()
                    .filter(|p| self.matches_active_filter(p))
                    .count();
                self.status_message =
                    crate::i18n::batch_selection_count_message(self.lang(), sel_count);
            }
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            if cmd && i.key_pressed(egui::Key::Backslash) {
                self.layout_config.workspace.left_panel_collapsed =
                    !self.layout_config.workspace.left_panel_collapsed;
                self.layout_config.save();
            } else if !cmd && i.key_pressed(egui::Key::Backslash) {
                self.session.is_comparing_original = !self.session.is_comparing_original;
            }
            if !wants_kb && i.key_pressed(egui::Key::Tab) {
                self.layout_config.workspace.left_panel_collapsed =
                    !self.layout_config.workspace.left_panel_collapsed;
                self.layout_config.save();
            }
            if (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(egui::Key::D) {
                let prev = self.library.selection.selected_photos.len();
                self.library.selection.selected_photos.clear();
                self.session.grading.masks.active_brush_mask_idx = None;
                self.session.grading.masks.active_lasso_mask_idx = None;
                self.status_message = crate::i18n::batch_deselection_message(self.lang(), prev);
            }
            if i.key_pressed(egui::Key::Space) {
                // In Darkroom with brush or lasso active, Space is reserved for panning zoomed image
                if self.session.grading.masks.active_brush_mask_idx.is_none()
                    && self.session.grading.masks.active_lasso_mask_idx.is_none()
                {
                    if let Some(photo) = &self.session.loaded_photo {
                        if self.library.selection.selected_photos.contains(&photo.path) {
                            self.library.selection.selected_photos.remove(&photo.path);
                            self.status_message = crate::i18n::batch_toggle_photo_message(
                                self.lang(),
                                false,
                                self.library.selection.selected_photos.len(),
                            );
                        } else {
                            self.library
                                .selection
                                .selected_photos
                                .insert(photo.path.clone());
                            self.status_message = crate::i18n::batch_toggle_photo_message(
                                self.lang(),
                                true,
                                self.library.selection.selected_photos.len(),
                            );
                        }
                    }
                }
            }
        });
    }

    fn handle_viewport_and_rating_shortcuts(&mut self, ui: &mut egui::Ui) {
        // Viewport display shortcuts (ignored while a text field has keyboard focus)
        let (toggle_filmstrip, toggle_hud, toggle_split, toggle_clipping, toggle_shortcuts) = ui
            .input(|i| {
                (
                    i.key_pressed(egui::Key::F9),
                    i.key_pressed(egui::Key::I) && !i.modifiers.any(),
                    i.key_pressed(egui::Key::Y) && !i.modifiers.any(),
                    i.key_pressed(egui::Key::J) && !i.modifiers.any(),
                    i.key_pressed(egui::Key::F1),
                )
            });
        if toggle_filmstrip {
            self.layout_config.workspace.filmstrip_visible =
                !self.layout_config.workspace.filmstrip_visible;
            self.layout_config.save();
        }
        if toggle_hud {
            self.layout_config.workspace.show_canvas_hud =
                !self.layout_config.workspace.show_canvas_hud;
            self.layout_config.save();
        }
        if toggle_split {
            self.viewport.split.active = !self.viewport.split.active;
        }
        if toggle_clipping {
            self.toggle_clipping_overlay();
        }
        if toggle_shortcuts {
            self.export
                .toggle_dialog(crate::controllers::export::ActiveModalDialog::Shortcuts);
        }

        let has_cmd_ctrl_alt =
            ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt);
        if !has_cmd_ctrl_alt {
            for digit in 0..=5 {
                let key = match digit {
                    0 => egui::Key::Num0,
                    1 => egui::Key::Num1,
                    2 => egui::Key::Num2,
                    3 => egui::Key::Num3,
                    4 => egui::Key::Num4,
                    5 => egui::Key::Num5,
                    _ => unreachable!(),
                };
                if ui.input(|i| i.key_pressed(key)) {
                    if self.library.grid.view_mode == AppViewMode::Compare {
                        if let Some(path) = self.compare.active_slot_path().cloned() {
                            self.set_photo_rating_for_path(&path, digit);
                        }
                    } else {
                        self.set_current_photo_rating(digit);
                    }
                }
            }

            // `G` or `Cmd+G`: toggle Lighttable / Federated Library Grid view
            if ui.input(|i| i.key_pressed(egui::Key::G)) {
                let is_cmd = ui.input(|i| i.modifiers.command);
                if is_cmd {
                    self.library.grid.federated_mode = !self.library.grid.federated_mode
                        || self.library.grid.view_mode != AppViewMode::Grid;
                    self.layout_config.workspace.library_grid_federated =
                        self.library.grid.federated_mode;
                    if self.library.grid.federated_mode {
                        self.library.grid.federated_dirty = true;
                    }
                    self.set_view_mode(AppViewMode::Grid);
                } else {
                    let next = match self.library.grid.view_mode {
                        AppViewMode::Grid => AppViewMode::Develop,
                        AppViewMode::Develop | AppViewMode::Compare => AppViewMode::Grid,
                    };
                    self.set_view_mode(next);
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::C)) {
                let next = match self.library.grid.view_mode {
                    AppViewMode::Compare => AppViewMode::Develop,
                    AppViewMode::Develop | AppViewMode::Grid => AppViewMode::Compare,
                };
                self.set_view_mode(next);
            }
            if self.library.grid.view_mode == AppViewMode::Develop
                && ui.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::R))
            {
                let pre_edit = self.session.grading.clone();
                let count = self.session.grading.masks.local_masks.len() + 1;
                let prefix = crate::i18n::Key::MaskRangePrefix
                    .translate(self.layout_config.workspace.language);
                self.session.grading.masks.local_masks.push(
                    crate::state::LocalMaskLayer::new_range(format!("{prefix} {count}")),
                );
                let new_idx = self.session.grading.masks.local_masks.len() - 1;
                self.session.grading.masks.show_local_mask_overlay = Some(new_idx);
                self.session.grading.masks.active_brush_mask_idx = None;
                self.session.grading.masks.active_parametric_picker = Some(new_idx);
                self.session.notify_grading_edited(pre_edit, false);
                ui.ctx().request_repaint();
            }
            if self.library.grid.view_mode == AppViewMode::Compare {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    self.compare.cycle_active_slot(-1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    self.compare.cycle_active_slot(1);
                }
            }
            if self.library.grid.view_mode == AppViewMode::Grid
                && !self.export.show_export_dialog
                && !self.export.show_shortcuts_dialog
                && !self.export.show_about_dialog
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                if self.session.loaded_photo.is_none()
                    && self.layout_config.explorer.last_open_photo.is_none()
                {
                    if let Some(path) = self
                        .library
                        .selection
                        .selected_photos
                        .iter()
                        .next()
                        .cloned()
                    {
                        self.open_raw_file(&path);
                    }
                }
                self.set_view_mode(AppViewMode::Develop);
            }
            if ui.input(|i| i.key_pressed(egui::Key::F) || i.key_pressed(egui::Key::P)) {
                if self.library.grid.view_mode == AppViewMode::Compare {
                    if let Some(path) = self.compare.active_slot_path().cloned() {
                        self.set_photo_pick_for_path(&path, rraw_core::PickStatus::Pick);
                    }
                } else {
                    self.set_current_photo_pick(rraw_core::PickStatus::Pick);
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::X)) {
                if self.library.grid.view_mode == AppViewMode::Compare {
                    if let Some(path) = self.compare.active_slot_path().cloned() {
                        self.set_photo_pick_for_path(&path, rraw_core::PickStatus::Reject);
                    }
                } else {
                    self.set_current_photo_pick(rraw_core::PickStatus::Reject);
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::U)) {
                if self.library.grid.view_mode == AppViewMode::Compare {
                    if let Some(path) = self.compare.active_slot_path().cloned() {
                        self.set_photo_pick_for_path(&path, rraw_core::PickStatus::Unflagged);
                    }
                } else {
                    self.set_current_photo_pick(rraw_core::PickStatus::Unflagged);
                }
            }

            let color_keys = [
                (egui::Key::Num6, rraw_core::ColorLabel::Red),
                (egui::Key::Num7, rraw_core::ColorLabel::Yellow),
                (egui::Key::Num8, rraw_core::ColorLabel::Green),
                (egui::Key::Num9, rraw_core::ColorLabel::Blue),
            ];
            for (key, target) in color_keys {
                if ui.input(|i| i.key_pressed(key)) {
                    let current = self
                        .session
                        .loaded_photo
                        .as_ref()
                        .and_then(|p| self.library.photo_labels.get(&p.path).copied())
                        .unwrap_or_default();
                    let next = if current == target {
                        rraw_core::ColorLabel::None
                    } else {
                        target
                    };
                    self.set_current_photo_label(next);
                }
            }
        }
    }
}
