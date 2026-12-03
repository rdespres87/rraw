pub mod ptp;
pub mod watched;

use std::path::{Path, PathBuf};

pub const TETHER_CHANNEL_CAPACITY: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TetherSource {
    WatchedFolder,
    UsbPtp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TetherEvent {
    Captured { path: PathBuf, source: TetherSource },
    CameraConnected { name: String },
    CameraDisconnected,
    BackpressureDropped { path: PathBuf },
    Error(String),
}

/// Creates a bounded tether event channel (`capacity = 64`) for non-blocking UI ingestion.
#[must_use]
pub fn bounded_tether_channel() -> (
    crossbeam_channel::Sender<TetherEvent>,
    crossbeam_channel::Receiver<TetherEvent>,
) {
    crossbeam_channel::bounded(TETHER_CHANNEL_CAPACITY)
}

/// Sends a tether event without blocking; returns `false` under backpressure or disconnect.
#[must_use]
pub fn send_with_backpressure(
    tx: &crossbeam_channel::Sender<TetherEvent>,
    event: TetherEvent,
) -> bool {
    tx.try_send(event).is_ok()
}

/// Returns `true` when `path` has a recognized camera RAW file extension.
#[must_use]
pub fn is_supported_raw_filename(path: &Path) -> bool {
    const SUPPORTED_EXTENSIONS: &[&str] = &[
        "arw", "cr2", "cr3", "nef", "nrw", "raf", "dng", "orf", "rw2", "pef", "srw", "iiq", "3fr",
        "fff", "erf", "mef", "mos", "kdc", "dcr",
    ];

    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| SUPPORTED_EXTENSIONS.contains(&ext.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bounded_tether_channel_capacity() {
        let (tx, rx) = bounded_tether_channel();

        for i in 0..TETHER_CHANNEL_CAPACITY {
            let event = TetherEvent::CameraConnected {
                name: format!("camera-{i}"),
            };
            assert!(send_with_backpressure(&tx, event));
        }

        let overflow = TetherEvent::CameraConnected {
            name: "overflow".to_owned(),
        };
        assert!(!send_with_backpressure(&tx, overflow));

        let mut count = 0;
        while rx.try_recv().is_ok() {
            count += 1;
        }
        assert_eq!(count, TETHER_CHANNEL_CAPACITY);
    }

    #[test]
    fn test_send_with_backpressure_disconnected() {
        let (tx, rx) = bounded_tether_channel();
        drop(rx);

        assert!(!send_with_backpressure(
            &tx,
            TetherEvent::CameraDisconnected
        ));
    }

    #[test]
    fn test_is_supported_raw_filename() {
        assert!(is_supported_raw_filename(Path::new("photo.ARW")));
        assert!(is_supported_raw_filename(Path::new("photo.cr3")));
        assert!(is_supported_raw_filename(Path::new("photo.dng")));
        assert!(is_supported_raw_filename(Path::new("photo.nef")));
        assert!(!is_supported_raw_filename(Path::new("photo.jpg")));
        assert!(!is_supported_raw_filename(Path::new("photo.png")));
        assert!(!is_supported_raw_filename(Path::new("noext")));
    }
}
