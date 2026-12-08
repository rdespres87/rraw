#![forbid(unsafe_code)]

//! Left facets sidebar (watched roots, calendar, camera/lens, ratings, collections) for the federated library grid.

use crate::app::RrawApp;
use crate::i18n::tc;
use rraw_storage::reconcile_root_sync;

impl RrawApp {
    pub(super) fn render_library_facets_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        lang: crate::i18n::Language,
    ) {
        ui.strong(tc(lang, "LibraryGrid.WatchedRoots"));
        if ui.button(tc(lang, "LibraryGrid.AddRoot")).clicked() {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.add_watched_root(folder);
            }
        }
        let roots = self.layout_config.workspace.watched_roots.clone();
        for root in roots {
            ui.horizontal(|ui| {
                let label = root.file_name().and_then(|n| n.to_str()).unwrap_or("root");
                let selected = self.library.grid.federated_filter.root_key.as_deref()
                    == Some(rraw_storage::normalize_path_key(&root).as_str());
                if ui.selectable_label(selected, label).clicked() {
                    let key = rraw_storage::normalize_path_key(&root);
                    self.library.grid.federated_filter.root_key =
                        if selected { None } else { Some(key) };
                    self.mark_federated_filter_dirty();
                }
                if ui
                    .small_button("↻")
                    .on_hover_text(tc(lang, "LibraryGrid.Rescan"))
                    .clicked()
                {
                    if let Some(db) = self.library.global_library.clone() {
                        let _ = reconcile_root_sync(&db, &root, &Self::make_exif_probe());
                        self.library.grid.federated_dirty = true;
                    }
                }
                if ui
                    .small_button("x")
                    .on_hover_text(tc(lang, "LibraryGrid.RemoveRoot"))
                    .clicked()
                {
                    self.remove_watched_root(&root);
                }
            });
        }

        ui.separator();
        ui.horizontal(|ui| {
            ui.strong(tc(lang, "LibraryGrid.Calendar"));
            if let Some(y) = self.library.grid.federated_filter.year.clone() {
                let mut chip = y;
                if let Some(m) = &self.library.grid.federated_filter.month {
                    chip.push('-');
                    chip.push_str(m);
                }
                if let Some(d) = &self.library.grid.federated_filter.day {
                    chip.push('-');
                    chip.push_str(d);
                }
                if ui
                    .small_button(format!("{chip} x"))
                    .on_hover_text(tc(lang, "LibraryGrid.ClearFilters"))
                    .clicked()
                {
                    self.library.grid.federated_filter.year = None;
                    self.library.grid.federated_filter.month = None;
                    self.library.grid.federated_filter.day = None;
                    self.mark_federated_filter_dirty();
                }
            }
        });
        let calendar = self.library.grid.federated_facets.calendar.clone();
        for yr in calendar {
            egui::CollapsingHeader::new(format!("{} ({})", yr.year, yr.count))
                .id_salt(("lib_cal_y", &yr.year))
                .show(ui, |ui| {
                    let yr_active = self.library.grid.federated_filter.year.as_deref()
                        == Some(yr.year.as_str())
                        && self.library.grid.federated_filter.month.is_none()
                        && self.library.grid.federated_filter.day.is_none();
                    if ui
                        .selectable_label(yr_active, format!("{} ({})", yr.year, yr.count))
                        .clicked()
                    {
                        self.library.grid.federated_filter.year = if yr_active {
                            None
                        } else {
                            Some(yr.year.clone())
                        };
                        self.library.grid.federated_filter.month = None;
                        self.library.grid.federated_filter.day = None;
                        self.mark_federated_filter_dirty();
                    }
                    for mo in yr.months {
                        egui::CollapsingHeader::new(format!("{} ({})", mo.month, mo.count))
                            .id_salt(("lib_cal_m", &yr.year, &mo.month))
                            .show(ui, |ui| {
                                let mo_active = self.library.grid.federated_filter.year.as_deref()
                                    == Some(yr.year.as_str())
                                    && self.library.grid.federated_filter.month.as_deref()
                                        == Some(mo.month.as_str())
                                    && self.library.grid.federated_filter.day.is_none();
                                if ui
                                    .selectable_label(
                                        mo_active,
                                        format!("{}-{} ({})", yr.year, mo.month, mo.count),
                                    )
                                    .clicked()
                                {
                                    if mo_active {
                                        self.library.grid.federated_filter.year = None;
                                        self.library.grid.federated_filter.month = None;
                                    } else {
                                        self.library.grid.federated_filter.year =
                                            Some(yr.year.clone());
                                        self.library.grid.federated_filter.month =
                                            Some(mo.month.clone());
                                    }
                                    self.library.grid.federated_filter.day = None;
                                    self.mark_federated_filter_dirty();
                                }
                                for (day, cnt) in mo.days {
                                    let active = self.library.grid.federated_filter.year.as_deref()
                                        == Some(yr.year.as_str())
                                        && self.library.grid.federated_filter.month.as_deref()
                                            == Some(mo.month.as_str())
                                        && self.library.grid.federated_filter.day.as_deref()
                                            == Some(day.as_str());
                                    if ui
                                        .selectable_label(active, format!("{day} ({cnt})"))
                                        .clicked()
                                    {
                                        if active {
                                            self.library.grid.federated_filter.year = None;
                                            self.library.grid.federated_filter.month = None;
                                            self.library.grid.federated_filter.day = None;
                                        } else {
                                            self.library.grid.federated_filter.year =
                                                Some(yr.year.clone());
                                            self.library.grid.federated_filter.month =
                                                Some(mo.month.clone());
                                            self.library.grid.federated_filter.day = Some(day);
                                        }
                                        self.mark_federated_filter_dirty();
                                    }
                                }
                            });
                    }
                });
        }

        let cameras = self.library.grid.federated_facets.cameras.clone();
        if !cameras.is_empty() {
            ui.separator();
            ui.strong(tc(lang, "LibraryGrid.Camera"));
            for cam in cameras {
                let active = self
                    .library
                    .grid
                    .federated_filter
                    .camera_model
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&cam));
                if ui.selectable_label(active, &cam).clicked() {
                    self.library.grid.federated_filter.camera_model =
                        if active { None } else { Some(cam) };
                    self.mark_federated_filter_dirty();
                }
            }
        }
        let lenses = self.library.grid.federated_facets.lenses.clone();
        if !lenses.is_empty() {
            ui.separator();
            ui.strong(tc(lang, "LibraryGrid.Lens"));
            for lens in lenses {
                let active = self
                    .library
                    .grid
                    .federated_filter
                    .lens_model
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case(&lens));
                if ui.selectable_label(active, &lens).clicked() {
                    self.library.grid.federated_filter.lens_model =
                        if active { None } else { Some(lens) };
                    self.mark_federated_filter_dirty();
                }
            }
        }

        ui.separator();
        ui.strong(tc(lang, "LibraryGrid.GlobalCollections"));
        ui.horizontal(|ui| {
            ui.add_sized(
                [140.0, 22.0],
                egui::TextEdit::singleline(&mut self.library.grid.new_collection_name),
            );
            if ui.button(tc(lang, "LibraryGrid.SaveCollection")).clicked() {
                let name = self.library.grid.new_collection_name.trim().to_owned();
                if !name.is_empty() {
                    if let Some(db) = self.library.global_library.clone() {
                        let id = format!("col_{}", name.to_lowercase().replace(' ', "_"));
                        let _ = db.save_global_collection(
                            &id,
                            &name,
                            &self.library.grid.federated_filter,
                        );
                        self.library.grid.new_collection_name.clear();
                        self.library.grid.federated_dirty = true;
                    }
                }
            }
        });
        let cols = self.library.grid.federated_collections.clone();
        for col in cols {
            ui.horizontal(|ui| {
                if ui.selectable_label(false, &col.name).clicked() {
                    self.library.grid.federated_filter = col.filter;
                    self.library.grid.federated_dirty = true;
                }
                if ui.small_button("x").clicked() {
                    if let Some(db) = self.library.global_library.clone() {
                        let _ = db.delete_global_collection(&col.id);
                        self.library.grid.federated_dirty = true;
                    }
                }
            });
        }
    }
}
