use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::i18n::Language;
use crate::sidecar::atomic_write_str;

use super::enums::{
    AppViewMode, CurveChannel, DarkroomSection, LeftPanelTab, PickFilter, RatingFilter, ToolFamily,
};

/// Inspector section ordering and fold state persisted across sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectorLayoutConfig {
    #[serde(default = "default_section_order")]
    pub section_order: Vec<DarkroomSection>,
    pub active_tool_family: ToolFamily,
    pub active_tools_only: bool,
    /// Persisted open Darkroom inspector sections across language switches and restarts.
    #[serde(default = "default_open_sections")]
    pub open_sections: Vec<DarkroomSection>,
    /// Persisted collapsed sections per dedicated tool family tab (default open unless listed).
    pub family_closed_sections: Vec<(ToolFamily, DarkroomSection)>,
    /// Persisted open/collapsed state of EXIF Detailed Tags section.
    #[serde(default = "default_true")]
    pub exif_detailed_tags_open: bool,
    /// Persisted open/collapsed state of IPTC/XMP Keywords section.
    #[serde(default = "default_true")]
    pub keywords_section_open: bool,
    /// Persisted open/collapsed state of the AI & Contour Masks inline user guide.
    #[serde(default = "default_true")]
    pub masks_ai_guide_open: bool,
}

impl Default for InspectorLayoutConfig {
    fn default() -> Self {
        Self {
            section_order: default_section_order(),
            active_tool_family: ToolFamily::All,
            active_tools_only: false,
            open_sections: default_open_sections(),
            family_closed_sections: Vec::new(),
            exif_detailed_tags_open: true,
            keywords_section_open: true,
            masks_ai_guide_open: true,
        }
    }
}

/// Workspace chrome, window geometry, and view-mode preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceLayoutConfig {
    /// Whether the bottom filmstrip is shown (toggled with `F9`).
    #[serde(default = "default_true")]
    pub filmstrip_visible: bool,
    /// Whether the translucent shooting-parameter HUD is painted over the canvas (`I`).
    #[serde(default = "default_true")]
    pub show_canvas_hud: bool,
    /// Active application UI language.
    pub language: Language,
    /// Active contextual tab in the left sidebar panel (toggled with `Cmd+1/2/3`).
    pub left_panel_tab: LeftPanelTab,
    /// Whether live WGPU compute preview acceleration is enabled (automatically falls back to CPU/Rayon when unavailable or for CPU-only modes).
    #[serde(default = "default_true")]
    pub gpu_preview_enabled: bool,
    /// User-enforced read-only session mode (prevents writing `.rraw.json` or mutating `library.db`).
    pub session_read_only: bool,
    /// Persisted left sidebar width in logical pixels (clamped to `240..=480`).
    #[serde(default = "default_left_panel_width")]
    pub left_panel_width: u16,
    /// Whether the left sidebar panel is collapsed (`Cmd+\`).
    pub left_panel_collapsed: bool,
    /// Persisted active workspace view mode (`Develop` vs `Grid`).
    pub view_mode: AppViewMode,
    /// Persisted comparison grid layout (`TwoUp` vs `FourUp`).
    #[serde(default)]
    pub compare_layout: crate::controllers::CompareLayoutMode,
    /// Persisted comparison slot paths across sessions.
    #[serde(default)]
    pub compare_slots: [Option<PathBuf>; 4],
    /// Persisted thumbnail card width in the Lighttable Grid.
    pub grid_thumb_size: Option<f32>,
    /// Persisted federated watched root directories for `library.db`.
    #[serde(default)]
    pub watched_roots: Vec<PathBuf>,
    /// Whether Grid view shows the federated global library (`true`) or current folder (`false`).
    #[serde(default)]
    pub library_grid_federated: bool,
    /// Whether the federated library facet sidebar is open inside Grid view.
    #[serde(default = "default_true")]
    pub library_sidebar_open: bool,
    /// Persisted federated library filter (calendar, camera/lens, rating, pick, color, RAW/Non-RAW).
    #[serde(default)]
    pub library_filter: rraw_storage::LibraryQueryFilter,
    /// Whether low-priority background MobileCLIP + pHash ANE indexing is active.
    #[serde(default)]
    pub library_semantic_indexing: bool,
    /// Persisted main window inner width in logical points.
    pub window_width: Option<f32>,
    /// Persisted main window inner height in logical points.
    pub window_height: Option<f32>,
}

