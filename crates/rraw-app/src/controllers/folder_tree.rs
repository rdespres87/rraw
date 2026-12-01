#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FolderSortMode {
    #[default]
    NameAsc,
    NameDesc,
}

#[derive(Debug, Clone)]
pub struct QuickAccessEntry {
    pub label: String,
    pub path: PathBuf,
    pub icon: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeLocation {
    Local,
    SdCard,
    External,
    Network,
}

impl VolumeLocation {
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Local => "\u{1F4BB}",
            Self::SdCard => "\u{1F4F7}",
            Self::External => "\u{1F5C4}",
            Self::Network => "\u{1F310}",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MountInfo {
    pub network: HashSet<PathBuf>,
    pub removable_fs: HashSet<PathBuf>,
}

#[must_use]
pub fn parse_mount_info(mount_stdout: &str) -> MountInfo {
    let mut info = MountInfo::default();
    for line in mount_stdout.lines() {
        let Some((_, rest)) = line.split_once(" on ") else {
            continue;
        };
        let Some((mount_point, fs_info)) = rest.rsplit_once(" (") else {
            continue;
        };
        let fs_lower = fs_info.to_lowercase();
        let path = PathBuf::from(mount_point.trim());
        if fs_lower.starts_with("smbfs")
            || fs_lower.starts_with("nfs")
            || fs_lower.starts_with("afpfs")
            || fs_lower.starts_with("webdav")
            || fs_lower.starts_with("cifs")
        {
            info.network.insert(path);
        } else if fs_lower.starts_with("msdos") || fs_lower.starts_with("exfat") {
            info.removable_fs.insert(path);
        }
    }
    info
}

fn detect_mount_info() -> MountInfo {
    std::process::Command::new("mount")
        .output()
        .ok()
        .map(|o| parse_mount_info(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

fn is_macos_system_volume(name: &str) -> bool {
    matches!(
        name,
        "Recovery" | "Preboot" | "VM" | "Update" | "Macintosh HD - Data"
    ) || name.starts_with("com.apple.TimeMachine")
}

#[must_use]
pub fn discover_quick_access_dirs(mounts: &MountInfo) -> Vec<QuickAccessEntry> {
    let mut entries = Vec::new();

    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if home.is_dir() {
            entries.push(QuickAccessEntry {
                label: "Home".to_string(),
                path: home.clone(),
                icon: "\u{1F3E0}",
            });
        }
        for (label, icon) in [("Desktop", "\u{1F5A5}"), ("Pictures", "\u{1F5BC}")] {
            let sub = home.join(label);
            if sub.is_dir() {
                entries.push(QuickAccessEntry {
                    label: label.to_string(),
                    path: sub,
                    icon,
                });
            }
        }
    }

    if let Ok(rd) = std::fs::read_dir(Path::new("/Volumes")) {
        for entry in rd.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.')
                || is_macos_system_volume(&name_str)
                || path.is_symlink()
                || !path.is_dir()
            {
                continue;
            }
            let icon = if mounts.network.contains(&path) {
                VolumeLocation::Network.icon()
            } else if mounts.removable_fs.contains(&path) || path.join("DCIM").is_dir() {
                VolumeLocation::SdCard.icon()
            } else {
                VolumeLocation::External.icon()
            };
            entries.push(QuickAccessEntry {
                label: name_str.into_owned(),
                path,
                icon,
            });
        }
    }

    entries
}

pub fn push_recent_folder(recent: &mut Vec<PathBuf>, dir: &Path, max_len: usize) {
    recent.retain(|p| p != dir);
    recent.insert(0, dir.to_path_buf());
    recent.truncate(max_len);
}

pub fn toggle_pinned_folder(pinned: &mut Vec<PathBuf>, dir: &Path) -> bool {
    if let Some(pos) = pinned.iter().position(|p| p == dir) {
        pinned.remove(pos);
        false
    } else {
        pinned.push(dir.to_path_buf());
        true
    }
}

#[derive(Debug, Clone)]
pub struct ChildrenLoadResult {
    pub dir: PathBuf,
    pub children: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct MountRefreshResult {
    pub mount_info: MountInfo,
    pub quick_access: Vec<QuickAccessEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreadcrumbSegment {
    pub is_root: bool,
    pub label: String,
    pub target: PathBuf,
    pub target_display: String,
}

#[derive(Debug, Clone)]
pub struct FolderTreeState {
    pub tree_root: Option<PathBuf>,
    pub expanded: HashSet<PathBuf>,
    pub children_cache: HashMap<PathBuf, Vec<PathBuf>>,
    pub quick_access_cache: Option<Vec<QuickAccessEntry>>,
    pub mount_info_cache: Option<MountInfo>,
    pub quick_access_refreshed_at: Option<std::time::Instant>,
    pub breadcrumbs_cache: Option<(PathBuf, Vec<BreadcrumbSegment>)>,
    pub filter_query: String,
    pub sort_mode: FolderSortMode,
    pub show_recent: bool,
    pub pending_children: HashSet<PathBuf>,
    children_tx: mpsc::Sender<ChildrenLoadResult>,
    children_rx: Arc<Mutex<mpsc::Receiver<ChildrenLoadResult>>>,
    mount_refresh_in_flight: bool,
    mount_tx: mpsc::Sender<MountRefreshResult>,
    mount_rx: Arc<Mutex<mpsc::Receiver<MountRefreshResult>>>,
}

impl Default for FolderTreeState {
    fn default() -> Self {
        let (children_tx, children_rx) = mpsc::channel();
        let (mount_tx, mount_rx) = mpsc::channel();
        Self {
            tree_root: None,
            expanded: HashSet::new(),
            children_cache: HashMap::new(),
            quick_access_cache: None,
            mount_info_cache: None,
            quick_access_refreshed_at: None,
            breadcrumbs_cache: None,
            filter_query: String::new(),
            sort_mode: FolderSortMode::default(),
            show_recent: false,
            pending_children: HashSet::new(),
            children_tx,
            children_rx: Arc::new(Mutex::new(children_rx)),
            mount_refresh_in_flight: false,
            mount_tx,
            mount_rx: Arc::new(Mutex::new(mount_rx)),
        }
    }
}

fn scan_dir_children(dir: &Path, ignored: &[String]) -> Vec<PathBuf> {
    let mut children = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() || !path.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') || rraw_storage::is_folder_ignored(&path, ignored) {
                continue;
            }
            children.push(path);
        }
    }
    children
}

impl FolderTreeState {
    /// Returns cached breadcrumb segments for `root`, recomputing only when `root` changes.
    pub fn breadcrumbs_for(&mut self, root: &Path) -> &[BreadcrumbSegment] {
        let needs_rebuild = self
            .breadcrumbs_cache
            .as_ref()
            .is_none_or(|(cached_root, _)| cached_root != root);
        if needs_rebuild {
            let mut accum = PathBuf::new();
            let mut segments = Vec::new();
            for (i, comp) in root.components().enumerate() {
                accum.push(comp);
                let label = comp.as_os_str().to_string_lossy().into_owned();
                let is_root = i == 0 && label == "/";
                let target_display = accum.display().to_string();
                segments.push(BreadcrumbSegment {
                    is_root,
                    label,
                    target: accum.clone(),
                    target_display,
                });
            }
            self.breadcrumbs_cache = Some((root.to_path_buf(), segments));
        }
        self.breadcrumbs_cache
            .as_ref()
            .map_or(&[], |(_, segments)| segments.as_slice())
    }

