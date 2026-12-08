#![forbid(unsafe_code)]

//! Centralized, rebuildable global SQLite library index (`library.db`) with
//! a dedicated single-writer thread and concurrent read-only connections.

use crate::error::StorageError;
use crate::paths::normalize_path_key;
use rraw_core::{ColorLabel, PhotoMetadata, PickStatus};
use rusqlite::{params, Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

enum WriterCmd {
    Upsert {
        raw_path: String,
        display_path: String,
        folder_key: String,
        camera_make: String,
        camera_model: String,
        rating: u8,
        pick_status: Option<String>,
        color_label: Option<String>,
        updated_at: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    DeleteFolderTree {
        folder_key: String,
        prefix: String,
        ack: Sender<Result<usize, StorageError>>,
    },
    UpsertIndexed {
        raw_path: String,
        display_path: String,
        folder_key: String,
        root_key: String,
        camera_make: String,
        camera_model: String,
        lens_model: String,
        date_taken: String,
        rating: u8,
        pick_status: Option<String>,
        color_label: Option<String>,
        file_mtime: i64,
        updated_at: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    DeletePhoto {
        raw_path: String,
        ack: Sender<Result<(), StorageError>>,
    },
    AddWatchedRoot {
        root_key: String,
        label: String,
        now: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    RemoveWatchedRoot {
        root_key: String,
        ack: Sender<Result<(), StorageError>>,
    },
    SaveGlobalCollection {
        id: String,
        name: String,
        filter_json: String,
        now: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    DeleteGlobalCollection {
        id: String,
        ack: Sender<Result<(), StorageError>>,
    },
    MarkExportFolder {
        folder_key: String,
        prefix: String,
        now: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    UpdateSemanticFeatures {
        raw_path: String,
        clip_embedding: Option<Vec<u8>>,
        phash: Option<i64>,
        sharpness: Option<f64>,
        indexed_mtime: i64,
        ack: Sender<Result<(), StorageError>>,
    },
    CheckpointAndQuit(Sender<Result<(), StorageError>>),
}

/// Global rebuildable library index backed by WAL SQLite (`library.db`).
#[derive(Clone)]
pub struct GlobalLibraryDb {
    db_path: PathBuf,
    tx: Sender<WriterCmd>,
    handle: Arc<Mutex<Option<thread::JoinHandle<()>>>>,
}

impl std::fmt::Debug for GlobalLibraryDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalLibraryDb")
            .field("db_path", &self.db_path)
            .finish_non_exhaustive()
    }
}

pub(crate) fn db_err(err: impl std::fmt::Display) -> StorageError {
    StorageError::Database(err.to_string())
}

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    def: &str,
) -> Result<(), StorageError> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db_err)?;
    let exists = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(db_err)?
        .filter_map(Result::ok)
        .any(|col| col == column);
    if !exists {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {def}"),
            [],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

fn init_writer_connection(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -20000;",
    )
    .map_err(db_err)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS photos (
            raw_path TEXT PRIMARY KEY,
            folder_key TEXT NOT NULL,
            camera_make TEXT NOT NULL,
            camera_model TEXT NOT NULL,
            rating INTEGER NOT NULL,
            pick_status TEXT NOT NULL,
            color_label TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS watched_roots (
            root_key TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            added_at INTEGER NOT NULL,
            last_scan INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS global_collections (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            filter_json TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS export_folders (
            folder_key TEXT PRIMARY KEY,
            created_at INTEGER NOT NULL
        );",
    )
    .map_err(db_err)?;
    ensure_column(conn, "photos", "lens_model", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "photos", "date_taken", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "photos", "file_mtime", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "photos", "root_key", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "photos", "display_path", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "photos", "clip_embedding", "BLOB")?;
    ensure_column(conn, "photos", "phash", "INTEGER")?;
    ensure_column(conn, "photos", "sharpness", "REAL")?;
    ensure_column(
        conn,
        "photos",
        "semantic_indexed_mtime",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_photos_folder ON photos(folder_key);
        CREATE INDEX IF NOT EXISTS idx_photos_rating ON photos(rating);
        CREATE INDEX IF NOT EXISTS idx_photos_pick ON photos(pick_status);
        CREATE INDEX IF NOT EXISTS idx_photos_label ON photos(color_label);
        CREATE INDEX IF NOT EXISTS idx_photos_date ON photos(date_taken);
        CREATE INDEX IF NOT EXISTS idx_photos_camera ON photos(camera_model);
        CREATE INDEX IF NOT EXISTS idx_photos_lens ON photos(lens_model);
        CREATE INDEX IF NOT EXISTS idx_photos_root ON photos(root_key);",
    )
    .map_err(db_err)?;
    Ok(())
}

fn writer_loop(
    db_path: PathBuf,
    rx: Receiver<WriterCmd>,
    init_ack: Sender<Result<(), StorageError>>,
) {
    let conn = match Connection::open(&db_path) {
        Ok(c) => c,
        Err(err) => {
            let _ = init_ack.send(Err(db_err(err)));
            return;
        }
    };
    if let Err(err) = init_writer_connection(&conn) {
        let _ = init_ack.send(Err(err));
        return;
    }
    let _ = init_ack.send(Ok(()));

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WriterCmd::Upsert {
                raw_path,
                display_path,
                folder_key,
                camera_make,
                camera_model,
                rating,
                pick_status,
                color_label,
                updated_at,
                ack,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO photos (
                            raw_path, display_path, folder_key, camera_make, camera_model,
                            rating, pick_status, color_label, updated_at
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, COALESCE(?7, 'unflagged'), COALESCE(?8, 'none'), ?9)
                        ON CONFLICT(raw_path) DO UPDATE SET
                            display_path = CASE WHEN excluded.display_path = '' THEN photos.display_path ELSE excluded.display_path END,
                            folder_key = excluded.folder_key,
                            camera_make = CASE WHEN excluded.camera_make = '' THEN photos.camera_make ELSE excluded.camera_make END,
                            camera_model = CASE WHEN excluded.camera_model = '' THEN photos.camera_model ELSE excluded.camera_model END,
                            rating = excluded.rating,
                            pick_status = COALESCE(?7, photos.pick_status),
                            color_label = COALESCE(?8, photos.color_label),
                            updated_at = excluded.updated_at",
                        params![
                            raw_path,
                            display_path,
                            folder_key,
                            camera_make,
                            camera_model,
                            i64::from(rating.min(5)),
                            pick_status,
                            color_label,
                            updated_at,
                        ],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::DeleteFolderTree {
                folder_key,
                prefix,
                ack,
            } => {
                let res = conn
                    .execute(
                        "DELETE FROM photos WHERE folder_key = ?1 OR folder_key LIKE ?2",
                        params![folder_key, prefix],
                    )
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::UpsertIndexed {
                raw_path,
                display_path,
                folder_key,
                root_key,
                camera_make,
                camera_model,
                lens_model,
                date_taken,
                rating,
                pick_status,
                color_label,
                file_mtime,
                updated_at,
                ack,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO photos (
                            raw_path, display_path, folder_key, root_key, camera_make, camera_model, lens_model,
                            date_taken, rating, pick_status, color_label, file_mtime, updated_at
                        ) VALUES (
                            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                            COALESCE(?10, 'unflagged'), COALESCE(?11, 'none'), ?12, ?13
                        )
                        ON CONFLICT(raw_path) DO UPDATE SET
                            display_path = CASE WHEN excluded.display_path = '' THEN photos.display_path ELSE excluded.display_path END,
                            folder_key = excluded.folder_key,
                            root_key = CASE WHEN excluded.root_key = '' THEN photos.root_key ELSE excluded.root_key END,
                            camera_make = CASE WHEN excluded.camera_make = '' THEN photos.camera_make ELSE excluded.camera_make END,
                            camera_model = CASE WHEN excluded.camera_model = '' THEN photos.camera_model ELSE excluded.camera_model END,
                            lens_model = CASE WHEN excluded.lens_model = '' THEN photos.lens_model ELSE excluded.lens_model END,
                            date_taken = CASE WHEN excluded.date_taken = '' THEN photos.date_taken ELSE excluded.date_taken END,
                            rating = excluded.rating,
                            pick_status = COALESCE(?10, photos.pick_status),
                            color_label = COALESCE(?11, photos.color_label),
                            file_mtime = excluded.file_mtime,
                            updated_at = excluded.updated_at",
                        params![
                            raw_path,
                            display_path,
                            folder_key,
                            root_key,
                            camera_make,
                            camera_model,
                            lens_model,
                            date_taken,
                            i64::from(rating.min(5)),
                            pick_status,
                            color_label,
                            file_mtime,
                            updated_at,
                        ],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::DeletePhoto { raw_path, ack } => {
                let res = conn
                    .execute("DELETE FROM photos WHERE raw_path = ?1", params![raw_path])
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::AddWatchedRoot {
                root_key,
                label,
                now,
                ack,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO watched_roots (root_key, label, added_at, last_scan)
                         VALUES (?1, ?2, ?3, ?3)
                         ON CONFLICT(root_key) DO UPDATE SET label = excluded.label, last_scan = excluded.last_scan",
                        params![root_key, label, now],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::RemoveWatchedRoot { root_key, ack } => {
                let res = conn
                    .execute(
                        "DELETE FROM watched_roots WHERE root_key = ?1",
                        params![root_key],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::SaveGlobalCollection {
                id,
                name,
                filter_json,
                now,
                ack,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO global_collections (id, name, filter_json, created_at)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(id) DO UPDATE SET name = excluded.name, filter_json = excluded.filter_json",
                        params![id, name, filter_json, now],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::UpdateSemanticFeatures {
                raw_path,
                clip_embedding,
                phash,
                sharpness,
                indexed_mtime,
                ack,
            } => {
                let res = conn
                    .execute(
                        "UPDATE photos
                         SET clip_embedding = ?2,
                             phash = ?3,
                             sharpness = ?4,
                             semantic_indexed_mtime = ?5
                         WHERE raw_path = ?1",
                        params![raw_path, clip_embedding, phash, sharpness, indexed_mtime],
                    )
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::DeleteGlobalCollection { id, ack } => {
                let res = conn
                    .execute("DELETE FROM global_collections WHERE id = ?1", params![id])
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::MarkExportFolder {
                folder_key,
                prefix,
                now,
                ack,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO export_folders (folder_key, created_at) VALUES (?1, ?2)
                         ON CONFLICT(folder_key) DO UPDATE SET created_at = excluded.created_at",
                        params![folder_key, now],
                    )
                    .and_then(|_| {
                        conn.execute(
                            "DELETE FROM photos WHERE folder_key = ?1 OR folder_key LIKE ?2",
                            params![folder_key, prefix],
                        )
                    })
                    .map(|_| ())
                    .map_err(db_err);
                let _ = ack.send(res);
            }
            WriterCmd::CheckpointAndQuit(ack) => {
                let res = conn
                    .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                    .map_err(db_err);
                let _ = ack.send(res);
                return;
            }
        }
    }
}

/// Bundled fields for a federated library photo upsert with `mtime` and EXIF facets.
#[derive(Debug, Clone)]
pub struct IndexedPhotoInput<'a> {
    pub photo_path: &'a Path,
    pub root_path: &'a Path,
    pub camera_make: String,
    pub camera_model: String,
    pub lens_model: String,
    pub date_taken: String,
    pub rating: u8,
    pub pick_status: Option<PickStatus>,
    pub color_label: Option<ColorLabel>,
    pub file_mtime: i64,
}

/// Bundled fields for a single-writer library metadata upsert command.
struct PhotoUpsertRecord<'a> {
    photo_path: &'a Path,
    camera_make: String,
    camera_model: String,
    rating: u8,
    pick_status: Option<String>,
    color_label: Option<String>,
    updated_at: i64,
}

impl GlobalLibraryDb {
    /// Opens or initializes `library.db` with a dedicated single-writer thread.
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, StorageError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let (tx, rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel();
        let writer_path = path.clone();
        let handle = thread::spawn(move || writer_loop(writer_path, rx, init_tx));
        init_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer failed to start".to_owned()))??;
        Ok(Self {
            db_path: path,
            tx,
            handle: Arc::new(Mutex::new(Some(handle))),
        })
    }

    /// Opens a concurrent read-only SQLite connection to `library.db`.
    pub fn open_reader(&self) -> Result<Connection, StorageError> {
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")
            .map_err(db_err)?;
        Ok(conn)
    }

    /// Upserts star rating for `photo_path`, preserving existing pick/label when `None`.
    pub fn upsert_rating(
        &self,
        photo_path: &Path,
        rating: u8,
        pick_status: Option<PickStatus>,
        color_label: Option<ColorLabel>,
    ) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.send_upsert(PhotoUpsertRecord {
            photo_path,
            camera_make: String::new(),
            camera_model: String::new(),
            rating,
            pick_status: pick_status.map(|p| pick_to_str(p).to_owned()),
            color_label: color_label.map(|l| label_to_str(l).to_owned()),
            updated_at: now,
        })
    }

    /// Upserts full metadata for `photo_path` via the single-writer queue.
    pub fn upsert_metadata(
        &self,
        photo_path: &Path,
        meta: &PhotoMetadata,
    ) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.send_upsert(PhotoUpsertRecord {
            photo_path,
            camera_make: meta.camera_make.clone(),
            camera_model: meta.camera_model.clone(),
            rating: meta.rating,
            pick_status: Some(pick_to_str(meta.pick).to_owned()),
            color_label: Some(label_to_str(meta.label).to_owned()),
            updated_at: now,
        })
    }

    fn send_upsert(&self, record: PhotoUpsertRecord<'_>) -> Result<(), StorageError> {
        let PhotoUpsertRecord {
            photo_path,
            camera_make,
            camera_model,
            rating,
            pick_status,
            color_label,
            updated_at,
        } = record;
        let raw_path = normalize_path_key(photo_path);
        let display_path = photo_path.to_string_lossy().into_owned();
        let folder_key = normalize_path_key(photo_path.parent().unwrap_or_else(|| Path::new("")));
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::Upsert {
                raw_path,
                display_path,
                folder_key,
                camera_make,
                camera_model,
                rating,
                pick_status,
                color_label,
                updated_at,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Imports ratings/metadata from a legacy `<folder>/.rraw/cache.db` strictly read-only.
    pub fn import_legacy_cache_db(&self, legacy_db: &Path) -> Result<usize, StorageError> {
        let conn = Connection::open_with_flags(legacy_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(db_err)?;
        let mut stmt = conn
            .prepare(
                "SELECT raw_path, camera_make, camera_model, rating, pick_status, color_label, updated_at
                 FROM photos",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?.clamp(0, 5) as u8,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(db_err)?;
        let mut imported = 0usize;
        for row in rows {
            let (raw_path, make, model, rating, pick, label, updated_at) = row.map_err(db_err)?;
            self.send_upsert(PhotoUpsertRecord {
                photo_path: Path::new(&raw_path),
                camera_make: make,
                camera_model: model,
                rating,
                pick_status: Some(pick),
                color_label: Some(label),
                updated_at,
            })?;
            imported += 1;
        }
        Ok(imported)
    }

    /// Queries normalized `(raw_path, rating)` pairs for all indexed photos inside `folder`.
    pub fn query_folder_ratings(&self, folder: &Path) -> Result<Vec<(String, u8)>, StorageError> {
        let folder_key = normalize_path_key(folder);
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare("SELECT raw_path, rating FROM photos WHERE folder_key = ?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![folder_key], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?.clamp(0, 5) as u8,
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Queries indexed `(raw_path, rating, pick_status, color_label)` for all photos inside `folder`.
    pub fn query_folder_flags(&self, folder: &Path) -> Result<Vec<FolderPhotoFlags>, StorageError> {
        let folder_key = normalize_path_key(folder);
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare(
                "SELECT raw_path, rating, pick_status, color_label FROM photos WHERE folder_key = ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![folder_key], |r| {
                let pick = r.get::<_, String>(2)?;
                let label = r.get::<_, String>(3)?;
                Ok(FolderPhotoFlags {
                    raw_path: r.get::<_, String>(0)?,
                    rating: r.get::<_, i64>(1)?.clamp(0, 5) as u8,
                    pick_status: str_to_pick(&pick),
                    color_label: str_to_label(&label),
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Upserts a federated photo entry with `file_mtime`, root key, lens, and capture date.
    pub fn upsert_indexed_photo(&self, input: IndexedPhotoInput<'_>) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let raw_path = normalize_path_key(input.photo_path);
        let display_path = input.photo_path.to_string_lossy().into_owned();
        let folder_key =
            normalize_path_key(input.photo_path.parent().unwrap_or_else(|| Path::new("")));
        let root_key = normalize_path_key(input.root_path);
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::UpsertIndexed {
                raw_path,
                display_path,
                folder_key,
                root_key,
                camera_make: input.camera_make,
                camera_model: input.camera_model,
                lens_model: input.lens_model,
                date_taken: input.date_taken,
                rating: input.rating,
                pick_status: input.pick_status.map(|p| pick_to_str(p).to_owned()),
                color_label: input.color_label.map(|l| label_to_str(l).to_owned()),
                file_mtime: input.file_mtime,
                updated_at: now,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Removes a single deleted photo from `library.db`.
    pub fn delete_photo(&self, photo_path: &Path) -> Result<(), StorageError> {
        let raw_path = normalize_path_key(photo_path);
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::DeletePhoto {
                raw_path,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Registers or refreshes a watched root directory in `library.db`.
    pub fn add_watched_root(&self, root: &Path) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let root_key = normalize_path_key(root);
        let label = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| root_key.clone());
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::AddWatchedRoot {
                root_key,
                label,
                now,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Unregisters a watched root directory from `library.db`.
    pub fn remove_watched_root(&self, root: &Path) -> Result<(), StorageError> {
        let root_key = normalize_path_key(root);
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::RemoveWatchedRoot {
                root_key,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Saves or updates a global smart collection filter in `library.db`.
    pub fn save_global_collection(
        &self,
        id: &str,
        name: &str,
        filter: &crate::library_queries::LibraryQueryFilter,
    ) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let filter_json = serde_json::to_string(filter)
            .map_err(|e| StorageError::Database(format!("Failed to serialize collection: {e}")))?;
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::SaveGlobalCollection {
                id: id.to_owned(),
                name: name.to_owned(),
                filter_json,
                now,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Persists MobileCLIP embedding, 64-bit pHash, and sharpness score for an indexed photo.
    pub fn update_photo_semantic_features(
        &self,
        photo_path: &Path,
        clip_embedding: Option<&[u8]>,
        phash: Option<u64>,
        sharpness: Option<f32>,
        indexed_mtime: i64,
    ) -> Result<(), StorageError> {
        let raw_path = normalize_path_key(photo_path);
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::UpdateSemanticFeatures {
                raw_path,
                clip_embedding: clip_embedding.map(|b| b.to_vec()),
                phash: phash.map(|h| h as i64),
                sharpness: sharpness.map(f64::from),
                indexed_mtime,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Deletes a saved global collection by `id`.
    pub fn delete_global_collection(&self, id: &str) -> Result<(), StorageError> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::DeleteGlobalCollection {
                id: id.to_owned(),
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Marks `dir` as an export output directory and purges any indexed photos inside it.
    pub fn mark_export_folder(&self, dir: &Path) -> Result<(), StorageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let folder_key = normalize_path_key(dir);
        let sep = if cfg!(windows) { '\\' } else { '/' };
        let prefix = format!("{folder_key}{sep}%");
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::MarkExportFolder {
                folder_key,
                prefix,
                now,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Removes all indexed photos belonging to `folder` or any of its subdirectories.
    pub fn delete_folder_tree(&self, folder: &Path) -> Result<usize, StorageError> {
        let folder_key = normalize_path_key(folder);
        let sep = if cfg!(windows) { '\\' } else { '/' };
        let prefix = format!("{folder_key}{sep}%");
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::DeleteFolderTree {
                folder_key,
                prefix,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))?
    }

    /// Flushes WAL (`TRUNCATE`) and cleanly shuts down the single-writer thread.
    pub fn checkpoint_and_close(self) -> Result<(), StorageError> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(WriterCmd::CheckpointAndQuit(ack_tx))
            .map_err(|_| StorageError::Database("Library writer channel closed".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| StorageError::Database("Library writer ack dropped".to_owned()))??;
        if let Ok(mut guard) = self.handle.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        Ok(())
    }
}

pub(crate) const fn pick_to_str(pick: PickStatus) -> &'static str {
    match pick {
        PickStatus::Unflagged => "unflagged",
        PickStatus::Pick => "pick",
        PickStatus::Reject => "reject",
    }
}

/// Indexed rating, pick status, and color label for a photo inside a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPhotoFlags {
    pub raw_path: String,
    pub rating: u8,
    pub pick_status: PickStatus,
    pub color_label: ColorLabel,
}

pub(crate) const fn str_to_pick(s: &str) -> PickStatus {
    match s.as_bytes() {
        b"pick" => PickStatus::Pick,
        b"reject" => PickStatus::Reject,
        _ => PickStatus::Unflagged,
    }
}

pub(crate) const fn str_to_label(s: &str) -> ColorLabel {
    match s.as_bytes() {
        b"red" => ColorLabel::Red,
        b"yellow" => ColorLabel::Yellow,
        b"green" => ColorLabel::Green,
        b"blue" => ColorLabel::Blue,
        b"purple" => ColorLabel::Purple,
        _ => ColorLabel::None,
    }
}

pub(crate) const fn label_to_str(label: ColorLabel) -> &'static str {
    match label {
        ColorLabel::None => "none",
        ColorLabel::Red => "red",
        ColorLabel::Yellow => "yellow",
        ColorLabel::Green => "green",
        ColorLabel::Blue => "blue",
        ColorLabel::Purple => "purple",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteDamIndex;

    #[test]
    fn single_writer_and_concurrent_reader_roundtrip() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rraw_libdb_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let db = GlobalLibraryDb::open(dir.join("library.db")).map_err(|e| e.to_string())?;
        let photo = dir.join("DSC0001.ARW");
        db.upsert_rating(&photo, 4, Some(PickStatus::Pick), Some(ColorLabel::Green))
            .map_err(|e| e.to_string())?;
        // Star-only update must preserve existing pick/label
        db.upsert_rating(&photo, 5, None, None)
            .map_err(|e| e.to_string())?;
        let rows = db.query_folder_ratings(&dir).map_err(|e| e.to_string())?;
        if rows.len() != 1 || rows[0].1 != 5 {
            return Err(format!("unexpected rows: {rows:?}"));
        }
        db.checkpoint_and_close().map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn imports_legacy_cache_db_read_only() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rraw_legacy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let legacy = SqliteDamIndex::open_session_database(&dir).map_err(|e| e.to_string())?;
        let photo = dir.join("IMG_0001.CR3");
        legacy
            .update_ratings(&photo, 5, ColorLabel::None, PickStatus::Unflagged)
            .map_err(|e| e.to_string())?;
        drop(legacy);

        let global = GlobalLibraryDb::open(dir.join("library.db")).map_err(|e| e.to_string())?;
        let count = global
            .import_legacy_cache_db(&dir.join(".rraw/cache.db"))
            .map_err(|e| e.to_string())?;
        if count != 1 {
            return Err(format!("expected 1 imported row, got {count}"));
        }
        global.checkpoint_and_close().map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn query_folder_flags_roundtrip() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rraw_flags_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let db = GlobalLibraryDb::open(dir.join("library.db")).map_err(|e| e.to_string())?;
        let photo = dir.join("IMG_0042.ARW");
        db.upsert_rating(&photo, 3, Some(PickStatus::Pick), Some(ColorLabel::Blue))
            .map_err(|e| e.to_string())?;
        let flags = db.query_folder_flags(&dir).map_err(|e| e.to_string())?;
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].rating, 3);
        assert_eq!(flags[0].pick_status, PickStatus::Pick);
        assert_eq!(flags[0].color_label, ColorLabel::Blue);
        db.checkpoint_and_close().map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
