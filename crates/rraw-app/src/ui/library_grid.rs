#![forbid(unsafe_code)]

//! Federated global library grid view with calendar, camera/lens, and collection facets.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Color32, Sense, Vec2};

use crate::app::RrawApp;
use crate::i18n::tc;
use crate::state::AppViewMode;
use crate::ui::filmstrip::context_menu::{self, CardContextActions, ContextMenuParams};
use crate::ui::filmstrip::{badges, thumbnail};
use rraw_coreml::{
    compute_phash_64, compute_sharpness_score, encode_embedding_le, AneMobileClipEmbedder,
};
use rraw_storage::{
    reconcile_root_sync, GlobalLibraryDb, LibraryIndexWatcher, LibraryQualityFilter,
    LibraryQueryFilter, MetadataProbeFn, ProbeResult,
};

fn unix_secs_to_date_str(secs: i64) -> String {
    let days = secs.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

impl RrawApp {
    fn make_exif_probe() -> MetadataProbeFn {
        Arc::new(|path: &Path| -> Option<ProbeResult> {
            let meta = rraw_decode::exif::probe_photo_metadata(path)?;
            let date_taken = rraw_storage::file_mtime_secs(path)
                .map(unix_secs_to_date_str)
                .unwrap_or_default();
            Some(ProbeResult {
                camera_make: meta.camera_make,
                camera_model: meta.camera_model,
                lens_model: meta.lens_model.unwrap_or_default(),
                date_taken,
            })
        })
    }

    /// Initializes `GlobalLibraryDb` and `LibraryIndexWatcher` for all persisted watched roots.
    pub fn ensure_federated_library_ready(&mut self) {
        if self.library.global_library.is_none() {
            let db_path = self
                .library
                .custom_library_db_path
                .clone()
                .or_else(rraw_storage::default_library_db_path);
            if let Some(path) = db_path {
                if let Ok(db) = GlobalLibraryDb::open(&path) {
                    self.library.global_library = Some(db);
                }
            }
        }
        if self.library.library_watcher.is_none() {
            if let Some(db) = self.library.global_library.clone() {
                if let Ok(mut watcher) =
                    LibraryIndexWatcher::start(db.clone(), Self::make_exif_probe())
                {
                    for root in &self.layout_config.workspace.watched_roots {
                        let _ = watcher.watch_root(root);
                    }
                    self.library.library_watcher = Some(Arc::new(Mutex::new(watcher)));
                }
            }
        }
    }

    /// Refreshes federated entries, facets, and global collections from `library.db`.
    pub fn refresh_federated_library_data(&mut self) {
        self.ensure_federated_library_ready();
        if let Some(db) = self.library.global_library.clone() {
            let _ = db.prune_missing_photos();
            let mut seen_keys = std::collections::HashSet::new();
            let mut deduped = Vec::new();
            let mut list_changed = false;
            for root in self.layout_config.workspace.watched_roots.drain(..) {
                let key = rraw_storage::normalize_path_key(&root);
                if seen_keys.insert(key) {
                    deduped.push(root);
                } else {
                    list_changed = true;
                }
            }
            self.layout_config.workspace.watched_roots = deduped;

            if let Ok(db_roots) = db.list_watched_roots() {
                for wr in db_roots {
                    let p = PathBuf::from(&wr.root_key);
                    if p.is_dir() && seen_keys.insert(wr.root_key.clone()) {
                        self.layout_config.workspace.watched_roots.push(p.clone());
                        if let Some(watcher) = &self.library.library_watcher {
                            if let Ok(mut guard) = watcher.lock() {
                                let _ = guard.watch_root(&p);
                            }
                        }
                        list_changed = true;
                    }
                }
            }
            if list_changed {
                self.layout_config.save();
            }
            if let Ok(entries) = db.query_library_photos(&self.library.grid.federated_filter) {
                for entry in entries.iter().take(64) {
                    let p = PathBuf::from(&entry.raw_path);
                    self.library
                        .photo_ratings
                        .entry(p.clone())
                        .or_insert(entry.rating);
                    if entry.pick_status != rraw_core::PickStatus::Unflagged {
                        self.library
                            .photo_picks
                            .entry(p.clone())
                            .or_insert(entry.pick_status);
                    }
                    if entry.color_label != rraw_core::ColorLabel::None {
                        self.library
                            .photo_labels
                            .entry(p.clone())
                            .or_insert(entry.color_label);
                    }
                    if self.workers.thumbnail_textures.get_and_touch(&p).is_none() {
                        self.request_thumbnail(p);
                    }
                }
                self.library.grid.federated_entries = entries;
            }
            if let Ok(facets) = db.query_library_facets_filtered(
                true,
                self.library.grid.federated_filter.root_key.as_deref(),
            ) {
                self.library.grid.federated_facets = facets;
            }
            if let Ok(collections) = db.list_global_collections() {
                self.library.grid.federated_collections = collections;
            }
            if let Ok(stats) = db.query_semantic_index_stats() {
                self.library.grid.semantic_stats = stats;
                self.library.grid.semantic_worker_last_poll = Some(Instant::now());
            }
            self.library.grid.federated_dirty = false;
        }
    }

    fn poll_semantic_indexer(&mut self, ctx: &egui::Context) {
        let Some(db) = self.library.global_library.clone() else {
            return;
        };
        let due = self
            .library
            .grid
            .semantic_worker_last_poll
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(1200));
        if due {
            if let Ok(stats) = db.query_semantic_index_stats() {
                let prev = self.library.grid.semantic_stats.indexed_photos;
                self.library.grid.semantic_stats = stats;
                if stats.indexed_photos != prev
                    && (self
                        .library
                        .grid
                        .federated_filter
                        .semantic_query_embedding
                        .is_some()
                        || self.library.grid.federated_filter.quality_filter
                            != LibraryQualityFilter::All)
                {
                    self.library.grid.federated_dirty = true;
                }
            }
            self.library.grid.semantic_worker_last_poll = Some(Instant::now());
        }

        let enabled = self.layout_config.workspace.library_semantic_indexing;
        let stats = self.library.grid.semantic_stats;
        if enabled && stats.indexed_photos < stats.total_photos {
            self.start_semantic_indexer_if_idle(db);
        }
        if self
            .library
            .grid
            .semantic_worker_running
            .load(Ordering::Acquire)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn start_semantic_indexer_if_idle(&self, db: GlobalLibraryDb) {
        if self
            .library
            .grid
            .semantic_worker_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.library
            .grid
            .semantic_worker_cancel
            .store(false, Ordering::Release);
        let cancel = Arc::clone(&self.library.grid.semantic_worker_cancel);
        let running = Arc::clone(&self.library.grid.semantic_worker_running);
        let embedder = self.library.grid.semantic_embedder.clone();

        let spawned = std::thread::Builder::new()
            .name("rraw-semantic-ane".to_owned())
            .spawn(move || {
                run_semantic_index_worker(db, embedder, cancel);
                running.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.library
                .grid
                .semantic_worker_running
                .store(false, Ordering::Release);
        }
    }

    /// Adds a watched root directory, persists `layout.json`, and reconciles its RAW files.
    pub fn add_watched_root(&mut self, root: PathBuf) {
        self.ensure_federated_library_ready();
        let new_key = rraw_storage::normalize_path_key(&root);
        let already = self
            .layout_config
            .workspace
            .watched_roots
            .iter()
            .any(|r| rraw_storage::normalize_path_key(r) == new_key);
        if !already {
            self.layout_config
                .workspace
                .watched_roots
                .push(root.clone());
            self.layout_config.save();
        }
        if let Some(watcher) = &self.library.library_watcher {
            if let Ok(mut guard) = watcher.lock() {
                let _ = guard.watch_root(&root);
            }
        }
        if let Some(db) = self.library.global_library.clone() {
            let _ = reconcile_root_sync(&db, &root, &Self::make_exif_probe());
        }
        self.library.grid.federated_dirty = true;
    }

    /// Removes a watched root directory and purges its indexed entries from `library.db`.
    pub fn remove_watched_root(&mut self, root: &Path) {
        self.ensure_federated_library_ready();
        self.layout_config
            .workspace
            .watched_roots
            .retain(|r| r != root);
        self.layout_config.save();
        if let Some(watcher) = &self.library.library_watcher {
            if let Ok(mut guard) = watcher.lock() {
                let _ = guard.unwatch_root(root);
            }
        }
        if let Some(db) = self.library.global_library.clone() {
            let _ = db.remove_watched_root(root);
            let _ = db.delete_folder_tree(root);
        }
        self.library.grid.federated_dirty = true;
    }

    /// Renders the 1-click source switch (`Current Folder` vs `Global Library`) inside Grid view.
    pub(super) fn render_grid_source_switch(
        &mut self,
        ui: &mut egui::Ui,
        lang: crate::i18n::Language,
    ) {
        let is_fed = self.library.grid.federated_mode;
        if ui
            .selectable_label(!is_fed, tc(lang, "LibraryGrid.CurrentFolder"))
            .clicked()
            && is_fed
        {
            self.library.grid.federated_mode = false;
            self.layout_config.workspace.library_grid_federated = false;
            self.layout_config.save();
        }
        if ui
            .selectable_label(is_fed, tc(lang, "LibraryGrid.GlobalLibrary"))
            .clicked()
            && !is_fed
        {
            self.library.grid.federated_mode = true;
            self.layout_config.workspace.library_grid_federated = true;
            self.layout_config.save();
            self.library.grid.federated_dirty = true;
        }
    }

    fn mark_federated_filter_dirty(&mut self) {
        self.library.grid.federated_filter.only_watched_roots = true;
        self.layout_config.workspace.library_filter = self.library.grid.federated_filter.clone();
        self.layout_config.save();
        self.library.grid.federated_dirty = true;
    }

    fn sync_active_filters_to_federated(&mut self) {
        use crate::state::{PickFilter, RatingFilter};
        let (min_rating, rating_exact_zero) = match self.library.filters.rating_filter {
            RatingFilter::All => (None, false),
            RatingFilter::MinStars(min) => (Some(min), false),
            RatingFilter::Unrated => (None, true),
        };
        let (pick_status, hide_rejected) = match self.library.filters.pick_filter {
            PickFilter::All => (None, false),
            PickFilter::PicksOnly => (Some(rraw_core::PickStatus::Pick), false),
            PickFilter::HideRejected => (None, true),
            PickFilter::RejectedOnly => (Some(rraw_core::PickStatus::Reject), false),
        };
        let raw_only = self.library.filters.raw_only_filter.then_some(true);
        let color_label = self.library.filters.label_filter;

        let f = &mut self.library.grid.federated_filter;
        if f.min_rating != min_rating
            || f.rating_exact_zero != rating_exact_zero
            || f.pick_status != pick_status
            || f.hide_rejected != hide_rejected
            || f.raw_only != raw_only
            || f.color_label != color_label
        {
            f.min_rating = min_rating;
            f.rating_exact_zero = rating_exact_zero;
            f.pick_status = pick_status;
            f.hide_rejected = hide_rejected;
            f.raw_only = raw_only;
            f.color_label = color_label;
            self.mark_federated_filter_dirty();
        }
    }

    /// Renders the federated global library grid with calendar, camera/lens, and collection facets.
    pub fn render_library_grid(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        self.poll_semantic_indexer(ui.ctx());
        if self.library.grid.federated_dirty {
            self.refresh_federated_library_data();
        }

        ui.horizontal_wrapped(|ui| {
            self.render_grid_source_switch(ui, lang);
            ui.separator();
            self.render_library_filters(ui, lang);
            self.sync_active_filters_to_federated();
            ui.separator();
            ui.add(
                egui::Slider::new(&mut self.library.grid.grid_thumb_size, 130.0..=280.0)
                    .show_value(false),
            )
            .on_hover_text(tc(lang, "Grid.ThumbSize"));
            ui.label(
                egui::RichText::new(format!(
                    "{}/{}",
                    self.library.grid.federated_entries.len(),
                    self.library.grid.federated_facets.total_count
                ))
                .size(11.5)
                .color(Color32::from_rgb(165, 172, 188)),
            );
            if ui.button(tc(lang, "LibraryGrid.ClearFilters")).clicked() {
                self.library.grid.semantic_search_query.clear();
                self.library.grid.federated_filter = LibraryQueryFilter {
                    only_watched_roots: true,
                    ..Default::default()
                };
                self.mark_federated_filter_dirty();
            }
        });
        ui.horizontal_wrapped(|ui| {
            let search_resp = ui.add_sized(
                [210.0, 22.0],
                egui::TextEdit::singleline(&mut self.library.grid.semantic_search_query)
                    .hint_text(tc(lang, "LibraryGrid.SemanticSearchHint")),
            );
            if search_resp.changed() {
                let q = self.library.grid.semantic_search_query.trim();
                self.library.grid.federated_filter.semantic_query_embedding = if q.is_empty() {
                    None
                } else {
                    Some(self.library.grid.semantic_embedder.embed_text(q))
                };
                self.mark_federated_filter_dirty();
            }
            if !self.library.grid.semantic_search_query.is_empty() && ui.small_button("x").clicked()
            {
                self.library.grid.semantic_search_query.clear();
                self.library.grid.federated_filter.semantic_query_embedding = None;
                self.mark_federated_filter_dirty();
            }

            ui.separator();
            for (q_filter, key) in [
                (LibraryQualityFilter::All, "LibraryGrid.QualityAll"),
                (
                    LibraryQualityFilter::BlurryOnly,
                    "LibraryGrid.QualityBlurry",
                ),
                (
                    LibraryQualityFilter::DuplicatesOnly,
                    "LibraryGrid.QualityDuplicates",
                ),
            ] {
                let active = self.library.grid.federated_filter.quality_filter == q_filter;
                if ui.selectable_label(active, tc(lang, key)).clicked() && !active {
                    self.library.grid.federated_filter.quality_filter = q_filter;
                    self.mark_federated_filter_dirty();
                }
            }

            ui.separator();
            let idx_on = self.layout_config.workspace.library_semantic_indexing;
            let stats = self.library.grid.semantic_stats;
            let label_key = if idx_on {
                "LibraryGrid.SemanticIndexOn"
            } else {
                "LibraryGrid.SemanticIndexOff"
            };
            let btn_text = format!(
                "{} ({}/{})",
                tc(lang, label_key),
                stats.indexed_photos,
                stats.total_photos
            );
            if ui.selectable_label(idx_on, btn_text).clicked() {
                let next = !idx_on;
                self.layout_config.workspace.library_semantic_indexing = next;
                self.layout_config.save();
                if next {
                    if let Some(db) = self.library.global_library.clone() {
                        self.start_semantic_indexer_if_idle(db);
                    }
                } else {
                    self.library
                        .grid
                        .semantic_worker_cancel
                        .store(true, Ordering::Release);
                }
            }
        });
        ui.separator();
        self.handle_grid_thumb_zoom(ui);

        egui::Panel::left("library_grid_facets_panel")
            .resizable(true)
            .default_size(240.0)
            .size_range(180.0..=360.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("lib_grid_facets_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.render_library_facets_sidebar(ui, lang));
            });

        let grid_w = ui.available_width().max(180.0);
        self.render_virtualized_federated_grid(ui, lang, grid_w);
    }

    fn render_library_facets_sidebar(&mut self, ui: &mut egui::Ui, lang: crate::i18n::Language) {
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

    fn render_virtualized_federated_grid(
        &mut self,
        ui: &mut egui::Ui,
        lang: crate::i18n::Language,
        avail_w: f32,
    ) {
        if self.library.grid.federated_entries.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(tc(lang, "LibraryGrid.EmptyHint"));
            });
            return;
        }

        let card_w = self.library.grid.grid_thumb_size;
        let thumb_h = (card_w * 0.68).round();
        let card_h = thumb_h + 44.0;
        let spacing = 10.0;
        let usable_w = (avail_w - 16.0).max(card_w);
        let cols = ((usable_w + spacing) / (card_w + spacing)).floor().max(1.0) as usize;
        self.library.grid.grid_cols = cols;
        let total = self.library.grid.federated_entries.len();
        let total_rows = total.div_ceil(cols);
        let mut open_path: Option<(PathBuf, bool)> = None;
        let mut star_change: Option<(PathBuf, u8)> = None;
        let mut thumbs_to_request: Vec<PathBuf> = Vec::new();
        let mut context_actions = CardContextActions::default();
        let mut range_select: Option<usize> = None;
        let mut toggle_select: Option<(PathBuf, usize)> = None;
        let mut clear_select_idx: Option<usize> = None;
        let active_path = self.session.loaded_photo.as_ref().map(|p| p.path.clone());
        let clipboard_summary = self
            .library
            .selection
            .recipe_clipboard
            .as_ref()
            .map(|c| c.summary(lang));
        let sel_len = self.library.selection.selected_photos.len();
        let has_clip = self.library.selection.recipe_clipboard.is_some();

        egui::ScrollArea::vertical()
            .id_salt("lib_grid_virtual_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, card_h + spacing, total_rows, |ui, row_range| {
                for row in row_range {
                    let start = row * cols;
                    let end = (start + cols).min(total);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        for (offset, entry) in self.library.grid.federated_entries[start..end]
                            .iter()
                            .enumerate()
                        {
                            let grid_idx = start + offset;
                            let path = PathBuf::from(&entry.raw_path);
                            let tex = self.workers.thumbnail_textures.get_and_touch(&path);
                            let is_active = active_path.as_ref() == Some(&path);
                            let is_selected =
                                self.library.selection.selected_photos.contains(&path);
                            let live_rating = self
                                .library
                                .photo_ratings
                                .get(&path)
                                .copied()
                                .unwrap_or(entry.rating);
                            let live_pick = self
                                .library
                                .photo_picks
                                .get(&path)
                                .copied()
                                .unwrap_or(entry.pick_status);
                            let live_label = self
                                .library
                                .photo_labels
                                .get(&path)
                                .copied()
                                .unwrap_or(entry.color_label);
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                            let menu_params = ContextMenuParams {
                                entry: &path,
                                lang,
                                is_in_selection: is_selected,
                                selection_len: sel_len,
                                has_clipboard: has_clip,
                                clipboard_summary: clipboard_summary.as_deref(),
                                rating: live_rating,
                                pick: live_pick,
                                label: live_label,
                                is_generated_merge: crate::merge::is_generated_merge_dng(&path),
                            };
                            context_menu::attach_card_context_menu(
                                &resp,
                                &menu_params,
                                &mut context_actions,
                            );
                            let (action, new_star, clicked_chk, needs_thumb) = paint_federated_card(
                                ui,
                                &resp,
                                rect,
                                (live_rating, live_pick, live_label, &path, tex),
                                (is_active, is_selected),
                                (card_w, thumb_h),
                            );
                            if needs_thumb {
                                thumbs_to_request.push(path.clone());
                            }
                            if let Some(r) = new_star {
                                star_change = Some((path, r));
                            } else if clicked_chk {
                                toggle_select = Some((path, grid_idx));
                            } else if let Some((p, dbl)) = action {
                                if dbl {
                                    open_path = Some((p, true));
                                } else if ui.input(|i| i.modifiers.shift) {
                                    range_select = Some(grid_idx);
                                    open_path = Some((p, false));
                                } else if ui.input(|i| i.modifiers.command || i.modifiers.ctrl) {
                                    toggle_select = Some((p, grid_idx));
                                } else {
                                    clear_select_idx = Some(grid_idx);
                                    open_path = Some((p, false));
                                }
                            }
                        }
                    });
                    ui.add_space(spacing);
                }
            });

        if let Some(grid_idx) = range_select {
            let anchor = self.library.selection.last_selected_index.unwrap_or(0);
            let (lo, hi) = (anchor.min(grid_idx), anchor.max(grid_idx));
            for e in &self.library.grid.federated_entries[lo..=hi.min(total.saturating_sub(1))] {
                self.library
                    .selection
                    .selected_photos
                    .insert(PathBuf::from(&e.raw_path));
            }
        } else if let Some((path, grid_idx)) = toggle_select {
            if !self.library.selection.selected_photos.remove(&path) {
                self.library.selection.selected_photos.insert(path);
            }
            self.library.selection.last_selected_index = Some(grid_idx);
        } else if let Some(grid_idx) = clear_select_idx {
            self.library.selection.selected_photos.clear();
            self.library.selection.last_selected_index = Some(grid_idx);
        }

        for p in thumbs_to_request {
            self.request_thumbnail(p);
        }
        let ctx_mutated = context_actions.set_rating.is_some()
            || context_actions.set_pick.is_some()
            || context_actions.set_label.is_some()
            || context_actions.delete_file_path.is_some();
        self.apply_card_context_actions(ui.ctx(), context_actions);
        if ctx_mutated {
            self.library.grid.federated_dirty = true;
        }
        if let Some((path, r)) = star_change {
            self.set_photo_rating_for_path(&path, r);
            self.library.grid.federated_dirty = true;
        }
        if let Some((path, to_develop)) = open_path {
            if let Some(parent) = path.parent() {
                if self.library.current_directory.as_deref() != Some(parent) {
                    self.open_directory(parent);
                }
                let matched_root = self
                    .layout_config
                    .workspace
                    .watched_roots
                    .iter()
                    .find(|r| parent.starts_with(r))
                    .cloned()
                    .unwrap_or_else(|| parent.to_path_buf());
                if self
                    .library
                    .folder_tree
                    .tree_root
                    .as_ref()
                    .is_none_or(|tr| !parent.starts_with(tr))
                {
                    self.library.folder_tree.tree_root = Some(matched_root.clone());
                    self.layout_config.explorer.explorer_tree_root = Some(matched_root.clone());
                }
                let mut cur = parent.to_path_buf();
                loop {
                    if !self.library.folder_tree.expanded.contains(&cur) {
                        self.library.folder_tree.toggle_expand(
                            &cur,
                            &self.layout_config.explorer.ignored_folder_patterns,
                            Some(ui.ctx()),
                        );
                    }
                    if cur == matched_root || !cur.pop() {
                        break;
                    }
                }
                self.layout_config.explorer.explorer_expanded_folders =
                    self.library.folder_tree.expanded.iter().cloned().collect();
            }
            self.open_raw_file(&path);
            self.layout_config.explorer.last_open_photo = Some(path);
            self.layout_config.save();
            if to_develop {
                self.set_view_mode(AppViewMode::Develop);
            }
        }
    }
}

