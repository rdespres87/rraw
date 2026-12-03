#![forbid(unsafe_code)]

//! Library-level smart collections and distinct EXIF facet queries for `SqliteDamIndex`.

use super::{DamFilter, SqliteDamIndex};
use crate::error::StorageError;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// A user-defined smart collection backed by a serializable multi-criteria filter predicate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartCollection {
    pub id: String,
    pub name: String,
    pub filter: DamFilter,
}

impl SqliteDamIndex {
    /// Inserts or updates a smart collection in the session database.
    pub fn upsert_smart_collection(
        &self,
        collection: &SmartCollection,
    ) -> Result<(), StorageError> {
        let predicate_json = serde_json::to_string(&collection.filter).map_err(|e| {
            StorageError::Database(format!("Failed to serialize smart collection filter: {e}"))
        })?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        guard
            .execute(
                "INSERT INTO smart_collections (id, name, predicate_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   predicate_json = excluded.predicate_json,
                   updated_at = excluded.updated_at",
                params![collection.id, collection.name, predicate_json, now],
            )
            .map_err(|e| StorageError::Database(format!("Upsert smart collection failed: {e}")))?;
        Ok(())
    }

    /// Lists all saved smart collections ordered alphabetically by name then id.
    pub fn list_smart_collections(&self) -> Result<Vec<SmartCollection>, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let mut stmt = guard
            .prepare(
                "SELECT id, name, predicate_json FROM smart_collections ORDER BY name ASC, id ASC",
            )
            .map_err(|e| StorageError::Database(format!("Prepare list collections failed: {e}")))?;

        let rows = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let predicate_json: String = row.get(2)?;
                let filter: DamFilter = serde_json::from_str(&predicate_json).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?;
                Ok(SmartCollection { id, name, filter })
            })
            .map_err(|e| StorageError::Database(format!("Query list collections failed: {e}")))?;

        let mut result = Vec::new();
        for row in rows {
            result.push(row.map_err(|e| {
                StorageError::Database(format!("Row error in list_smart_collections: {e}"))
            })?);
        }
        Ok(result)
    }

    /// Deletes a smart collection by id. Returns `true` if a row was removed.
    pub fn delete_smart_collection(&self, id: &str) -> Result<bool, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let affected = guard
            .execute("DELETE FROM smart_collections WHERE id = ?1", params![id])
            .map_err(|e| StorageError::Database(format!("Delete smart collection failed: {e}")))?;
        Ok(affected > 0)
    }

    /// Resolves a smart collection to its matching photo paths.
    pub fn query_smart_collection_paths(&self, id: &str) -> Result<Vec<PathBuf>, StorageError> {
        let predicate_json: Option<String> = {
            let guard = self
                .conn
                .lock()
                .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
            guard
                .query_row(
                    "SELECT predicate_json FROM smart_collections WHERE id = ?1 LIMIT 1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| {
                    StorageError::Database(format!("Query smart collection failed: {e}"))
                })?
        };

        let json = predicate_json
            .ok_or_else(|| StorageError::Database(format!("Smart collection not found: {id}")))?;
        let filter: DamFilter = serde_json::from_str(&json).map_err(|e| {
            StorageError::Database(format!(
                "Failed to deserialize smart collection filter: {e}"
            ))
        })?;

        self.query_filtered_paths(&filter)
    }

    /// Returns distinct non-empty camera models indexed in the session database.
    pub fn distinct_camera_models(&self) -> Result<Vec<String>, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let mut stmt = guard
            .prepare(
                "SELECT MIN(camera_model) FROM photos
                 WHERE camera_model != ''
                   AND UPPER(camera_model) NOT IN ('DNG', 'PNG', 'JPEG', 'JPG', 'TIFF', 'TIF', 'RAW')
                 GROUP BY LOWER(camera_model)
                 ORDER BY LOWER(camera_model) ASC",
            )
            .map_err(|e| StorageError::Database(format!("Prepare camera models failed: {e}")))?;

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| StorageError::Database(format!("Query camera models failed: {e}")))?;

        let mut result = Vec::new();
        for row in rows {
            result.push(
                row.map_err(|e| StorageError::Database(format!("Row error camera models: {e}")))?,
            );
        }
        Ok(result)
    }

    /// Returns distinct non-null, non-empty lens models indexed in the session database.
    pub fn distinct_lens_models(&self) -> Result<Vec<String>, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let mut stmt = guard
            .prepare(
                "SELECT DISTINCT lens_model FROM photos WHERE lens_model IS NOT NULL AND lens_model != '' ORDER BY lens_model ASC",
            )
            .map_err(|e| StorageError::Database(format!("Prepare lens models failed: {e}")))?;

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| StorageError::Database(format!("Query lens models failed: {e}")))?;

        let mut result = Vec::new();
        for row in rows {
            result.push(
                row.map_err(|e| StorageError::Database(format!("Row error lens models: {e}")))?,
            );
        }
        Ok(result)
    }
}
