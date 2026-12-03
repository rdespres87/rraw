#![forbid(unsafe_code)]

//! Directory explorer navigation tab in the left panel.

use crate::app::RrawApp;
use crate::controllers::folder_tree::{toggle_pinned_folder, FolderSortMode};
use crate::i18n::Key;
use egui::Color32;
use std::path::{Path, PathBuf};

impl RrawApp {
    /// Renders the folder explorer navigation in the left panel with quick access, lazy tree, and cleanup.
    pub fn render_explorer_tab(&mut self, ui: &mut egui::Ui) {
        let dir_opt = self.library.current_directory.clone();
        let tree_root_opt = self
            .library
            .folder_tree
            .tree_root
            .clone()
            .or_else(|| dir_opt.clone());
        let mut dir_to_open = None;
        let mut tree_root_to_set = None;

        ui.vertical(|ui| {
            self.render_quick_access_section(ui, &mut dir_to_open, &mut tree_root_to_set);
            ui.separator();

            if let Some(tree_root) = tree_root_opt {
                // Action row: Browse button & photo count
                ui.horizontal(|ui| {
                    if ui
                        .button(self.t(Key::SidebarBrowseButton))
                        .on_hover_text(self.t(Key::SidebarBrowseTooltip))
                        .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            tree_root_to_set = Some(folder.clone());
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

                // Interactive Breadcrumb path navigation (for the tree root)
                let lang = self.lang();
                let tree_loc = self
                    .library
                    .folder_tree
                    .volume_location(&tree_root, Some(ui.ctx()));
                let loc_tooltip = match tree_loc {
                    crate::controllers::folder_tree::VolumeLocation::Local => {
                        crate::i18n::tc(lang, "Explorer.LocationLocal")
                    }
                    crate::controllers::folder_tree::VolumeLocation::SdCard => {
                        crate::i18n::tc(lang, "Explorer.LocationSdCard")
                    }
                    crate::controllers::folder_tree::VolumeLocation::External => {
                        crate::i18n::tc(lang, "Explorer.LocationExternal")
                    }
                    crate::controllers::folder_tree::VolumeLocation::Network => {
                        crate::i18n::tc(lang, "Explorer.LocationNetwork")
                    }
                };
                let breadcrumbs = self.library.folder_tree.breadcrumbs_for(&tree_root);
                let crumb_count = breadcrumbs.len();
                ui.horizontal_wrapped(|ui| {
                    for (i, seg) in breadcrumbs.iter().enumerate() {
                        let display_name = if seg.is_root {
                            tree_loc.icon()
                        } else {
                            seg.label.as_str()
                        };
                        let resp = ui.small_button(display_name);
                        let resp = if seg.is_root {
                            resp.on_hover_text(format!("{loc_tooltip} ({})", seg.target_display))
                        } else {
                            resp.on_hover_text(&seg.target_display)
                        };
                        if resp.clicked() {
                            tree_root_to_set = Some(seg.target.clone());
                            dir_to_open = Some(seg.target.clone());
                        }
                        if i + 1 < crumb_count {
                            ui.label(egui::RichText::new("/").color(Color32::DARK_GRAY));
                        }
                    }
                });

                ui.add_space(6.0);

                // Inline folder filter & sort toggle
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.library.folder_tree.filter_query)
                            .desired_width(ui.available_width() - 42.0)
                            .hint_text(crate::i18n::tc(lang, "Explorer.FilterPlaceholder")),
                    );
                    let sort_label = match self.library.folder_tree.sort_mode {
                        FolderSortMode::NameAsc => "A-Z",
                        FolderSortMode::NameDesc => "Z-A",
                    };
                    if ui
                        .small_button(sort_label)
                        .on_hover_text(crate::i18n::tc(lang, "Explorer.SortTooltip"))
                        .clicked()
                    {
                        self.library.folder_tree.sort_mode =
                            match self.library.folder_tree.sort_mode {
                                FolderSortMode::NameAsc => FolderSortMode::NameDesc,
                                FolderSortMode::NameDesc => FolderSortMode::NameAsc,
                            };
                    }
                });

                ui.separator();

                // "📁 .." parent directory navigation entry at the top of the list
                if let Some(parent) = tree_root.parent() {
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
                            tree_root_to_set = Some(parent.to_path_buf());
                            dir_to_open = Some(parent.to_path_buf());
                        }
                    }
                }

