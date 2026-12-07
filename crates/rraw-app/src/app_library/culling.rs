#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::app::RrawApp;
use crate::i18n::Key;
use crate::state::*;

impl RrawApp {
    /// Returns the number of photos in `directory_entries` with rating >= `min_stars`.
    pub fn count_photos_with_min_rating(&self, min_stars: u8) -> usize {
        self.library
            .directory_entries
            .iter()
            .filter(|p| {
                let rating = self.library.photo_ratings.get(*p).copied().unwrap_or(0);
                rating >= min_stars
            })
            .count()
    }

    /// Returns the number of photos in `directory_entries` with 0 stars (unrated).
    pub fn count_photos_unrated(&self) -> usize {
        self.library
            .directory_entries
            .iter()
            .filter(|p| {
                let rating = self.library.photo_ratings.get(*p).copied().unwrap_or(0);
                rating == 0
            })
            .count()
    }

    /// Toggles both clipping warning layers together (`J` shortcut).
    pub fn toggle_clipping_overlay(&mut self) {
        let enable = !self.viewport.clipping_overlay.is_active();
        self.viewport.clipping_overlay = crate::view_tools::ClippingOverlay {
            shadows: enable,
            highlights: enable,
        };
        self.session.needs_preview_update = true;
    }

    /// Handles the Escape key press hierarchically:
    /// 1. Closes open modal dialogs (shortcuts cheat sheet, export dialog).
    /// 2. Deactivates active interactive viewport tools (crop editing, perspective lines, brush mask).
    /// 3. Clears the filmstrip batch selection if no dialog or tool is active.
    ///
    /// Returns `true` if an active dialog, tool, or selection was dismissed.
    pub fn handle_escape_key(&mut self) -> bool {
        if self.export.show_about_dialog {
            self.export
                .close_dialog(crate::controllers::export::ActiveModalDialog::About);
            true
        } else if self.export.show_models_dialog {
            self.export
                .close_dialog(crate::controllers::export::ActiveModalDialog::Models);
            true
        } else if self.export.show_shortcuts_dialog {
            self.export
                .close_dialog(crate::controllers::export::ActiveModalDialog::Shortcuts);
            true
        } else if self.export.show_export_dialog {
            self.export
                .close_dialog(crate::controllers::export::ActiveModalDialog::Export);
            true
        } else if self.viewport.crop.is_editing {
            self.viewport.crop.is_editing = false;
            self.viewport.crop.drag_handle = CropDragHandle::None;
            self.status_message = self.t(Key::EscapeCropDeactivated).to_string();
            true
        } else if self.viewport.geometry_tools.horizon_active {
            self.viewport.geometry_tools.horizon_active = false;
            self.viewport.geometry_tools.horizon_start_point = None;
            self.status_message = self.t(Key::EscapeHorizonDeactivated).to_string();
            true
        } else if self.viewport.geometry_tools.parallel_phase != ParallelToolPhase::Inactive {
            self.viewport.geometry_tools.parallel_phase = ParallelToolPhase::Inactive;
            self.viewport.geometry_tools.parallel_line1 = None;
            self.viewport.geometry_tools.parallel_line2 = None;
            self.viewport.geometry_tools.parallel_drag_start = None;
            self.status_message = self.t(Key::EscapePerspectiveDeactivated).to_string();
            true
        } else if self.session.grading.masks.active_brush_mask_idx.is_some() {
            self.session.grading.masks.active_brush_mask_idx = None;
            self.status_message = self.t(Key::EscapeBrushDeactivated).to_string();
            true
        } else if self.session.grading.masks.active_lasso_mask_idx.is_some() {
            self.session.grading.masks.active_lasso_mask_idx = None;
            self.status_message = self.t(Key::EscapeBrushDeactivated).to_string();
            true
        } else if self.session.grading.masks.spot_tool_active {
            self.session.grading.masks.spot_tool_active = false;
            self.status_message = self.t(Key::EscapeSpotDeactivated).to_string();
            true
        } else if !self.library.selection.selected_photos.is_empty() {
            let prev = self.library.selection.selected_photos.len();
            self.library.selection.selected_photos.clear();
            self.status_message = self.t(Key::EscapeSelectionReset).to_string();
            prev > 0
        } else {
            false
        }
    }

    /// Drains pending background DAM session indexing updates (bounded to max_events to preserve 120 FPS).
    pub fn drain_dam_indexing_events(&mut self, max_events: usize) -> usize {
        let mut drained = 0;
        while drained < max_events {
            match self.workers.dam_index_receiver.try_recv() {
                Ok((path, rating)) => {
                    self.library.photo_ratings.insert(path, rating);
                    drained += 1;
                }
                Err(_) => break,
            }
        }
        drained
    }

    /// Sets the rating (0 to 5) of the currently loaded photo and persists to `.rraw.json` and SQLite session DAM.
    pub fn set_current_photo_rating(&mut self, rating: u8) {
        if let Some(photo) = &mut self.session.loaded_photo {
            let path = photo.path.clone();
            self.set_photo_rating_for_path(&path, rating);
            self.prune_selection_to_active_filter();
        }
    }

