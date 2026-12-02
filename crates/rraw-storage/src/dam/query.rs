#![forbid(unsafe_code)]

//! Querying and enum mapping helpers for `SqliteDamIndex`.

use super::{DamFilter, DamPhotoRecord, SqliteDamIndex};
use crate::error::StorageError;
use rraw_core::{ColorLabel, PickStatus};
use rusqlite::params;
use std::path::{Path, PathBuf};

impl SqliteDamIndex {
    /// Retrieves an indexed photo record by raw file path.
    pub fn get_photo<P: AsRef<Path>>(
        &self,
        raw_path: P,
    ) -> Result<Option<DamPhotoRecord>, StorageError> {
        let path_str = raw_path.as_ref().to_string_lossy().to_string();
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let mut stmt = guard
            .prepare(
                "SELECT raw_path, camera_make, camera_model, rating, color_label, pick_status
                 FROM photos WHERE raw_path = ?1 LIMIT 1",
            )
            .map_err(|e| StorageError::Database(format!("Prepare get_photo failed: {e}")))?;

        let mut rows = stmt
            .query_map(params![path_str], |row| {
                let raw_path: String = row.get(0)?;
                let camera_make: String = row.get(1)?;
                let camera_model: String = row.get(2)?;
                let rating: u8 = row.get::<_, i64>(3)? as u8;
                let label_str: String = row.get(4)?;
                let pick_str: String = row.get(5)?;

                let label = parse_color_label(&label_str);
                let pick = parse_pick_status(&pick_str);

                Ok(DamPhotoRecord {
                    raw_path,
                    camera_make,
                    camera_model,
                    rating,
                    label,
                    pick,
                })
            })
            .map_err(|e| StorageError::Database(format!("Query get_photo failed: {e}")))?;

        if let Some(r) = rows.next() {
            let record =
                r.map_err(|e| StorageError::Database(format!("Row error in get_photo: {e}")))?;
            Ok(Some(record))
        } else {
            Ok(None)
        }
    }

    /// Retrieves the `updated_at` timestamp for a photo record.
    pub fn get_photo_updated_at<P: AsRef<Path>>(
        &self,
        raw_path: P,
    ) -> Result<Option<i64>, StorageError> {
        let path_str = raw_path.as_ref().to_string_lossy().to_string();
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let mut stmt = guard
            .prepare("SELECT updated_at FROM photos WHERE raw_path = ?1 LIMIT 1")
            .map_err(|e| {
                StorageError::Database(format!("Prepare get_photo_updated_at failed: {e}"))
            })?;

        let mut rows = stmt
            .query_map(params![path_str], |row| row.get::<_, i64>(0))
            .map_err(|e| {
                StorageError::Database(format!("Query get_photo_updated_at failed: {e}"))
            })?;

        if let Some(r) = rows.next() {
            let val = r.map_err(|e| StorageError::Database(format!("Row error: {e}")))?;
            Ok(Some(val))
        } else {
            Ok(None)
        }
    }

    /// Queries indexed photos matching the provided criteria.
    pub fn query_photos(&self, filter: &DamFilter) -> Result<Vec<DamPhotoRecord>, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let mut query = "SELECT DISTINCT p.raw_path, p.camera_make, p.camera_model, p.rating, p.color_label, p.pick_status
                         FROM photos p
                         LEFT JOIN keywords k ON p.raw_path = k.raw_path
                         WHERE 1=1".to_owned();

        let mut params_vec: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(r) = filter.min_rating {
            query.push_str(" AND p.rating >= ?");
            params_vec.push(Box::new(r as i64));
        }

        if let Some(l) = filter.color_label {
            query.push_str(" AND p.color_label = ?");
            params_vec.push(Box::new(color_label_to_str(l).to_owned()));
        }

        if let Some(p) = filter.pick_status {
            query.push_str(" AND p.pick_status = ?");
            params_vec.push(Box::new(pick_status_to_str(p).to_owned()));
        }

