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
            self.session.base_preview_demosaic = rraw_core::DemosaicMethod::EdgeAwareAdaptive;
            self.session.in_flight_demosaic = None;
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
                                crate::state::ExportTargetMode::ContactSheetPdf => {
                                    format!(
                                        "{}{file_name}",
                                        self.t(crate::i18n::Key::ExportSuccessSinglePrefix)
                                    )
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

    /// Drains up to 16 live tether capture events per frame without blocking the 120 Hz UI loop.
    pub fn drain_tether_events(&mut self, ctx: &egui::Context) {
        let mut latest_captured = None;
        for _ in 0..16 {
            let Ok(event) = self.tether.rx.try_recv() else {
                break;
            };
            match event {
                rraw_storage::tether::TetherEvent::Captured { path, .. } => {
                    self.tether.captured_count += 1;
                    self.tether.last_captured_name =
                        path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
                    if !self.library.directory_entries.contains(&path) {
                        self.library.directory_entries.push(path.clone());
                    }
                    self.request_thumbnail(path.clone());
                    latest_captured = Some(path);
                }
                rraw_storage::tether::TetherEvent::CameraConnected { name } => {
                    self.status_message = format!("Tether connected: {name}");
                }
                rraw_storage::tether::TetherEvent::CameraDisconnected => {
                    self.status_message = "Tether disconnected".to_owned();
                }
                rraw_storage::tether::TetherEvent::BackpressureDropped { path } => {
                    self.tether.last_error = Some(format!(
                        "Tether queue full, skipped: {}",
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                    ));
                }
                rraw_storage::tether::TetherEvent::Error(err) => {
                    self.tether.last_error = Some(err);
                }
            }
        }

        if let Some(latest) = latest_captured {
            if self.tether.auto_switch {
                self.open_raw_file(&latest);
            }
            ctx.request_repaint();
        }
    }

    /// Drains completed asynchronous re-demosaicing results matching the active `demosaic_epoch`.
    pub(super) fn drain_demosaic_results(&mut self) {
        while let Ok((epoch, path, method, new_base)) = self.workers.demosaic_receiver.try_recv() {
            if epoch != self.session.demosaic_epoch
                || self
                    .session
                    .loaded_photo
                    .as_ref()
                    .is_none_or(|p| p.path != path)
            {
                continue;
            }
            self.session.base_preview = Some(new_base.clone());
            self.session.base_preview_demosaic = method;
            self.session.in_flight_demosaic = None;
            self.session.original_texture = None;
            self.session.needs_preview_update = true;
            if let Some(entry) = self.photo_cache.iter_mut().find(|e| e.path == path) {
                entry.base_preview = new_base;
            }
        }
    }

    /// Triggers an asynchronous re-demosaicing pass whenever the active `DemosaicAlgorithm`
    /// differs from the currently cached `base_preview_demosaic`.
    pub(super) fn sync_active_demosaic_algorithm(&mut self) {
        if self.session.cached_linear_rgb.is_some() {
            return;
        }
        let (Some(photo), Some(cfa), Some(base)) = (
            &self.session.loaded_photo,
            &self.session.cached_cfa,
            &self.session.base_preview,
        ) else {
            return;
        };
        let desired = self
            .session
            .grading
            .denoise_sharpen
            .demosaic_algorithm
            .to_core_method();
        if desired == self.session.base_preview_demosaic {
            return;
        }
        if self.session.in_flight_demosaic.as_ref() == Some(&(photo.path.clone(), desired)) {
            return;
        }
        self.session.demosaic_epoch = self.session.demosaic_epoch.wrapping_add(1);
        let epoch = self.session.demosaic_epoch;
        let path = photo.path.clone();
        self.session.in_flight_demosaic = Some((path.clone(), desired));
        let cfa = cfa.clone();
        let tx = self.workers.demosaic_sender.clone();
        let wb = base.as_shot_wb;
        let cam_to_srgb = base.cam_to_srgb;
        let orient = base.exif_orientation;
        let matched_lens = base.matched_lens.clone();
        let focal = base.focal_length_mm;
        let aperture = base.aperture_f_number;
        std::thread::spawn(move || {
            let mut new_base =
                crate::preview::BaseRgbPreview::from_cfa_with_method_and_target_width(
                    &cfa,
                    wb,
                    None,
                    crate::preview::PREVIEW_PROXY_MAX_WIDTH,
                    desired,
                )
                .with_exif_orientation(orient);
            new_base.cam_to_srgb = cam_to_srgb;
            new_base.matched_lens = matched_lens;
            new_base.focal_length_mm = focal;
            new_base.aperture_f_number = aperture;
            let _ = tx.send((epoch, path, desired, new_base));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rraw_storage::tether::{send_with_backpressure, TetherEvent, TetherSource};

    #[test]
    fn drain_tether_events_ingests_capture_and_auto_switches() -> Result<(), std::io::Error> {
        let mut app = RrawApp::new_headless();
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("rraw_drain_tether_{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("tether_shot_001.arw");
        std::fs::write(&path, b"fake raw")?;

        assert!(send_with_backpressure(
            &app.tether.tx,
            TetherEvent::Captured {
                path: path.clone(),
                source: TetherSource::WatchedFolder,
            },
        ));

        app.drain_tether_events(&ctx);

        assert_eq!(app.tether.captured_count, 1);
        assert_eq!(
            app.tether.last_captured_name.as_deref(),
            Some("tether_shot_001.arw")
        );
        assert!(app.library.directory_entries.contains(&path));
        assert_eq!(
            app.layout_config.explorer.last_open_photo.as_ref(),
            Some(&path)
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn demosaic_drain_ignores_stale_epoch_and_applies_matching_epoch(
    ) -> Result<(), rraw_core::CoreError> {
        let mut app = RrawApp::new_headless();
        let path = std::path::PathBuf::from("/tmp/demosaic_test.dng");
        app.session.loaded_photo = Some(crate::preview::LoadedPhotoView {
            path: path.clone(),
            ..Default::default()
        });
        app.session.demosaic_epoch = 3;

        let cfa = rraw_core::SignedCfaBuffer::new(
            4,
            4,
            rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
            vec![0.5; 16],
        )?;
        let base = crate::preview::BaseRgbPreview::from_cfa(&cfa);

        let _ = app.workers.demosaic_sender.send((
            2,
            path.clone(),
            rraw_core::DemosaicMethod::Rcd,
            base.clone(),
        ));
        app.drain_demosaic_results();
        assert!(app.session.base_preview.is_none());

        let _ = app
            .workers
            .demosaic_sender
            .send((3, path, rraw_core::DemosaicMethod::Rcd, base));
        app.drain_demosaic_results();
        assert!(app.session.base_preview.is_some());
        assert_eq!(
            app.session.base_preview_demosaic,
            rraw_core::DemosaicMethod::Rcd
        );
        assert!(app.session.needs_preview_update);

        Ok(())
    }

    #[test]
    fn demosaic_sync_increments_epoch_on_algorithm_switch() -> Result<(), rraw_core::CoreError> {
        let mut app = RrawApp::new_headless();
        let path = std::path::PathBuf::from("/tmp/demosaic_test.dng");
        app.session.loaded_photo = Some(crate::preview::LoadedPhotoView {
            path,
            ..Default::default()
        });

        let cfa = rraw_core::SignedCfaBuffer::new(
            4,
            4,
            rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
            vec![0.5; 16],
        )?;
        app.session.cached_cfa = Some(cfa.clone());
        let base = crate::preview::BaseRgbPreview::from_cfa(&cfa);
        app.session.base_preview = Some(base);

        app.session.grading.denoise_sharpen.demosaic_algorithm =
            crate::grading::DemosaicAlgorithm::Rcd;
        app.sync_active_demosaic_algorithm();

        assert_eq!(app.session.demosaic_epoch, 1);
        assert!(app.session.in_flight_demosaic.is_some());

        Ok(())
    }
}
