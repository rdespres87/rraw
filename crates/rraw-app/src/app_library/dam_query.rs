#![forbid(unsafe_code)]

//! Non-blocking background SQLite DAM queries and smart-collection persistence via MPSC channels.

use crate::app::RrawApp;
use crate::controllers::library::DamQueryWorkerMsg;
use rraw_storage::{DamFilter, SmartCollection, SqliteDamIndex};
use std::collections::HashSet;
use std::path::PathBuf;

impl RrawApp {
    /// Returns a clone of the session DAM index if available, opening `.rraw/cache.db` if it
    /// already exists on disk or creating an in-memory index to avoid polluting browsed folders.
    fn ensure_session_dam_for_worker(&mut self) -> Option<SqliteDamIndex> {
        if let Some(dam) = self.library.session_dam.as_ref() {
            return Some(dam.clone());
        }
        if let Some(dam) = self.library.filters.dam_query_index.as_ref() {
            return Some(dam.clone());
        }
        if let Some(dir) = &self.library.current_directory {
            if SqliteDamIndex::session_db_path(dir).exists() {
                if let Ok(dam) = SqliteDamIndex::open_session_database(dir) {
                    self.library.filters.dam_query_index = Some(dam.clone());
                    return Some(dam);
                }
            }
        }
        if let Ok(dam) = SqliteDamIndex::open_in_memory() {
            self.library.filters.dam_query_index = Some(dam.clone());
            return Some(dam);
        }
        None
    }

    /// Indexes missing EXIF metadata for all directory entries in the background, then refreshes DAM facets.
    pub fn spawn_dam_exif_indexer(&mut self, ctx: Option<&egui::Context>) {
        let Some(dam) = self.ensure_session_dam_for_worker() else {
            return;
        };

        let entries = self.library.directory_entries.clone();
        let ratings = self.library.photo_ratings.clone();
        let picks = self.library.photo_picks.clone();
        let labels = self.library.photo_labels.clone();
        let filter = self.library.filters.dam_filter.clone();
        let is_default_filter = filter == DamFilter::default();
        let tx = self.library.filters.dam_tx.clone();
        let ctx_opt = ctx.cloned();

        self.library.filters.dam_query_epoch += 1;
        let epoch = self.library.filters.dam_query_epoch;
        self.library.filters.dam_query_busy = true;

        std::thread::spawn(move || {
            for path in &entries {
                let mut needs_index = match dam.get_photo(path) {
                    Ok(Some(existing)) => existing.camera_model.eq_ignore_ascii_case("KP"),
                    _ => true,
                };
                if !needs_index
                    && rraw_storage::find_xmp_sidecar(path).is_some()
                    && dam.get_photo_keywords(path).is_ok_and(|k| k.is_empty())
                {
                    needs_index = true;
                }
                if needs_index {
                    let meta_opt = rraw_decode::exif::probe_photo_metadata(path).or_else(|| {
                        rraw_core::NoiseProfile::new(
                            [0.001; 3],
                            [0.0001; 3],
                            rraw_core::NoiseProfileSource::WaveletMadFallback,
                        )
                        .ok()
                        .map(|noise_profile| rraw_core::PhotoMetadata {
                            camera_make: String::new(),
                            camera_model: String::new(),
                            lens_model: None,
                            focal_length_mm: None,
                            aperture_f_number: None,
                            iso: None,
                            width: 0,
                            height: 0,
                            black_levels: [0.0; 4],
                            white_levels: [16383.0; 4],
                            cfa_pattern: rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
                            noise_profile,
                            vignette_handled_by_gainmap: false,
                            dng_warp_rectilinear: None,
                            rating: 0,
                            pick: rraw_core::PickStatus::Unflagged,
                            label: rraw_core::ColorLabel::None,
                            keywords: Vec::new(),
                        })
                    });
                    if let Some(mut meta) = meta_opt {
                        let loaded_sc = crate::sidecar::load_photo_sidecars_full(path);
                        if !loaded_sc.keywords.is_empty() {
                            meta.keywords = loaded_sc.keywords;
                        } else if let Some(xmp) = rraw_storage::read_xmp_sidecar(path) {
                            meta.keywords = xmp.keywords;
                            if loaded_sc.rating.is_none() {
                                if let Some(xr) = xmp.rating {
                                    meta.rating = xr;
                                }
                            }
                            if loaded_sc.color_label == rraw_core::ColorLabel::None {
                                if let Some(xl) = xmp.label {
                                    meta.label = xl;
                                }
                            }
                        }
                        if let Some(&r) = ratings.get(path) {
                            meta.rating = r;
                        }
                        if let Some(&p) = picks.get(path) {
                            meta.pick = p;
                        }
                        if let Some(&l) = labels.get(path) {
                            meta.label = l;
                        }
                        let _ = dam.index_photo(path, &meta);
                    }
                }
            }

            let cameras = dam.distinct_camera_models().unwrap_or_default();
            let lenses = dam.distinct_lens_models().unwrap_or_default();
            let keywords = dam.distinct_keywords().unwrap_or_default();
            let collections = dam.list_smart_collections().unwrap_or_default();
            let matched_paths = if is_default_filter {
                None
            } else {
                Some(
                    dam.query_filtered_paths(&filter)
                        .unwrap_or_default()
                        .into_iter()
                        .collect::<HashSet<PathBuf>>(),
                )
            };

            let _ = tx.send(DamQueryWorkerMsg {
                epoch,
                matched_paths,
                cameras,
                lenses,
                keywords,
                collections,
            });
            if let Some(c) = ctx_opt {
                c.request_repaint();
            }
        });
    }