        if let Some(ref m) = filter.camera_model {
            query.push_str(" AND p.camera_model = ?");
            params_vec.push(Box::new(m.clone()));
        }

        if let Some(ref kw) = filter.keyword {
            query.push_str(" AND k.keyword = ?");
            params_vec.push(Box::new(kw.clone()));
        }

        query.push_str(" ORDER BY p.raw_path ASC");

        let mut stmt = guard
            .prepare(&query)
            .map_err(|e| StorageError::Database(format!("Prepare query failed: {e}")))?;

        let slice_params: Vec<&dyn rusqlite::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();

        let rows = stmt
            .query_map(&slice_params[..], |row| {
                let raw_path: String = row.get(0)?;
                let camera_make: String = row.get(1)?;
                let camera_model: String = row.get(2)?;
                let rating: u8 = row.get::<_, i64>(3)? as u8;
                let label_str: String = row.get(4)?;
                let pick_str: String = row.get(5)?;

                let label = parse_color_label(&label_str);
                let pick = parse_pick_status(&pick_str);

                Ok(DamPhotoRecord {
                    raw_path,
                    camera_make,
                    camera_model,
                    rating,
                    label,
                    pick,
                })
            })
            .map_err(|e| StorageError::Database(format!("Query failed: {e}")))?;

        let mut records = Vec::new();
        for r in rows {
            records.push(r.map_err(|e| StorageError::Database(format!("Row error: {e}")))?);
        }

        Ok(records)
    }

    /// Preloads all photo ratings currently stored in the database in a single query.
    pub fn load_all_ratings(&self) -> Result<std::collections::HashMap<PathBuf, u8>, StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        let mut stmt = guard
            .prepare("SELECT raw_path, rating FROM photos")
            .map_err(|e| StorageError::Database(format!("Prepare load_all_ratings failed: {e}")))?;

        let rows = stmt
            .query_map([], |row| {
                let path_str: String = row.get(0)?;
                let rating: u8 = row.get::<_, i64>(1)? as u8;
                Ok((PathBuf::from(path_str), rating))
            })
            .map_err(|e| StorageError::Database(format!("Query load_all_ratings failed: {e}")))?;

        let mut map = std::collections::HashMap::new();
        for r in rows {
            let (path, rating) = r.map_err(|e| {
                StorageError::Database(format!("Row error in load_all_ratings: {e}"))
            })?;
            map.insert(path, rating);
        }

        Ok(map)
    }

    /// Queries photo file paths matching the provided criteria.
    pub fn query_filtered_paths(&self, filter: &DamFilter) -> Result<Vec<PathBuf>, StorageError> {
        let records = self.query_photos(filter)?;
        Ok(records
            .into_iter()
            .map(|r| PathBuf::from(r.raw_path))
            .collect())
    }
}

pub(crate) fn parse_color_label(s: &str) -> ColorLabel {
    match s.trim().to_ascii_lowercase().as_str() {
        "red" => ColorLabel::Red,
        "yellow" => ColorLabel::Yellow,
        "green" => ColorLabel::Green,
        "blue" => ColorLabel::Blue,
        "purple" => ColorLabel::Purple,
        _ => ColorLabel::None,
    }
}

pub(crate) fn parse_pick_status(s: &str) -> PickStatus {
    match s.trim().to_ascii_lowercase().as_str() {
        "pick" => PickStatus::Pick,
        "reject" => PickStatus::Reject,
        _ => PickStatus::Unflagged,
    }
}

pub(crate) fn color_label_to_str(label: ColorLabel) -> &'static str {
    match label {
        ColorLabel::None => "none",
        ColorLabel::Red => "red",
        ColorLabel::Yellow => "yellow",
        ColorLabel::Green => "green",
        ColorLabel::Blue => "blue",
        ColorLabel::Purple => "purple",
    }
}

pub(crate) fn pick_status_to_str(pick: PickStatus) -> &'static str {
    match pick {
        PickStatus::Unflagged => "unflagged",
        PickStatus::Pick => "pick",
        PickStatus::Reject => "reject",
    }
}
