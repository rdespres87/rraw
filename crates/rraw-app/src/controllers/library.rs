#![forbid(unsafe_code)]

//! Dedicated domain controller managing the local image library, navigation, selection and ratings.

use crate::state::{DarkroomGradingState, GradingRecipeClipboard, RatingFilter};
use rraw_storage::{CleanupPlan, CleanupScope, GlobalLibraryDb, SqliteDamIndex};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};

/// Result message sent back from background `.rraw` cleanup worker threads.
#[derive(Debug)]
pub enum CleanupWorkerMsg {
    ScanDone(Result<(CleanupScope, CleanupPlan), String>),
    ExecDone(Result<usize, String>),
}

/// Result message sent back from background SQLite DAM filter & smart-collection queries.
#[derive(Debug)]
pub struct DamQueryWorkerMsg {
    pub epoch: u64,
    pub matched_paths: Option<HashSet<PathBuf>>,
    pub cameras: Vec<String>,
    pub lenses: Vec<String>,
    pub keywords: Vec<String>,
    pub collections: Vec<rraw_storage::SmartCollection>,
}

/// Active filmstrip, Lighttable Grid, and EXIF metadata filter criteria.
#[derive(Debug, Clone)]
pub struct FilterState {
    /// Filter displaying only genuine RAW files in the filmstrip.
    pub raw_only_filter: bool,
    /// Active rating filter applied to bottom filmstrip.
    pub rating_filter: RatingFilter,
    /// Active culling pick filter applied to filmstrip and lighttable grid.
    pub pick_filter: crate::state::PickFilter,
    /// Active color label filter (`None` shows all labels).
    pub label_filter: Option<rraw_core::ColorLabel>,
    /// Search query for filtering EXIF metadata tags table.
    pub exif_search_query: String,
    /// Multi-criteria SQLite DAM filter (camera, lens, ISO range, keyword, smart collection).
    pub dam_filter: rraw_storage::DamFilter,
    /// Dedicated SQLite DAM index for multi-criteria queries and smart collections (in-memory or existing session DB).
    pub dam_query_index: Option<SqliteDamIndex>,
    /// Matched file paths returned asynchronously by the DAM query worker (`None` = no DAM filter active).
    pub dam_matched_paths: Option<HashSet<PathBuf>>,
    /// Distinct camera models discovered in the active DAM database.
    pub dam_available_cameras: Vec<String>,
    /// Distinct lens models discovered in the active DAM database.
    pub dam_available_lenses: Vec<String>,
    /// Distinct IPTC/XMP keywords discovered in the active DAM database.
    pub dam_available_keywords: Vec<String>,
    /// Saved smart collections loaded from the active DAM database.
    pub smart_collections: Vec<rraw_storage::SmartCollection>,
    /// Currently selected smart collection ID, if any.
    pub active_smart_collection_id: Option<String>,
    /// Text buffer for naming a new smart collection.
    pub new_collection_name: String,
    /// Text buffer for minimum ISO filter input.
    pub dam_iso_min_input: String,
    /// Text buffer for maximum ISO filter input.
    pub dam_iso_max_input: String,
    /// Text buffer for DAM keyword filter input.
    pub dam_keyword_input: String,
    /// Monotonic epoch to discard stale out-of-order DAM query responses.
    pub dam_query_epoch: u64,
    /// Whether a background DAM query is currently in flight.
    pub dam_query_busy: bool,
    /// Sender for background DAM query worker threads.
    pub dam_tx: mpsc::Sender<DamQueryWorkerMsg>,
    /// Receiver for background DAM query worker threads.
    pub dam_rx: Arc<Mutex<mpsc::Receiver<DamQueryWorkerMsg>>>,
}

impl Default for FilterState {
    fn default() -> Self {
        let (dam_tx, dam_rx) = mpsc::channel();
        Self {
            raw_only_filter: false,
            rating_filter: RatingFilter::All,
            pick_filter: crate::state::PickFilter::All,
            label_filter: None,
            exif_search_query: String::new(),
            dam_filter: rraw_storage::DamFilter::default(),
            dam_query_index: None,
            dam_matched_paths: None,
            dam_available_cameras: Vec::new(),
            dam_available_lenses: Vec::new(),
            dam_available_keywords: Vec::new(),
            smart_collections: Vec::new(),
            active_smart_collection_id: None,
            new_collection_name: String::new(),
            dam_iso_min_input: String::new(),
            dam_iso_max_input: String::new(),
            dam_keyword_input: String::new(),
            dam_query_epoch: 0,
            dam_query_busy: false,
            dam_tx,
            dam_rx: Arc::new(Mutex::new(dam_rx)),
        }
    }
}

