#![forbid(unsafe_code)]

//! Application chrome UI components: top control bar, bottom status bar, and global keyboard shortcuts.

mod shortcuts;
mod topbar;

use egui::Color32;

use crate::app::RrawApp;
use crate::i18n::{I18nEngine, Key};
use crate::state::*;

impl RrawApp {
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
                        if ui
                            .small_button(
                                egui::RichText::new(self.t(Key::AiModelsBadgeButton))
                                    .small()
                                    .color(Color32::from_rgb(130, 195, 245)),
                            )
                            .on_hover_text(self.t(Key::AiModelsBadgeTooltip))
                            .clicked()
                        {
                            self.export
                                .toggle_dialog(crate::controllers::export::ActiveModalDialog::Models);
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
