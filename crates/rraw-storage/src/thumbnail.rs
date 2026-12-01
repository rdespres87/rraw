#![forbid(unsafe_code)]

//! Disk-backed thumbnail cache for fast filmstrip and grid browsing.

use crate::error::StorageError;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const DEFAULT_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Mipmap level resolution for cached thumbnails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbnailSize {
    /// 160px longest edge (fast filmstrip preview).
    Size160,
    /// 320px longest edge (grid thumbnail).
    Size320,
    /// 560px longest edge (HiDPI zoomed grid thumbnail).
    Size560,
}

impl ThumbnailSize {
    /// Dimension in pixels along the longest edge.
    #[must_use]
    pub const fn pixel_dimension(self) -> u32 {
        match self {
            Self::Size160 => 160,
            Self::Size320 => 320,
            Self::Size560 => 560,
        }
    }

    /// File suffix identifying this thumbnail tier.
    #[must_use]
    pub const fn filename_suffix(self) -> &'static str {
        match self {
            Self::Size160 => "_160.bin",
            Self::Size320 => "_320.bin",
            Self::Size560 => "_560.bin",
        }
    }
}

/// Disk cache manager for storing and retrieving rendered photo thumbnails.
#[derive(Debug, Clone)]
pub struct DiskThumbnailCache {
    cache_dir: PathBuf,
    max_bytes: u64,
}

impl DiskThumbnailCache {
    /// Initializes thumbnail cache at `cache_dir`, creating the directory if missing.
    pub fn new<P: AsRef<Path>>(cache_dir: P) -> Result<Self, StorageError> {
        Self::with_max_bytes(cache_dir, DEFAULT_MAX_BYTES)
    }

    /// Initializes thumbnail cache with an explicit maximum byte budget (`0` = unbounded).
    pub fn with_max_bytes<P: AsRef<Path>>(
        cache_dir: P,
        max_bytes: u64,
    ) -> Result<Self, StorageError> {
        let dir = cache_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            cache_dir: dir,
            max_bytes,
        })
    }

    fn path_for(&self, hash: &str, size: ThumbnailSize) -> PathBuf {
        let mut filename = hash.to_owned();
        filename.push_str(size.filename_suffix());
        self.cache_dir.join(filename)
    }

    /// Stores thumbnail bytes atomically via `<hash><suffix>.tmp.<pid>` -> `rename`,
    /// handling `ENOSPC` via oldest-25% eviction + single retry and enforcing `max_bytes`.
    pub fn store_thumbnail(
        &self,
        hash: &str,
        size: ThumbnailSize,
        data: &[u8],
    ) -> Result<(), StorageError> {
        let target = self.path_for(hash, size);
        let tmp = self.cache_dir.join(format!(
            "{}{}.tmp.{}",
            hash,
            size.filename_suffix(),
            std::process::id()
        ));
        let write_atomic = || -> Result<(), std::io::Error> {
            fs::write(&tmp, data)?;
            fs::rename(&tmp, &target)
        };
        match write_atomic() {
            Ok(()) => {
                self.prune_to_max();
                Ok(())
            }
            Err(err) if err.raw_os_error() == Some(28) => {
                let _ = fs::remove_file(&tmp);
                self.evict_oldest_fraction(0.25);
                if let Err(retry_err) = write_atomic() {
                    let _ = fs::remove_file(&tmp);
                    return Err(StorageError::Io(retry_err));
                }
                self.prune_to_max();
                Ok(())
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(StorageError::Io(err))
            }
        }
    }

    /// Retrieves cached thumbnail bytes if present on disk.
    #[must_use]
    pub fn get_thumbnail(&self, hash: &str, size: ThumbnailSize) -> Option<Vec<u8>> {
        let path = self.path_for(hash, size);
        fs::read(path).ok()
    }

    fn list_cached_bins(&self) -> Vec<(SystemTime, PathBuf, u64)> {
        let mut files = fs::read_dir(&self.cache_dir)
            .ok()
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
                    .filter_map(|e| {
                        let p = e.path();
                        let meta = fs::metadata(&p).ok()?;
                        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                        Some((mtime, p, meta.len()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        files.sort_by_key(|(mtime, _, _)| *mtime);
        files
    }

    fn evict_oldest_fraction(&self, fraction: f64) {
        let files = self.list_cached_bins();
        if files.is_empty() {
            return;
        }
        let count = ((files.len() as f64) * fraction).ceil() as usize;
        for (_, path, _) in files.into_iter().take(count.max(1)) {
            let _ = fs::remove_file(path);
        }
    }

    fn prune_to_max(&self) {
        if self.max_bytes == 0 {
            return;
        }
        let files = self.list_cached_bins();
        let mut total: u64 = files.iter().map(|(_, _, sz)| *sz).sum();
        for (_, path, sz) in files {
            if total <= self.max_bytes {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total = total.saturating_sub(sz);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_read_roundtrip() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rraw_thumb_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = DiskThumbnailCache::new(&dir).map_err(|e| e.to_string())?;
        cache
            .store_thumbnail("abc", ThumbnailSize::Size160, b"hello")
            .map_err(|e| e.to_string())?;
        let got = cache
            .get_thumbnail("abc", ThumbnailSize::Size160)
            .ok_or_else(|| "missing thumbnail".to_owned())?;
        if got != b"hello" {
            return Err("thumbnail payload mismatch".to_owned());
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn lru_eviction_respects_max_bytes() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rraw_thumb_lru_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = DiskThumbnailCache::with_max_bytes(&dir, 12).map_err(|e| e.to_string())?;
        cache
            .store_thumbnail("a", ThumbnailSize::Size160, &[1u8; 8])
            .map_err(|e| e.to_string())?;
        let old_time = SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .ok_or_else(|| "system clock underflow".to_owned())?;
        fs::File::options()
            .write(true)
            .open(cache.path_for("a", ThumbnailSize::Size160))
            .and_then(|f| f.set_modified(old_time))
            .map_err(|e| e.to_string())?;
        cache
            .store_thumbnail("b", ThumbnailSize::Size160, &[2u8; 8])
            .map_err(|e| e.to_string())?;
        let remaining = cache.list_cached_bins();
        if remaining.len() != 1 {
            return Err(format!(
                "expected 1 cached file after LRU prune, got {}",
                remaining.len()
            ));
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
