#![forbid(unsafe_code)]

//! WAL-safe sidecar and legacy `.rraw` cache cleanup scanner and executor.

use crate::error::StorageError;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Scope of cleanup targets under a user photo directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupScope {
    /// Only legacy `cache.db`, `cache.db-wal`, and `cache.db-shm` files.
    CacheOnly,
    /// Only `.rraw.json` sidecars that match untouched default values.
    UnmodifiedSidecars,
    /// All files inside `.rraw/` directories and the `.rraw/` directories themselves.
    FullPurge,
}

/// Dry-run cleanup plan produced by [`scan_cleanup_targets`].
#[derive(Debug, Clone, Default)]
pub struct CleanupPlan {
    pub cache_files: Vec<PathBuf>,
    pub sidecar_files: Vec<PathBuf>,
    pub rraw_dirs: Vec<PathBuf>,
    pub total_bytes: u64,
}

/// Validates a `.rraw.json` payload directly against schema defaults (`1e-5` float epsilon).
/// Returns `false` if invalid JSON or if any rating, flag, label, preset, mask, or slider differs.
#[must_use]
pub fn is_sidecar_unmodified(json_str: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(json_str) else {
        return false;
    };
    let Some(obj) = v.as_object() else {
        return false;
    };

    if obj.get("rating").and_then(Value::as_i64).unwrap_or(0) != 0 {
        return false;
    }
    if let Some(s) = obj.get("pick_status") {
        if s.as_str() != Some("Unflagged") {
            return false;
        }
    }
    if let Some(s) = obj.get("color_label") {
        if s.as_str() != Some("None") {
            return false;
        }
    }
    if let Some(s) = obj.get("preset") {
        if s.as_str() != Some("as_shot") {
            return false;
        }
    }
    for key in ["local_masks", "semantic_masks", "spot_patches"] {
        if let Some(arr) = obj.get(key) {
            if !arr.as_array().is_some_and(Vec::is_empty) {
                return false;
            }
        }
    }
    if let Some(sl) = obj.get("smart_lighting") {
        let is_default = if let Some(s) = sl.as_str() {
            s.eq_ignore_ascii_case("off")
        } else if let Some(o) = sl.as_object() {
            let mode_ok = o
                .get("mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m == "off" || m == "slight");
            let intensity_ok = o
                .get("intensity")
                .and_then(Value::as_f64)
                .is_none_or(|v| (v - 1.0).abs() <= 1e-5);
            let shadow_ok = o
                .get("custom_shadow_lift")
                .and_then(Value::as_f64)
                .is_none_or(|v| v.abs() <= 1e-5);
            let hi_ok = o
                .get("custom_highlight_compression")
                .and_then(Value::as_f64)
                .is_none_or(|v| v.abs() <= 1e-5);
            mode_ok && intensity_ok && shadow_ok && hi_ok
        } else {
            false
        };
        if !is_default {
            return false;
        }
    }
    let denoise_val = obj
        .get("denoise")
        .and_then(|d| d.get("color_strength"))
        .or_else(|| obj.get("color_denoise"));
    if let Some(v) = denoise_val.and_then(Value::as_f64) {
        if (v - 25.0).abs() > 1e-5 && v.abs() > 1e-5 {
            return false;
        }
    }
    if let Some(v) = obj.get("wavelet_denoise_sigma").and_then(Value::as_f64) {
        if (v - 1.0).abs() > 1e-5 && v.abs() > 1e-5 {
            return false;
        }
    }
    if let Some(v) = obj.get("capture_sharpening_amount").and_then(Value::as_f64) {
        if (v - 0.5).abs() > 1e-5 && v.abs() > 1e-5 {
            return false;
        }
    }
    for field in [
        "exposure",
        "contrast",
        "highlights",
        "shadows",
        "whites",
        "blacks",
        "temperature_offset",
        "tint",
        "vibrance",
        "saturation",
        "clarity",
        "dehaze",
        "sharpen_amount",
        "vignette_amount",
        "grain_amount",
        "rotation_deg",
    ] {
        if let Some(v) = obj.get(field).and_then(Value::as_f64) {
            if v.abs() > 1e-5 {
                return false;
            }
        }
    }
    true
}

/// Scans `root` for `.rraw` cleanup targets without following symlinks.
/// Inaccessible nested subdirectories (e.g. `PermissionDenied`) are skipped gracefully.
pub fn scan_cleanup_targets(
    root: &Path,
    scope: CleanupScope,
    recursive: bool,
) -> Result<CleanupPlan, StorageError> {
    let mut plan = CleanupPlan::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(err) if dir == root => return Err(StorageError::Io(err)),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name == ".rraw" {
                    let _ = collect_rraw_dir(&path, scope, &mut plan);
                } else if recursive
                    && !matches!(name, ".git" | "node_modules" | "target")
                    && !name.ends_with(".app")
                {
                    stack.push(path);
                }
            }
        }
    }
    Ok(plan)
}

