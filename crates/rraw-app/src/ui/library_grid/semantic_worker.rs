#![forbid(unsafe_code)]

//! Background ANE/CPU MobileCLIP, pHash, and sharpness indexer worker for the federated library.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::RrawApp;
use rraw_coreml::{
    compute_phash_64, compute_sharpness_score, encode_embedding_le, AneMobileClipEmbedder,
};
use rraw_storage::{GlobalLibraryDb, LibraryQualityFilter};

impl RrawApp {
    pub(super) fn poll_semantic_indexer(&mut self, ctx: &egui::Context) {
        let Some(db) = self.library.global_library.clone() else {
            return;
        };
        if let Ok(mut guard) = self.library.grid.semantic_stats_pending.try_lock() {
            if let Some(stats) = guard.take() {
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
        }

        let due = self
            .library
            .grid
            .semantic_worker_last_poll
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(1200));
        if due
            && self
                .library
                .grid
                .semantic_stats_in_flight
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.library.grid.semantic_worker_last_poll = Some(Instant::now());
            let stats_db = db.clone();
            let pending = Arc::clone(&self.library.grid.semantic_stats_pending);
            let in_flight = Arc::clone(&self.library.grid.semantic_stats_in_flight);
            let spawned = std::thread::Builder::new()
                .name("rraw-semantic-stats".to_owned())
                .spawn(move || {
                    if let Ok(stats) = stats_db.query_semantic_index_stats() {
                        if let Ok(mut guard) = pending.lock() {
                            *guard = Some(stats);
                        }
                    }
                    in_flight.store(false, Ordering::Release);
                });
            if spawned.is_err() {
                self.library
                    .grid
                    .semantic_stats_in_flight
                    .store(false, Ordering::Release);
            }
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

    pub(super) fn start_semantic_indexer_if_idle(&self, db: GlobalLibraryDb) {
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