/// Multi-selection, recipe clipboard, and selective-paste dialog state.
#[derive(Debug, Clone, Default)]
pub struct SelectionState {
    /// Set of photos selected for batch operations in the filmstrip.
    pub selected_photos: HashSet<PathBuf>,
    /// Last selected index in filmstrip for Shift-range selection.
    pub last_selected_index: Option<usize>,
    /// In-memory clipboard holding a snapshot of color & tone grading parameters for batch copy/paste.
    pub recipe_clipboard: Option<GradingRecipeClipboard>,
    /// Whether the selective paste modal dialog (`Cmd+Shift+V`) is open.
    pub show_selective_paste_dialog: bool,
    /// Active group mask for the selective paste modal dialog.
    pub selective_paste_mask: crate::state::SelectivePasteMask,
    /// Optional single-photo target path when selective paste was triggered from a card context menu.
    pub selective_paste_target: Option<PathBuf>,
}

/// Lighttable Grid and filmstrip layout / scroll state.
#[derive(Debug, Clone)]
pub struct GridState {
    /// Active workspace view mode (`Develop` darkroom vs `Grid` lighttable).
    pub view_mode: crate::state::AppViewMode,
    /// Card width in points for the Lighttable Grid view.
    pub grid_thumb_size: f32,
    /// Number of columns currently displayed in the Lighttable Grid.
    pub grid_cols: usize,
    /// Whether to scroll the bottom filmstrip so the active thumbnail card is brought into view.
    pub scroll_filmstrip_to_active: bool,
    /// Whether to scroll the Lighttable Grid so the active thumbnail card is brought into view.
    pub scroll_grid_to_active: bool,
    /// Whether Grid view is currently browsing the federated global library across watched roots.
    pub federated_mode: bool,
    /// Cached entries returned by `GlobalLibraryDb::query_library_photos` for the virtualized grid.
    pub federated_entries: Vec<rraw_storage::LibraryPhotoEntry>,
    /// Cached calendar/camera/lens facets for the federated library sidebar.
    pub federated_facets: rraw_storage::LibraryFacets,
    /// Active multi-criteria filter applied to `GlobalLibraryDb`.
    pub federated_filter: rraw_storage::LibraryQueryFilter,
    /// Saved global collections loaded from `library.db`.
    pub federated_collections: Vec<rraw_storage::GlobalCollectionRecord>,
    /// Input buffer for naming a new global collection.
    pub new_collection_name: String,
    /// Marks federated library entries/facets as needing a refresh from `library.db`.
    pub federated_dirty: bool,
    /// Offline MobileCLIP semantic search query text.
    pub semantic_search_query: String,
    /// Local MobileCLIP embedder (ANE-accelerated when model is installed, deterministic CPU fallback).
    pub semantic_embedder: rraw_coreml::AneMobileClipEmbedder,
    /// Latest semantic & pHash indexing progress counters across watched roots.
    pub semantic_stats: rraw_storage::SemanticIndexStats,
    /// Cooperative cancellation flag for the low-priority semantic/pHash indexing worker.
    pub semantic_worker_cancel: Arc<AtomicBool>,
    /// Indicates whether a background semantic/pHash indexing worker is currently running.
    pub semantic_worker_running: Arc<AtomicBool>,
    /// Timestamp of the last semantic index stats poll.
    pub semantic_worker_last_poll: Option<std::time::Instant>,
    /// Background-computed semantic index stats waiting to be picked up by the UI thread.
    pub semantic_stats_pending: Arc<std::sync::Mutex<Option<rraw_storage::SemanticIndexStats>>>,
    /// Guards against spawning overlapping background semantic stats queries.
    pub semantic_stats_in_flight: Arc<AtomicBool>,
}

