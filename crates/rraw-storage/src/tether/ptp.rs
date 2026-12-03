//! Pure-Rust USB/PTP discovery and capture loop.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;
use nusb::MaybeFuture;

use super::{is_supported_raw_filename, send_with_backpressure, TetherEvent, TetherSource};
use crate::StorageError;

pub const USB_CLASS_IMAGE: u8 = 0x06;
pub const USB_SUBCLASS_PTP: u8 = 0x01;
pub const USB_PROTOCOL_PTP: u8 = 0x01;

pub const PTP_OP_OPEN_SESSION: u16 = 0x1002;
pub const PTP_OP_CLOSE_SESSION: u16 = 0x1003;
pub const PTP_OP_GET_OBJECT_INFO: u16 = 0x1008;
pub const PTP_OP_GET_OBJECT: u16 = 0x1009;
pub const PTP_EVT_OBJECT_ADDED: u16 = 0x4002;

/// Metadata for a discovered USB/PTP camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtpCameraInfo {
    pub bus_id: String,
    pub device_address: u8,
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
}

/// Metadata for a PTP object reported by the camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtpObjectInfo {
    pub handle: u32,
    pub filename: String,
    pub compressed_size: u32,
}

/// Abstraction over a PTP transport (USB host or deterministic test mock).
pub trait PtpTransport {
    fn open_session(&mut self, session_id: u32) -> Result<(), StorageError>;
    fn close_session(&mut self) -> Result<(), StorageError>;
    fn poll_object_added(&mut self) -> Result<Option<u32>, StorageError>;
    fn get_object_info(&mut self, handle: u32) -> Result<PtpObjectInfo, StorageError>;
    fn get_object(&mut self, handle: u32) -> Result<Vec<u8>, StorageError>;
}

/// Lists all PTP/Still-Imaging cameras currently visible on the USB bus.
pub fn list_ptp_cameras() -> Result<Vec<PtpCameraInfo>, StorageError> {
    let devices = nusb::list_devices()
        .wait()
        .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))?;

    let mut cameras = Vec::new();
    for dev in devices {
        let is_ptp = dev.interfaces().any(|i| {
            i.class() == USB_CLASS_IMAGE
                && i.subclass() == USB_SUBCLASS_PTP
                && (i.protocol() == USB_PROTOCOL_PTP || i.protocol() == 0)
        }) || (dev.class() == USB_CLASS_IMAGE && dev.subclass() == USB_SUBCLASS_PTP);

        if !is_ptp {
            continue;
        }

        let name = dev.product_string().unwrap_or("PTP Camera").to_owned();
        cameras.push(PtpCameraInfo {
            bus_id: format!("{:?}", dev.bus_id()),
            device_address: dev.device_address(),
            vendor_id: dev.vendor_id(),
            product_id: dev.product_id(),
            name,
        });
    }

    Ok(cameras)
}

/// Validates a PTP object filename, rejecting empty names, separators, and `..` traversal.
#[must_use]
pub fn sanitize_capture_filename(raw_name: &str) -> Option<String> {
    if raw_name.is_empty()
        || raw_name.contains('/')
        || raw_name.contains('\\')
        || raw_name.contains("..")
    {
        return None;
    }
    let file_name = Path::new(raw_name).file_name()?.to_str()?.to_owned();
    (raw_name == file_name).then_some(file_name)
}

const MAX_PTP_OBJECT_BYTES: usize = 512 * 1024 * 1024;

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    use std::io::Write;

    let mut tmp = path.to_path_buf();
    let name = tmp.file_name().and_then(|n| n.to_str()).unwrap_or("obj");
    tmp.set_file_name(format!("{name}.tmp.{}", std::process::id()));

    let res = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();

    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn run_ptp_loop_inner<T: PtpTransport>(
    transport: &mut T,
    capture_dir: &Path,
    tx: &Sender<TetherEvent>,
    stop_flag: &AtomicBool,
) -> Result<usize, StorageError> {
    let mut captured_count: usize = 0;

    while !stop_flag.load(Ordering::Acquire) {
        let Some(handle) = transport.poll_object_added()? else {
            break;
        };

        let info = match transport.get_object_info(handle) {
            Ok(i) => i,
            Err(e) => {
                let _ = send_with_backpressure(tx, TetherEvent::Error(e.to_string()));
                continue;
            }
        };

        let Some(safe_name) = sanitize_capture_filename(&info.filename) else {
            let _ = send_with_backpressure(
                tx,
                TetherEvent::Error(format!("invalid capture filename: {}", info.filename)),
            );
            continue;
        };

        let path = capture_dir.join(&safe_name);
        if !is_supported_raw_filename(&path) {
            continue;
        }

        if u64::from(info.compressed_size) > MAX_PTP_OBJECT_BYTES as u64 {
            let _ = send_with_backpressure(
                tx,
                TetherEvent::Error(format!(
                    "PTP object '{}' exceeds max allowed size ({} bytes)",
                    safe_name, info.compressed_size
                )),
            );
            continue;
        }

        let bytes = match transport.get_object(handle) {
            Ok(b) => b,
            Err(e) => {
                let _ = send_with_backpressure(tx, TetherEvent::Error(e.to_string()));
                continue;
            }
        };

        if bytes.len() > MAX_PTP_OBJECT_BYTES {
            let _ = send_with_backpressure(
                tx,
                TetherEvent::Error(format!(
                    "PTP object '{}' payload exceeds max allowed size ({} bytes)",
                    safe_name,
                    bytes.len()
                )),
            );
            continue;
        }

        if let Err(e) = write_bytes_atomic(&path, &bytes) {
            let _ = send_with_backpressure(tx, TetherEvent::Error(e.to_string()));
            continue;
        }

        let _ = send_with_backpressure(
            tx,
            TetherEvent::Captured {
                path,
                source: TetherSource::UsbPtp,
            },
        );
        captured_count += 1;
    }

    Ok(captured_count)
}