fn collect_rraw_dir(
    dir: &Path,
    scope: CleanupScope,
    plan: &mut CleanupPlan,
) -> Result<(), StorageError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match scope {
            CleanupScope::CacheOnly => {
                if matches!(name.as_str(), "cache.db" | "cache.db-wal" | "cache.db-shm") {
                    plan.cache_files.push(path);
                    plan.total_bytes = plan.total_bytes.saturating_add(size);
                }
            }
            CleanupScope::UnmodifiedSidecars => {
                if name.ends_with(".rraw.json") {
                    if let Ok(content) = fs::read_to_string(&path) {
                        if is_sidecar_unmodified(&content) {
                            plan.sidecar_files.push(path);
                            plan.total_bytes = plan.total_bytes.saturating_add(size);
                        }
                    }
                }
            }
            CleanupScope::FullPurge => {
                plan.cache_files.push(path);
                plan.total_bytes = plan.total_bytes.saturating_add(size);
            }
        }
    }
    if matches!(scope, CleanupScope::FullPurge) {
        plan.rraw_dirs.push(dir.to_path_buf());
    }
    Ok(())
}

/// Executes a dry-run [`CleanupPlan`], checking `cancel` before each filesystem removal.
pub fn execute_cleanup_plan(
    plan: &CleanupPlan,
    cancel: &AtomicBool,
) -> Result<usize, StorageError> {
    let mut removed = 0usize;
    for file in plan.cache_files.iter().chain(plan.sidecar_files.iter()) {
        if cancel.load(Ordering::Acquire) {
            return Ok(removed);
        }
        if file.exists() {
            fs::remove_file(file)?;
            removed += 1;
        }
    }
    for dir in &plan.rraw_dirs {
        if cancel.load(Ordering::Acquire) {
            return Ok(removed);
        }
        let is_rraw_dir = dir.file_name().is_some_and(|n| n == ".rraw");
        let is_symlink = fs::symlink_metadata(dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true);
        if is_rraw_dir && !is_symlink && dir.exists() {
            fs::remove_dir_all(dir)?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmodified_sidecar_detection_handles_defaults_and_edits() {
        let default_json = r#"{"schema_version":1,"rating":0,"preset":"as_shot","smart_lighting":{"mode":"slight","intensity":1.0},"exposure":0.0}"#;
        assert!(is_sidecar_unmodified(default_json));

        let edited_json = r#"{"schema_version":1,"rating":0,"preset":"as_shot","exposure":0.5}"#;
        assert!(!is_sidecar_unmodified(edited_json));

        let rated_json = r#"{"schema_version":1,"rating":3,"preset":"as_shot"}"#;
        assert!(!is_sidecar_unmodified(rated_json));
    }

    #[test]
    fn scan_and_execute_cache_only_preserves_sidecars() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("rraw_clean_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let rraw = root.join(".rraw");
        fs::create_dir_all(&rraw).map_err(|e| e.to_string())?;
        fs::write(rraw.join("cache.db"), b"db").map_err(|e| e.to_string())?;
        fs::write(rraw.join("cache.db-wal"), b"wal").map_err(|e| e.to_string())?;
        fs::write(rraw.join("DSC0001.ARW.rraw.json"), r#"{"rating":4}"#)
            .map_err(|e| e.to_string())?;

        let plan = scan_cleanup_targets(&root, CleanupScope::CacheOnly, true)
            .map_err(|e| e.to_string())?;
        if plan.cache_files.len() != 2 {
            return Err(format!(
                "expected 2 cache files, got {}",
                plan.cache_files.len()
            ));
        }
        let cancel = AtomicBool::new(false);
        let removed = execute_cleanup_plan(&plan, &cancel).map_err(|e| e.to_string())?;
        if removed != 2 || !rraw.join("DSC0001.ARW.rraw.json").exists() {
            return Err("sidecar should be preserved".to_owned());
        }
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn full_purge_survives_unreadable_subdir_and_nested_rraw_files() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("rraw_purge_edge_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let rraw = root.join(".rraw");
        fs::create_dir_all(rraw.join("thumbnails")).map_err(|e| e.to_string())?;
        fs::write(rraw.join(".DS_Store"), b"mac").map_err(|e| e.to_string())?;
        fs::write(rraw.join("thumbnails").join("a.bin"), b"thumb").map_err(|e| e.to_string())?;

        let locked = root.join("locked_subdir");
        fs::create_dir_all(&locked).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o000));
        }

        let plan = scan_cleanup_targets(&root, CleanupScope::FullPurge, true)
            .map_err(|e| e.to_string())?;
        let cancel = AtomicBool::new(false);
        let removed = execute_cleanup_plan(&plan, &cancel).map_err(|e| e.to_string())?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
        }
        let still_exists = rraw.exists();
        let _ = fs::remove_dir_all(&root);

        if still_exists || removed == 0 {
            return Err(format!(
                "expected .rraw to be purged completely (removed={removed}, still_exists={still_exists})"
            ));
        }
        Ok(())
    }
}
