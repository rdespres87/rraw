#![forbid(unsafe_code)]

//! Dedicated single-writer thread and SQLite WAL schema initialization for `library.db`.

use super::db_err;
use crate::error::StorageError;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

pub(super) enum WriterCmd {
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

pub(super) fn writer_loop(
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
