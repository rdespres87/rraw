#![forbid(unsafe_code)]

//! SQLite DAM metadata indexing, session caching, and multi-criteria querying.

mod dust;
mod indexing;
mod query;
mod smart_collections;

pub use dust::{format_dust_series_key, DustSpotRecord};
pub use smart_collections::SmartCollection;

use crate::error::StorageError;
use rraw_core::{ColorLabel, PickStatus};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Result of an incremental synchronization operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    /// The record was newly inserted or updated.
    Updated,
    /// The record was already up-to-date with disk files; write skipped.
    Skipped,
}

/// Multi-criteria search filter for querying indexed photos.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DamFilter {
    pub min_rating: Option<u8>,
    pub color_label: Option<ColorLabel>,
    pub pick_status: Option<PickStatus>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub min_iso: Option<u32>,
    pub max_iso: Option<u32>,
    pub keyword: Option<String>,
}

/// Lightweight record representing an indexed photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamPhotoRecord {
    pub raw_path: String,
    pub camera_make: String,
    pub camera_model: String,
    pub rating: u8,
    pub label: ColorLabel,
    pub pick: PickStatus,
}

/// Thread-safe SQLite index for catalog-free RAW photos and directory sessions.
#[derive(Clone)]
pub struct SqliteDamIndex {
    pub(crate) conn: Arc<Mutex<Connection>>,
    db_path: Option<PathBuf>,
}

impl std::fmt::Debug for SqliteDamIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteDamIndex")
            .field("db_path", &self.db_path)
            .finish()
    }
}

impl SqliteDamIndex {
    /// Returns the canonical path to `.rraw/cache.db` within `folder`.
    #[must_use]
    pub fn session_db_path<P: AsRef<Path>>(folder: P) -> PathBuf {
        folder.as_ref().join(".rraw").join("cache.db")
    }

    /// Opens or creates the session database inside `folder/.rraw/cache.db` with WAL pragmas enabled.
    pub fn open_session_database<P: AsRef<Path>>(folder: P) -> Result<Self, StorageError> {
        let folder = folder.as_ref();
        let rraw_dir = folder.join(".rraw");
        std::fs::create_dir_all(&rraw_dir).map_err(|e| {
            StorageError::Database(format!("Failed to create .rraw directory: {e}"))
        })?;
        let db_path = rraw_dir.join("cache.db");
        Self::open_internal(Some(db_path))
    }

    /// Opens an in-memory SQLite DAM database for testing.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::open_internal(None)
    }

    /// Opens or creates an SQLite DAM database at `db_path` with WAL pragmas enabled.
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, StorageError> {
        let p = db_path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    StorageError::Database(format!("Failed to create DB directory: {e}"))
                })?;
            }
        }
        Self::open_internal(Some(p))
    }

    fn open_internal(db_path: Option<PathBuf>) -> Result<Self, StorageError> {
        let conn = match &db_path {
            Some(path) => Connection::open(path)
                .map_err(|e| StorageError::Database(format!("Failed to open DB: {e}")))?,
            None => Connection::open_in_memory()
                .map_err(|e| StorageError::Database(format!("Failed to open in-memory DB: {e}")))?,
        };

        let index = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        };

        index.apply_pragmas()?;
        index.init_schema()?;
        Ok(index)
    }

    /// Returns the database file path on disk, or `None` if opened in-memory.
    #[must_use]
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    fn apply_pragmas(&self) -> Result<(), StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        if self.db_path.is_some() {
            guard
                .execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = NORMAL;
                     PRAGMA temp_store = MEMORY;
                     PRAGMA busy_timeout = 5000;",
                )
                .map_err(|e| {
                    StorageError::Database(format!("Failed to configure WAL pragmas: {e}"))
                })?;
        } else {
            guard
                .execute_batch(
                    "PRAGMA synchronous = NORMAL;
                     PRAGMA temp_store = MEMORY;
                     PRAGMA busy_timeout = 5000;",
                )
                .map_err(|e| {
                    StorageError::Database(format!("Failed to configure in-memory pragmas: {e}"))
                })?;
        }

        Ok(())
    }

    /// Queries a SQLite PRAGMA value as a String (safe alphanumeric pragma names only).
    pub fn query_pragma_string(&self, pragma: &str) -> Result<String, StorageError> {
        if !pragma
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(StorageError::Database(
                "Invalid pragma identifier".to_owned(),
            ));
        }
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let sql = format!("PRAGMA {pragma};");
        let mut stmt = guard.prepare(&sql).map_err(|e| {
            StorageError::Database(format!("Failed to prepare pragma {pragma}: {e}"))
        })?;
        let val: String = stmt
            .query_row([], |row| row.get(0))
            .map_err(|e| StorageError::Database(format!("Failed to query pragma {pragma}: {e}")))?;
        Ok(val)
    }

    /// Queries a SQLite PRAGMA value as an i64 integer (safe alphanumeric pragma names only).
    pub fn query_pragma_i64(&self, pragma: &str) -> Result<i64, StorageError> {
        if !pragma
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(StorageError::Database(
                "Invalid pragma identifier".to_owned(),
            ));
        }
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;
        let sql = format!("PRAGMA {pragma};");
        let mut stmt = guard.prepare(&sql).map_err(|e| {
            StorageError::Database(format!("Failed to prepare pragma {pragma}: {e}"))
        })?;
        let val: i64 = stmt
            .query_row([], |row| row.get(0))
            .map_err(|e| StorageError::Database(format!("Failed to query pragma {pragma}: {e}")))?;
        Ok(val)
    }

    fn init_schema(&self) -> Result<(), StorageError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| StorageError::Database("Mutex poisoned".to_owned()))?;

        guard
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS photos (
                    raw_path TEXT PRIMARY KEY,
                    camera_make TEXT NOT NULL,
                    camera_model TEXT NOT NULL,
                    lens_model TEXT,
                    focal_length_mm REAL,
                    aperture_f_number REAL,
                    iso INTEGER,
                    width INTEGER NOT NULL,
                    height INTEGER NOT NULL,
                    rating INTEGER NOT NULL,
                    pick_status TEXT NOT NULL,
                    color_label TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS keywords (
                    raw_path TEXT NOT NULL,
                    keyword TEXT NOT NULL,
                    PRIMARY KEY (raw_path, keyword)
                );
                CREATE INDEX IF NOT EXISTS idx_photos_rating ON photos(rating);
                CREATE INDEX IF NOT EXISTS idx_photos_label ON photos(color_label);
                CREATE INDEX IF NOT EXISTS idx_photos_pick ON photos(pick_status);
                CREATE INDEX IF NOT EXISTS idx_photos_camera ON photos(camera_model);
                CREATE INDEX IF NOT EXISTS idx_photos_updated_at ON photos(updated_at);
                CREATE INDEX IF NOT EXISTS idx_keywords_kw ON keywords(keyword);
                CREATE TABLE IF NOT EXISTS dust_spots (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    series_key TEXT NOT NULL,
                    x REAL NOT NULL,
                    y REAL NOT NULL,
                    radius REAL NOT NULL,
                    confidence REAL NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_dust_spots_series ON dust_spots(series_key);
                CREATE INDEX IF NOT EXISTS idx_photos_lens ON photos(lens_model);
                CREATE INDEX IF NOT EXISTS idx_photos_iso ON photos(iso);
                CREATE TABLE IF NOT EXISTS smart_collections (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    predicate_json TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );",
            )
            .map_err(|e| StorageError::Database(format!("Failed to init schema: {e}")))?;

        Ok(())
    }
}
