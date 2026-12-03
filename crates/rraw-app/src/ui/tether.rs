#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::i18n::tc;
use crate::RrawApp;
use egui::Color32;

impl RrawApp {
    /// Renders the compact live-tethering section (`<= 320.0 px` wide) inside the Explorer panel.
    pub fn render_tether_section(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let mut tether_open = self.layout_config.explorer.explorer_tether_open;
        let mut tether_changed = false;
        let mut layout_dirty = false;

        let external_volumes: Vec<(String, &'static str, PathBuf)> = self
            .library
            .folder_tree
            .quick_access_dirs(Some(ui.ctx()))
            .iter()
            .filter(|e| e.path.starts_with("/Volumes") && e.icon != "\u{1F310}")
            .map(|e| (e.label.clone(), e.icon, e.path.clone()))
            .collect();

        crate::ui::inspector::show_persisted_collapsing(
            ui,
            "explorer_tether_header",
            tc(lang, "Tether.Header"),
            &mut tether_open,
            &mut tether_changed,
            |ui| {
                ui.set_max_width(320.0);

                ui.horizontal(|ui| {
                    if ui.small_button(tc(lang, "Tether.SelectFolder")).clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.select_tether_watch_dir(dir);
                            layout_dirty = true;
                        }
                    }

                    let start_stop_label = if self.tether.active {
                        tc(lang, "Tether.Stop")
                    } else {
                        tc(lang, "Tether.Start")
                    };
                    let enabled = self.tether.watch_dir.is_some() || self.tether.active;
                    if ui
                        .add_enabled(enabled, egui::Button::new(start_stop_label).small())
                        .clicked()
                    {
                        if self.tether.active {
                            self.tether.stop();
                        } else if let Some(dir) = self.tether.watch_dir.clone() {
                            let _ = self.tether.start_watched(dir);
                        }
                    }
                });

                if !external_volumes.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (label, icon, path) in &external_volumes {
                            let selected = self.tether.watch_dir.as_ref() == Some(path);
                            if ui
                                .selectable_label(selected, format!("{icon} {label}"))
                                .clicked()
                            {
                                self.select_tether_watch_dir(path.clone());
                                layout_dirty = true;
                            }
                        }
                    });
                }

                if let Some(ref dir) = self.tether.watch_dir {
                    let name = dir
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| dir.to_string_lossy().into_owned());
                    ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate());
                }

                if ui
                    .checkbox(&mut self.tether.auto_switch, tc(lang, "Tether.AutoSwitch"))
                    .changed()
                {
                    self.layout_config.explorer.tether_auto_switch = self.tether.auto_switch;
                    layout_dirty = true;
                }

                ui.horizontal(|ui| {
                    if ui.small_button(tc(lang, "Tether.RefreshUsb")).clicked() {
                        self.tether.refresh_ptp_cameras();
                    }
                    if self.tether.ptp_cameras.is_empty() {
                        ui.label(egui::RichText::new(tc(lang, "Tether.NoUsbCamera")).small());
                    } else {
                        let count = self.tether.ptp_cameras.len();
                        let first_name = self
                            .tether
                            .ptp_cameras
                            .first()
                            .map(|c| c.name.as_str())
                            .unwrap_or("PTP");
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("{count} ({first_name})")).small(),
                            )
                            .truncate(),
                        );
                    }
                });

                if self.tether.captured_count > 0 || self.tether.last_captured_name.is_some() {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {}",
                                tc(lang, "Tether.CapturedCount"),
                                self.tether.captured_count
                            ))
                            .small(),
                        );
                        if let Some(ref name) = self.tether.last_captured_name {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{}: {name}",
                                        tc(lang, "Tether.LastCapture")
                                    ))
                                    .small(),
                                )
                                .truncate(),
                            );
                        }
                    });
                }

                if let Some(ref err) = self.tether.last_error {
                    ui.label(
                        egui::RichText::new(err)
                            .color(Color32::from_rgb(240, 100, 100))
                            .small(),
                    );
                }
            },
        );

        if tether_changed {
            self.layout_config.explorer.explorer_tether_open = tether_open;
            layout_dirty = true;
        }
        if layout_dirty {
            self.layout_config.save();
        }
    }

    fn select_tether_watch_dir(&mut self, dir: PathBuf) {
        self.tether.watch_dir = Some(dir.clone());
        self.layout_config.explorer.tether_watch_dir = Some(dir.clone());
        if self.tether.active {
            let _ = self.tether.start_watched(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::i18n::Language;
    use crate::state::AppLayoutConfig;
    use crate::RrawApp;

    #[test]
    fn tether_section_renders_at_320px_across_locales_and_persists_state() {
        let locales = [
            Language::En,
            Language::Fr,
            Language::custom("es", "Español"),
        ];
        let mut app = RrawApp::new_headless();
        app.layout_config.explorer.explorer_tether_open = true;
        app.tether.watch_dir = Some(PathBuf::from("/Volumes/PENTAX_KP"));
        app.layout_config.explorer.tether_watch_dir = app.tether.watch_dir.clone();
        app.tether.auto_switch = false;
        app.layout_config.explorer.tether_auto_switch = false;

        for lang in locales {
            app.layout_config.workspace.language = lang;

            let ctx = egui::Context::default();
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(320.0, 600.0),
                )),
                ..Default::default()
            };

            let mut max_width = 0.0f32;
            let mut output = ctx.run_ui(raw_input, |ui| {
                egui::Panel::left("tether_test")
                    .exact_size(320.0)
                    .show(ui, |ui| {
                        app.render_tether_section(ui);
                        max_width = ui.available_rect_before_wrap().width();
                    });
            });
            output.textures_delta.clear();

            assert!(
                max_width <= 320.0,
                "Locale {lang:?}: rendered width {max_width} exceeds 320px",
            );
            assert!(app.layout_config.explorer.explorer_tether_open);
            assert_eq!(
                app.layout_config.explorer.tether_watch_dir,
                Some(PathBuf::from("/Volumes/PENTAX_KP"))
            );
            assert!(!app.layout_config.explorer.tether_auto_switch);
        }

        let json = serde_json::to_string(&app.layout_config).unwrap_or_default();
        let decoded: AppLayoutConfig = serde_json::from_str(&json).unwrap_or_default();
        assert!(decoded.explorer.explorer_tether_open);
        assert_eq!(
            decoded.explorer.tether_watch_dir,
            Some(PathBuf::from("/Volumes/PENTAX_KP"))
        );
        assert!(!decoded.explorer.tether_auto_switch);
    }
}
