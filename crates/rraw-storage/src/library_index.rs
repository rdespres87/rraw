#![forbid(unsafe_code)]

//! Multi-root federated library indexer with `notify` debouncing (`500 ms`),
//! rate-limiting (`10 events/s`), and `mtime` reconciliation against `.rraw.json` sidecars.

use crate::error::StorageError;
use crate::library_db::{GlobalLibraryDb, IndexedPhotoInput};
use crate::paths::{default_ignored_folder_patterns, is_folder_ignored};
use crate::SidecarPaths;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rraw_core::{ColorLabel, PickStatus};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Debounce window (`500 ms`) before reconciling a burst of filesystem events for a path.
pub const DEBOUNCE_MS: u64 = 500;

/// Maximum number of filesystem reconciliation operations executed per second.
pub const MAX_EVENTS_PER_SEC: usize = 10;

const MAX_SIDECAR_BYTES: u64 = 2 * 1024 * 1024;

/// Lightweight metadata extracted by a caller-supplied EXIF/RAW prober.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeResult {
    pub camera_make: String,
    pub camera_model: String,
    pub lens_model: String,
    pub date_taken: String,
}

/// Callback used by the indexer to probe EXIF metadata without coupling `rraw-storage` to `rraw-decode`.
pub type MetadataProbeFn = Arc<dyn Fn(&Path) -> Option<ProbeResult> + Send + Sync>;

/// Summary counters returned by `reconcile_root_sync`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexStats {
    pub scanned: usize,
    pub updated: usize,
    pub skipped_mtime: usize,
    pub removed: usize,
}

/// Returns `true` if `path` has a supported RAW image extension (case-insensitive).
#[must_use]
pub fn is_supported_raw_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "nrw"
            | "dng"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "iiq"
            | "x3f"
    )
}

/// Returns `true` if `path` has a supported non-RAW standard image extension (case-insensitive).
#[must_use]
pub fn is_supported_image_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "jxl" | "heic"
    )
}

/// Returns `true` if `path` is any supported RAW or standard image file for the federated library.
#[must_use]
pub fn is_supported_library_file(path: &Path) -> bool {
    is_supported_raw_file(path) || is_supported_image_file(path)
}

/// Returns the file modification timestamp in whole Unix seconds, or `None` on failure.
#[must_use]
pub fn file_mtime_secs(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let duration = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(duration.as_secs() as i64)
}

fn read_sidecar_flags(raw_path: &Path) -> (u8, Option<PickStatus>, Option<ColorLabel>) {
    let sidecar = SidecarPaths::from_raw_path(raw_path);
    let Ok(file) = std::fs::File::open(&sidecar.recipe_json) else {
        return (0, None, None);
    };
    let mut buf = Vec::new();
    if file
        .take(MAX_SIDECAR_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() as u64 > MAX_SIDECAR_BYTES
    {
        return (0, None, None);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&buf) else {
        return (0, None, None);
    };

    let rating = value
        .get("rating")
        .and_then(serde_json::Value::as_u64)
        .filter(|&r| r <= 5)
        .unwrap_or(0) as u8;

    let pick_status = value
        .get("pick_status")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| match s.to_ascii_lowercase().as_str() {
            "pick" => Some(PickStatus::Pick),
            "reject" => Some(PickStatus::Reject),
            "unflagged" => Some(PickStatus::Unflagged),
            _ => None,
        });

    let color_label = value
        .get("color_label")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| match s.to_ascii_lowercase().as_str() {
            "red" => Some(ColorLabel::Red),
            "yellow" => Some(ColorLabel::Yellow),
            "green" => Some(ColorLabel::Green),
            "blue" => Some(ColorLabel::Blue),
            "purple" => Some(ColorLabel::Purple),
            "none" => Some(ColorLabel::None),
            _ => None,
        });

    (rating, pick_status, color_label)
}

/// Reconciles a single RAW file against `library.db` using `file_mtime` and its portable `.rraw.json` sidecar.
/// Returns `Ok(true)` if the database was updated or deleted, or `Ok(false)` if `mtime` matched and write was skipped.
pub fn reconcile_raw_path(
    db: &GlobalLibraryDb,
    root: &Path,
    raw_path: &Path,
    probe: &MetadataProbeFn,
    force_sidecar: bool,
) -> Result<bool, StorageError> {
    if !raw_path.exists() {
        db.delete_photo(raw_path)?;
        return Ok(true);
    }

    let sidecar_mtime =
        file_mtime_secs(&SidecarPaths::from_raw_path(raw_path).recipe_json).unwrap_or(0);
    let disk_mtime = file_mtime_secs(raw_path).unwrap_or(0).max(sidecar_mtime);
    if !force_sidecar && db.get_file_mtime(raw_path)? == Some(disk_mtime) {
        return Ok(false);
    }

    let probe_result = probe(raw_path).unwrap_or_default();
    let (rating, pick_status, color_label) = read_sidecar_flags(raw_path);

    db.upsert_indexed_photo(IndexedPhotoInput {
        photo_path: raw_path,
        root_path: root,
        camera_make: probe_result.camera_make,
        camera_model: probe_result.camera_model,
        lens_model: probe_result.lens_model,
        date_taken: probe_result.date_taken,
        rating,
        pick_status,
        color_label,
        file_mtime: disk_mtime,
    })?;
    Ok(true)
}

