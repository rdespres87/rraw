#![forbid(unsafe_code)]

//! Platform-aware path helpers for Rraw storage.

use std::path::{Path, PathBuf};

/// Returns the default library database path for the current platform.
#[must_use]
pub fn default_library_db_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/Rraw/library.db"))
    }
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(local).join("Rraw/library.db"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                let home = std::env::var_os("HOME")?;
                Some(PathBuf::from(home).join(".local/share"))
            })?;
        Some(base.join("rraw/library.db"))
    }
}

/// Returns the default thumbnail cache directory for the current platform.
#[must_use]
pub fn default_thumbnail_cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Caches/Rraw/thumbnails"))
    }
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(local).join("Rraw/Cache/thumbnails"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                let home = std::env::var_os("HOME")?;
                Some(PathBuf::from(home).join(".cache"))
            })?;
        Some(base.join("rraw/thumbnails"))
    }
}

/// Canonicalizes `path` (falling back to the raw path) and lowercases on case-insensitive FS.
#[must_use]
pub fn normalize_path_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().to_string();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        s.to_lowercase()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        s
    }
}

/// Returns the default list of ignored folder name patterns.
#[must_use]
pub fn default_ignored_folder_patterns() -> Vec<String> {
    [
        ".git",
        "node_modules",
        "target",
        "Exports",
        "Timelapse",
        "Timelapses",
        "Trash",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// Returns `true` if `dir` contains a `.rrawignore` file or its name matches a pattern.
#[must_use]
pub fn is_folder_ignored(dir: &Path, patterns: &[String]) -> bool {
    if dir.join(".rrawignore").exists() {
        return true;
    }
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let lower = name.to_lowercase();
        patterns.iter().any(|p| p.to_lowercase() == lower)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        patterns.iter().any(|p| p == name)
    }
}

/// Returns `true` if `dir` exists and its filesystem permissions mark it read-only.
#[must_use]
pub fn is_path_read_only(dir: &Path) -> bool {
    match std::fs::metadata(dir) {
        Ok(meta) => meta.permissions().readonly(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_normalize_path_key() -> Result<(), String> {
        let tmp = std::env::temp_dir();
        let key = normalize_path_key(&tmp);
        if key.is_empty() {
            return Err("normalized key should not be empty".to_owned());
        }
        Ok(())
    }

    #[test]
    fn test_is_folder_ignored() -> Result<(), String> {
        let tmp = std::env::temp_dir().join(format!("rraw_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join(".git")).map_err(|e| e.to_string())?;
        fs::create_dir_all(tmp.join("ignored")).map_err(|e| e.to_string())?;
        fs::write(tmp.join("ignored/.rrawignore"), "").map_err(|e| e.to_string())?;
        let patterns = default_ignored_folder_patterns();
        if !is_folder_ignored(&tmp.join(".git"), &patterns) {
            return Err(".git should be ignored".to_owned());
        }
        if !is_folder_ignored(&tmp.join("ignored"), &[]) {
            return Err(".rrawignore marker should cause ignore".to_owned());
        }
        let _ = fs::remove_dir_all(&tmp);
        Ok(())
    }

    #[test]
    fn test_default_paths() -> Result<(), String> {
        if default_library_db_path().is_none() {
            return Err("default_library_db_path returned None".to_owned());
        }
        if default_thumbnail_cache_dir().is_none() {
            return Err("default_thumbnail_cache_dir returned None".to_owned());
        }
        Ok(())
    }
}