    /// Sets the rating of any photo in the library, persisting to `.rraw.json` and asynchronously
    /// enqueueing the SQLite session DAM update off the UI thread.
    pub fn set_photo_rating_for_path(&mut self, photo_path: &Path, rating: u8) {
        self.library
            .photo_ratings
            .insert(photo_path.to_path_buf(), rating);

        if let Some(photo) = &mut self.session.loaded_photo {
            if photo.path == photo_path {
                photo.rating = rating;
            }
        }
        if let Some(entry) = self.photo_cache.iter_mut().find(|e| e.path == photo_path) {
            entry.photo_view.rating = rating;
        }

        // Save lazily to adjacent .rraw/<photo>.rraw.json (respecting SessionReadOnly)
        let grading = self
            .library
            .photo_gradings
            .get(photo_path)
            .cloned()
            .unwrap_or_else(|| self.session.grading.clone());
        let pick = self
            .library
            .photo_picks
            .get(photo_path)
            .copied()
            .unwrap_or_default();
        let label = self
            .library
            .photo_labels
            .get(photo_path)
            .copied()
            .unwrap_or_default();
        save_photo_sidecars_lazy_with_flags(
            photo_path,
            &grading,
            rating,
            pick,
            label,
            self.library.session_read_only,
        );

        // Upsert to global library.db via single-writer channel (unless user-enforced read-only)
        if !self.layout_config.workspace.session_read_only {
            if let Some(global) = &self.library.global_library {
                let _ = global.upsert_rating(photo_path, rating, None, None);
            }
        }
        if let Some(dam) = &self.library.session_dam {
            self.workers
                .enqueue_dam_rating_update(dam.clone(), photo_path.to_path_buf(), rating);
        }

        let star_text = if rating > 0 {
            "★".repeat(rating as usize)
        } else {
            "Unrated".to_string()
        };
        self.status_message = format!(
            "Rated {}: {} (Saved to .rraw.json & session DAM)",
            photo_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("photo"),
            star_text
        );
    }

    /// Applies `pick` to all selected photos, or to the loaded photo if none selected.
    pub fn set_current_photo_pick(&mut self, pick: rraw_core::PickStatus) {
        if self.library.selection.selected_photos.is_empty() {
            if let Some(photo) = &self.session.loaded_photo {
                let path = photo.path.clone();
                self.set_photo_pick_for_path(&path, pick);
            }
        } else {
            let paths: Vec<PathBuf> = self
                .library
                .selection
                .selected_photos
                .iter()
                .cloned()
                .collect();
            for p in paths {
                self.set_photo_pick_for_path(&p, pick);
            }
        }
        self.prune_selection_to_active_filter();
    }

    /// Sets pick status for `photo_path`, persisting lazily to `.rraw.json` and `library.db`.
    pub fn set_photo_pick_for_path(&mut self, photo_path: &Path, pick: rraw_core::PickStatus) {
        self.library
            .photo_picks
            .insert(photo_path.to_path_buf(), pick);
        let rating = self
            .library
            .photo_ratings
            .get(photo_path)
            .copied()
            .unwrap_or(0);
        let label = self
            .library
            .photo_labels
            .get(photo_path)
            .copied()
            .unwrap_or_default();
        let grading = self
            .library
            .photo_gradings
            .get(photo_path)
            .cloned()
            .unwrap_or_else(|| self.session.grading.clone());
        save_photo_sidecars_lazy_with_flags(
            photo_path,
            &grading,
            rating,
            pick,
            label,
            self.library.session_read_only,
        );
        if !self.layout_config.workspace.session_read_only {
            if let Some(global) = &self.library.global_library {
                let _ = global.upsert_rating(photo_path, rating, Some(pick), None);
            }
        }
        let name = photo_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo");
        self.status_message = format!("{name}: {pick:?}");
    }

    /// Applies `label` to all selected photos, or to the loaded photo if none selected.
    pub fn set_current_photo_label(&mut self, label: rraw_core::ColorLabel) {
        if self.library.selection.selected_photos.is_empty() {
            if let Some(photo) = &self.session.loaded_photo {
                let path = photo.path.clone();
                self.set_photo_label_for_path(&path, label);
            }
        } else {
            let paths: Vec<PathBuf> = self
                .library
                .selection
                .selected_photos
                .iter()
                .cloned()
                .collect();
            for p in paths {
                self.set_photo_label_for_path(&p, label);
            }
        }
        self.prune_selection_to_active_filter();
    }

    /// Sets color label for `photo_path`, persisting lazily to `.rraw.json` and `library.db`.
    pub fn set_photo_label_for_path(&mut self, photo_path: &Path, label: rraw_core::ColorLabel) {
        self.library
            .photo_labels
            .insert(photo_path.to_path_buf(), label);
        let rating = self
            .library
            .photo_ratings
            .get(photo_path)
            .copied()
            .unwrap_or(0);
        let pick = self
            .library
            .photo_picks
            .get(photo_path)
            .copied()
            .unwrap_or_default();
        let grading = self
            .library
            .photo_gradings
            .get(photo_path)
            .cloned()
            .unwrap_or_else(|| self.session.grading.clone());
        save_photo_sidecars_lazy_with_flags(
            photo_path,
            &grading,
            rating,
            pick,
            label,
            self.library.session_read_only,
        );
        if !self.layout_config.workspace.session_read_only {
            if let Some(global) = &self.library.global_library {
                let _ = global.upsert_rating(photo_path, rating, None, Some(label));
            }
        }
        let name = photo_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo");
        self.status_message = format!("{name}: {label:?}");
    }

    /// Returns the number of photos in `directory_entries` matching `pick`.
    #[must_use]
    pub fn count_photos_by_pick(&self, pick: rraw_core::PickStatus) -> usize {
        self.library
            .directory_entries
            .iter()
            .filter(|p| {
                self.library
                    .photo_picks
                    .get(*p)
                    .copied()
                    .unwrap_or_default()
                    == pick
            })
            .count()
    }

    /// Returns the number of photos in `directory_entries` matching `label`.
    #[must_use]
    pub fn count_photos_by_label(&self, label: rraw_core::ColorLabel) -> usize {
        self.library
            .directory_entries
            .iter()
            .filter(|p| {
                self.library
                    .photo_labels
                    .get(*p)
                    .copied()
                    .unwrap_or_default()
                    == label
            })
            .count()
    }
}
