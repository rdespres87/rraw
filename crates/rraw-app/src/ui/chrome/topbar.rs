#![forbid(unsafe_code)]

//! Top application control bar: file dialogs, history/undo, zoom, and soft-proofing controls.

use egui::Color32;

use crate::app::RrawApp;
use crate::i18n::Key;
use crate::state::*;

impl RrawApp {
    pub(super) fn open_image_dialog(&mut self) {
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

    pub(super) fn open_folder_dialog(&mut self) {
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

        let can_merge = self.library.selection.selected_photos.len() >= 2;
        if ui
            .add_enabled(can_merge, egui::Button::new(self.t(Key::TopBarMergeHdr)))
            .on_hover_text(self.t(Key::TopBarMergeHdrTooltip))
            .clicked()
        {
            self.spawn_background_merge(false, ui.ctx());
        }
        if ui
            .add_enabled(can_merge, egui::Button::new(self.t(Key::TopBarMergePano)))
            .on_hover_text(self.t(Key::TopBarMergePanoTooltip))
            .clicked()
        {
            self.spawn_background_merge(true, ui.ctx());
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
}