fn is_path_excluded(db: &GlobalLibraryDb, path: &Path, root: &Path, ignored: &[String]) -> bool {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.')
            || name.eq_ignore_ascii_case("export")
            || name.eq_ignore_ascii_case("exports")
            || name.eq_ignore_ascii_case("timelapse")
            || name.eq_ignore_ascii_case("timelapses")
            || is_folder_ignored(dir, ignored)
            || db.is_export_folder(dir).unwrap_or(false)
        {
            return true;
        }
        if dir == root {
            break;
        }
        cur = dir.parent();
    }
    false
}

/// Synchronously scans a watched root directory, skipping files whose `mtime` has not changed.
pub fn reconcile_root_sync(
    db: &GlobalLibraryDb,
    root: &Path,
    probe: &MetadataProbeFn,
) -> Result<IndexStats, StorageError> {
    let mut stats = IndexStats::default();
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    db.add_watched_root(&canonical_root)?;
    let mut stack = vec![canonical_root.clone()];
    let ignored = default_ignored_folder_patterns();

    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.starts_with('.')
                    || name.eq_ignore_ascii_case("export")
                    || name.eq_ignore_ascii_case("exports")
                    || name.eq_ignore_ascii_case("timelapse")
                    || name.eq_ignore_ascii_case("timelapses")
                    || is_folder_ignored(&path, &ignored)
                    || db.is_export_folder(&path).unwrap_or(false)
                {
                    let _ = db.delete_folder_tree(&path);
                    continue;
                }
                stack.push(path);
            } else if path.is_file() && is_supported_library_file(&path) {
                stats.scanned += 1;
                if reconcile_raw_path(db, &canonical_root, &path, probe, false)? {
                    stats.updated += 1;
                } else {
                    stats.skipped_mtime += 1;
                }
            }
        }
    }
    Ok(stats)
}

fn raw_path_from_sidecar(sidecar_path: &Path) -> Option<PathBuf> {
    let parent = sidecar_path.parent()?;
    if parent.file_name()?.to_str()? != ".rraw" {
        return None;
    }
    let file_name = sidecar_path.file_name()?.to_str()?;
    let photo_name = file_name.strip_suffix(".rraw.json")?;
    let grandparent = parent.parent()?;
    Some(grandparent.join(photo_name))
}

fn resolve_event_target(path: &Path) -> Option<(PathBuf, bool)> {
    let is_rraw_sidecar = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".rraw.json"));
    if is_rraw_sidecar {
        raw_path_from_sidecar(path).map(|p| (p, true))
    } else if is_supported_library_file(path) {
        Some((path.to_path_buf(), false))
    } else {
        None
    }
}

fn flush_ready_events(
    pending: &mut HashMap<PathBuf, Instant>,
    roots: &Arc<Mutex<Vec<PathBuf>>>,
    db: &GlobalLibraryDb,
    probe: &MetadataProbeFn,
    last_reconcile: &mut Option<Instant>,
) {
    let now = Instant::now();
    let debounce = Duration::from_millis(DEBOUNCE_MS);
    let min_spacing = Duration::from_millis((1000 / MAX_EVENTS_PER_SEC).max(1) as u64);

    if let Some(prev) = *last_reconcile {
        if now.duration_since(prev) < min_spacing {
            return;
        }
    }

    let next_ready = pending
        .iter()
        .find(|(_, ts)| now.duration_since(**ts) >= debounce)
        .map(|(p, _)| p.clone());

    if let Some(path) = next_ready {
        pending.remove(&path);
        *last_reconcile = Some(now);
        if let Some((raw_path, force_sidecar)) = resolve_event_target(&path) {
            let matched_root = roots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .find(|r| raw_path.starts_with(r))
                .cloned();
            if let Some(root) = matched_root {
                let ignored = default_ignored_folder_patterns();
                if !is_path_excluded(db, &raw_path, &root, &ignored) {
                    let _ = reconcile_raw_path(db, &root, &raw_path, probe, force_sidecar);
                }
            }
        }
    }
}

/// Multi-root background filesystem watcher that keeps `library.db` synchronized with disk changes.
pub struct LibraryIndexWatcher {
    watcher: RecommendedWatcher,
    stop: Arc<AtomicBool>,
    roots: Arc<Mutex<Vec<PathBuf>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for LibraryIndexWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibraryIndexWatcher")
            .finish_non_exhaustive()
    }
}

