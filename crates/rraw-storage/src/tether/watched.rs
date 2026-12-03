use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::{is_supported_raw_filename, send_with_backpressure, TetherEvent, TetherSource};
use crate::StorageError;

/// Watches a local directory via OS filesystem events and emits RAW captures into a bounded channel.
pub struct WatchedFolderSession {
    watch_dir: PathBuf,
    _watcher: RecommendedWatcher,
}

impl WatchedFolderSession {
    /// Starts watching `watch_dir` (non-recursively) for newly created or modified RAW files.
    pub fn start(watch_dir: PathBuf, tx: Sender<TetherEvent>) -> Result<Self, StorageError> {
        if !watch_dir.is_dir() {
            return Err(StorageError::Io(std::io::Error::new(
                ErrorKind::NotFound,
                format!("watch directory does not exist: {}", watch_dir.display()),
            )));
        }

        let canonical = watch_dir
            .canonicalize()
            .unwrap_or_else(|_| watch_dir.clone());
        let seen: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));

        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| match res {
                Ok(event) => {
                    if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                        return;
                    }
                    for path in &event.paths {
                        if !is_supported_raw_filename(path) || !path.is_file() {
                            continue;
                        }
                        let key = path.canonicalize().unwrap_or_else(|_| path.clone());
                        let is_new = {
                            let mut guard = seen.lock().unwrap_or_else(|e| e.into_inner());
                            guard.insert(key)
                        };
                        if !is_new {
                            continue;
                        }
                        let _ = send_with_backpressure(
                            &tx,
                            TetherEvent::Captured {
                                path: path.clone(),
                                source: TetherSource::WatchedFolder,
                            },
                        );
                    }
                }
                Err(err) => {
                    let _ = send_with_backpressure(&tx, TetherEvent::Error(err.to_string()));
                }
            },
            Config::default(),
        )
        .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))?;

        watcher
            .watch(&canonical, RecursiveMode::Recursive)
            .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))?;

        Ok(Self {
            watch_dir: canonical,
            _watcher: watcher,
        })
    }

    /// Returns the canonicalized directory currently being watched.
    #[must_use]
    pub fn watch_dir(&self) -> &Path {
        &self.watch_dir
    }

    /// Stops the filesystem watcher by dropping the session.
    pub fn stop(self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn watched_folder_ingests_ten_dropped_raw_files() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_tether_test_{}", std::process::id()));
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        fs::create_dir_all(&dir)?;

        let (tx, rx) = super::super::bounded_tether_channel();
        let session = WatchedFolderSession::start(dir.clone(), tx)?;

        for i in 0..10 {
            let file_path = dir.join(format!("shot_{i:02}.arw"));
            fs::write(&file_path, b"fake raw data")?;
        }
        fs::write(dir.join("ignored_photo.jpg"), b"fake jpg data")?;

        let mut received = Vec::new();
        while received.len() < 10 {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(TetherEvent::Captured { path, source }) => {
                    assert_eq!(source, TetherSource::WatchedFolder);
                    received.push(path);
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }

        assert_eq!(received.len(), 10, "expected 10 captured RAW events");
        assert!(
            received
                .iter()
                .all(|p| p.extension().and_then(|e| e.to_str()) == Some("arw")),
            "only .arw files should be ingested"
        );

        session.stop();
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
