#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::app::RrawApp;
use crate::preview::*;
use crate::state::*;

impl RrawApp {
    /// Checks if a file path matches the currently active filmstrip/grid filters.
    #[must_use]
    pub fn matches_active_filter(&self, path: &Path) -> bool {
        let rating = self.library.photo_ratings.get(path).copied().unwrap_or(0);
        let rating_match = self.library.filters.rating_filter.matches(rating);
        let pick = self
            .library
            .photo_picks
            .get(path)
            .copied()
            .unwrap_or_default();
        let pick_match = self.library.filters.pick_filter.matches(pick);
        let label = self
            .library
            .photo_labels
            .get(path)
            .copied()
            .unwrap_or_default();
        let label_match = color_label_matches(self.library.filters.label_filter, label);
        let raw_match = !self.library.filters.raw_only_filter
            || path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(crate::preview::is_raw_extension);
        let dam_match = self
            .library
            .filters
            .dam_matched_paths
            .as_ref()
            .is_none_or(|matched| matched.contains(path));
        rating_match && pick_match && label_match && raw_match && dam_match
    }

    /// Clears all loaded photo state and resets decoding/preview flags.
    pub fn clear_loaded_photo(&mut self) {
        self.workers.is_decoding = false;
        self.session.loaded_photo = None;
        self.session.base_preview = None;
        self.session.cached_cfa = None;
        self.session.cached_linear_rgb = None;
        self.session.preview_texture = None;
        self.session.original_texture = None;
        self.session.needs_preview_update = false;
    }

    /// Opens the first filtered entry, or clears the loaded photo if none exists.
    pub fn open_first_filtered_or_clear(&mut self) {
        if let Some(first) = self.first_filtered_entry() {
            self.open_raw_file(&first);
        } else {
            self.clear_loaded_photo();
        }
    }

    /// Returns the nearest remaining filtered entry after `current` (falling back to the
    /// closest preceding filtered entry, or `first_filtered_entry` if `current` is absent).
    #[must_use]
    pub fn next_filtered_entry_after(&self, current: &Path) -> Option<PathBuf> {
        let Some(pos) = self
            .library
            .directory_entries
            .iter()
            .position(|p| p == current)
        else {
            return self.first_filtered_entry();
        };
        let entries = &self.library.directory_entries;
        entries
            .get(pos + 1..)
            .unwrap_or_default()
            .iter()
            .find(|p| self.matches_active_filter(p))
            .or_else(|| {
                entries
                    .get(..pos)
                    .unwrap_or_default()
                    .iter()
                    .rev()
                    .find(|p| self.matches_active_filter(p))
            })
            .cloned()
    }

    /// Returns the first photo in `directory_entries` that satisfies active filmstrip filters.
    #[must_use]
    pub fn first_filtered_entry(&self) -> Option<PathBuf> {
        self.library
            .directory_entries
            .iter()
            .find(|p| self.matches_active_filter(p))
            .cloned()
    }

    /// Navigates relative to the current photo in the filtered filmstrip.
    pub fn navigate_relative(&mut self, delta: isize) {
        self.navigate_relative_with_shift(delta, false);
    }

    fn filtered_navigation_entries(&self) -> Vec<PathBuf> {
        if self.library.grid.view_mode == AppViewMode::Grid && self.library.grid.federated_mode {
            self.library
                .grid
                .federated_entries
                .iter()
                .map(|e| PathBuf::from(&e.raw_path))
                .collect()
        } else {
            self.library
                .directory_entries
                .iter()
                .filter(|p| self.matches_active_filter(p))
                .cloned()
                .collect()
        }
    }

    fn open_nav_target(&mut self, target: &Path) {
        if self.library.grid.view_mode == AppViewMode::Grid && self.library.grid.federated_mode {
            if let Some(parent) = target.parent() {
                if self.library.current_directory.as_deref() != Some(parent) {
                    self.open_directory(parent);
                }
            }
        }
        self.open_raw_file(target);
    }

    /// Navigates relative to current photo with optional Shift-range selection extension.
    pub fn navigate_relative_with_shift(&mut self, delta: isize, shift: bool) {
        let filtered = self.filtered_navigation_entries();

        if filtered.is_empty() {
            return;
        }

        let current_path = self.session.loaded_photo.as_ref().map(|p| &p.path).or(self
            .layout_config
            .explorer
            .last_open_photo
            .as_ref());
        let current_idx = current_path
            .and_then(|cp| {
                let norm = rraw_storage::normalize_path_key(cp);
                filtered
                    .iter()
                    .position(|p| p == cp || rraw_storage::normalize_path_key(p) == norm)
            })
            .unwrap_or(0);

        let new_idx = (current_idx as isize + delta).rem_euclid(filtered.len() as isize) as usize;
        let target = filtered[new_idx].clone();

        if shift {
            let anchor = self
                .library
                .selection
                .last_selected_index
                .unwrap_or(current_idx);
            let min_i = anchor.min(new_idx);
            let max_i = anchor.max(new_idx);
            for i in min_i..=max_i {
                if let Some(p) = filtered.get(i) {
                    self.library.selection.selected_photos.insert(p.clone());
                }
            }
        } else {
            self.library.selection.last_selected_index = Some(new_idx);
        }

        self.library.grid.scroll_filmstrip_to_active = true;
        self.library.grid.scroll_grid_to_active = true;
        self.open_nav_target(&target);
    }