    /// Dispatches a parameterized DAM query and facet refresh to a background worker thread.
    pub fn dispatch_dam_query(&mut self, ctx: Option<&egui::Context>) {
        self.library.filters.dam_query_epoch += 1;
        let epoch = self.library.filters.dam_query_epoch;
        let filter = self.library.filters.dam_filter.clone();
        let is_default_filter = filter == DamFilter::default();

        if is_default_filter {
            self.library.filters.dam_matched_paths = None;
        }

        let Some(dam) = self.ensure_session_dam_for_worker() else {
            self.library.filters.dam_query_busy = false;
            return;
        };

        self.library.filters.dam_query_busy = true;

        let tx = self.library.filters.dam_tx.clone();
        let ctx_opt = ctx.cloned();

        std::thread::spawn(move || {
            let cameras = dam.distinct_camera_models().unwrap_or_default();
            let lenses = dam.distinct_lens_models().unwrap_or_default();
            let keywords = dam.distinct_keywords().unwrap_or_default();
            let collections = dam.list_smart_collections().unwrap_or_default();
            let matched_paths = if is_default_filter {
                None
            } else {
                Some(
                    dam.query_filtered_paths(&filter)
                        .unwrap_or_default()
                        .into_iter()
                        .collect::<HashSet<PathBuf>>(),
                )
            };
            let _ = tx.send(DamQueryWorkerMsg {
                epoch,
                matched_paths,
                cameras,
                lenses,
                keywords,
                collections,
            });
            if let Some(c) = ctx_opt {
                c.request_repaint();
            }
        });
    }

    /// Drains pending DAM query results from the background worker channel.
    pub fn drain_dam_query_results(&mut self) {
        let mut collected = Vec::new();
        if let Ok(rx) = self.library.filters.dam_rx.try_lock() {
            while let Ok(msg) = rx.try_recv() {
                collected.push(msg);
            }
        }
        let mut matched_changed = false;
        let mut restore_filter_from_collection = false;
        for msg in collected {
            if msg.epoch == self.library.filters.dam_query_epoch {
                if self.library.filters.dam_matched_paths != msg.matched_paths {
                    matched_changed = true;
                }
                self.library.filters.dam_matched_paths = msg.matched_paths;
                self.library.filters.dam_available_cameras = msg.cameras;
                self.library.filters.dam_available_lenses = msg.lenses;
                self.library.filters.dam_available_keywords = msg.keywords;
                self.library.filters.smart_collections = msg.collections;
                self.library.filters.dam_query_busy = false;

                if let Some(active_id) = self.library.filters.active_smart_collection_id.as_deref()
                {
                    if self.library.filters.dam_filter == DamFilter::default() {
                        if let Some(sc) = self
                            .library
                            .filters
                            .smart_collections
                            .iter()
                            .find(|c| c.id == active_id)
                            .cloned()
                        {
                            if sc.filter != DamFilter::default() {
                                self.library.filters.dam_filter = sc.filter.clone();
                                self.library.filters.dam_iso_min_input =
                                    sc.filter.min_iso.map(|v| v.to_string()).unwrap_or_default();
                                self.library.filters.dam_iso_max_input =
                                    sc.filter.max_iso.map(|v| v.to_string()).unwrap_or_default();
                                self.library.filters.dam_keyword_input =
                                    sc.filter.keyword.clone().unwrap_or_default();
                                restore_filter_from_collection = true;
                            }
                        }
                    }
                }
            }
        }
        if restore_filter_from_collection {
            self.dispatch_dam_query(None);
        }
        if matched_changed {
            self.library.grid.scroll_filmstrip_to_active = true;
            self.library.grid.scroll_grid_to_active = true;
        }
    }

    /// Persists a smart collection into SQLite and refreshes the active DAM filter state.
    pub fn save_smart_collection(&mut self, name: &str, ctx: Option<&egui::Context>) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let id = format!(
            "sc-{}",
            trimmed
                .to_ascii_lowercase()
                .replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        );
        let sc = SmartCollection {
            id: id.clone(),
            name: trimmed.to_owned(),
            filter: self.library.filters.dam_filter.clone(),
        };
        let persistent_dam =
            if self.library.session_dam.is_none() && !self.library.session_read_only {
                self.library
                    .current_directory
                    .as_ref()
                    .and_then(|dir| SqliteDamIndex::open_session_database(dir).ok())
            } else {
                None
            };
        let target_dam = persistent_dam.or_else(|| self.ensure_session_dam_for_worker());
        if let Some(dam) = target_dam {
            if dam.upsert_smart_collection(&sc).is_ok() {
                if self.library.session_dam.is_none() {
                    self.library.filters.dam_query_index = Some(dam);
                }
                self.library.filters.active_smart_collection_id = Some(id.clone());
                self.layout_config.explorer.active_smart_collection_id = Some(id);
                self.layout_config.save();
                self.library.filters.new_collection_name.clear();
                self.spawn_dam_exif_indexer(ctx);
            }
        }
    }

    /// Deletes a smart collection from SQLite and refreshes the list.
    pub fn delete_smart_collection(&mut self, id: &str, ctx: Option<&egui::Context>) {
        if let Some(dam) = self.ensure_session_dam_for_worker() {
            if dam.delete_smart_collection(id).unwrap_or(false) {
                if self.library.filters.active_smart_collection_id.as_deref() == Some(id) {
                    self.library.filters.active_smart_collection_id = None;
                    self.layout_config.explorer.active_smart_collection_id = None;
                    self.layout_config.save();
                }
                self.dispatch_dam_query(ctx);
            }
        }
    }
}
