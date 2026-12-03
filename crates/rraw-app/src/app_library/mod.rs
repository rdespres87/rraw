#![forbid(unsafe_code)]

//! Library navigation, directory polling, DAM indexing, ratings, filtering, and RAW file opening for `RrawApp`.

use std::path::{Path, PathBuf};

use crate::app::RrawApp;
use crate::preview::*;
use crate::state::*;

mod culling;
mod dam_query;
mod navigation;

impl RrawApp {
    /// Initializes the global `library.db` (Option A) without creating per-folder `.rraw/cache.db`,
    /// preloads indexed ratings for `abs_dir`, and imports legacy `.rraw/cache.db` read-only if present.
    pub fn initialize_session_dam(&mut self, abs_dir: &Path) {
        self.library.session_dam = None;
        self.library.filters.dam_query_index = None;
        self.library.filters.active_smart_collection_id = self
            .layout_config
            .explorer
            .active_smart_collection_id
            .clone();
        self.library.session_read_only = self.layout_config.workspace.session_read_only
            || rraw_storage::is_path_read_only(abs_dir);

        if self.library.global_library.is_none() {
            let db_path_opt = self
                .library
                .custom_library_db_path
                .clone()
                .or_else(rraw_storage::default_library_db_path);
            if let Some(db_path) = db_path_opt {
                match rraw_storage::GlobalLibraryDb::open(&db_path) {
                    Ok(db) => self.library.global_library = Some(db),
                    Err(err) => eprintln!("Failed to open global library.db: {err}"),
                }
            }
        }

        if let Some(global) = &self.library.global_library {
            let legacy_db = abs_dir.join(".rraw").join("cache.db");
            if legacy_db.exists() && !self.layout_config.workspace.session_read_only {
                let _ = global.import_legacy_cache_db(&legacy_db);
            }

            if let Ok(rows) = global.query_folder_flags(abs_dir) {
                for row in rows {
                    if let Some(entry) = self
                        .library
                        .directory_entries
                        .iter()
                        .find(|p| rraw_storage::normalize_path_key(p) == row.raw_path)
                    {
                        self.library.photo_ratings.insert(entry.clone(), row.rating);
                        if row.pick_status != rraw_core::PickStatus::Unflagged {
                            self.library
                                .photo_picks
                                .insert(entry.clone(), row.pick_status);
                        }
                        if row.color_label != rraw_core::ColorLabel::None {
                            self.library
                                .photo_labels
                                .insert(entry.clone(), row.color_label);
                        }
                    }
                }
            }

            // Background sidecar scanner: streams `.rraw.json` ratings to filmstrip & global library.db
            let entries = self.library.directory_entries.clone();
            let tx = self.workers.dam_index_sender.clone();
            let epoch_handle = std::sync::Arc::clone(&self.workers.dam_index_epoch);
            let current_epoch = epoch_handle
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1);
            let global_clone = global.clone();
            let read_only = self.layout_config.workspace.session_read_only;
            std::thread::spawn(move || {
                for path in entries {
                    if epoch_handle.load(std::sync::atomic::Ordering::Acquire) != current_epoch {
                        break;
                    }
                    let sidecars = rraw_storage::SidecarPaths::from_raw_path(&path);
                    if sidecars.recipe_json.exists() {
                        let (_, rating_opt) = load_photo_sidecars(&path);
                        if let Some(rating) = rating_opt {
                            let _ = tx.send((path.clone(), rating));
                            if !read_only {
                                let _ = global_clone.upsert_rating(&path, rating, None, None);
                            }
                        }
                    }
                }
            });
        }