fn paint_federated_card(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    rect: egui::Rect,
    (rating, pick_status, color_label, path, tex): (
        u8,
        rraw_core::PickStatus,
        rraw_core::ColorLabel,
        &Path,
        Option<&egui::TextureHandle>,
    ),
    (is_active, is_selected): (bool, bool),
    (card_w, thumb_h): (f32, f32),
) -> (Option<(PathBuf, bool)>, Option<u8>, bool, bool) {
    let painter = ui.painter_at(rect);
    let bg = if is_selected {
        Color32::from_rgb(38, 56, 86)
    } else if resp.hovered() {
        Color32::from_rgb(38, 41, 48)
    } else {
        Color32::from_rgb(28, 31, 37)
    };
    let stroke = if is_active {
        egui::Stroke::new(2.0, Color32::from_rgb(80, 150, 255))
    } else {
        egui::Stroke::new(1.0, Color32::from_rgb(54, 58, 68))
    };
    painter.rect_filled(rect, 5.0, bg);
    painter.rect_stroke(rect, 5.0, stroke, egui::StrokeKind::Inside);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("RAW")
        .to_uppercase();
    let thumb_rect = egui::Rect::from_min_size(
        rect.min + Vec2::new(5.0, 5.0),
        Vec2::new(card_w - 10.0, thumb_h),
    );
    let needs_thumb = thumbnail::paint_thumbnail_frame(&painter, thumb_rect, tex, &ext);
    badges::paint_format_badge(&painter, thumb_rect, &ext);
    badges::paint_pick_badge(&painter, thumb_rect, pick_status);
    badges::paint_color_label_dot(&painter, thumb_rect, color_label);
    let clicked_chk = badges::paint_selection_checkbox(ui, &painter, resp, thumb_rect, is_selected);

    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("photo");
    painter.text(
        egui::pos2(rect.center().x, thumb_rect.max.y + 4.0),
        egui::Align2::CENTER_TOP,
        badges::truncate_card_filename(name),
        egui::FontId::proportional(11.0),
        if is_active {
            Color32::WHITE
        } else {
            Color32::from_rgb(200, 205, 215)
        },
    );
    let star_card_rect =
        egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - 104.0), rect.max);
    let clicked_star = badges::paint_star_rating_row(ui, &painter, resp, star_card_rect, rating);

    let action = if resp.double_clicked() {
        Some((path.to_path_buf(), true))
    } else if resp.clicked() && clicked_star.is_none() && !clicked_chk {
        Some((path.to_path_buf(), false))
    } else {
        None
    };
    (action, clicked_star, clicked_chk, needs_thumb)
}