    /// Navigate the grid vertically by `row_delta` rows, optionally extending selection with `shift`.
    pub fn navigate_grid_vertical(&mut self, row_delta: isize, shift: bool) {
        let filtered = self.filtered_navigation_entries();
        if filtered.is_empty() {
            return;
        }
        let cols = self.library.grid.grid_cols.max(1);
        let current_idx = self
            .session
            .loaded_photo
            .as_ref()
            .map(|p| &p.path)
            .or(self.layout_config.explorer.last_open_photo.as_ref())
            .and_then(|cp| {
                let norm = rraw_storage::normalize_path_key(cp);
                filtered
                    .iter()
                    .position(|p| p == cp || rraw_storage::normalize_path_key(p) == norm)
            })
            .unwrap_or(0);
        let new_idx = if row_delta < 0 {
            let step = row_delta.unsigned_abs().saturating_mul(cols);
            if current_idx >= step {
                current_idx - step
            } else {
                return;
            }
        } else if row_delta > 0 {
            let step = (row_delta as usize).saturating_mul(cols);
            let target = current_idx.saturating_add(step);
            if target < filtered.len() {
                target
            } else if current_idx / cols < (filtered.len() - 1) / cols {
                filtered.len() - 1
            } else {
                return;
            }
        } else {
            return;
        };
        self.navigate_to_filtered_index(new_idx, shift);
    }

    /// Navigates directly to an absolute index in the filtered filmstrip (e.g. 0 for Home, usize::MAX for End).
    pub fn navigate_to_filtered_index(&mut self, index: usize, shift: bool) {
        let filtered = self.filtered_navigation_entries();

        if filtered.is_empty() {
            return;
        }

        let new_idx = index.min(filtered.len() - 1);
        let target = filtered[new_idx].clone();

        if shift {
            let current_path = self.session.loaded_photo.as_ref().map(|p| &p.path).or(self
                .layout_config
                .explorer
                .last_open_photo
                .as_ref());
            let current_idx = current_path
                .and_then(|cp| {
                    let norm = rraw_storage::normalize_path_key(cp);
                    filtered
                        .iter()
                        .position(|p| p == cp || rraw_storage::normalize_path_key(p) == norm)
                })
                .unwrap_or(0);
            let anchor = self
                .library
                .selection
                .last_selected_index
                .unwrap_or(current_idx);
            let min_i = anchor.min(new_idx);
            let max_i = anchor.max(new_idx);
            for i in min_i..=max_i {
                if let Some(p) = filtered.get(i) {
                    self.library.selection.selected_photos.insert(p.clone());
                }
            }
        } else {
            self.library.selection.last_selected_index = Some(new_idx);
        }

        self.library.grid.scroll_filmstrip_to_active = true;
        self.open_nav_target(&target);
    }

    /// Inserts an entry into the LRU photo cache, enforcing both count and byte-budget limits.
    pub fn insert_cached_photo(&mut self, entry: CachedPhotoEntry) {
        if let Some(pos) = self.photo_cache.iter().position(|e| e.path == entry.path) {
            self.photo_cache.remove(pos);
        }

        // Memory budget: 800 MB default RAM budget for cached RAWs (~4-5x 45MP uncompressed images)
        const MAX_PHOTO_CACHE_BYTES: usize = 800_000_000;
        const MAX_PHOTO_CACHE_ENTRIES: usize = 10;

        self.photo_cache.insert(0, entry);

        while self.photo_cache.len() > MAX_PHOTO_CACHE_ENTRIES {
            self.photo_cache.pop();
        }

        let mut total_bytes: usize = self
            .photo_cache
            .iter()
            .map(|e| e.memory_footprint_bytes())
            .sum();
        while total_bytes > MAX_PHOTO_CACHE_BYTES && self.photo_cache.len() > 1 {
            if let Some(evicted) = self.photo_cache.pop() {
                total_bytes = total_bytes.saturating_sub(evicted.memory_footprint_bytes());
            } else {
                break;
            }
        }
    }

    /// Decodes and loads a RAW file at `path`, utilizing in-memory MRU cache or async worker thread.
    pub fn open_raw_file(&mut self, path: &Path) {
        self.library.grid.scroll_filmstrip_to_active = true;
        self.library.grid.scroll_grid_to_active = true;
        let abs_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };

        // Automatically populate filmstrip with all photos in parent folder
        if let Some(parent) = abs_path.parent() {
            if !parent.as_os_str().is_empty()
                && self.library.current_directory.as_deref() != Some(parent)
            {
                self.open_directory(parent);
            }
        }

