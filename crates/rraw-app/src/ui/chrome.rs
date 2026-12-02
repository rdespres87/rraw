#![forbid(unsafe_code)]

//! Application chrome UI components: top control bar, bottom status bar, and global keyboard shortcuts.

use egui::Color32;

use crate::app::RrawApp;
use crate::i18n::{I18nEngine, Key};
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
        // Top-level file & dialog shortcuts (Cmd/Ctrl + O / Shift+O / E / 1 / 2 / 3)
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
                self.status_message = crate::i18n::batch_deselection_message(self.lang(), prev);
            }
            if i.key_pressed(egui::Key::Space) {
                // In Darkroom with brush active, Space is reserved for panning zoomed image
                if self.session.grading.masks.active_brush_mask_idx.is_none() {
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

            if ui.input(|i| i.key_pressed(egui::Key::G)) {
                let next = match self.library.grid.view_mode {
                    AppViewMode::Grid => AppViewMode::Develop,
                    AppViewMode::Develop | AppViewMode::Compare => AppViewMode::Grid,
                };
                self.set_view_mode(next);
            }
            if ui.input(|i| i.key_pressed(egui::Key::C)) {
                let next = match self.library.grid.view_mode {
                    AppViewMode::Compare => AppViewMode::Develop,
                    AppViewMode::Develop | AppViewMode::Grid => AppViewMode::Compare,
                };
                self.set_view_mode(next);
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

    fn open_image_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Supported Images",
                crate::preview::SUPPORTED_IMAGE_EXTENSIONS,
            )
            .pick_file()
        {
            self.open_raw_file(&path);
        }
    }

    fn open_folder_dialog(&mut self) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.open_directory(&folder);
            self.open_first_filtered_or_clear();
        }
    }

    /// Renders the top control and navigation bar.
    pub fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let headroom = self.current_headroom();
        egui::Panel::top("top_bar")
            .frame(
                egui::Frame::side_top_panel(ui.style()).fill(egui::Color32::from_rgb(22, 24, 28)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let is_develop = self.library.grid.view_mode == AppViewMode::Develop;
                    self.render_top_bar_file_and_history_controls(ui, headroom);
                    ui.add_enabled_ui(is_develop, |ui| {
                        self.render_top_bar_zoom_controls(ui);
                        self.render_top_bar_soft_proof_controls(ui);
                    });
                });
            });
    }

    fn render_top_bar_file_and_history_controls(&mut self, ui: &mut egui::Ui, headroom: f32) {
        if ui.button(self.t(Key::TopBarOpenImage)).clicked() {
            self.open_image_dialog();
        }

        if ui.button(self.t(Key::TopBarOpenFolder)).clicked() {
            self.open_folder_dialog();
        }

        if ui.button(self.t(Key::TopBarExport)).clicked() {
            self.export
                .open_dialog(crate::controllers::export::ActiveModalDialog::Export);
            self.export.stats.status = None;
        }

        if ui
            .button(self.t(Key::TopBarTimelapse))
            .on_hover_text(self.t(Key::TopBarTimelapseTooltip))
            .clicked()
        {
            self.export
                .set_target_mode(ExportTargetMode::TimelapseSequence);
            self.export.config.subfolder = "Timelapse".to_string();
            self.export
                .open_dialog(crate::controllers::export::ActiveModalDialog::Export);
            self.export.stats.status = None;
        }

        ui.separator();
        self.render_view_mode_switch(ui);
        ui.separator();

        let is_develop = self.library.grid.view_mode == AppViewMode::Develop;
        let can_undo = is_develop && self.session.can_undo();
        let can_redo = is_develop && self.session.can_redo();
        let undo_tip = crate::i18n::tc(self.lang(), "TopBar.UndoTooltip");
        let redo_tip = crate::i18n::tc(self.lang(), "TopBar.RedoTooltip");
        if ui
            .add_enabled(can_undo, egui::Button::new("↶"))
            .on_hover_text(undo_tip)
            .clicked()
            && self.undo_grading()
        {
            ui.ctx().request_repaint();
        }
        if ui
            .add_enabled(can_redo, egui::Button::new("↷"))
            .on_hover_text(redo_tip)
            .clicked()
            && self.redo_grading()
        {
            ui.ctx().request_repaint();
        }

        ui.separator();

        // Live EDR Headroom Badge (compact; details on hover)
        let (headroom_text, headroom_col, headroom_tip) = if headroom > 1.05 {
            (
                format!("{} {headroom:.1}x", self.t(Key::TopBarEdrHeadroom)),
                egui::Color32::from_rgb(255, 200, 50),
                self.t(Key::TopBarEdrTooltip),
            )
        } else {
            (
                format!("{} {headroom:.1}x", self.t(Key::TopBarSdrHeadroom)),
                egui::Color32::LIGHT_GRAY,
                self.t(Key::TopBarSdrTooltip),
            )
        };
        ui.label(egui::RichText::new(headroom_text).color(headroom_col))
            .on_hover_text(headroom_tip);

        ui.separator();
        self.render_view_toggles(ui);

        ui.separator();
    }

    fn render_top_bar_zoom_controls(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(self.t(Key::TopBarZoom)).size(12.0));
        if ui
            .selectable_label(
                self.viewport.camera.zoom_level <= 0.0,
                self.t(Key::TopBarZoomFit),
            )
            .clicked()
        {
            self.viewport.camera.zoom_level = 0.0;
            self.viewport.camera.pan_offset = egui::Vec2::ZERO;
        }
        if ui
            .selectable_label(
                (self.viewport.camera.zoom_level - 1.0).abs() < 0.01,
                self.t(Key::TopBarZoom11),
            )
            .clicked()
        {
            self.viewport.camera.zoom_level = 1.0;
            self.viewport.camera.pan_offset = egui::Vec2::ZERO;
        }
        let fit_s = self.viewport.camera.last_fit_scale.max(0.001);
        if ui.small_button("➖").clicked() {
            let cur_s = if self.viewport.camera.zoom_level <= 0.0 {
                fit_s
            } else {
                self.viewport.camera.zoom_level
            };
            let new_s = (cur_s / 1.25).max(fit_s);
            if (new_s - fit_s).abs() / fit_s < 0.015 || new_s <= fit_s {
                self.viewport.camera.zoom_level = 0.0;
                self.viewport.camera.pan_offset = egui::Vec2::ZERO;
            } else {
                self.viewport.camera.zoom_level = new_s;
            }
        }
        let zoom_pct_str = if self.viewport.camera.zoom_level <= 0.0 {
            self.t(Key::TopBarZoomFitted).to_string()
        } else {
            format!(
                "{}%",
                ((self.viewport.camera.zoom_level / fit_s) * 100.0).round() as u32
            )
        };
        ui.label(egui::RichText::new(zoom_pct_str).monospace().strong());
        if ui.small_button("➕").clicked() {
            let cur_s = if self.viewport.camera.zoom_level <= 0.0 {
                fit_s
            } else {
                self.viewport.camera.zoom_level
            };
            let new_s = (cur_s * 1.25).min(fit_s * 20.0);
            self.viewport.camera.zoom_level = new_s;
        }
        if ui
            .button(self.t(Key::TopBarCenter))
            .on_hover_text(self.t(Key::TopBarCenterTooltip))
            .clicked()
        {
            self.viewport.camera.pan_offset = egui::Vec2::ZERO;
        }

        ui.separator();
    }

    fn render_top_bar_soft_proof_controls(&mut self, ui: &mut egui::Ui) {
        let sp_active = self.session.grading.soft_proof.enabled;
        let sp_btn_label = if sp_active {
            egui::RichText::new(self.t(Key::TopBarSoftProofActive))
                .strong()
                .color(Color32::from_rgb(120, 230, 165))
        } else {
            egui::RichText::new(self.t(Key::TopBarSoftProofInactive))
        };
        if ui
            .selectable_label(sp_active, sp_btn_label)
            .on_hover_text(self.t(Key::TopBarSoftProofTooltip))
            .clicked()
        {
            self.record_undo_snapshot();
            self.session.grading.soft_proof.enabled = !self.session.grading.soft_proof.enabled;
            if !self.session.grading.soft_proof.enabled {
                self.session.grading.soft_proof.show_gamut_warning = false;
            }
            self.session.needs_preview_update = true;
            self.save_current_photo_sidecar();
            ui.ctx().request_repaint();
        }

        if sp_active {
            let cur_lang = self.lang();
            let prev_sp = self.session.grading.soft_proof;
            egui::ComboBox::from_id_salt("top_bar_soft_proof_profile")
                .selected_text(crate::i18n::soft_proof_profile_short_label_lang(
                    self.session.grading.soft_proof.profile,
                    cur_lang,
                ))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for prof in rraw_color::SoftProofProfile::ALL {
                        if ui
                            .selectable_value(
                                &mut self.session.grading.soft_proof.profile,
                                prof,
                                crate::i18n::soft_proof_profile_label_lang(prof, cur_lang),
                            )
                            .changed()
                        {
                            self.session.grading.soft_proof.simulate_paper_and_ink =
                                prof.is_print_medium();
                        }
                    }
                });

            egui::ComboBox::from_id_salt("top_bar_soft_proof_intent")
                .selected_text(crate::i18n::soft_proof_intent_short_label_lang(
                    self.session.grading.soft_proof.intent,
                    cur_lang,
                ))
                .width(90.0)
                .show_ui(ui, |ui| {
                    for intent in rraw_color::SoftProofRenderingIntent::ALL {
                        ui.selectable_value(
                            &mut self.session.grading.soft_proof.intent,
                            intent,
                            crate::i18n::soft_proof_intent_label_lang(intent, cur_lang),
                        );
                    }
                });

            let paper_ink_label = self.t(Key::TopBarPaperInk);
            let paper_ink_tip = self.t(Key::TopBarPaperInkTooltip);
            ui.checkbox(
                &mut self.session.grading.soft_proof.simulate_paper_and_ink,
                paper_ink_label,
            )
            .on_hover_text(paper_ink_tip);

            let oog_active = self.session.grading.soft_proof.show_gamut_warning;
            let oog_count = self.viewport.histogram.out_of_gamut_count;
            let oog_btn_label = if oog_active {
                if oog_count > 0 {
                    egui::RichText::new(crate::i18n::soft_proof_out_of_gamut_badge(
                        cur_lang, oog_count,
                    ))
                    .strong()
                    .color(Color32::from_rgb(255, 110, 230))
                } else {
                    egui::RichText::new(self.t(Key::TopBarGamutOk))
                        .strong()
                        .color(Color32::from_rgb(120, 230, 165))
                }
            } else {
                egui::RichText::new(self.t(Key::TopBarGamutAlert))
            };
            if ui
                .selectable_label(oog_active, oog_btn_label)
                .on_hover_text(self.t(Key::TopBarGamutTooltip))
                .clicked()
            {
                self.session.grading.soft_proof.show_gamut_warning =
                    !self.session.grading.soft_proof.show_gamut_warning;
            }

            if self.session.grading.soft_proof != prev_sp {
                let mut pre_edit = self.session.grading.clone();
                pre_edit.soft_proof = prev_sp;
                self.session.push_pre_edit_snapshot(pre_edit);
                self.session.needs_preview_update = true;
                self.save_current_photo_sidecar();
                ui.ctx().request_repaint();
            }
        }
    }

    /// Renders the bottom application status bar.
    pub fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status_bar")
            .frame(
                egui::Frame::side_top_panel(ui.style()).fill(egui::Color32::from_rgb(18, 19, 22)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.export.stats.is_exporting {
                        ui.spinner();
                        ui.label(egui::RichText::new(&self.export.stats.progress_label).strong());
                        ui.add(
                            egui::ProgressBar::new(self.export.stats.progress)
                                .desired_width(120.0)
                                .animate(true),
                        );
                        if ui
                            .small_button(crate::i18n::tc(self.lang(), "Export.CancelButton"))
                            .clicked()
                        {
                            self.cancel_active_export();
                        }
                        ui.label(egui::RichText::new("·").weak());
                    } else if self.workers.is_decoding {
                        ui.spinner();
                    }
                    ui.label(&self.status_message);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .link(egui::RichText::new(rraw_core::build_info::VERSION_TAG).weak())
                            .on_hover_text(rraw_core::build_info::BuildInfo::about_text())
                            .clicked()
                        {
                            self.export
                                .open_dialog(crate::controllers::export::ActiveModalDialog::About);
                        }
                        ui.label(egui::RichText::new("·").weak());
                        let (backend_label, backend_color) = match self.active_preview_backend {
                            crate::preview::PreviewBackendKind::GpuWgpu => {
                                ("⚡ GPU", Color32::from_rgb(120, 230, 165))
                            }
                            crate::preview::PreviewBackendKind::CpuRayon => {
                                ("⚙ CPU", Color32::from_rgb(165, 170, 180))
                            }
                        };
                        let adapter_hint = self
                            .gpu_engine
                            .adapter_name()
                            .unwrap_or("CPU Rayon fallback");
                        let backend_tooltip = if self.layout_config.workspace.gpu_preview_enabled {
                            if let Some(reason) = self.gpu_engine.last_fallback_reason() {
                                format!(
                                    "Preview backend: {backend_label} (fallback: {reason}) — click to force CPU"
                                )
                            } else {
                                format!(
                                    "Preview backend: {backend_label} ({adapter_hint}) — click to force CPU"
                                )
                            }
                        } else {
                            "Preview backend: CPU forced — click to enable WGPU acceleration"
                                .to_string()
                        };
                        if ui
                            .selectable_label(
                                self.layout_config.workspace.gpu_preview_enabled,
                                egui::RichText::new(backend_label)
                                    .small()
                                    .strong()
                                    .color(backend_color),
                            )
                            .on_hover_text(backend_tooltip)
                            .clicked()
                        {
                            self.layout_config.workspace.gpu_preview_enabled =
                                !self.layout_config.workspace.gpu_preview_enabled;
                            self.layout_config.save();
                            self.session.needs_preview_update = true;
                            ui.ctx().request_repaint();
                        }
                        ui.label(egui::RichText::new("·").weak());
                        ui.label(self.t(Key::StatusSurfaceInfo));
                        ui.label(egui::RichText::new("·").weak());

                        // Dynamic language selector from all registered catalogs
                        let cur_lang = self.layout_config.workspace.language;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                            let available = I18nEngine::global().available_languages();
                            for (i, &lang) in available.iter().enumerate() {
                                if i > 0 {
                                    ui.label(egui::RichText::new("|").weak());
                                }
                                if ui
                                    .selectable_label(cur_lang == lang, lang.code())
                                    .on_hover_text(lang.name())
                                    .clicked()
                                    && cur_lang != lang
                                {
                                    self.layout_config.workspace.language = lang;
                                    self.layout_config.save();
                                }
                            }
                        });
                    });
                });
            });
    }

    pub(crate) fn sync_compare_layout_config(&mut self) {
        self.layout_config.workspace.compare_layout = self.compare.layout;
        self.layout_config.workspace.compare_slots = self.compare.slots.clone();
        self.layout_config.save();
    }

    pub(crate) fn set_view_mode(&mut self, mode: AppViewMode) {
        if mode == AppViewMode::Compare {
            let filtered_entries: Vec<std::path::PathBuf> = self
                .library
                .directory_entries
                .iter()
                .filter(|p| self.matches_active_filter(p))
                .cloned()
                .collect();
            let selected: Vec<std::path::PathBuf> = self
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
            let slots_stale = self
                .compare
                .slots
                .iter()
                .flatten()
                .any(|p| !filtered_entries.contains(p));
            if self.compare.slots.iter().all(Option::is_none) || slots_stale || selected.len() >= 2
            {
                self.compare
                    .populate_slots(&selected, &filtered_entries, active);
            }
            self.layout_config.workspace.compare_layout = self.compare.layout;
            self.layout_config.workspace.compare_slots = self.compare.slots.clone();
        }
        self.library.grid.view_mode = mode;
        self.layout_config.workspace.view_mode = mode;
        self.layout_config.save();
    }

    pub(crate) fn render_view_mode_switch(&mut self, ui: &mut egui::Ui) -> egui::Rect {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            let lang = self.lang();
            let view_mode = self.library.grid.view_mode;
            let is_develop = view_mode == AppViewMode::Develop;

            let mode_label = |text: &str, active: bool| {
                let color = if active {
                    egui::Color32::from_rgb(235, 238, 245)
                } else {
                    egui::Color32::from_rgb(130, 136, 148)
                };
                let mut rt = egui::RichText::new(text).color(color);
                if active {
                    rt = rt.strong();
                }
                egui::Label::new(rt).sense(egui::Sense::click())
            };

            if ui
                .add(mode_label(
                    crate::i18n::tc(lang, "View.Grid"),
                    view_mode == AppViewMode::Grid,
                ))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::tc(lang, "View.GridTooltip"))
                .clicked()
            {
                self.set_view_mode(AppViewMode::Grid);
            }

            let (rect, switch_resp) =
                ui.allocate_exact_size(egui::vec2(34.0, 18.0), egui::Sense::click());
            let switch_resp = switch_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::tc(
                    lang,
                    if is_develop {
                        "View.GridTooltip"
                    } else {
                        "View.DevelopTooltip"
                    },
                ));

            if switch_resp.clicked() {
                self.set_view_mode(if is_develop {
                    AppViewMode::Grid
                } else {
                    AppViewMode::Develop
                });
            }

            let rounding = rect.height() * 0.5;
            let track_color = match (is_develop, switch_resp.hovered()) {
                (true, true) => egui::Color32::from_rgb(65, 140, 235),
                (true, false) => egui::Color32::from_rgb(45, 125, 220),
                (false, true) => egui::Color32::from_rgb(72, 78, 92),
                (false, false) => egui::Color32::from_rgb(56, 62, 74),
            };
            ui.painter().rect_filled(rect, rounding, track_color);
            ui.painter().rect_stroke(
                rect,
                rounding,
                egui::Stroke::new(1.0, egui::Color32::from_rgb(95, 102, 116)),
                egui::StrokeKind::Inside,
            );

            let t = ui.ctx().animate_bool_responsive(switch_resp.id, is_develop);
            let knob_radius = (rect.height() - 4.0) * 0.5;
            let left_x = rect.min.x + knob_radius + 2.0;
            let right_x = rect.max.x - knob_radius - 2.0;
            let knob_x = egui::lerp(left_x..=right_x, t);
            ui.painter().circle_filled(
                egui::pos2(knob_x, rect.center().y),
                knob_radius,
                egui::Color32::WHITE,
            );

            if ui
                .add(mode_label(
                    crate::i18n::tc(lang, "View.Develop"),
                    is_develop,
                ))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::tc(lang, "View.DevelopTooltip"))
                .clicked()
            {
                self.set_view_mode(AppViewMode::Develop);
            }

            ui.separator();
            let is_compare = view_mode == AppViewMode::Compare;
            let compare_btn = egui::Button::new(
                egui::RichText::new(crate::i18n::tc(lang, "View.Compare"))
                    .size(12.0)
                    .color(if is_compare {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_rgb(175, 182, 195)
                    }),
            )
            .fill(if is_compare {
                egui::Color32::from_rgb(45, 125, 220)
            } else {
                egui::Color32::from_rgb(42, 46, 54)
            })
            .corner_radius(4.0);
            if ui
                .add(compare_btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::tc(lang, "View.CompareTooltip"))
                .clicked()
            {
                self.set_view_mode(if is_compare {
                    AppViewMode::Develop
                } else {
                    AppViewMode::Compare
                });
            }

            rect
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_mode_switch_toggles_grid_and_develop_on_click() {
        let mut app = RrawApp::new_headless();
        app.set_view_mode(AppViewMode::Grid);

        let ctx = egui::Context::default();
        let run_frame = |app: &mut RrawApp, events: Vec<egui::Event>| -> egui::Rect {
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    rect = app.render_view_mode_switch(ui);
                },
            );
            out.textures_delta.clear();
            rect
        };

        let switch_rect = run_frame(&mut app, vec![]);
        let center = switch_rect.center();

        let click_at = |app: &mut RrawApp, pos: egui::Pos2| {
            run_frame(
                app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            run_frame(
                app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        };

        click_at(&mut app, center);
        assert_eq!(app.library.grid.view_mode, AppViewMode::Develop);
        assert_eq!(app.layout_config.workspace.view_mode, AppViewMode::Develop);

        click_at(&mut app, center);
        assert_eq!(app.library.grid.view_mode, AppViewMode::Grid);
        assert_eq!(app.layout_config.workspace.view_mode, AppViewMode::Grid);
    }

    #[test]
    fn compare_mode_targets_active_slot_and_preserves_panel_widths() {
        let mut app = RrawApp::new_headless();
        let left_w = app.layout_config.workspace.left_panel_width;
        let left_collapsed = app.layout_config.workspace.left_panel_collapsed;

        let p0 = std::path::PathBuf::from("/tmp/compare_a.dng");
        let p1 = std::path::PathBuf::from("/tmp/compare_b.dng");
        app.library.directory_entries = vec![p0.clone(), p1.clone()];
        app.compare.slots[0] = Some(p0.clone());
        app.compare.slots[1] = Some(p1.clone());
        app.compare.set_active_slot(1);
        app.set_view_mode(AppViewMode::Compare);

        let initial_cam_zoom = app.viewport.camera.zoom_level;
        let initial_cam_pan = app.viewport.camera.pan_offset;
        app.compare.apply_zoom(2.0);
        app.compare.apply_pan(egui::vec2(12.0, -8.0));
        assert!((app.viewport.camera.zoom_level - initial_cam_zoom).abs() < f32::EPSILON);
        assert_eq!(app.viewport.camera.pan_offset, initial_cam_pan);

        let ctx = egui::Context::default();
        let key_press = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events: vec![key_press(egui::Key::Num4), key_press(egui::Key::P)],
                ..Default::default()
            },
            |ui| {
                app.handle_global_keyboard_shortcuts(ui);
                app.render_compare_viewport(ui);
            },
        );
        out.textures_delta.clear();

        assert_eq!(app.library.photo_ratings.get(&p1).copied(), Some(4));
        assert_eq!(
            app.library.photo_picks.get(&p1).copied(),
            Some(rraw_core::PickStatus::Pick)
        );
        assert_eq!(app.library.photo_ratings.get(&p0), None);
        assert_eq!(app.layout_config.workspace.left_panel_width, left_w);
        assert_eq!(
            app.layout_config.workspace.left_panel_collapsed,
            left_collapsed
        );
    }
}