fn run_semantic_index_worker(
    db: GlobalLibraryDb,
    embedder: AneMobileClipEmbedder,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) {
    while !cancel.load(Ordering::Acquire) {
        let Ok(batch) = db.query_unindexed_semantic_photos(8) else {
            break;
        };
        if batch.is_empty() {
            break;
        }
        for (raw_path, file_mtime) in batch {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let path = Path::new(&raw_path);
            let Some(thumb) = crate::preview::decoder::generate_fast_thumbnail(path) else {
                let _ = db.update_photo_semantic_features(path, None, None, None, file_mtime);
                continue;
            };
            let w = thumb.width();
            let h = thumb.height();
            if w == 0 || h == 0 {
                let _ = db.update_photo_semantic_features(path, None, None, None, file_mtime);
                continue;
            }
            let mut rgb = Vec::with_capacity(w * h * 3);
            for px in &thumb.pixels {
                rgb.push(px.r());
                rgb.push(px.g());
                rgb.push(px.b());
            }
            let embedding_blob = embedder
                .embed_rgb_u8(&rgb, w, h)
                .ok()
                .map(|v| encode_embedding_le(&v));
            let phash = compute_phash_64(&rgb, w, h).ok();
            let sharpness = compute_sharpness_score(&rgb, w, h).ok();
            let _ = db.update_photo_semantic_features(
                path,
                embedding_blob.as_deref(),
                phash,
                sharpness,
                file_mtime,
            );
            std::thread::yield_now();
        }
    }
}
