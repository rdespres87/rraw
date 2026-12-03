#![forbid(unsafe_code)]

//! Sensor dust cache persistence and batch sidecar propagation across series photos.

use crate::sidecar::{load_photo_sidecars, save_photo_sidecars};
use rraw_ai::{dust_spots_to_patches, DetectedDustSpot};
use rraw_storage::{DustSpotRecord, SqliteDamIndex, StorageError};
use std::path::PathBuf;

/// Propagates detected sensor dust spots onto each photo's `.rraw.json` sidecar,
/// replacing any prior `dust_*` entries while preserving manual spot patches.
pub fn propagate_dust_spots_to_series(
    photo_paths: &[PathBuf],
    dust_spots: &[DetectedDustSpot],
) -> usize {
    let patches = dust_spots_to_patches(dust_spots);
    let mut updated = 0_usize;
    for path in photo_paths {
        let (maybe_grading, maybe_rating) = load_photo_sidecars(path);
        let mut grading = maybe_grading.unwrap_or_default();
        grading.masks.spots.retain(|s| !s.id.starts_with("dust_"));
        grading.masks.spots.extend(patches.iter().cloned());
        if !grading.masks.spots.is_empty() {
            grading.section_toggles.spots = true;
        }
        save_photo_sidecars(path, &grading, maybe_rating.unwrap_or(0));
        updated += 1;
    }
    updated
}

/// Persists detected dust spots in `.rraw/cache.db` (`dust_spots` table) and propagates
/// them across all matching series sidecars.
pub fn cache_and_propagate_dust_spots(
    dam: &SqliteDamIndex,
    series_key: &str,
    photo_paths: &[PathBuf],
    dust_spots: &[DetectedDustSpot],
) -> Result<usize, StorageError> {
    let records: Vec<DustSpotRecord> = dust_spots
        .iter()
        .map(|spot| DustSpotRecord {
            series_key: series_key.to_owned(),
            x: spot.x,
            y: spot.y,
            radius: spot.radius,
            confidence: spot.confidence,
        })
        .collect();
    dam.upsert_dust_spots(series_key, &records)?;
    Ok(propagate_dust_spots_to_series(photo_paths, dust_spots))
}
