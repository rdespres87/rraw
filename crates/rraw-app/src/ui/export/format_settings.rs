#![forbid(unsafe_code)]

//! Export format, quality, bit-depth, and HDR Gain Map settings UI.

use egui::Color32;

use crate::app::RrawApp;
use crate::i18n::{Key, Language};
use crate::state::{ExportBitDepth, ExportFormatChoice};

impl RrawApp {
    /// Renders the output format selector, codec quality/bit-depth controls, and HDR Gain Map toggle.
    pub(super) fn render_export_format_section(&mut self, ui: &mut egui::Ui, lang: Language) {
        let t = |key: Key| key.translate(lang);

        ui.separator();
        ui.heading(t(Key::ExportFormatHeading));
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::i18n::tc(lang, "Export.PresetLabel"));
            for preset in rraw_export::ExportPreset::builtin_presets() {
                if ui.button(preset.name.to_uppercase()).clicked() {
                    self.export.config.apply_preset(&preset);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::i18n::tc(lang, "Export.MultiTargetLabel"));
            for group in rraw_export::ExportPresetGroup::builtin_groups() {
                let selected = self
                    .export
                    .config
                    .active_preset_group
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&group.name));
                let label = group.name.replace('_', " + ").to_uppercase();
                if ui.selectable_label(selected, label).clicked() {
                    self.export.config.active_preset_group = if selected {
                        None
                    } else {
                        Some(group.name.clone())
                    };
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.export.config.format,
                ExportFormatChoice::Jpeg,
                "JPEG",
            );
            ui.selectable_value(
                &mut self.export.config.format,
                ExportFormatChoice::Png,
                "PNG",
            );
            ui.selectable_value(
                &mut self.export.config.format,
                ExportFormatChoice::Tiff,
                "TIFF",
            );
            ui.selectable_value(
                &mut self.export.config.format,
                ExportFormatChoice::Avif,
                "AVIF",
            );
            ui.selectable_value(
                &mut self.export.config.format,
                ExportFormatChoice::Jxl,
                "JXL",
            );
        });

        ui.add_space(4.0);
        match self.export.config.format {
            ExportFormatChoice::Jpeg | ExportFormatChoice::Avif => {
                self.render_lossy_quality_slider(ui, lang);
            }
            ExportFormatChoice::Png | ExportFormatChoice::Jxl => {
                ui.horizontal(|ui| {
                    ui.label(t(Key::ExportBitDepth));
                    ui.radio_value(
                        &mut self.export.config.bit_depth,
                        ExportBitDepth::Bits8,
                        t(Key::ExportBitDepth8Standard),
                    );
                    ui.radio_value(
                        &mut self.export.config.bit_depth,
                        ExportBitDepth::Bits16,
                        t(Key::ExportBitDepth16Lossless),
                    );
                });
            }
            ExportFormatChoice::Tiff => {
                ui.horizontal(|ui| {
                    ui.label(t(Key::ExportBitDepth));
                    ui.radio_value(
                        &mut self.export.config.bit_depth,
                        ExportBitDepth::Bits8,
                        t(Key::ExportBitDepth8),
                    );
                    ui.radio_value(
                        &mut self.export.config.bit_depth,
                        ExportBitDepth::Bits16,
                        t(Key::ExportBitDepth16Studio),
                    );
                });
            }
        }

        ui.add_space(4.0);
        ui.checkbox(
            &mut self.export.config.hdr_gain_map,
            crate::i18n::export_hdr_gain_map_checkbox_label(lang),
        )
        .on_hover_text(crate::i18n::export_hdr_gain_map_checkbox_tooltip(lang));

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.checkbox(
                &mut self.export.config.auto_ane_denoise_above_iso,
                t(Key::ExportAutoAneIso),
            )
            .on_hover_text(t(Key::ExportAutoAneIsoTooltip));
            ui.add_enabled(
                self.export.config.auto_ane_denoise_above_iso,
                egui::DragValue::new(&mut self.export.config.auto_ane_iso_threshold)
                    .range(400..=51200)
                    .speed(100.0)
                    .prefix("ISO "),
            );
        });

        ui.add_space(4.0);
        self.render_watermark_controls(ui, lang);
    }

    fn render_watermark_controls(&mut self, ui: &mut egui::Ui, lang: Language) {
        use crate::controllers::export::WatermarkSourceMode;
        use rraw_export::WatermarkAnchor;

        let tc = crate::i18n::tc;
        ui.checkbox(
            &mut self.export.config.watermark_enabled,
            tc(lang, "Export.WatermarkLabel"),
        );
        if !self.export.config.watermark_enabled {
            return;
        }

        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.export.config.watermark_mode,
                WatermarkSourceMode::Text,
                tc(lang, "Export.WatermarkTypeText"),
            );
            ui.selectable_value(
                &mut self.export.config.watermark_mode,
                WatermarkSourceMode::Image,
                tc(lang, "Export.WatermarkTypeImage"),
            );

            match self.export.config.watermark_mode {
                WatermarkSourceMode::Text => {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.export.config.watermark_text)
                            .desired_width(120.0)
                            .hint_text("© RRAW"),
                    );
                }
                WatermarkSourceMode::Image => {
                    if ui.button(tc(lang, "Export.WatermarkChoosePng")).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("PNG", &["png"])
                            .pick_file()
                        {
                            self.export.config.watermark_image_path = Some(path);
                        }
                    }
                    let filename = self
                        .export
                        .config
                        .watermark_image_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or(tc(lang, "Export.WatermarkNoPng"));
                    ui.label(egui::RichText::new(filename).small().color(Color32::GRAY));
                    if self.export.config.watermark_image_path.is_some()
                        && ui.small_button("✕").clicked()
                    {
                        self.export.config.watermark_image_path = None;
                    }
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label(tc(lang, "Export.WatermarkOpacity"));
            ui.add(
                egui::Slider::new(&mut self.export.config.watermark_opacity, 0.05..=1.0)
                    .show_value(false),
            );
            egui::ComboBox::from_id_salt("export_wm_anchor")
                .selected_text(watermark_anchor_label(
                    lang,
                    self.export.config.watermark_anchor,
                ))
                .width(110.0)
                .show_ui(ui, |ui| {
                    for anchor in [
                        WatermarkAnchor::BottomRight,
                        WatermarkAnchor::BottomCenter,
                        WatermarkAnchor::BottomLeft,
                        WatermarkAnchor::Center,
                        WatermarkAnchor::TopRight,
                        WatermarkAnchor::TopCenter,
                        WatermarkAnchor::TopLeft,
                    ] {
                        ui.selectable_value(
                            &mut self.export.config.watermark_anchor,
                            anchor,
                            watermark_anchor_label(lang, anchor),
                        );
                    }
                });
        });
    }

    fn render_lossy_quality_slider(&mut self, ui: &mut egui::Ui, lang: Language) {
        let t = |key: Key| key.translate(lang);
        ui.horizontal(|ui| {
            ui.label(t(Key::ExportJpegQuality));
            ui.add(egui::Slider::new(&mut self.export.config.jpeg_quality, 1..=100).suffix("%"));
        });
        let quality_desc = if self.export.config.jpeg_quality >= 92 {
            t(Key::ExportJpegQualityMax)
        } else if self.export.config.jpeg_quality >= 80 {
            t(Key::ExportJpegQualityBalanced)
        } else {
            t(Key::ExportJpegQualityLow)
        };
        ui.label(
            egui::RichText::new(quality_desc)
                .small()
                .color(Color32::GRAY),
        );
    }
}

fn watermark_anchor_label(lang: Language, anchor: rraw_export::WatermarkAnchor) -> &'static str {
    use rraw_export::WatermarkAnchor;
    let tc = crate::i18n::tc;
    match anchor {
        WatermarkAnchor::TopLeft => tc(lang, "Export.WatermarkAnchor.TopLeft"),
        WatermarkAnchor::TopCenter => tc(lang, "Export.WatermarkAnchor.TopCenter"),
        WatermarkAnchor::TopRight => tc(lang, "Export.WatermarkAnchor.TopRight"),
        WatermarkAnchor::Center => tc(lang, "Export.WatermarkAnchor.Center"),
        WatermarkAnchor::BottomLeft => tc(lang, "Export.WatermarkAnchor.BottomLeft"),
        WatermarkAnchor::BottomCenter => tc(lang, "Export.WatermarkAnchor.BottomCenter"),
        WatermarkAnchor::BottomRight => tc(lang, "Export.WatermarkAnchor.BottomRight"),
    }
}
