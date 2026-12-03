use crate::state::{DarkroomGradingState, GradingPreset};
use crate::CachedPhotoEntry;

use super::RrawApp;

impl RrawApp {
    /// Collects decoded photo payloads from the background worker without blocking the UI.
    pub(super) fn drain_decode_results(&mut self) {
        while let Ok(payload) = self.workers.decode_receiver.try_recv() {
            if payload.is_prefetch {
                if !self.photo_cache.iter().any(|e| e.path == payload.path) {
                    self.insert_cached_photo(CachedPhotoEntry {
                        path: payload.path,
                        photo_view: payload.photo_view,
                        base_preview: payload.base_preview,
                        cfa: payload.cfa,
                        linear_rgb: payload.linear_rgb,
                    });
                }
                continue;
            }

            let file_name = payload
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("photo")
                .to_string();

            self.status_message = format!(
                "Loaded {} | {}x{} | ISO {} | {}",
                file_name,
                payload.photo_view.dimensions.0,
                payload.photo_view.dimensions.1,
                payload.photo_view.iso,
                payload.photo_view.camera_model
            );

            // Record rating if extracted from EXIF and not already tracked
            if payload.photo_view.rating > 0
                && !self.library.photo_ratings.contains_key(&payload.path)
            {
                self.library
                    .photo_ratings
                    .insert(payload.path.clone(), payload.photo_view.rating);
            }

            let is_still_active_target = self
                .workers
                .decode_coordinator
                .is_current(payload.epoch, payload.is_prefetch)
                && self
                    .layout_config
                    .explorer
                    .last_open_photo
                    .as_ref()
                    .is_some_and(|target| target == &payload.path);

            if !is_still_active_target {
                // If the user already switched to another photo while this background thread was running,
                // cache the result in memory but do NOT hijack the active viewport.
                if !self.photo_cache.iter().any(|e| e.path == payload.path) {
                    self.insert_cached_photo(CachedPhotoEntry {
                        path: payload.path,
                        photo_view: payload.photo_view,
                        base_preview: payload.base_preview,
                        cfa: payload.cfa,
                        linear_rgb: payload.linear_rgb,
                    });
                }
                continue;
            }

            let mut view = payload.photo_view.clone();
            if let Some(&rating) = self.library.photo_ratings.get(&payload.path) {
                view.rating = rating;
            }

            self.session.loaded_photo = Some(view);
            self.session.base_preview = Some(payload.base_preview.clone());
            self.session.cached_cfa = Some(payload.cfa.clone());
            self.session.cached_linear_rgb = payload.linear_rgb.clone();
            self.session.original_texture = None;

            // Restore per-photo grading state and sidecar history
            let loaded_sidecar = crate::sidecar::load_photo_sidecars_full(&payload.path);
            self.session.snapshots = loaded_sidecar.snapshots;
            self.session.virtual_copies = loaded_sidecar.virtual_copies;
            self.session.active_virtual_copy = loaded_sidecar.active_virtual_copy;
            self.session.master_recipe = loaded_sidecar.master_recipe;
            if let Some(saved) = self.library.photo_gradings.get(&payload.path) {
                self.session.grading = saved.clone();
                self.session.current_preset = self.session.grading.preset;
            } else if let Some(g) = loaded_sidecar.grading {
                self.session.grading = g;
                self.session.current_preset = self.session.grading.preset;
            } else {
                self.session.grading = DarkroomGradingState::default();
                self.session.current_preset = GradingPreset::AsShot;
            }

            self.insert_cached_photo(CachedPhotoEntry {
                path: payload.path.clone(),
                photo_view: payload.photo_view,
                base_preview: payload.base_preview,
                cfa: payload.cfa,
                linear_rgb: payload.linear_rgb,
            });

            self.workers.is_decoding = false;
            self.session.needs_preview_update = true;

            // Trigger background prefetching for adjacent photos
            self.trigger_prefetch(&payload.path);
        }
    }

    /// Drains background export progress and completion status updates.
    pub(super) fn drain_export_results(&mut self) {
        while let Ok((progress, label, outcome)) = self.workers.export_receiver.try_recv() {
            self.export.stats.progress = progress;
            self.export.stats.progress_label = label;
            if let Some(res) = outcome {
                self.export.stats.is_exporting = false;
                match res {
                    Ok(path) => {
                        let file_name =
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("image");
                        let is_merged_dng = crate::merge::is_generated_merge_dng(&path);
                        if is_merged_dng {
                            self.poll_current_directory_changes();
                            self.open_raw_file(&path);
                            let msg = format!("Linear DNG created: {file_name}");
                            self.status_message = msg.clone();
                            self.export.stats.status = Some((msg, true));
                        } else {
                            let status_txt = match self.export.config.target_mode {
                                crate::state::ExportTargetMode::CurrentPhoto => {
                                    format!(
                                        "{}{file_name}",
                                        self.t(crate::i18n::Key::ExportSuccessSinglePrefix)
                                    )
                                }
                                crate::state::ExportTargetMode::BatchSelection => {
                                    let count = self.library.selection.selected_photos.len().max(1);
                                    crate::i18n::tc(self.lang(), "Export.BatchSuccess")
                                        .replace("{count}", &count.to_string())
                                }
                                crate::state::ExportTargetMode::TimelapseSequence => {
                                    let frames = self.timelapse_candidate_paths().len();
                                    let fps = self.export.config.timelapse.fps.fps();
                                    crate::i18n::tc(self.lang(), "Export.TimelapseSuccess")
                                        .replace("{frames}", &frames.to_string())
                                        .replace("{fps}", &fps.to_string())
                                }
                            };
                            self.status_message = status_txt.clone();
                            self.export.stats.status = Some((status_txt, true));
                            self.export.close_dialog(
                                crate::controllers::export::ActiveModalDialog::Export,
                            );
                        }
                    }
                    Err(err) => {
                        let err_msg =
                            format!("{}{err}", self.t(crate::i18n::Key::ExportFailedPrefix));
                        self.status_message = err_msg.clone();
                        self.export.stats.status = Some((err_msg, false));
                    }
                }
            }
        }
    }
}