/// Runs the PTP capture loop: opens a session, polls for added objects, writes RAW files
/// to `capture_dir`, emits bounded `TetherEvent`s, and closes the session on exit.
pub fn run_ptp_capture_loop<T: PtpTransport>(
    transport: &mut T,
    capture_dir: &Path,
    tx: &Sender<TetherEvent>,
    stop_flag: &AtomicBool,
) -> Result<usize, StorageError> {
    transport.open_session(1)?;
    let inner = run_ptp_loop_inner(transport, capture_dir, tx, stop_flag);
    let close = transport.close_session();
    match (inner, close) {
        (Ok(count), Ok(())) => Ok(count),
        (Err(err), _) => Err(err),
        (Ok(_), Err(close_err)) => Err(close_err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockPtpTransport {
        queued_handles: Vec<u32>,
        open_called: bool,
        close_called: bool,
        fail_poll: bool,
        object_size_override: Option<u32>,
    }

    impl MockPtpTransport {
        fn new(handles: Vec<u32>) -> Self {
            Self {
                queued_handles: handles,
                open_called: false,
                close_called: false,
                fail_poll: false,
                object_size_override: None,
            }
        }
    }

    impl PtpTransport for MockPtpTransport {
        fn open_session(&mut self, _session_id: u32) -> Result<(), StorageError> {
            self.open_called = true;
            Ok(())
        }

        fn close_session(&mut self) -> Result<(), StorageError> {
            self.close_called = true;
            Ok(())
        }

        fn poll_object_added(&mut self) -> Result<Option<u32>, StorageError> {
            if self.fail_poll {
                return Err(StorageError::Io(std::io::Error::other("poll failed")));
            }
            Ok(self.queued_handles.pop())
        }

        fn get_object_info(&mut self, handle: u32) -> Result<PtpObjectInfo, StorageError> {
            Ok(PtpObjectInfo {
                handle,
                filename: "DSC0001.ARW".to_owned(),
                compressed_size: self.object_size_override.unwrap_or(8),
            })
        }

        fn get_object(&mut self, _handle: u32) -> Result<Vec<u8>, StorageError> {
            Ok(b"RAWBYTES".to_vec())
        }
    }

    #[test]
    fn mock_ptp_capture_loop_writes_raw_and_closes_session(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_ptp_test_{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;

        let (tx, rx) = super::super::bounded_tether_channel();
        let stop_flag = AtomicBool::new(false);
        let mut transport = MockPtpTransport::new(vec![0x0001_0001]);

        let count = run_ptp_capture_loop(&mut transport, &dir, &tx, &stop_flag)?;
        assert_eq!(count, 1);
        assert!(transport.open_called);
        assert!(transport.close_called);

        let captured_path = dir.join("DSC0001.ARW");
        assert_eq!(std::fs::read(&captured_path)?, b"RAWBYTES");

        let event = rx.try_recv()?;
        assert_eq!(
            event,
            TetherEvent::Captured {
                path: captured_path,
                source: TetherSource::UsbPtp,
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn sanitize_capture_filename_rejects_traversal() {
        assert_eq!(sanitize_capture_filename(""), None);
        assert_eq!(sanitize_capture_filename("../../evil.arw"), None);
        assert_eq!(sanitize_capture_filename("/etc/passwd"), None);
        assert_eq!(sanitize_capture_filename("sub/file.arw"), None);
        assert_eq!(sanitize_capture_filename("..\\evil.arw"), None);
        assert_eq!(
            sanitize_capture_filename("DSC0001.ARW"),
            Some("DSC0001.ARW".to_owned())
        );
    }

    #[test]
    fn mock_ptp_capture_loop_closes_session_on_poll_error() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("rraw_ptp_poll_err_{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;

        let (tx, _rx) = super::super::bounded_tether_channel();
        let stop_flag = AtomicBool::new(false);
        let mut transport = MockPtpTransport::new(vec![]);
        transport.fail_poll = true;

        let res = run_ptp_capture_loop(&mut transport, &dir, &tx, &stop_flag);
        assert!(res.is_err());
        assert!(transport.close_called);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn mock_ptp_capture_loop_rejects_oversized_object() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_ptp_oversize_{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;

        let (tx, rx) = super::super::bounded_tether_channel();
        let stop_flag = AtomicBool::new(false);
        let mut transport = MockPtpTransport::new(vec![0x0001_0001]);
        transport.object_size_override = Some(u32::MAX);

        let count = run_ptp_capture_loop(&mut transport, &dir, &tx, &stop_flag)?;
        assert_eq!(count, 0);
        let ev = rx.try_recv()?;
        assert!(matches!(ev, TetherEvent::Error(_)));
        assert!(!dir.join("DSC0001.ARW").exists());

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn mock_ptp_capture_loop_leaves_no_tmp_files() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("rraw_ptp_tmp_{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;

        let (tx, _rx) = super::super::bounded_tether_channel();
        let stop_flag = AtomicBool::new(false);
        let mut transport = MockPtpTransport::new(vec![0x0001_0001]);

        let count = run_ptp_capture_loop(&mut transport, &dir, &tx, &stop_flag)?;
        assert_eq!(count, 1);
        assert!(dir.join("DSC0001.ARW").exists());
        for entry in std::fs::read_dir(&dir)? {
            let name = entry?.file_name().to_string_lossy().to_string();
            assert!(!name.contains(".tmp"), "found tmp file: {name}");
        }

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