                // Hierarchical lazy-loaded subdirectories tree (keeps tree_root stable)
                self.library.folder_tree.ensure_children_loaded(
                    &tree_root,
                    &self.layout_config.explorer.ignored_folder_patterns,
                    Some(ui.ctx()),
                );
                let subdirs = self.library.folder_tree.visible_children(&tree_root);
                if !subdirs.is_empty() {
                    ui.add_space(2.0);
                    for subdir in subdirs {
                        self.render_folder_tree_node(
                            ui,
                            &subdir,
                            0,
                            &mut dir_to_open,
                            &mut tree_root_to_set,
                        );
                    }
                }

                let dir = dir_opt.unwrap_or_else(|| tree_root.clone());

                ui.add_space(6.0);
                ui.separator();
                self.render_dam_filters_and_collections(ui);

                ui.add_space(6.0);
                ui.separator();
                self.render_tether_section(ui);

                ui.add_space(8.0);
                ui.separator();
                let mut cleanup_msgs = Vec::new();
                if let Ok(rx) = self.library.cleanup.cleanup_rx.lock() {
                    while let Ok(msg) = rx.try_recv() {
                        cleanup_msgs.push(msg);
                    }
                }
                for msg in cleanup_msgs {
                    self.library.cleanup.is_cleanup_busy = false;
                    match msg {
                        crate::controllers::library::CleanupWorkerMsg::ScanDone(Ok((
                            scope,
                            plan,
                        ))) => {
                            self.library.cleanup.pending_cleanup_plan = Some((scope, plan));
                        }
                        crate::controllers::library::CleanupWorkerMsg::ScanDone(Err(err)) => {
                            self.library.cleanup.last_cleanup_status =
                                Some(format!("Erreur : {err}"));
                        }
                        crate::controllers::library::CleanupWorkerMsg::ExecDone(Ok(removed)) => {
                            self.reset_cleaned_folder_state(&dir);
                            self.library.cleanup.last_cleanup_status = if removed > 0 {
                                Some(
                                    "Dossier nettoyé (retouches et étoiles réinitialisées)."
                                        .to_owned(),
                                )
                            } else {
                                Some("Dossier déjà propre.".to_owned())
                            };
                        }
                        crate::controllers::library::CleanupWorkerMsg::ExecDone(Err(err)) => {
                            self.library.cleanup.last_cleanup_status =
                                Some(format!("Erreur : {err}"));
                        }
                    }
                }
                ui.horizontal(|ui| {
                    let busy = self.library.cleanup.is_cleanup_busy;
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(crate::i18n::tc(lang, "Explorer.CleanFolder"))
                                .small(),
                        )
                        .on_hover_text(crate::i18n::tc(lang, "Explorer.CleanFolderTooltip"))
                        .clicked()
                    {
                        self.library.cleanup.is_cleanup_busy = true;
                        self.library.cleanup.last_cleanup_status = None;
                        let scan_dir = dir.clone();
                        let tx = self.library.cleanup.cleanup_tx.clone();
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
                if self.library.cleanup.is_cleanup_busy {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Analyse en cours…").small());
                        if ui.small_button("Annuler").clicked() {
                            self.library
                                .cleanup
                                .cleanup_cancel
                                .store(true, std::sync::atomic::Ordering::Release);
                        }
                    });
                } else if let Some((_, plan)) = &self.library.cleanup.pending_cleanup_plan {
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
                                if let Some((_, p)) =
                                    self.library.cleanup.pending_cleanup_plan.take()
                                {
                                    self.library.cleanup.is_cleanup_busy = true;
                                    let cancel =
                                        std::sync::Arc::clone(&self.library.cleanup.cleanup_cancel);
                                    cancel.store(false, std::sync::atomic::Ordering::Release);
                                    let tx = self.library.cleanup.cleanup_tx.clone();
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
                                self.library.cleanup.pending_cleanup_plan = None;
                            }
                        });
                    }
                }
                if let Some(msg) = &self.library.cleanup.last_cleanup_status {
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
                        tree_root_to_set = Some(folder.clone());
                        dir_to_open = Some(folder);
                    }
                }
            }
        });

        if let Some(new_root) = tree_root_to_set {
            self.library.folder_tree.tree_root = Some(new_root.clone());
            self.layout_config.explorer.explorer_tree_root = Some(new_root);
            self.layout_config.save();
        }
        if let Some(d) = dir_to_open {
            self.open_directory(&d);
            self.open_first_filtered_or_clear();
        }
    }

    fn render_quick_access_section(
        &mut self,
        ui: &mut egui::Ui,
        dir_to_open: &mut Option<PathBuf>,
        tree_root_to_set: &mut Option<PathBuf>,
    ) {
        let lang = self.lang();
        let mut quick_open = self.layout_config.explorer.explorer_quick_access_open;
        let mut recent_open = self.layout_config.explorer.explorer_recent_folders_open;
        let mut quick_changed = false;
        let mut recent_changed = false;
        let pinned_folders = &self.layout_config.explorer.pinned_folders;
        let recent_folders = &self.layout_config.explorer.recent_folders;
        let quick_entries = self.library.folder_tree.quick_access_dirs(Some(ui.ctx()));
        let mut unpin_path: Option<PathBuf> = None;

        crate::ui::inspector::show_persisted_collapsing(
            ui,
            "explorer_quick_access_header",
            crate::i18n::tc(lang, "Explorer.QuickAccess"),
            &mut quick_open,
            &mut quick_changed,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for entry in quick_entries {
                        if ui
                            .button(format!("{} {}", entry.icon, entry.label))
                            .clicked()
                        {
                            *tree_root_to_set = Some(entry.path.clone());
                            *dir_to_open = Some(entry.path.clone());
                        }
                    }
                });
                if !pinned_folders.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for path in pinned_folders {
                            let name = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or_default();
                            let resp = ui.button(format!("★ {name}"));
                            if resp.clicked() {
                                *tree_root_to_set = Some(path.clone());
                                *dir_to_open = Some(path.clone());
                            }
                            resp.context_menu(|ui| {
                                if ui
                                    .button(crate::i18n::tc(lang, "Explorer.UnpinFavorite"))
                                    .clicked()
                                {
                                    unpin_path = Some(path.clone());
                                }
                            });
                        }
                    });
                }
                if !recent_folders.is_empty() {
                    crate::ui::inspector::show_persisted_collapsing(
                        ui,
                        "explorer_recent_folders_header",
                        crate::i18n::tc(lang, "Explorer.RecentFolders"),
                        &mut recent_open,
                        &mut recent_changed,
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for path in recent_folders {
                                    let name = path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or_default();
                                    if ui.button(format!("🕐 {name}")).clicked() {
                                        *tree_root_to_set = Some(path.clone());
                                        *dir_to_open = Some(path.clone());
                                    }
                                }
                            });
                        },
                    );
                }
            },
        );

        let mut layout_changed = quick_changed || recent_changed;
        if let Some(path) = unpin_path {
            toggle_pinned_folder(&mut self.layout_config.explorer.pinned_folders, &path);
            layout_changed = true;
        }
        if layout_changed {
            self.layout_config.explorer.explorer_quick_access_open = quick_open;
            self.layout_config.explorer.explorer_recent_folders_open = recent_open;
            self.layout_config.save();
        }
    }

    fn render_folder_tree_node(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        depth: usize,
        dir_to_open: &mut Option<PathBuf>,
        tree_root_to_set: &mut Option<PathBuf>,
    ) {
        if depth > 12 {
            return;
        }
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.0);
            let is_expanded = self.library.folder_tree.expanded.contains(dir);
            let arrow = if is_expanded { "▾" } else { "▸" };
            if ui.small_button(arrow).clicked() {
                let expanded_now = self.library.folder_tree.toggle_expand(
                    dir,
                    &self.layout_config.explorer.ignored_folder_patterns,
                    Some(ui.ctx()),
                );
                self.layout_config.explorer.explorer_expanded_folders =
                    self.library.folder_tree.expanded.iter().cloned().collect();
                self.layout_config.save();
                if expanded_now {
                    *dir_to_open = Some(dir.to_path_buf());
                }
            }
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            let is_current = self.library.current_directory.as_deref() == Some(dir);
            let text = egui::RichText::new(name).strong().color(if is_current {
                Color32::from_rgb(100, 180, 255)
            } else {
                Color32::LIGHT_GRAY
            });
            let resp = ui.add(egui::Button::new(text).frame(false));
            if resp.double_clicked() {
                *tree_root_to_set = Some(dir.to_path_buf());
                *dir_to_open = Some(dir.to_path_buf());
            } else if resp.clicked() {
                *dir_to_open = Some(dir.to_path_buf());
            }
            let lang = self.lang();
            resp.context_menu(|ui| {
                let is_pinned = self
                    .layout_config
                    .explorer
                    .pinned_folders
                    .iter()
                    .any(|p| p == dir);
                let label = if is_pinned {
                    crate::i18n::tc(lang, "Explorer.UnpinFavorite")
                } else {
                    crate::i18n::tc(lang, "Explorer.PinFavorite")
                };
                if ui.button(label).clicked() {
                    toggle_pinned_folder(&mut self.layout_config.explorer.pinned_folders, dir);
                    self.layout_config.save();
                }
                if ui
                    .button(crate::i18n::tc(lang, "Explorer.RefreshFolder"))
                    .clicked()
                {
                    self.library.folder_tree.invalidate(dir);
                    self.library.folder_tree.ensure_children_loaded(
                        dir,
                        &self.layout_config.explorer.ignored_folder_patterns,
                        Some(ui.ctx()),
                    );
                }
                if ui
                    .button(crate::i18n::tc(lang, "Explorer.RevealInFinder"))
                    .clicked()
                {
                    let _ = std::process::Command::new("open")
                        .arg("-R")
                        .arg(dir)
                        .spawn();
                }
            });
        });
        if let Some(child) = self
            .library
            .folder_tree
            .expanded
            .contains(dir)
            .then(|| self.library.folder_tree.visible_children(dir))
        {
            for child in child {
                self.render_folder_tree_node(ui, &child, depth + 1, dir_to_open, tree_root_to_set);
            }
        }
    }

    /// Resets in-memory ratings, gradings, active Darkroom session, and `library.db` entries
    /// for `dir` and its subdirectories after a folder cleanup.
    pub fn reset_cleaned_folder_state(&mut self, dir: &Path) {
        if let Some(global) = &self.library.global_library {
            let _ = global.delete_folder_tree(dir);
        }
        self.library
            .photo_gradings
            .retain(|p, _| !p.starts_with(dir));
        self.library
            .photo_ratings
            .retain(|p, _| !p.starts_with(dir));
        self.library.photo_picks.retain(|p, _| !p.starts_with(dir));
        self.library.photo_labels.retain(|p, _| !p.starts_with(dir));
        self.library.photo_picks.retain(|p, _| !p.starts_with(dir));
        self.library.photo_labels.retain(|p, _| !p.starts_with(dir));
        for entry in &mut self.photo_cache {
            if entry.path.starts_with(dir) {
                entry.photo_view.rating = 0;
            }
        }
        if let Some(loaded) = &mut self.session.loaded_photo {
            if loaded.path.starts_with(dir) {
                loaded.rating = 0;
                self.session.grading = crate::state::DarkroomGradingState::default();
                self.session.sidecar_dirty = false;
                self.session.needs_preview_update = true;
            }
        }
        self.workers.prune_thumbnails(&[]);
    }
}
