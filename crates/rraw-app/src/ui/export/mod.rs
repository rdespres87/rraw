#![forbid(unsafe_code)]

//! Image export dialog, batch processor, and RAW Timelapse & Temporal Deflicker sequence exporter.

mod destination_settings;
mod format_settings;
mod timelapse;

use crate::app::RrawApp;
use crate::i18n::Key;
use crate::state::{ExportBitDepth, ExportFormatChoice, ExportScaleMode};

/// Configuration parameters for single image encoding and disk serialization.
#[derive(Debug, Clone)]
pub struct ExportWriteConfig {
    pub format: ExportFormatChoice,
    pub jpeg_quality: u8,
    pub bit_depth: ExportBitDepth,
    pub scale_mode: ExportScaleMode,
    pub hdr_gain_map: bool,
    pub watermark: Option<rraw_export::WatermarkSpec>,
    pub auto_ane_denoise_above_iso: bool,
    pub auto_ane_iso_threshold: u32,
    pub preset_group: Option<String>,
}

impl ExportWriteConfig {
    /// Enables ANE neural denoising for exported photos at or above `auto_ane_iso_threshold`.
    pub fn apply_export_ane_threshold(
        &self,
        grading: &mut crate::state::DarkroomGradingState,
        iso: u32,
    ) {
        if self.auto_ane_denoise_above_iso
            && iso >= self.auto_ane_iso_threshold
            && !grading.denoise_sharpen.ane_neural_denoise
        {
            grading.denoise_sharpen.ane_neural_denoise = true;
            if grading.denoise_sharpen.ane_denoise_strength <= 1e-4 {
                grading.denoise_sharpen.ane_denoise_strength =
                    crate::denoise::default_ane_strength();
            }
        }
    }
}

impl RrawApp {
    /// Renders the export configuration dialog window.
    pub fn render_export_dialog(&mut self, ctx: &egui::Context) {
        if !self.export.show_export_dialog {
            return;
        }

        let lang = self.lang();
        let t = |key: Key| key.translate(lang);
        let mut is_open = self.export.show_export_dialog;
        let mut trigger_export =
            ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !ctx.egui_wants_keyboard_input();
        let mut close_dialog = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        egui::Window::new(t(Key::ExportWindowTitle))
            .id(egui::Id::NULL.with("export_timelapse_modal_window"))
            .open(&mut is_open)
            .movable(true)
            .collapsible(true)
            .resizable(false)
            .default_width(470.0)
            .default_pos(egui::pos2(780.0, 52.0))
            .show(ctx, |ui| {
                self.render_export_target_section(ui, lang);
                self.render_export_format_section(ui, lang);
                self.render_export_destination_section(ui, lang);
                let footer = self.render_export_footer(ui, lang);
                close_dialog |= footer.close_dialog;
                trigger_export |= footer.trigger_export;
            });

        if close_dialog {
            is_open = false;
        }
        self.export.set_dialog_open(
            crate::controllers::export::ActiveModalDialog::Export,
            is_open,
        );

        if trigger_export {
            self.export.stats.is_exporting = true;
            self.export.stats.progress = 0.05;
            self.export.stats.progress_label =
                crate::i18n::tc(lang, "Export.PreparingStatus").to_owned();
            self.export.stats.status = None;
            // Close the export modal immediately while progress is tracked in the status bar
            self.export
                .close_dialog(crate::controllers::export::ActiveModalDialog::Export);

            if let Err(err) = self.spawn_background_export() {
                self.export.stats.is_exporting = false;
                self.export.stats.status =
                    Some((format!("{}{err}", t(Key::ExportFailedPrefix)), false));
                self.status_message = format!("{}{err}", t(Key::ExportFailedPrefix));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_config(auto: bool, threshold: u32) -> ExportWriteConfig {
        ExportWriteConfig {
            format: ExportFormatChoice::Jpeg,
            jpeg_quality: 95,
            bit_depth: ExportBitDepth::Bits8,
            scale_mode: ExportScaleMode::Original,
            hdr_gain_map: false,
            watermark: None,
            auto_ane_denoise_above_iso: auto,
            auto_ane_iso_threshold: threshold,
            preset_group: None,
        }
    }

    fn make_grading(ane: bool, strength: f32) -> crate::state::DarkroomGradingState {
        crate::state::DarkroomGradingState {
            denoise_sharpen: crate::grading::DenoiseSharpenParams {
                ane_neural_denoise: ane,
                ane_denoise_strength: strength,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn auto_ane_threshold_enables_ane_at_or_above_iso() {
        let cfg = make_config(true, 3200);

        let mut g = make_grading(false, 0.0);
        cfg.apply_export_ane_threshold(&mut g, 1600);
        assert!(!g.denoise_sharpen.ane_neural_denoise);
        assert!(g.denoise_sharpen.ane_denoise_strength <= 1e-4);

        let mut g = make_grading(false, 0.0);
        cfg.apply_export_ane_threshold(&mut g, 3200);
        assert!(g.denoise_sharpen.ane_neural_denoise);
        assert!(
            (g.denoise_sharpen.ane_denoise_strength - crate::denoise::default_ane_strength()).abs()
                < 1e-6
        );

        let mut g = make_grading(false, 0.0);
        cfg.apply_export_ane_threshold(&mut g, 6400);
        assert!(g.denoise_sharpen.ane_neural_denoise);
        assert!(
            (g.denoise_sharpen.ane_denoise_strength - crate::denoise::default_ane_strength()).abs()
                < 1e-6
        );
    }

    #[test]
    fn auto_ane_threshold_noop_when_disabled() {
        let cfg = make_config(false, 100);

        let mut g = make_grading(false, 0.0);
        cfg.apply_export_ane_threshold(&mut g, 12800);
        assert!(!g.denoise_sharpen.ane_neural_denoise);
        assert!(g.denoise_sharpen.ane_denoise_strength <= 1e-4);
    }
}
