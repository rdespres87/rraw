#![forbid(unsafe_code)]

//! Directory explorer navigation tab in the left panel.

use egui::Color32;
use std::path::PathBuf;

use crate::app::RrawApp;
use crate::i18n::Key;

impl RrawApp {
    /// Renders the folder explorer navigation in the left panel with breadcrumbs and `..` parent navigation.
    pub fn render_explorer_tab(&mut self, ui: &mut egui::Ui) {
        let dir_opt = self.library.current_directory.clone();
        let mut dir_to_open = None;

        ui.vertical(|ui| {
            if let Some(dir) = dir_opt {
                // Action row: Browse button & photo count
                ui.horizontal(|ui| {
                    if ui
                        .button(self.t(Key::SidebarBrowseButton))
                        .on_hover_text(self.t(Key::SidebarBrowseTooltip))
                        .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            dir_to_open = Some(folder);
                        }
                    }
                    let count = self.library.directory_entries.len();
                    let unit = if count > 1 {
                        self.t(Key::SidebarPhotosCountPlural)
                    } else {
                        self.t(Key::SidebarPhotosCount)
                    };
                    ui.label(
                        egui::RichText::new(format!("{count} {unit}"))
                            .small()
                            .color(Color32::from_rgb(100, 180, 255)),
                    );
                });

                ui.add_space(4.0);

                // Interactive Breadcrumb path navigation
                ui.horizontal_wrapped(|ui| {
                    let mut accum = PathBuf::new();
                    let components: Vec<_> = dir.components().collect();
                    for (i, comp) in components.iter().enumerate() {
                        accum.push(comp);
                        let name = comp.as_os_str().to_str().unwrap_or("/");
                        let display_name = if i == 0 && name == "/" { "🏠" } else { name };
                        let target = accum.clone();
                        if ui
                            .small_button(display_name)
                            .on_hover_text(target.display().to_string())
                            .clicked()
                        {
                            dir_to_open = Some(target);
                        }
                        if i + 1 < components.len() {
                            ui.label(egui::RichText::new("/").color(Color32::DARK_GRAY));
                        }
                    }
                });

                ui.add_space(6.0);
                ui.separator();

                // "📁 .." parent directory navigation entry at the top of the list
                let lang = self.lang();
                if let Some(parent) = dir.parent() {
                    if !parent.as_os_str().is_empty() {
                        let btn = ui.add(
                            egui::Button::new(
                                egui::RichText::new(crate::i18n::explorer_parent_folder_label(
                                    lang,
                                ))
                                .strong()
                                .color(Color32::from_rgb(140, 190, 255)),
                            )
                            .frame(false),
                        );
                        if btn
                            .on_hover_text(crate::i18n::explorer_parent_folder_tooltip(
                                lang,
                                &parent.display().to_string(),
                            ))
                            .clicked()
                        {
                            dir_to_open = Some(parent.to_path_buf());
                        }
                    }
                }

                // Subdirectories list (served from sorted cache without per-frame read_dir syscalls)
                if !self.library.cached_subdirectories.is_empty() {
                    ui.add_space(2.0);
                    for subdir in &self.library.cached_subdirectories {
                        let name = subdir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("folder");
                        let btn = ui.add(egui::Button::new(format!("📁 {name}")).frame(false));
                        if btn.clicked() {
                            dir_to_open = Some(subdir.clone());
                        }
                    }
                }

                ui.add_space(8.0);
                ui.separator();
                if let Ok(rx) = self.library.cleanup_rx.lock() {
                    while let Ok(msg) = rx.try_recv() {
                        self.library.is_cleanup_busy = false;
                        match msg {
                            crate::controllers::library::CleanupWorkerMsg::ScanDone(Ok((
                                scope,
                                plan,
                            ))) => {
                                self.library.pending_cleanup_plan = Some((scope, plan));
                            }
                            crate::controllers::library::CleanupWorkerMsg::ScanDone(Err(err)) => {
                                self.library.last_cleanup_status = Some(format!("Erreur : {err}"));
                            }
                            crate::controllers::library::CleanupWorkerMsg::ExecDone(Ok(
                                removed,
                            )) => {
                                self.library.last_cleanup_status = if removed > 0 {
                                    Some("Dossier nettoyé.".to_owned())
                                } else {
                                    Some("Rien à nettoyer.".to_owned())
                                };
                            }
                            crate::controllers::library::CleanupWorkerMsg::ExecDone(Err(err)) => {
                                self.library.last_cleanup_status = Some(format!("Erreur : {err}"));
                            }
                        }
                    }
                }
                ui.horizontal(|ui| {
                    let busy = self.library.is_cleanup_busy;
                    if ui
                        .add_enabled(!busy, egui::Button::new("🧹 Nettoyer .rraw").small())
                        .on_hover_text(
                            "Supprime les dossiers .rraw de ce dossier et ses sous-dossiers",
                        )
                        .clicked()
                    {
                        self.library.is_cleanup_busy = true;
                        self.library.last_cleanup_status = None;
                        let scan_dir = dir.clone();
                        let tx = self.library.cleanup_tx.clone();
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let res = rraw_storage::scan_cleanup_targets(
                                &scan_dir,
                                rraw_storage::CleanupScope::FullPurge,
                                true,
                            )
                            .map(|p| (rraw_storage::CleanupScope::FullPurge, p))
                            .map_err(|e| e.to_string());
                            let _ = tx
                                .send(crate::controllers::library::CleanupWorkerMsg::ScanDone(res));
                            ctx.request_repaint();
                        });
                    }
                });
                if self.library.is_cleanup_busy {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Analyse en cours…").small());
                        if ui.small_button("Annuler").clicked() {
                            self.library
                                .cleanup_cancel
                                .store(true, std::sync::atomic::Ordering::Release);
                        }
                    });
                } else if let Some((_, plan)) = &self.library.pending_cleanup_plan {
                    let files = plan.cache_files.len() + plan.sidecar_files.len();
                    let dirs = plan.rraw_dirs.len();
                    if dirs == 0 && files == 0 {
                        ui.label(
                            egui::RichText::new("Ce dossier est déjà propre.")
                                .small()
                                .color(Color32::GRAY),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(format!(
                                "{dirs} dossier(s) .rraw trouvé(s) ({:.1} KB)",
                                plan.total_bytes as f64 / 1024.0
                            ))
                            .small(),
                        );
                        ui.horizontal(|ui| {
                            if ui.small_button("Confirmer le nettoyage").clicked() {
                                self.workers.flush_dam_writes();
                                if let Some(dam) = self.library.session_dam.take() {
                                    let _ = dam.query_pragma_string("wal_checkpoint(TRUNCATE)");
                                }
                                if let Some((_, p)) = self.library.pending_cleanup_plan.take() {
                                    self.library.is_cleanup_busy = true;
                                    let cancel =
                                        std::sync::Arc::clone(&self.library.cleanup_cancel);
                                    cancel.store(false, std::sync::atomic::Ordering::Release);
                                    let tx = self.library.cleanup_tx.clone();
                                    let ctx = ui.ctx().clone();
                                    std::thread::spawn(move || {
                                        let res = rraw_storage::execute_cleanup_plan(&p, &cancel)
                                            .map_err(|e| e.to_string());
                                        let _ = tx.send(
                                            crate::controllers::library::CleanupWorkerMsg::ExecDone(
                                                res,
                                            ),
                                        );
                                        ctx.request_repaint();
                                    });
                                }
                            }
                            if ui.small_button("Annuler").clicked() {
                                self.library.pending_cleanup_plan = None;
                            }
                        });
                    }
                }
                if let Some(msg) = &self.library.last_cleanup_status {
                    ui.label(egui::RichText::new(msg).small().color(Color32::GRAY));
                }
            } else {
                let lang = self.lang();
                ui.label(crate::i18n::explorer_no_folder_open(lang));
                if ui
                    .button(crate::i18n::explorer_browse_folder_button(lang))
                    .clicked()
                {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        dir_to_open = Some(folder);
                    }
                }
            }
        });

        if let Some(d) = dir_to_open {
            self.open_directory(&d);
            if let Some(first) = self
                .first_filtered_entry()
                .or_else(|| self.library.directory_entries.first().cloned())
            {
                self.open_raw_file(&first);
            }
        }
    }
}