impl Default for WorkspaceLayoutConfig {
    fn default() -> Self {
        Self {
            filmstrip_visible: true,
            show_canvas_hud: true,
            language: Language::Fr,
            left_panel_tab: LeftPanelTab::Explorer,
            gpu_preview_enabled: true,
            session_read_only: false,
            left_panel_width: default_left_panel_width(),
            left_panel_collapsed: false,
            view_mode: AppViewMode::Develop,
            compare_layout: crate::controllers::CompareLayoutMode::default(),
            compare_slots: [None, None, None, None],
            grid_thumb_size: None,
            watched_roots: Vec::new(),
            library_grid_federated: false,
            library_sidebar_open: true,
            library_filter: rraw_storage::LibraryQueryFilter::default(),
            library_semantic_indexing: false,
            window_width: None,
            window_height: None,
        }
    }
}

/// File-explorer navigation, folder tree, and quick-access preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExplorerLayoutConfig {
    /// Last opened directory path, persisted across application restarts.
    pub last_open_directory: Option<PathBuf>,
    /// Last opened photo file path, persisted across application restarts.
    pub last_open_photo: Option<PathBuf>,
    /// Folder names or `.rrawignore` patterns excluded from directory browsing.
    #[serde(default = "rraw_storage::default_ignored_folder_patterns")]
    pub ignored_folder_patterns: Vec<String>,
    /// Whether clicking a folder in the explorer automatically opens its first photo (decoupled by default).
    pub auto_open_first_photo_on_folder_change: bool,
    /// User-pinned favorite folders in the left sidebar Quick Access.
    pub pinned_folders: Vec<PathBuf>,
    /// Recently visited folders in the left sidebar (MRU, capped at 8).
    pub recent_folders: Vec<PathBuf>,
    /// Persisted root directory of the left-panel folder tree.
    pub explorer_tree_root: Option<PathBuf>,
    /// Persisted expanded folders in the left-panel folder tree.
    pub explorer_expanded_folders: Vec<PathBuf>,
    /// Persisted open/collapsed state of Explorer Quick Access section.
    #[serde(default = "default_true")]
    pub explorer_quick_access_open: bool,
    /// Persisted open/collapsed state of Explorer Recent Folders section.
    pub explorer_recent_folders_open: bool,
    /// Persisted open/collapsed state of Explorer Photo Filters & Collections section.
    pub explorer_photo_filters_open: bool,
    /// Persisted active Smart Collection ID selected in Explorer.
    pub active_smart_collection_id: Option<String>,
    /// Persisted open/collapsed state of Explorer Tether section.
    pub explorer_tether_open: bool,
    /// Persisted watched folder path for live tethering.
    pub tether_watch_dir: Option<PathBuf>,
    /// Persisted auto-switch toggle for live tethering.
    #[serde(default = "default_true")]
    pub tether_auto_switch: bool,
}

impl Default for ExplorerLayoutConfig {
    fn default() -> Self {
        Self {
            last_open_directory: None,
            last_open_photo: None,
            ignored_folder_patterns: rraw_storage::default_ignored_folder_patterns(),
            auto_open_first_photo_on_folder_change: false,
            pinned_folders: Vec::new(),
            recent_folders: Vec::new(),
            explorer_tree_root: None,
            explorer_expanded_folders: Vec::new(),
            explorer_quick_access_open: true,
            explorer_recent_folders_open: false,
            explorer_photo_filters_open: false,
            active_smart_collection_id: None,
            explorer_tether_open: false,
            tether_watch_dir: None,
            tether_auto_switch: true,
        }
    }
}

/// Viewport scope, clipping overlay, and tone-curve channel preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewportOverlayConfig {
    /// Persisted toggle between Histogram (`false`) and Vectorscope (`true`).
    pub show_vectorscope: bool,
    /// Persisted highlight clipping overlay toggle.
    pub clipping_highlights: bool,
    /// Persisted shadow clipping overlay toggle.
    pub clipping_shadows: bool,
    /// Persisted active tone curve channel tab.
    pub curve_active_channel: CurveChannel,
}

impl Default for ViewportOverlayConfig {
    fn default() -> Self {
        Self {
            show_vectorscope: false,
            clipping_highlights: false,
            clipping_shadows: false,
            curve_active_channel: CurveChannel::CombinedRgb,
        }
    }
}

