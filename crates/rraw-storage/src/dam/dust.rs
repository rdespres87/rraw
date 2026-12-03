#![forbid(unsafe_code)]

//! Sensor dust spot SQLite cache (`dust_spots` table in `.rraw/cache.db`).

use super::SqliteDamIndex;
use crate::error::StorageError;

/// Persisted sensor dust spot coordinates and confidence for a camera+aperture series.
#[derive(Debug, Clone, PartialEq)]
pub struct DustSpotRecord {
    pub series_key: String,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub confidence: f32,
}

/// Formats a canonical series key from camera body serial and aperture f-number.
#[must_use]
pub fn format_dust_series_key(camera_serial: &str, aperture_f_number: f32) -> String {
    format!("{}:f{:.1}", camera_serial.trim(), aperture_f_number)
}

impl SqliteDamIndex {
    /// Atomically replaces all cached sensor dust spots for `series_key`.
    pub fn upsert_dust_spots(
        &self,
        series_key: &str,
        spots: &[DustSpotRecord],
    ) -> Result<(), StorageError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let tx = conn
            .transaction()
            .map_err(|e| StorageError::Database(format!("Failed to start dust tx: {e}")))?;

        tx.execute("DELETE FROM dust_spots WHERE series_key = ?1", [series_key])
            .map_err(|e| StorageError::Database(format!("Failed to clear dust spots: {e}")))?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO dust_spots (series_key, x, y, radius, confidence)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .map_err(|e| {
                    StorageError::Database(format!("Failed to prepare dust insert: {e}"))
                })?;
            for spot in spots {
                stmt.execute(rusqlite::params![
                    series_key,
                    spot.x,
                    spot.y,
                    spot.radius,
                    spot.confidence
                ])
                .map_err(|e| StorageError::Database(format!("Failed to insert dust spot: {e}")))?;
            }
        }

        tx.commit()
            .map_err(|e| StorageError::Database(format!("Failed to commit dust spots: {e}")))?;
        Ok(())
    }

    /// Queries cached sensor dust spots for `series_key`, ordered by confidence descending.
    pub fn query_dust_spots(&self, series_key: &str) -> Result<Vec<DustSpotRecord>, StorageError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let mut stmt = conn
            .prepare(
                "SELECT series_key, x, y, radius, confidence
                 FROM dust_spots
                 WHERE series_key = ?1
                 ORDER BY confidence DESC",
            )
            .map_err(|e| StorageError::Database(format!("Failed to prepare dust query: {e}")))?;

        let rows = stmt
            .query_map([series_key], |row| {
                Ok(DustSpotRecord {
                    series_key: row.get(0)?,
                    x: row.get(1)?,
                    y: row.get(2)?,
                    radius: row.get(3)?,
                    confidence: row.get(4)?,
                })
            })
            .map_err(|e| StorageError::Database(format!("Failed to query dust spots: {e}")))?;

        let mut records = Vec::new();
        for row in rows {
            records.push(
                row.map_err(|e| StorageError::Database(format!("Failed to read dust row: {e}")))?,
            );
        }
        Ok(records)
    }

    /// Deletes all cached sensor dust spots for `series_key` and returns the deleted count.
    pub fn clear_dust_spots(&self, series_key: &str) -> Result<usize, StorageError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        conn.execute("DELETE FROM dust_spots WHERE series_key = ?1", [series_key])
            .map_err(|e| StorageError::Database(format!("Failed to delete dust spots: {e}")))
    }
}