        self.spawn_dam_exif_indexer(None);
    }

    /// Dispatches a thumbnail generation request to background worker pool if not already loaded, pending, or failed.
    pub fn request_thumbnail(&mut self, path: PathBuf) {
        self.workers.request_thumbnail(path);
    }

    /// Changes the active directory in the file explorer and preloads sidecars.
    pub fn open_directory(&mut self, dir: &Path) {
        let abs_dir = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(dir))
                .unwrap_or_else(|_| dir.to_path_buf())
        };

        self.library.current_directory = Some(abs_dir.clone());
        self.compare.slots = [None, None, None, None];
        self.library.cleanup.pending_cleanup_plan = None;
        self.library.cleanup.last_cleanup_status = None;
        self.library.directory_entries = scan_directory_for_images(&abs_dir);
        self.library.refresh_subdirectories();
        self.library
            .filter_ignored_subdirectories(&self.layout_config.explorer.ignored_folder_patterns);

        if self.library.directory_entries.is_empty() {
            self.clear_loaded_photo();
            self.layout_config.explorer.last_open_photo = None;
        }
        self.workers
            .prune_thumbnails(&self.library.directory_entries);
        self.library.grid.scroll_filmstrip_to_active = true;
        crate::controllers::folder_tree::push_recent_folder(
            &mut self.layout_config.explorer.recent_folders,
            &abs_dir,
            8,
        );

        let raw_count = self
            .library
            .directory_entries
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(crate::preview::is_raw_extension)
            })
            .count();
        self.library.filters.raw_only_filter = self
            .layout_config
            .filters
            .raw_only_filter
            .unwrap_or(raw_count > 0);

        // Track last opened directory in persistent layout configuration
        self.layout_config.explorer.last_open_directory = Some(abs_dir.clone());
        self.layout_config.save();

        // 1. Open SQLite session database (creates .rraw/cache.db) with WAL pragmas and preload Frame-0 ratings
        self.initialize_session_dam(&abs_dir);

        // Only preload sidecar synchronously for the currently active photo (if in this directory).
        // Other photos in the folder have their ratings streamed asynchronously by `spawn_directory_indexer`
        // and their full `.rraw.json` recipes loaded lazily on demand.
        if let Some(active_path) = self
            .session
            .loaded_photo
            .as_ref()
            .map(|p| p.path.clone())
            .or_else(|| self.layout_config.explorer.last_open_photo.clone())
        {
            if active_path.parent() == Some(abs_dir.as_path()) {
                let (grading_opt, rating_opt) = load_photo_sidecars(&active_path);
                if let Some(g) = grading_opt {
                    self.library.photo_gradings.insert(active_path.clone(), g);
                }
                if let Some(r) = rating_opt {
                    self.library.photo_ratings.insert(active_path, r);
                }
            }
        }

        self.status_message = format!(
            "Directory: {} ({} photos found)",
            abs_dir.display(),
            self.library.directory_entries.len()
        );
    }

    /// Polls the currently open directory for newly added or deleted image files without requiring a manual folder reopen.
    pub fn poll_current_directory_changes(&mut self) -> bool {
        let Some(dir) = self.library.current_directory.clone() else {
            return false;
        };
        let mut latest = self.library.directory_entries.clone();
        if !sync_directory_entries(&dir, &mut latest) {
            return false;
        }

        for path in &latest {
            if !self.library.directory_entries.contains(path) {
                let (grading_opt, rating_opt) = load_photo_sidecars(path);
                if let Some(g) = grading_opt {
                    self.library.photo_gradings.insert(path.clone(), g);
                }
                if let Some(r) = rating_opt {
                    self.library.photo_ratings.insert(path.clone(), r);
                }
            }
        }
        self.library
            .selection
            .selected_photos
            .retain(|p| latest.contains(p));
        self.library.directory_entries = latest;
        self.library.refresh_subdirectories();
        true
    }

    /// Triggers background prefetching of immediate adjacent photos (+1, -1) for instant switching.
    pub fn trigger_prefetch(&self, around_path: &Path) {
        if let Some(pos) = self
            .library
            .directory_entries
            .iter()
            .position(|p| p == around_path)
        {
            let mut candidates = Vec::with_capacity(2);
            if pos + 1 < self.library.directory_entries.len() {
                candidates.push(self.library.directory_entries[pos + 1].clone());
            }
            if pos > 0 {
                candidates.push(self.library.directory_entries[pos - 1].clone());
            }

            for path in candidates {
                if !self.photo_cache.iter().any(|e| e.path == path) {
                    let req = self.workers.decode_coordinator.create_request(path, true);
                    let _ = self.workers.decode_req_tx.send(req);
                }
            }
        }
    }
}