    /// Drains completed background folder scans and mount refreshes without blocking the UI thread.
    pub fn drain_background_results(&mut self) -> bool {
        let mut changed = false;
        if let Ok(rx) = self.children_rx.lock() {
            while let Ok(res) = rx.try_recv() {
                self.pending_children.remove(&res.dir);
                self.children_cache.insert(res.dir, res.children);
                changed = true;
            }
        }
        if let Ok(rx) = self.mount_rx.lock() {
            while let Ok(res) = rx.try_recv() {
                self.mount_refresh_in_flight = false;
                self.quick_access_cache = Some(res.quick_access);
                self.mount_info_cache = Some(res.mount_info);
                self.quick_access_refreshed_at = Some(std::time::Instant::now());
                changed = true;
            }
        }
        changed
    }

    pub fn request_mount_refresh_if_stale(&mut self, ctx: Option<&egui::Context>) {
        if self.mount_refresh_in_flight {
            return;
        }
        let stale = self
            .quick_access_refreshed_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if stale {
            self.mount_refresh_in_flight = true;
            let tx = self.mount_tx.clone();
            let ctx = ctx.cloned();
            std::thread::spawn(move || {
                let mount_info = detect_mount_info();
                let quick_access = discover_quick_access_dirs(&mount_info);
                let _ = tx.send(MountRefreshResult {
                    mount_info,
                    quick_access,
                });
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        }
    }

    pub fn volume_location(&mut self, path: &Path, ctx: Option<&egui::Context>) -> VolumeLocation {
        if !path.starts_with("/Volumes") {
            return VolumeLocation::Local;
        }
        self.request_mount_refresh_if_stale(ctx);
        let Some(info) = &self.mount_info_cache else {
            return VolumeLocation::External;
        };
        if info.network.iter().any(|m| path.starts_with(m)) {
            VolumeLocation::Network
        } else if info.removable_fs.iter().any(|m| path.starts_with(m))
            || path.join("DCIM").is_dir()
        {
            VolumeLocation::SdCard
        } else {
            VolumeLocation::External
        }
    }

    pub fn quick_access_dirs(&mut self, ctx: Option<&egui::Context>) -> &[QuickAccessEntry] {
        self.request_mount_refresh_if_stale(ctx);
        self.quick_access_cache.as_deref().unwrap_or(&[])
    }

    pub fn ensure_children_loaded(
        &mut self,
        dir: &Path,
        ignored: &[String],
        ctx: Option<&egui::Context>,
    ) {
        if self.children_cache.contains_key(dir) || !self.pending_children.insert(dir.to_path_buf())
        {
            return;
        }
        let dir_buf = dir.to_path_buf();
        let ignored_buf = ignored.to_vec();
        let tx = self.children_tx.clone();
        let ctx = ctx.cloned();
        std::thread::spawn(move || {
            let children = scan_dir_children(&dir_buf, &ignored_buf);
            let _ = tx.send(ChildrenLoadResult {
                dir: dir_buf,
                children,
            });
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    pub fn toggle_expand(
        &mut self,
        dir: &Path,
        ignored: &[String],
        ctx: Option<&egui::Context>,
    ) -> bool {
        if self.expanded.remove(dir) {
            false
        } else {
            self.ensure_children_loaded(dir, ignored, ctx);
            self.expanded.insert(dir.to_path_buf());
            true
        }
    }

    pub fn invalidate(&mut self, dir: &Path) {
        self.children_cache.remove(dir);
        self.pending_children.remove(dir);
    }

    #[must_use]
    pub fn visible_children(&self, dir: &Path) -> Vec<PathBuf> {
        let Some(cached) = self.children_cache.get(dir) else {
            return Vec::new();
        };
        let query = self.filter_query.to_lowercase();
        let mut out: Vec<PathBuf> = cached
            .iter()
            .filter(|p| {
                query.is_empty()
                    || p.file_name()
                        .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            let an = a
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let bn = b
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            match self.sort_mode {
                FolderSortMode::NameAsc => an.cmp(&bn),
                FolderSortMode::NameDesc => bn.cmp(&an),
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_folder_tree_and_quick_access_helpers() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("rraw_ft_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Exports"))?;
        fs::create_dir_all(root.join(".hidden"))?;
        fs::create_dir_all(root.join("alpha"))?;
        fs::create_dir_all(root.join("beta"))?;

        let mut recent = Vec::new();
        push_recent_folder(&mut recent, &root.join("alpha"), 2);
        push_recent_folder(&mut recent, &root.join("beta"), 2);
        push_recent_folder(&mut recent, &root.join("alpha"), 2);
        assert_eq!(recent, vec![root.join("alpha"), root.join("beta")]);
        push_recent_folder(&mut recent, &root.join("gamma"), 2);
        assert_eq!(recent, vec![root.join("gamma"), root.join("alpha")]);

        let mut pinned = vec![root.join("alpha")];
        assert!(!toggle_pinned_folder(&mut pinned, &root.join("alpha")));
        assert!(pinned.is_empty());
        assert!(toggle_pinned_folder(&mut pinned, &root.join("beta")));
        assert_eq!(pinned, vec![root.join("beta")]);

        let ignored = vec!["Exports".to_string()];
        let mut st = FolderTreeState::default();
        assert!(st.toggle_expand(&root, &ignored, None));
        // Calling again while in flight should not duplicate or panic.
        st.ensure_children_loaded(&root, &ignored, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !st.drain_background_results() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for async folder children"
            );
            std::thread::yield_now();
        }
        assert_eq!(
            st.visible_children(&root),
            vec![root.join("alpha"), root.join("beta")]
        );

        st.sort_mode = FolderSortMode::NameDesc;
        assert_eq!(
            st.visible_children(&root),
            vec![root.join("beta"), root.join("alpha")]
        );

        st.filter_query = "alp".to_string();
        assert_eq!(st.visible_children(&root), vec![root.join("alpha")]);
        let info = parse_mount_info(
            "//nas/photos on /Volumes/NAS (smbfs, nodev, nosuid)\n/dev/disk5s1 on /Volumes/EOS_DIGITAL (msdos, local)\n/dev/disk4s1 on /Volumes/SSD (apfs, local)",
        );
        assert!(info.network.contains(Path::new("/Volumes/NAS")));
        assert!(info
            .removable_fs
            .contains(Path::new("/Volumes/EOS_DIGITAL")));
        assert!(!info.network.contains(Path::new("/Volumes/SSD")));

        let crumbs = st.breadcrumbs_for(Path::new("/Users/test/Photos"));
        assert_eq!(crumbs.len(), 4);
        assert!(crumbs[0].is_root);
        assert_eq!(crumbs[1].label, "Users");
        assert_eq!(crumbs[3].target, PathBuf::from("/Users/test/Photos"));
        // Second call with the same path reuses the cached slice.
        assert_eq!(st.breadcrumbs_for(Path::new("/Users/test/Photos")).len(), 4);
        // Changing the path invalidates and rebuilds the cache.
        let crumbs2 = st.breadcrumbs_for(Path::new("/Volumes"));
        assert_eq!(crumbs2.len(), 2);
        assert_eq!(crumbs2[1].label, "Volumes");

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
