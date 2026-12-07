#![forbid(unsafe_code)]

//! Incremental photo indexing and sidecar synchronization for `SqliteDamIndex`.

use super::query::{color_label_to_str, parse_color_label, parse_pick_status, pick_status_to_str};
use super::{SqliteDamIndex, SyncAction};
use crate::error::StorageError;
use crate::SidecarPaths;
use rraw_core::{ColorLabel, PhotoMetadata, PickStatus};
use rusqlite::params;
use std::path::Path;
use std::time::UNIX_EPOCH;

impl SqliteDamIndex {
    /// Indexes or updates a photo's metadata in the DAM database.
    pub fn index_photo(&self, path: &Path, meta: &PhotoMetadata) -> Result<(), StorageError> {
        let current_time = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.index_photo_with_mtime(path, meta, current_time)
    }

    fn index_photo_with_mtime(
        &self,
        path: &Path,
        meta: &PhotoMetadata,
        updated_at: i64,
    ) -> Result<(), StorageError> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let tx = guard
            .transaction()
            .map_err(|e| StorageError::Database(format!("Transaction begin failed: {e}")))?;

        let raw_path = path.to_string_lossy().to_string();
        let pick_str = pick_status_to_str(meta.pick);
        let label_str = color_label_to_str(meta.label);

        tx.execute(
            "INSERT INTO photos (
                raw_path, camera_make, camera_model, lens_model, focal_length_mm,
                aperture_f_number, iso, width, height, rating, pick_status, color_label, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(raw_path) DO UPDATE SET
                camera_make=excluded.camera_make,
                camera_model=excluded.camera_model,
                lens_model=excluded.lens_model,
                focal_length_mm=excluded.focal_length_mm,
                aperture_f_number=excluded.aperture_f_number,
                iso=excluded.iso,
                width=excluded.width,
                height=excluded.height,
                rating=excluded.rating,
                pick_status=excluded.pick_status,
                color_label=excluded.color_label,
                updated_at=excluded.updated_at",
            params![
                raw_path,
                meta.camera_make,
                meta.camera_model,
                meta.lens_model,
                meta.focal_length_mm,
                meta.aperture_f_number,
                meta.iso.map(|v| v as i64),
                meta.width as i64,
                meta.height as i64,
                meta.rating as i64,
                pick_str,
                label_str,
                updated_at,
            ],
        )
        .map_err(|e| StorageError::Database(format!("Insert photo failed: {e}")))?;

        tx.execute(
            "DELETE FROM keywords WHERE raw_path = ?1",
            params![raw_path],
        )
        .map_err(|e| StorageError::Database(format!("Delete keywords failed: {e}")))?;

        for kw in &meta.keywords {
            tx.execute(
                "INSERT OR IGNORE INTO keywords (raw_path, keyword) VALUES (?1, ?2)",
                params![raw_path, kw],
            )
            .map_err(|e| StorageError::Database(format!("Insert keyword failed: {e}")))?;
        }

        tx.commit()
            .map_err(|e| StorageError::Database(format!("Commit failed: {e}")))?;

