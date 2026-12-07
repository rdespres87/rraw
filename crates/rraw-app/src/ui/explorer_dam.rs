#![forbid(unsafe_code)]

//! Compact photo multi-criteria filter bar and Smart Collections UI for the 320 px Explorer sidebar.

use crate::app::RrawApp;
use rraw_storage::DamFilter;

impl RrawApp {
    /// Renders the compact photo filter controls and Smart Collections inside the Explorer panel.
    pub fn render_dam_filters_and_collections(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let mut filters_open = self.layout_config.explorer.explorer_photo_filters_open;
        let mut filters_changed = false;

        let mut dirty = false;
        let mut save_name: Option<String> = None;
        let mut delete_id: Option<String> = None;

        crate::ui::inspector::show_persisted_collapsing(
            ui,
            "explorer_smart_filters_header",
            crate::i18n::tc(lang, "Explorer.DamFiltersTitle"),
            &mut filters_open,
            &mut filters_changed,
            |ui| {
                let combo_width = (ui.available_width() - 88.0).max(96.0);

                ui.horizontal(|ui| {
                    ui.label(crate::i18n::tc(lang, "Explorer.DamCamera"));
                    let cam_selected = self
                        .library
                        .filters
                        .dam_filter
                        .camera_model
                        .clone()
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("dam_camera_combo")
                        .width(combo_width)
                        .selected_text(if cam_selected.is_empty() {
                            crate::i18n::tc(lang, "Explorer.DamAllOption")
                        } else {
                            cam_selected.as_str()
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    cam_selected.is_empty(),
                                    crate::i18n::tc(lang, "Explorer.DamAllOption"),
                                )
                                .clicked()
                            {
                                self.library.filters.dam_filter.camera_model = None;
                                self.library.filters.active_smart_collection_id = None;
                                dirty = true;
                            }
                            for cam in self.library.filters.dam_available_cameras.clone() {
                                if ui.selectable_label(cam == cam_selected, &cam).clicked() {
                                    self.library.filters.dam_filter.camera_model = Some(cam);
                                    self.library.filters.active_smart_collection_id = None;
                                    dirty = true;
                                }
                            }
                        });
                });

                ui.horizontal(|ui| {
                    ui.label(crate::i18n::tc(lang, "Explorer.DamLens"));
                    let lens_selected = self
                        .library
                        .filters
                        .dam_filter
                        .lens_model
                        .clone()
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("dam_lens_combo")
                        .width(combo_width)
                        .selected_text(if lens_selected.is_empty() {
                            crate::i18n::tc(lang, "Explorer.DamAllOption")
                        } else {
                            lens_selected.as_str()
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    lens_selected.is_empty(),
                                    crate::i18n::tc(lang, "Explorer.DamAllOption"),
                                )
                                .clicked()
                            {
                                self.library.filters.dam_filter.lens_model = None;
                                self.library.filters.active_smart_collection_id = None;
                                dirty = true;
                            }
                            for lens in self.library.filters.dam_available_lenses.clone() {
                                if ui.selectable_label(lens == lens_selected, &lens).clicked() {
                                    self.library.filters.dam_filter.lens_model = Some(lens);
                                    self.library.filters.active_smart_collection_id = None;
                                    dirty = true;
                                }
                            }
                        });
                });

                ui.horizontal(|ui| {
                    ui.label(crate::i18n::tc(lang, "Explorer.DamIsoRange"));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.library.filters.dam_iso_min_input)
                                .desired_width(52.0)
                                .hint_text("min"),
                        )
                        .changed()
                    {
                        self.library.filters.dam_filter.min_iso = self
                            .library
                            .filters
                            .dam_iso_min_input
                            .trim()
                            .parse::<u32>()
                            .ok();
                        self.library.filters.active_smart_collection_id = None;
                        dirty = true;
                    }
                    ui.label("–");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.library.filters.dam_iso_max_input)
                                .desired_width(52.0)
                                .hint_text("max"),
                        )
                        .changed()
                    {
                        self.library.filters.dam_filter.max_iso = self
                            .library
                            .filters
                            .dam_iso_max_input
                            .trim()
                            .parse::<u32>()
                            .ok();
                        self.library.filters.active_smart_collection_id = None;
                        dirty = true;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(crate::i18n::tc(lang, "Explorer.DamKeyword"));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.library.filters.dam_keyword_input)
                                .desired_width(combo_width),
                        )
                        .changed()
                    {
                        let trimmed = self.library.filters.dam_keyword_input.trim().to_owned();
                        self.library.filters.dam_filter.keyword = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        };
                        self.library.filters.active_smart_collection_id = None;
                        dirty = true;
                    }
                });

                if !self.library.filters.dam_available_keywords.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for kw in self
                            .library
                            .filters
                            .dam_available_keywords
                            .iter()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                        {
                            let selected = self.library.filters.dam_filter.keyword.as_deref()
                                == Some(kw.as_str());
                            if ui.selectable_label(selected, &kw).clicked() {
                                if selected {
                                    self.library.filters.dam_filter.keyword = None;
                                    self.library.filters.dam_keyword_input.clear();
                                } else {
                                    self.library.filters.dam_filter.keyword = Some(kw.clone());
                                    self.library.filters.dam_keyword_input = kw;
                                }
                                self.library.filters.active_smart_collection_id = None;
                                dirty = true;
                            }
                        }
                    });
                }

                ui.horizontal(|ui| {
                    if ui
                        .small_button(crate::i18n::tc(lang, "Explorer.DamReset"))
                        .clicked()
                    {
                        self.library.filters.dam_filter = DamFilter::default();
                        self.library.filters.dam_iso_min_input.clear();
                        self.library.filters.dam_iso_max_input.clear();
                        self.library.filters.dam_keyword_input.clear();
                        self.library.filters.active_smart_collection_id = None;
                        dirty = true;
                    }
                    if self.library.filters.dam_query_busy {
                        ui.spinner();
                    }
                });

                ui.separator();
                ui.label(
                    egui::RichText::new(crate::i18n::tc(lang, "Explorer.DamSmartCollections"))
                        .small()
                        .strong(),
                );

                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 92.0).max(80.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.library.filters.new_collection_name)
                            .desired_width(input_w)
                            .hint_text(crate::i18n::tc(lang, "Explorer.DamCollectionNameHint")),
                    );
                    if ui
                        .small_button(crate::i18n::tc(lang, "Explorer.DamSaveCollection"))
                        .clicked()
                    {
                        let name = self.library.filters.new_collection_name.trim().to_owned();
                        if !name.is_empty() {
                            save_name = Some(name);
                        }
                    }
                });

                if self.library.filters.smart_collections.is_empty() {
                    ui.label(
                        egui::RichText::new(crate::i18n::tc(lang, "Explorer.DamNoCollectionsHint"))
                            .small()
                            .weak(),
                    );
                }

                for sc in self.library.filters.smart_collections.clone() {
                    ui.horizontal(|ui| {
                        let selected = self.library.filters.active_smart_collection_id.as_deref()
                            == Some(sc.id.as_str());
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - 32.0).max(80.0));
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            if ui.selectable_label(selected, &sc.name).clicked() {
                                if selected {
                                    self.library.filters.dam_filter = DamFilter::default();
                                    self.library.filters.dam_iso_min_input.clear();
                                    self.library.filters.dam_iso_max_input.clear();
                                    self.library.filters.dam_keyword_input.clear();
                                    self.library.filters.active_smart_collection_id = None;
                                } else {
                                    self.library.filters.dam_filter = sc.filter.clone();
                                    self.library.filters.dam_iso_min_input = sc
                                        .filter
                                        .min_iso
                                        .map(|v| v.to_string())
                                        .unwrap_or_default();
                                    self.library.filters.dam_iso_max_input = sc
                                        .filter
                                        .max_iso
                                        .map(|v| v.to_string())
                                        .unwrap_or_default();
                                    self.library.filters.dam_keyword_input =
                                        sc.filter.keyword.clone().unwrap_or_default();
                                    self.library.filters.active_smart_collection_id =
                                        Some(sc.id.clone());
                                }
                                dirty = true;
                            }
                        });
                        ui.add_space(4.0);
                        if ui.small_button("✖").clicked() {
                            delete_id = Some(sc.id);
                        }
                    });
                }
            },
        );

        if filters_changed {
            self.layout_config.explorer.explorer_photo_filters_open = filters_open;
            self.layout_config.save();
        }
        if let Some(name) = save_name {
            self.save_smart_collection(&name, Some(ui.ctx()));
        }
        if let Some(id) = delete_id {
            self.delete_smart_collection(&id, Some(ui.ctx()));
        }
        if dirty {
            self.layout_config.explorer.active_smart_collection_id =
                self.library.filters.active_smart_collection_id.clone();
            self.layout_config.save();
            self.dispatch_dam_query(Some(ui.ctx()));
        }
    }
}
