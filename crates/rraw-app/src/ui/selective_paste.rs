#![forbid(unsafe_code)]

//! Modal dialog for selective recipe paste (`Cmd+Shift+V`).

use crate::app::RrawApp;
use crate::i18n::tc;
use crate::state::SelectivePasteMask;

impl RrawApp {
    /// Renders the modal dialog allowing the user to pick which grading groups to paste.
    pub fn render_selective_paste_dialog(&mut self, ctx: &egui::Context) {
        if !self.library.selection.show_selective_paste_dialog {
            return;
        }

        let lang = self.lang();
        let mut is_open = true;

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            is_open = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Enter))
            && self.library.selection.selective_paste_mask.any_selected()
            && self.library.selection.recipe_clipboard.is_some()
        {
            self.apply_selective_paste(ctx);
            is_open = false;
        }

        egui::Window::new(tc(lang, "SelectivePaste.Title"))
            .id(egui::Id::NULL.with("selective_paste_modal"))
            .open(&mut is_open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                if let Some(clip) = &self.library.selection.recipe_clipboard {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(clip.summary(lang)).monospace().weak());
                }
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tc(lang, "SelectivePaste.Subtitle")).weak());
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    if ui
                        .small_button(tc(lang, "SelectivePaste.SelectAll"))
                        .clicked()
                    {
                        self.library.selection.selective_paste_mask = SelectivePasteMask::all();
                    }
                    if ui
                        .small_button(tc(lang, "SelectivePaste.SelectColorTone"))
                        .clicked()
                    {
                        self.library.selection.selective_paste_mask = SelectivePasteMask::default();
                    }
                    if ui
                        .small_button(tc(lang, "SelectivePaste.SelectNone"))
                        .clicked()
                    {
                        self.library.selection.selective_paste_mask = SelectivePasteMask::none();
                    }
                });
                ui.add_space(8.0);

                egui::Grid::new("selective_paste_grid")
                    .num_columns(2)
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        let m = &mut self.library.selection.selective_paste_mask;
                        ui.checkbox(
                            &mut m.tone_and_preset,
                            tc(lang, "SelectivePaste.ToneAndPreset"),
                        );
                        ui.checkbox(&mut m.color_and_lut, tc(lang, "SelectivePaste.ColorAndLut"));
                        ui.end_row();
                        ui.checkbox(&mut m.tone_curves, tc(lang, "SelectivePaste.ToneCurves"));
                        ui.checkbox(&mut m.effects, tc(lang, "SelectivePaste.Effects"));
                        ui.end_row();
                        ui.checkbox(
                            &mut m.denoise_sharpen,
                            tc(lang, "SelectivePaste.DenoiseSharpen"),
                        );
                        ui.checkbox(&mut m.optics, tc(lang, "SelectivePaste.Optics"));
                        ui.end_row();
                        ui.checkbox(&mut m.geometry, tc(lang, "SelectivePaste.Geometry"));
                        ui.checkbox(&mut m.masks, tc(lang, "SelectivePaste.Masks"));
                        ui.end_row();
                    });
                ui.add_space(12.0);
                ui.separator();

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tc(lang, "SelectivePaste.Cancel")).clicked() {
                        self.library.selection.show_selective_paste_dialog = false;
                        self.library.selection.selective_paste_target = None;
                    }
                    let enabled = self.library.selection.selective_paste_mask.any_selected()
                        && self.library.selection.recipe_clipboard.is_some();
                    if ui
                        .add_enabled(enabled, egui::Button::new(tc(lang, "SelectivePaste.Apply")))
                        .clicked()
                    {
                        self.apply_selective_paste(ctx);
                    }
                });
            });

        if !is_open {
            self.library.selection.show_selective_paste_dialog = false;
            self.library.selection.selective_paste_target = None;
        }
    }

    fn apply_selective_paste(&mut self, ctx: &egui::Context) {
        let mask = self.library.selection.selective_paste_mask;
        let target = self.library.selection.selective_paste_target.take();
        self.library.selection.show_selective_paste_dialog = false;
        if let Some(path) = target {
            self.paste_selective_to_path(&path, mask, ctx);
        } else {
            self.paste_selective_to_selection(mask, ctx);
        }
    }
}
