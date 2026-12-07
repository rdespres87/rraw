use std::path::{Path, PathBuf};

use crate::preview::*;
use crate::state::*;

use super::RrawApp;

impl RrawApp {
    /// Updates the main viewport texture and histogram from the active base preview.
    pub fn update_preview_textures(&mut self, ctx: &egui::Context) {
        if let Some(base) = &self.session.base_preview {
            let (mut preview, hist, _timing, backend) = self.gpu_engine.render_preview_profiled(
                base,
                &self.session.grading,
                self.layout_config.workspace.gpu_preview_enabled,
            );
            self.active_preview_backend = backend;

            // Dynamically update the active filmstrip thumbnail with live grading and crop
            if let Some(photo) = &self.session.loaded_photo {
                let thumb_img = create_thumbnail_from_preview(
                    &preview,
                    &self.session.grading,
                    THUMBNAIL_MAX_W,
                    THUMBNAIL_MAX_H,
                );
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(&photo.path) {
                    tex.set(thumb_img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", photo.path.display()),
                        thumb_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers
                        .thumbnail_textures
                        .insert(photo.path.clone(), tex);
                }
            }

            // Clipping warnings are painted after the thumbnail so the filmstrip stays clean.
            crate::view_tools::apply_clipping_overlay(
                &mut preview.pixels,
                self.viewport.clipping_overlay,
            );

            if let Some(tex) = &mut self.session.preview_texture {
                if tex.name() == "raw_preview" {
                    tex.set(preview, egui::TextureOptions::LINEAR);
                } else {
                    self.session.preview_texture = Some(ctx.load_texture(
                        "raw_preview",
                        preview,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            } else {
                self.session.preview_texture =
                    Some(ctx.load_texture("raw_preview", preview, egui::TextureOptions::LINEAR));
            }
            self.viewport.histogram = hist;

            if self.session.original_texture.is_none() {
                let untouched = DarkroomGradingState::untouched_raw();
                let (orig_preview, _) = render_preview_from_base(base, &untouched);
                self.session.original_texture = Some(ctx.load_texture(
                    "raw_original",
                    orig_preview,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.session.needs_preview_update = false;
    }

    /// Persists current photo grading, rating, snapshots, and virtual copies to `.rraw/<photo>.rraw.json` and memory cache.
    pub fn save_current_photo_sidecar(&mut self) {
        if let Some(photo) = &self.session.loaded_photo {
            let rating = self
                .library
                .photo_ratings
                .get(&photo.path)
                .copied()
                .unwrap_or(photo.rating);
            let pick_status = self
                .library
                .photo_picks
                .get(&photo.path)
                .copied()
                .unwrap_or(rraw_core::PickStatus::Unflagged);
            let color_label = self
                .library
                .photo_labels
                .get(&photo.path)
                .copied()
                .unwrap_or(rraw_core::ColorLabel::None);
            self.library
                .photo_gradings
                .insert(photo.path.clone(), self.session.grading.clone());
            if !self.library.session_read_only {
                let history = crate::sidecar::SidecarHistoryRef {
                    snapshots: &self.session.snapshots,
                    virtual_copies: &self.session.virtual_copies,
                    active_virtual_copy: self.session.active_virtual_copy,
                    master_recipe: self.session.master_recipe.as_deref(),
                    keywords: self
                        .library
                        .photo_keywords
                        .get(&photo.path)
                        .map(Vec::as_slice),
                };
                crate::sidecar::save_photo_sidecars_with_history(
                    &photo.path,
                    &self.session.grading,
                    rating,
                    pick_status,
                    color_label,
                    history,
                );
            }
            self.session.sidecar_dirty = false;
        }
    }

    /// Records the current grading state onto the session's bounded Undo stack before a discrete mutation.
    pub fn record_undo_snapshot(&mut self) {
        self.session.record_undo_snapshot();
    }

    /// Notifies the session that grading parameters were modified during a UI frame,
    /// coalescing continuous drag frames into a single Undo snapshot and deferring disk `fsync` until pointer release.
    pub fn notify_grading_edited(&mut self, pre_edit: DarkroomGradingState, pointer_down: bool) {
        self.session.notify_grading_edited(pre_edit, pointer_down);
        self.sync_active_photo_grading_cache();
    }

    /// Notifies the session of an overlay-only edit (e.g. interactive crop box dragging),
    /// recording Undo/sidecar state without forcing a preview texture rebuild on every frame.
    pub fn notify_grading_edited_deferred_preview(
        &mut self,
        pre_edit: DarkroomGradingState,
        pointer_down: bool,
    ) {
        self.session
            .notify_grading_edited_deferred_preview(pre_edit, pointer_down);
        self.sync_active_photo_grading_cache();
    }

    pub(crate) fn sync_active_photo_grading_cache(&mut self) {
        if let Some(photo) = &self.session.loaded_photo {
            self.library
                .photo_gradings
                .insert(photo.path.clone(), self.session.grading.clone());
        }
    }

    /// Flushes pending sidecar changes to disk once pointer dragging has stopped (`pointer_down == false`).
    /// Returns `true` if sidecars were flushed to disk during this call.
    pub fn flush_dirty_sidecar_if_idle(&mut self, pointer_down: bool) -> bool {
        if pointer_down {
            return false;
        }
        self.session.is_continuous_drag_active = false;
        if !self.session.sidecar_dirty {
            return false;
        }
        self.session.sidecar_dirty = false;
        self.save_current_photo_sidecar();
        true
    }

    /// Restores the most recent Undo snapshot (`Cmd+Z`), updating memory cache and sidecars.
    pub fn undo_grading(&mut self) -> bool {
        if !self.session.undo() {
            return false;
        }
        self.save_current_photo_sidecar();
        self.status_message = crate::i18n::tc(self.lang(), "Undo.Status").to_string();
        true
    }

    /// Re-applies the most recent Redo snapshot (`Cmd+Shift+Z`), updating memory cache and sidecars.
    pub fn redo_grading(&mut self) -> bool {
        if !self.session.redo() {
            return false;
        }
        self.save_current_photo_sidecar();
        self.status_message = crate::i18n::tc(self.lang(), "Redo.Status").to_string();
        true
    }

    /// Resolves the active photograph path even while an async RAW decode is still in flight.
    fn resolve_active_photo_path(&self) -> Option<PathBuf> {
        self.session
            .loaded_photo
            .as_ref()
            .map(|p| p.path.clone())
            .or_else(|| {
                if self.workers.is_decoding {
                    self.layout_config.explorer.last_open_photo.clone()
                } else {
                    None
                }
            })
    }

    /// Copies the active (or single-selected in Grid) photo's grading parameters into the clipboard.
    pub fn copy_active_recipe(&mut self) {
        if self.library.grid.view_mode == crate::state::AppViewMode::Grid
            && self.library.selection.selected_photos.len() == 1
        {
            if let Some(selected) = self
                .library
                .selection
                .selected_photos
                .iter()
                .next()
                .cloned()
            {
                self.copy_recipe_for_path(&selected);
                return;
            }
        }
        if self.session.loaded_photo.is_some() {
            let clipboard = GradingRecipeClipboard::from_grading(&self.session.grading);
            let summary = clipboard.summary(self.lang());
            self.library.selection.recipe_clipboard = Some(clipboard);
            self.status_message = format!("📋 Rendu copié dans le presse-papiers ({summary})");
        } else if let Some(path) = self.resolve_active_photo_path() {
            self.copy_recipe_for_path(&path);
        } else if let Some(selected) = self
            .library
            .selection
            .selected_photos
            .iter()
            .next()
            .cloned()
        {
            self.copy_recipe_for_path(&selected);
        } else {
            self.status_message = "Presse-papiers : aucune photo active à copier".to_string();
        }
    }

    /// Copies the color & tone grading parameters for a specific photograph path.
    pub fn copy_recipe_for_path(&mut self, path: &Path) {
        if self.session.loaded_photo.as_ref().map(|p| p.path.as_path()) == Some(path) {
            self.copy_active_recipe();
            return;
        }

        let grading = if let Some(g) = self.library.photo_gradings.get(path) {
            g.clone()
        } else if let (Some(g), _) = load_photo_sidecars(path) {
            g
        } else {
            DarkroomGradingState::default()
        };

        let clipboard = GradingRecipeClipboard::from_grading(&grading);
        let summary = clipboard.summary(self.lang());
        self.library.selection.recipe_clipboard = Some(clipboard);
        self.status_message = format!("📋 Rendu copié dans le presse-papiers ({summary})");
    }

    /// Opens the selective paste modal dialog (`Cmd+Shift+V`), or reports an empty clipboard.
    pub fn open_selective_paste_dialog(&mut self, target: Option<PathBuf>) {
        if self.library.selection.recipe_clipboard.is_none() {
            self.status_message =
                crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
            return;
        }
        if target.is_none()
            && self.library.selection.selected_photos.is_empty()
            && self.resolve_active_photo_path().is_none()
        {
            self.status_message = "Presse-papiers : aucune photo sélectionnée".to_string();
            return;
        }
        self.library.selection.selective_paste_target = target;
        self.library.selection.show_selective_paste_dialog = true;
    }

    /// Pastes the in-memory clipboard recipe onto a single target photograph.
    pub fn paste_recipe_to_path(&mut self, target_path: &Path, ctx: &egui::Context) {
        self.paste_selective_to_path(
            target_path,
            crate::state::SelectivePasteMask::default(),
            ctx,
        );
    }

    /// Pastes selected parameter groups from the clipboard onto a single target photograph.
    pub fn paste_selective_to_path(
        &mut self,
        target_path: &Path,
        mask: crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let clipboard = match self.library.selection.recipe_clipboard.clone() {
            Some(c) => c,
            None => {
                self.status_message =
                    crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
                return;
            }
        };

        self.apply_clipboard_to_single_photo(target_path, &clipboard, &mask, ctx);
        self.status_message = "✓ Rendu collé avec succès sur la photo".to_string();
    }

    /// Pastes the in-memory clipboard recipe onto all selected photos in the filmstrip,
    /// or onto the currently active photo if no batch selection is active.
    pub fn paste_recipe_to_selection(&mut self, ctx: &egui::Context) {
        self.paste_selective_to_selection(crate::state::SelectivePasteMask::default(), ctx);
    }

    /// Pastes selected parameter groups from the clipboard onto the active selection or current photo.
    pub fn paste_selective_to_selection(
        &mut self,
        mask: crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let clipboard = match self.library.selection.recipe_clipboard.clone() {
            Some(c) => c,
            None => {
                self.status_message =
                    crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
                return;
            }
        };

        let targets: Vec<PathBuf> = if !self.library.selection.selected_photos.is_empty() {
            self.library
                .selection
                .selected_photos
                .iter()
                .cloned()
                .collect()
        } else if let Some(path) = self.resolve_active_photo_path() {
            vec![path]
        } else {
            self.status_message = "Presse-papiers : aucune photo sélectionnée".to_string();
            return;
        };

        let count = targets.len();
        for target_path in &targets {
            self.apply_clipboard_to_single_photo(target_path, &clipboard, &mask, ctx);
        }

        self.status_message = format!(
            "✓ Rendu collé avec succès sur {} photo{}",
            count,
            if count > 1 { "s" } else { "" }
        );
    }

    /// Helper applying a clipboard recipe to a single photograph, saving sidecars and updating thumbnails.
    fn apply_clipboard_to_single_photo(
        &mut self,
        target_path: &Path,
        clipboard: &GradingRecipeClipboard,
        mask: &crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let is_loaded =
            self.session.loaded_photo.as_ref().map(|p| p.path.as_path()) == Some(target_path);

        if is_loaded {
            self.record_undo_snapshot();
            clipboard.apply_selective_to_grading(&mut self.session.grading, mask);
            self.session.current_preset = self.session.grading.preset;
            self.library
                .photo_gradings
                .insert(target_path.to_path_buf(), self.session.grading.clone());
            self.session.needs_preview_update = true;
            let rating = self
                .library
                .photo_ratings
                .get(target_path)
                .copied()
                .or_else(|| self.session.loaded_photo.as_ref().map(|p| p.rating))
                .unwrap_or(0);
            save_photo_sidecars(target_path, &self.session.grading, rating);
        } else {
            let mut target_grading = if let Some(g) = self.library.photo_gradings.get(target_path) {
                g.clone()
            } else if let (Some(g), _) = load_photo_sidecars(target_path) {
                g
            } else {
                DarkroomGradingState::default()
            };

            clipboard.apply_selective_to_grading(&mut target_grading, mask);
            self.library
                .photo_gradings
                .insert(target_path.to_path_buf(), target_grading.clone());
            let rating = self
                .library
                .photo_ratings
                .get(target_path)
                .copied()
                .unwrap_or(0);
            save_photo_sidecars(target_path, &target_grading, rating);

            // If the photo is cached in memory, re-render its thumbnail immediately
            if let Some(entry) = self.photo_cache.iter_mut().find(|e| e.path == target_path) {
                let (preview, _) = render_preview_from_base(&entry.base_preview, &target_grading);
                let thumb_img = create_thumbnail_from_preview(
                    &preview,
                    &target_grading,
                    THUMBNAIL_MAX_W,
                    THUMBNAIL_MAX_H,
                );
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(target_path) {
                    tex.set(thumb_img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", target_path.display()),
                        thumb_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers
                        .thumbnail_textures
                        .insert(target_path.to_path_buf(), tex);
                }
            } else {
                // Invalidate texture so background thumbnail worker reloads it with updated sidecar
                self.workers.thumbnail_textures.remove(target_path);
                self.workers.thumbnail_pending.remove(target_path);
                self.workers.thumbnail_failed.remove(target_path);
                self.request_thumbnail(target_path.to_path_buf());
            }
        }
    }
}