        Ok(())
    }

    /// Replaces all keywords associated with `path` in the DAM database without re-indexing EXIF.
    pub fn update_photo_keywords(
        &self,
        path: &Path,
        keywords: &[String],
    ) -> Result<(), StorageError> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let tx = guard
            .transaction()
            .map_err(|e| StorageError::Database(format!("Transaction begin failed: {e}")))?;
        let raw_path = path.to_string_lossy().to_string();
        tx.execute(
            "DELETE FROM keywords WHERE raw_path = ?1",
            params![raw_path],
        )
        .map_err(|e| StorageError::Database(format!("Delete keywords failed: {e}")))?;
        for kw in keywords {
            tx.execute(
                "INSERT OR IGNORE INTO keywords (raw_path, keyword) VALUES (?1, ?2)",
                params![raw_path, kw],
            )
            .map_err(|e| StorageError::Database(format!("Insert keyword failed: {e}")))?;
        }
        tx.commit()
            .map_err(|e| StorageError::Database(format!("Commit failed: {e}")))?;
        Ok(())
    }

    /// Incrementally synchronizes a photo with the DAM database.
    ///
    /// Respects `.rraw.json` as the single source of truth for ratings and tags.
    /// If the database record already exists and has `updated_at >= max(raw_mtime, sidecars_mtime)`,
    /// indexing is skipped to maximize performance.
    pub fn sync_photo(
        &self,
        raw_path: &Path,
        meta: &PhotoMetadata,
    ) -> Result<SyncAction, StorageError> {
        let latest_mtime = get_latest_mtime(raw_path);

        if let Some(updated_at) = self.get_photo_updated_at(raw_path)? {
            if latest_mtime > 0 && updated_at >= latest_mtime {
                return Ok(SyncAction::Skipped);
            }
        }

        let (sidecar_rating, sidecar_label, sidecar_pick) = read_sidecar_overrides(raw_path);
        let rating = sidecar_rating.unwrap_or(meta.rating);
        let label = sidecar_label.unwrap_or(meta.label);
        let pick = sidecar_pick.unwrap_or(meta.pick);

        let mut merged_meta = meta.clone();
        merged_meta.rating = rating;
        merged_meta.label = label;
        merged_meta.pick = pick;

        let record_time = if latest_mtime > 0 {
            latest_mtime
        } else {
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        };

        self.index_photo_with_mtime(raw_path, &merged_meta, record_time)?;
        Ok(SyncAction::Updated)
    }

    /// Fast sidecar sync path: updates star rating, color label, and pick status
    /// directly from `.rraw.json` without requiring photo re-decoding.
    pub fn sync_sidecar<P: AsRef<Path>>(&self, raw_path: P) -> Result<bool, StorageError> {
        let p = raw_path.as_ref();
        let (sidecar_rating, sidecar_label, sidecar_pick) = read_sidecar_overrides(p);
        if sidecar_rating.is_none() && sidecar_label.is_none() && sidecar_pick.is_none() {
            return Ok(false);
        }

        let existing = self.get_photo(p)?;
        let record = match existing {
            Some(r) => r,
            None => return Ok(false),
        };

        let rating = sidecar_rating.unwrap_or(record.rating);
        let label = sidecar_label.unwrap_or(record.label);
        let pick = sidecar_pick.unwrap_or(record.pick);
        let latest_mtime = get_latest_mtime(p);

        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let path_str = p.to_string_lossy().to_string();
        let label_str = color_label_to_str(label);
        let pick_str = pick_status_to_str(pick);
        let updated_at = if latest_mtime > 0 {
            latest_mtime
        } else {
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        };

        let rows_affected = guard
            .execute(
                "UPDATE photos SET rating = ?1, color_label = ?2, pick_status = ?3, updated_at = ?4 WHERE raw_path = ?5",
                params![rating as i64, label_str, pick_str, updated_at, path_str],
            )
            .map_err(|e| StorageError::Database(format!("Update sidecar ratings failed: {e}")))?;

        Ok(rows_affected > 0)
    }

    /// Updates rating, color label, and pick status directly in the database with automatic retry on busy.
    pub fn update_ratings<P: AsRef<Path>>(
        &self,
        raw_path: P,
        rating: u8,
        label: ColorLabel,
        pick: PickStatus,
    ) -> Result<bool, StorageError> {
        let path_str = raw_path.as_ref().to_string_lossy().to_string();
        let label_str = color_label_to_str(label);
        let pick_str = pick_status_to_str(pick);

        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let rows = guard
            .execute(
                "INSERT INTO photos (
                    raw_path, camera_make, camera_model, width, height, rating, pick_status, color_label, updated_at
                ) VALUES (?1, 'Unknown', 'Unknown', 0, 0, ?2, ?3, ?4, unixepoch())
                ON CONFLICT(raw_path) DO UPDATE SET
                    rating = excluded.rating,
                    color_label = excluded.color_label,
                    pick_status = excluded.pick_status,
                    updated_at = excluded.updated_at",
                params![path_str, rating as i64, pick_str, label_str],
            )
            .map_err(|e| StorageError::Database(format!("Update ratings failed: {e}")))?;

        Ok(rows > 0)
    }
}

fn get_latest_mtime(raw_path: &Path) -> i64 {
    let sidecars = SidecarPaths::from_raw_path(raw_path);
    let mut max_mtime = 0i64;

    for path in [&raw_path.to_path_buf(), &sidecars.recipe_json] {
        if let Ok(metadata) = std::fs::metadata(path) {
            if let Ok(modified) = metadata.modified() {
                if let Ok(duration) = modified.duration_since(UNIX_EPOCH) {
                    let secs = duration.as_secs() as i64;
                    if secs > max_mtime {
                        max_mtime = secs;
                    }
                }
            }
        }
    }
    max_mtime
}

fn read_sidecar_overrides(raw_path: &Path) -> (Option<u8>, Option<ColorLabel>, Option<PickStatus>) {
    let sidecars = SidecarPaths::from_raw_path(raw_path);
    let mut rating = None;
    let mut label = None;
    let mut pick = None;

    // Read .rraw.json from .rraw/ (Single source of truth)
    if sidecars.recipe_json.exists() {
        if let Ok(content) = std::fs::read_to_string(&sidecars.recipe_json) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(r) = val.get("rating").and_then(|v| v.as_u64()) {
                    rating = Some(r.min(5) as u8);
                }
                if let Some(l) = val
                    .get("color_label")
                    .or_else(|| val.get("label"))
                    .and_then(|v| v.as_str())
                {
                    label = Some(parse_color_label(l));
                }
                if let Some(p) = val
                    .get("pick_status")
                    .or_else(|| val.get("pick"))
                    .and_then(|v| v.as_str())
                {
                    pick = Some(parse_pick_status(p));
                }
            }
        }
    }

    (rating, label, pick)
}