        // If explicitly opening a non-RAW image (e.g. PNG / JPG via dialog or CLI), disable raw-only filter so it appears in filmstrip
        let is_raw = abs_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(crate::preview::is_raw_extension);
        if !is_raw && self.library.filters.raw_only_filter {
            self.library.filters.raw_only_filter = false;
            self.layout_config.filters.raw_only_filter = Some(false);
            self.layout_config.save();
        }

        // Track last opened photo and directory in persistent layout configuration
        self.layout_config.explorer.last_open_photo = Some(abs_path.clone());
        if let Some(parent) = abs_path.parent() {
            if parent.is_dir() {
                self.layout_config.explorer.last_open_directory = Some(parent.to_path_buf());
            }
        }
        self.layout_config.save();

        // Flush current photo's grading only if the user actually modified it
        if self.session.sidecar_dirty {
            self.save_current_photo_sidecar();
        }
        self.session.clear_history();

        // Reset zoom & pan and active canvas tools on new photo open
        self.activate_canvas_tool(crate::controllers::viewport::ActiveCanvasTool::None);
        self.viewport.camera.zoom_level = 0.0;
        self.viewport.camera.pan_offset = egui::Vec2::ZERO;
        self.session.original_texture = None;
        self.session.is_comparing_original = false;

        // Check sidecars on disk first
        let loaded_sidecar = crate::sidecar::load_photo_sidecars_full(&abs_path);
        let disk_grading = loaded_sidecar.grading;
        let disk_rating = loaded_sidecar.rating;
        if let Some(r) = disk_rating {
            self.library.photo_ratings.insert(abs_path.clone(), r);
        }
        if let Some(g) = disk_grading.as_ref() {
            self.library
                .photo_gradings
                .insert(abs_path.clone(), g.clone());
        }
        self.session.snapshots = loaded_sidecar.snapshots;
        self.session.virtual_copies = loaded_sidecar.virtual_copies;
        self.session.active_virtual_copy = loaded_sidecar.active_virtual_copy;
        self.session.master_recipe = loaded_sidecar.master_recipe;
        if !loaded_sidecar.keywords.is_empty() {
            self.library
                .photo_keywords
                .insert(abs_path.clone(), loaded_sidecar.keywords);
        } else if !self.library.photo_keywords.contains_key(&abs_path) {
            if let Some(xmp) = rraw_storage::read_xmp_sidecar(&abs_path) {
                if !xmp.keywords.is_empty() {
                    self.library
                        .photo_keywords
                        .insert(abs_path.clone(), xmp.keywords);
                }
                if disk_rating.is_none() {
                    if let Some(xr) = xmp.rating {
                        self.library.photo_ratings.insert(abs_path.clone(), xr);
                    }
                }
                if loaded_sidecar.color_label == rraw_core::ColorLabel::None {
                    if let Some(xl) = xmp.label {
                        if xl != rraw_core::ColorLabel::None {
                            self.library.photo_labels.insert(abs_path.clone(), xl);
                        }
                    }
                }
            }
        }

        // Check if photo is already cached in memory for instantaneous 0 ms switching
        if let Some(pos) = self
            .photo_cache
            .iter()
            .position(|entry| entry.path == abs_path)
        {
            let mut entry = self.photo_cache.remove(pos);
            if let Some(&rating) = self.library.photo_ratings.get(&abs_path) {
                entry.photo_view.rating = rating;
            }
            self.session.loaded_photo = Some(entry.photo_view.clone());
            self.session.base_preview = Some(entry.base_preview.clone());
            self.session.base_preview_demosaic = rraw_core::DemosaicMethod::EdgeAwareAdaptive;
            self.session.in_flight_demosaic = None;
            self.session.cached_cfa = Some(entry.cfa.clone());
            self.session.cached_linear_rgb = entry.linear_rgb.clone();
            self.session.original_texture = None;

            // Restore per-photo grading state (preferring disk sidecar if present)
            if let Some(g) = disk_grading {
                self.session.grading = g;
                self.session.current_preset = self.session.grading.preset;
            } else if let Some(saved) = self.library.photo_gradings.get(&abs_path) {
                self.session.grading = saved.clone();
                self.session.current_preset = self.session.grading.preset;
            } else {
                self.session.grading = DarkroomGradingState::default();
                self.session.current_preset = GradingPreset::AsShot;
            }

            self.status_message = format!("Loaded (cached) {}", entry.photo_view.camera_model);
            self.session.needs_preview_update = true;
            self.workers.is_decoding = false;
            self.insert_cached_photo(entry);
            self.trigger_prefetch(&abs_path);
            return;
        }

        let file_name = abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("RAW")
            .to_string();

        self.status_message = format!("Decoding {}...", file_name);
        self.clear_loaded_photo();
        self.workers.is_decoding = true;

        let req = self
            .workers
            .decode_coordinator
            .create_request(abs_path, false);
        let _ = self.workers.decode_req_tx.send(req);
    }
}
