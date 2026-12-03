#![forbid(unsafe_code)]

use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender};
use rraw_storage::tether::{
    bounded_tether_channel,
    ptp::{list_ptp_cameras, PtpCameraInfo},
    watched::WatchedFolderSession,
    TetherEvent,
};

/// Controller managing live tethering (watched folder & USB/PTP camera discovery).
pub struct TetherController {
    pub active: bool,
    pub auto_switch: bool,
    pub watch_dir: Option<PathBuf>,
    pub captured_count: usize,
    pub last_captured_name: Option<String>,
    pub last_error: Option<String>,
    pub ptp_cameras: Vec<PtpCameraInfo>,
    pub tx: Sender<TetherEvent>,
    pub rx: Receiver<TetherEvent>,
    watched_session: Option<WatchedFolderSession>,
}

impl Default for TetherController {
    fn default() -> Self {
        let (tx, rx) = bounded_tether_channel();
        Self {
            active: false,
            auto_switch: true,
            watch_dir: None,
            captured_count: 0,
            last_captured_name: None,
            last_error: None,
            ptp_cameras: Vec::new(),
            tx,
            rx,
            watched_session: None,
        }
    }
}

impl TetherController {
    /// Starts a watched-folder tether session on `dir`.
    pub fn start_watched(&mut self, dir: PathBuf) -> Result<(), String> {
        self.stop();
        match WatchedFolderSession::start(dir.clone(), self.tx.clone()) {
            Ok(session) => {
                self.active = true;
                self.watch_dir = Some(dir);
                self.last_error = None;
                self.watched_session = Some(session);
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                self.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// Stops any active watched-folder tether session.
    pub fn stop(&mut self) {
        self.watched_session = None;
        self.active = false;
    }

    /// Refreshes the list of USB/PTP cameras visible to `nusb`.
    pub fn refresh_ptp_cameras(&mut self) {
        match list_ptp_cameras() {
            Ok(cameras) => {
                self.ptp_cameras = cameras;
                self.last_error = None;
            }
            Err(e) => {
                self.last_error = Some(e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_enables_auto_switch_and_starts_inactive() {
        let ctrl = TetherController::default();
        assert!(ctrl.auto_switch);
        assert!(!ctrl.active);
    }

    #[test]
    fn start_watched_missing_dir_sets_error() {
        let mut ctrl = TetherController::default();
        let missing = PathBuf::from("/nonexistent/path/that/does/not/exist");
        assert!(ctrl.start_watched(missing).is_err());
        assert!(ctrl.last_error.is_some());
    }
}