impl LibraryIndexWatcher {
    /// Starts the debounced, rate-limited background `notify` watcher.
    pub fn start(db: GlobalLibraryDb, probe: MetadataProbeFn) -> Result<Self, StorageError> {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let stop = Arc::new(AtomicBool::new(false));
        let roots = Arc::new(Mutex::new(Vec::new()));

        let watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    if matches!(
                        event.kind,
                        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                    ) {
                        for path in event.paths {
                            let _ = tx.send(path);
                        }
                    }
                }
            },
            notify::Config::default(),
        )
        .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))?;

        let stop_clone = Arc::clone(&stop);
        let roots_clone = Arc::clone(&roots);
        let worker = std::thread::spawn(move || {
            let mut pending: HashMap<PathBuf, Instant> = HashMap::new();
            let mut last_reconcile: Option<Instant> = None;

            while !stop_clone.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(path) => {
                        if resolve_event_target(&path).is_some() {
                            pending.insert(path, Instant::now());
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                flush_ready_events(&mut pending, &roots_clone, &db, &probe, &mut last_reconcile);
            }
        });

        Ok(Self {
            watcher,
            stop,
            roots,
            worker: Some(worker),
        })
    }

    /// Registers a directory root for recursive watching.
    pub fn watch_root(&mut self, root: &Path) -> Result<(), StorageError> {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        self.watcher
            .watch(&canonical, RecursiveMode::Recursive)
            .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))?;
        let mut guard = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.iter().any(|r| r == &canonical) {
            guard.push(canonical);
        }
        Ok(())
    }

    /// Unregisters a previously watched directory root.
    pub fn unwatch_root(&mut self, root: &Path) -> Result<(), StorageError> {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let _ = self.watcher.unwatch(&canonical);
        let mut guard = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|r| r != &canonical && r != root);
        Ok(())
    }

    /// Returns a snapshot of currently watched root directories.
    #[must_use]
    pub fn watched_roots(&self) -> Vec<PathBuf> {
        self.roots.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for LibraryIndexWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryQueryFilter;

    fn test_probe() -> MetadataProbeFn {
        Arc::new(|_| {
            Some(ProbeResult {
                camera_make: "Sony".to_owned(),
                camera_model: "ILCE-7M4".to_owned(),
                lens_model: "FE 35mm F1.4 GM".to_owned(),
                date_taken: "2026-06-15 10:00:00".to_owned(),
            })
        })
    }

    #[test]
    fn skips_unchanged_mtime_on_rescan() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_mtime_skip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let raw = dir.join("DSC0001.ARW");
        std::fs::write(&raw, b"dummy-raw")?;

        let db = GlobalLibraryDb::open(dir.join("library.db"))?;
        let probe = test_probe();

        let first = reconcile_root_sync(&db, &dir, &probe)?;
        assert_eq!(first.scanned, 1);
        assert_eq!(first.updated, 1);
        assert_eq!(first.skipped_mtime, 0);

        let second = reconcile_root_sync(&db, &dir, &probe)?;
        assert_eq!(second.scanned, 1);
        assert_eq!(second.updated, 0);
        assert_eq!(second.skipped_mtime, 1);

        db.checkpoint_and_close()?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn reconciles_mtime_without_corruption_under_notify_burst(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_burst_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".rraw"))?;
        let raw = dir.join("DSC0099.ARW");
        std::fs::write(&raw, b"raw-v1")?;

        // Write portable sidecar source of truth with 5-star rating
        let sidecar = SidecarPaths::from_raw_path(&raw).recipe_json;
        std::fs::write(
            &sidecar,
            r#"{"rating":5,"pick_status":"pick","color_label":"green"}"#,
        )?;

        let db = GlobalLibraryDb::open(dir.join("library.db"))?;
        let mut watcher = LibraryIndexWatcher::start(db.clone(), test_probe())?;
        watcher.watch_root(&dir)?;

        // Burst 20 rapid writes on the same RAW file and sidecar
        for idx in 0..20 {
            std::fs::write(&raw, format!("raw-burst-{idx}"))?;
        }

        // Wait up to 3s for 500ms debounce + rate-limited reconciliation
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut found = Vec::new();
        while Instant::now() < deadline {
            found = db.query_library_photos(&LibraryQueryFilter::default())?;
            if found.len() == 1 && found[0].rating == 5 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rating, 5);
        assert_eq!(found[0].pick_status, PickStatus::Pick);
        assert_eq!(found[0].color_label, ColorLabel::Green);
        assert_eq!(found[0].camera_model, "ILCE-7M4");
        assert_eq!(found[0].lens_model, "FE 35mm F1.4 GM");

        drop(watcher);
        db.checkpoint_and_close()?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