/// Filmstrip and Lighttable Grid filtering preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterLayoutConfig {
    /// User preference for the raw-only filmstrip filter, persisted across sessions.
    /// If `None`, defaults adaptively to `raw_count > 0`.
    pub raw_only_filter: Option<bool>,
    /// Persisted filmstrip/grid star rating filter.
    pub rating_filter: RatingFilter,
    /// Persisted filmstrip/grid pick culling filter.
    pub pick_filter: PickFilter,
    /// Persisted filmstrip/grid color label filter.
    pub label_filter: Option<rraw_core::ColorLabel>,
}

impl Default for FilterLayoutConfig {
    fn default() -> Self {
        Self {
            raw_only_filter: None,
            rating_filter: RatingFilter::All,
            pick_filter: PickFilter::All,
            label_filter: None,
        }
    }
}

/// Persistent user layout preferences saved to disk across sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppLayoutConfig {
    #[serde(flatten, default)]
    pub inspector: InspectorLayoutConfig,
    #[serde(flatten, default)]
    pub workspace: WorkspaceLayoutConfig,
    #[serde(flatten, default)]
    pub explorer: ExplorerLayoutConfig,
    #[serde(flatten, default)]
    pub viewport: ViewportOverlayConfig,
    #[serde(flatten, default)]
    pub filters: FilterLayoutConfig,
}

const fn default_true() -> bool {
    true
}

const fn default_left_panel_width() -> u16 {
    320
}

fn default_section_order() -> Vec<DarkroomSection> {
    DarkroomSection::ALL.to_vec()
}

fn default_open_sections() -> Vec<DarkroomSection> {
    vec![
        DarkroomSection::ExposureTone,
        DarkroomSection::ToneCurves,
        DarkroomSection::WhiteBalanceColor,
    ]
}

impl AppLayoutConfig {
    /// Returns whether `section` is persisted as open in the inspector.
    #[must_use]
    pub fn is_section_open(&self, section: DarkroomSection) -> bool {
        self.inspector.open_sections.contains(&section)
    }

    /// Updates the persisted open/collapsed state of `section` without duplicates.
    pub fn set_section_open(&mut self, section: DarkroomSection, open: bool) {
        if open {
            if !self.inspector.open_sections.contains(&section) {
                self.inspector.open_sections.push(section);
            }
        } else {
            self.inspector.open_sections.retain(|s| *s != section);
        }
    }

    /// Returns whether `section` is persisted as open for the given `family` tab.
    #[must_use]
    pub fn is_section_open_in_family(&self, family: ToolFamily, section: DarkroomSection) -> bool {
        if family == ToolFamily::All {
            self.is_section_open(section)
        } else {
            !self
                .inspector
                .family_closed_sections
                .contains(&(family, section))
        }
    }

    /// Updates the persisted open/collapsed state of `section` for the given `family` tab.
    pub fn set_section_open_in_family(
        &mut self,
        family: ToolFamily,
        section: DarkroomSection,
        open: bool,
    ) {
        if family == ToolFamily::All {
            self.set_section_open(section, open);
            return;
        }
        if open {
            self.inspector
                .family_closed_sections
                .retain(|entry| *entry != (family, section));
        } else if !self
            .inspector
            .family_closed_sections
            .contains(&(family, section))
        {
            self.inspector
                .family_closed_sections
                .push((family, section));
        }
    }

    #[must_use]
    pub fn config_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("rraw")
                .join("layout.json")
        })
    }

    /// Loads persisted layout configuration from disk, falling back to defaults.
    #[must_use]
    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(data) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(mut loaded) = serde_json::from_str::<Self>(&data) else {
            return Self::default();
        };

        // Filter out unknown legacy sections and ensure all valid sections are present
        let mut order: Vec<DarkroomSection> = loaded
            .inspector
            .section_order
            .into_iter()
            .filter(|s| *s != DarkroomSection::LegacyOther)
            .collect();
        for s in DarkroomSection::ALL {
            if !order.contains(&s) {
                order.push(s);
            }
        }
        let mut open_sections = Vec::with_capacity(loaded.inspector.open_sections.len());
        for s in loaded.inspector.open_sections {
            if s != DarkroomSection::LegacyOther && !open_sections.contains(&s) {
                open_sections.push(s);
            }
        }
        loaded.inspector.section_order = order;
        loaded.inspector.open_sections = open_sections;
        loaded.workspace.left_panel_width = loaded.workspace.left_panel_width.clamp(240, 480);
        loaded
    }

    /// Persists layout configuration to disk atomically via write-temp-then-rename.
    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            if let Err(err) = atomic_write_str(&path, &json) {
                eprintln!(
                    "rraw: failed to persist layout configuration to {}: {err}",
                    path.display()
                );
            }
        }
    }
}