impl Default for GridState {
    fn default() -> Self {
        Self {
            view_mode: crate::state::AppViewMode::Develop,
            grid_thumb_size: 180.0,
            grid_cols: 1,
            scroll_filmstrip_to_active: false,
            scroll_grid_to_active: false,
            federated_mode: false,
            federated_entries: Vec::new(),
            federated_facets: rraw_storage::LibraryFacets::default(),
            federated_filter: rraw_storage::LibraryQueryFilter {
                only_watched_roots: true,
                ..Default::default()
            },
            federated_collections: Vec::new(),
            new_collection_name: String::new(),
            federated_dirty: true,
            semantic_search_query: String::new(),
            semantic_embedder: rraw_coreml::AneMobileClipEmbedder::new(),
            semantic_stats: rraw_storage::SemanticIndexStats::default(),
            semantic_worker_cancel: Arc::new(AtomicBool::new(false)),
            semantic_worker_running: Arc::new(AtomicBool::new(false)),
            semantic_worker_last_poll: None,
            semantic_stats_pending: Arc::new(std::sync::Mutex::new(None)),
            semantic_stats_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Background `.rraw` cleanup worker state and channels.
#[derive(Debug, Clone)]
pub struct CleanupState {
    /// Cooperative cancellation flag for background `.rraw` cleanup tasks.
    pub cleanup_cancel: Arc<AtomicBool>,
    /// Last dry-run cleanup plan awaiting user confirmation in the UI.
    pub pending_cleanup_plan: Option<(CleanupScope, CleanupPlan)>,
    /// Human-readable status from the latest cleanup scan or execution.
    pub last_cleanup_status: Option<String>,
    /// Whether a background cleanup scan or execution is currently running.
    pub is_cleanup_busy: bool,
    /// Sender for background cleanup worker results.
    pub cleanup_tx: mpsc::Sender<CleanupWorkerMsg>,
    /// Receiver for background cleanup worker results.
    pub cleanup_rx: Arc<Mutex<mpsc::Receiver<CleanupWorkerMsg>>>,
}

impl CleanupState {
    fn new() -> Self {
        let (cleanup_tx, cleanup_rx) = mpsc::channel();
        Self {
            cleanup_cancel: Arc::new(AtomicBool::new(false)),
            pending_cleanup_plan: None,
            last_cleanup_status: None,
            is_cleanup_busy: false,
            cleanup_tx,
            cleanup_rx: Arc::new(Mutex::new(cleanup_rx)),
        }
    }
}

/// Image library navigation, ratings and multi-selection controller.
#[derive(Debug, Clone)]
pub struct LibraryController {
    /// Currently selected directory in file explorer.
    pub current_directory: Option<PathBuf>,
    /// Active SQLite DAM session index for currently opened directory.
    pub session_dam: Option<SqliteDamIndex>,
    /// Image files discovered in `current_directory`.
    pub directory_entries: Vec<PathBuf>,
    /// Cached and alphabetically sorted subdirectories of `current_directory` (eliminating per-frame `read_dir` syscalls).
    pub cached_subdirectories: Vec<PathBuf>,
    /// Active filmstrip, grid, and EXIF filters.
    pub filters: FilterState,
    /// Multi-selection and recipe clipboard state.
    pub selection: SelectionState,
    /// Lighttable Grid and filmstrip scroll state.
    pub grid: GridState,
    /// Background `.rraw` cleanup worker state.
    pub cleanup: CleanupState,
    /// Per-photo darkroom grading state persisted by photo path.
    pub photo_gradings: HashMap<PathBuf, DarkroomGradingState>,
    /// Per-photo star ratings persisted by photo path (0 to 5).
    pub photo_ratings: HashMap<PathBuf, u8>,
    /// Per-photo culling pick status persisted by photo path.
    pub photo_picks: HashMap<PathBuf, rraw_core::PickStatus>,
    /// Per-photo color label persisted by photo path.
    pub photo_labels: HashMap<PathBuf, rraw_core::ColorLabel>,
    /// Per-photo IPTC/XMP keywords persisted by photo path.
    pub photo_keywords: HashMap<PathBuf, Vec<String>>,
    /// Text input buffer for adding a new keyword to the active photo.
    pub new_keyword_input: String,
    /// Timestamp of last automatic filesystem check for new/deleted photos in `current_directory`.
    pub last_dir_poll: std::time::Instant,
    /// Centralized rebuildable SQLite library index (`library.db`).
    pub global_library: Option<GlobalLibraryDb>,
    /// Optional override path for `library.db` (used by headless tests to avoid touching user data).
    pub custom_library_db_path: Option<PathBuf>,
    /// True when the active folder is read-only or `session_read_only` is user-enforced.
    pub session_read_only: bool,
    /// Lazy-loaded hierarchical folder tree state for the left sidebar.
    pub folder_tree: crate::controllers::folder_tree::FolderTreeState,
    /// Background `notify` watcher synchronizing watched root directories into `library.db`.
    pub library_watcher: Option<Arc<Mutex<rraw_storage::LibraryIndexWatcher>>>,
}

impl Default for LibraryController {
    fn default() -> Self {
        Self::new()
    }
}

impl LibraryController {
    /// Creates an empty initial library controller.
    #[must_use]
    pub fn new() -> Self {
        Self {
            current_directory: None,
            session_dam: None,
            directory_entries: Vec::new(),
            cached_subdirectories: Vec::new(),
            filters: FilterState::default(),
            selection: SelectionState::default(),
            grid: GridState::default(),
            cleanup: CleanupState::new(),
            photo_gradings: HashMap::new(),
            photo_ratings: HashMap::new(),
            photo_picks: HashMap::new(),
            photo_labels: HashMap::new(),
            photo_keywords: HashMap::new(),
            new_keyword_input: String::new(),
            last_dir_poll: std::time::Instant::now(),
            global_library: None,
            custom_library_db_path: None,
            session_read_only: false,
            folder_tree: crate::controllers::folder_tree::FolderTreeState::default(),
            library_watcher: None,
        }
    }

    /// Removes subdirectories matching `ignored_patterns` or containing `.rrawignore`.
    pub fn filter_ignored_subdirectories(&mut self, ignored_patterns: &[String]) {
        self.cached_subdirectories
            .retain(|p| !rraw_storage::is_folder_ignored(p, ignored_patterns));
    }

    /// Refreshes and alphabetically sorts `cached_subdirectories` from `current_directory`.
    pub fn refresh_subdirectories(&mut self) {
        let Some(dir) = &self.current_directory else {
            self.cached_subdirectories.clear();
            return;
        };
        let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().map(|ft| ft.is_dir()).unwrap_or(false))
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_none_or(|name| !name.starts_with('.'))
            })
            .map(|e| e.path())
            .collect();
        subdirs.sort_by(|a, b| {
            let ka = a
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let kb = b
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            ka.cmp(&kb).then_with(|| a.cmp(b))
        });
        self.cached_subdirectories = subdirs;
    }

    /// Returns the number of photos in `directory_entries` with rating >= `min_stars`.
    #[must_use]
    pub fn count_photos_with_min_rating(&self, min_stars: u8) -> usize {
        self.directory_entries
            .iter()
            .filter(|p| {
                let rating = self.photo_ratings.get(*p).copied().unwrap_or(0);
                rating >= min_stars
            })
            .count()
    }

    /// Returns the number of photos in `directory_entries` with 0 stars (unrated).
    #[must_use]
    pub fn count_photos_unrated(&self) -> usize {
        self.directory_entries
            .iter()
            .filter(|p| {
                let rating = self.photo_ratings.get(*p).copied().unwrap_or(0);
                rating == 0
            })
            .count()
    }

    /// Returns true if `path` is part of the active multi-selection.
    #[must_use]
    pub fn is_selected(&self, path: &Path) -> bool {
        self.selection.selected_photos.contains(path)
    }

    /// Clears the multi-selection set.
    pub fn clear_selection(&mut self) {
        self.selection.selected_photos.clear();
        self.selection.last_selected_index = None;
    }

    /// Returns the number of selected photos that currently match the active filter.
    #[must_use]
    pub fn active_selection_count(&self, filter_fn: impl Fn(&Path) -> bool) -> usize {
        self.selection
            .selected_photos
            .iter()
            .filter(|p| filter_fn(p.as_path()))
            .count()
    }
}
