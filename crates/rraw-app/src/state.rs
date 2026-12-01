#![forbid(unsafe_code)]

//! State definitions, darkroom configuration, and re-exports of grading presets, mask layers, and sidecars.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use crate::grading::*;
use crate::i18n::{Key, Language};
pub use crate::mask_layers::*;
pub use crate::presets::*;
pub use crate::sidecar::*;

/// Navigation tabs in the left panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LeftPanelTab {
    #[default]
    Explorer,
    Presets,
    Exif,
}

/// Active channel in the interactive tone curve editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CurveChannel {
    #[default]
    CombinedRgb,
    Red,
    Green,
    Blue,
    Luma,
}

impl CurveChannel {
    pub const ALL: [Self; 5] = [
        Self::CombinedRgb,
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Luma,
    ];

    #[must_use]
    pub fn label_lang(self, lang: Language) -> &'static str {
        match self {
            Self::CombinedRgb => Key::CurveChannelRgb.translate(lang),
            Self::Red => Key::CurveChannelRed.translate(lang),
            Self::Green => Key::CurveChannelGreen.translate(lang),
            Self::Blue => Key::CurveChannelBlue.translate(lang),
            Self::Luma => Key::CurveChannelLuma.translate(lang),
        }
    }
}

/// High-level inspector navigation tabs in the right panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Develop,
    Explorer,
    Exif,
}

/// Top-level workspace mode (`Develop` single-photo darkroom vs `Grid` lighttable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppViewMode {
    #[default]
    Develop,
    Grid,
}

/// Culling pick filter applied to filmstrip and lighttable grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PickFilter {
    #[default]
    All,
    PicksOnly,
    HideRejected,
    RejectedOnly,
}

impl PickFilter {
    /// Returns `true` if `pick` passes this filter.
    #[must_use]
    pub fn matches(self, pick: rraw_core::PickStatus) -> bool {
        use rraw_core::PickStatus::{Pick, Reject};
        match self {
            Self::All => true,
            Self::PicksOnly => pick == Pick,
            Self::HideRejected => pick != Reject,
            Self::RejectedOnly => pick == Reject,
        }
    }
}

/// Returns `true` if `filter` is `None` or matches `label`.
#[must_use]
pub fn color_label_matches(
    filter: Option<rraw_core::ColorLabel>,
    label: rraw_core::ColorLabel,
) -> bool {
    filter.is_none_or(|f| f == label)
}

/// Rating filter applied to bottom filmstrip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RatingFilter {
    #[default]
    All,
    MinStars(u8),
    Unrated,
}

impl RatingFilter {
    /// Returns true if a photograph with `rating` passes the filter.
    #[must_use]
    pub fn matches(self, rating: u8) -> bool {
        match self {
            Self::All => true,
            Self::MinStars(min) => rating >= min,
            Self::Unrated => rating == 0,
        }
    }
}

/// Aspect ratio presets for the cropping tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CropAspectRatio {
    Free,
    #[default]
    Original,
    Square1x1,
    Ratio3x2,
    Ratio4x3,
    Ratio16x9,
    Ratio5x4,
    Ratio9x16,
}

impl CropAspectRatio {
    pub const ALL: [Self; 8] = [
        Self::Free,
        Self::Original,
        Self::Square1x1,
        Self::Ratio3x2,
        Self::Ratio4x3,
        Self::Ratio16x9,
        Self::Ratio5x4,
        Self::Ratio9x16,
    ];

    #[must_use]
    pub fn label_lang(self, lang: Language) -> &'static str {
        match self {
            Self::Free => Key::CropRatioFree.translate(lang),
            Self::Original => Key::CropRatioOriginal.translate(lang),
            Self::Square1x1 => Key::CropRatioSquare.translate(lang),
            Self::Ratio3x2 => Key::CropRatio3x2.translate(lang),
            Self::Ratio4x3 => Key::CropRatio4x3.translate(lang),
            Self::Ratio16x9 => Key::CropRatio16x9.translate(lang),
            Self::Ratio5x4 => Key::CropRatio5x4.translate(lang),
            Self::Ratio9x16 => Key::CropRatio9x16.translate(lang),
        }
    }

    #[must_use]
    pub fn ratio(self, orig_w: f32, orig_h: f32) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Original => {
                if orig_h > 0.0 {
                    Some(orig_w / orig_h)
                } else {
                    None
                }
            }
            Self::Square1x1 => Some(1.0),
            Self::Ratio3x2 => Some(3.0 / 2.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
            Self::Ratio5x4 => Some(5.0 / 4.0),
            Self::Ratio9x16 => Some(9.0 / 16.0),
        }
    }
}

/// Active drag handle for interactive viewport cropping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropDragHandle {
    #[default]
    None,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

/// State of the interactive 2-parallel-lines perspective correction tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParallelToolPhase {
    #[default]
    Inactive,
    DrawingLine1,
    WaitingLine2,
    DrawingLine2,
}

/// Export target scope selected in the export dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportTargetMode {
    #[default]
    CurrentPhoto,
    BatchSelection,
    TimelapseSequence,
}

/// Supported export raster formats with user-selectable compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormatChoice {
    #[default]
    Jpeg,
    Png,
    Tiff,
    Avif,
    Jxl,
}

impl ExportFormatChoice {
    #[must_use]
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Tiff => "tif",
            Self::Avif => "avif",
            Self::Jxl => "jxl",
        }
    }

    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG (.jpg)",
            Self::Png => "PNG (.png)",
            Self::Tiff => "TIFF (.tif)",
            Self::Avif => "AVIF (.avif)",
            Self::Jxl => "JPEG XL (.jxl)",
        }
    }
}

/// Bit depth options for raster export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportBitDepth {
    #[default]
    Bits8,
    Bits16,
}

/// Output scaling mode for darkroom image export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportScaleMode {
    #[default]
    Original,
    Percent75,
    Percent50,
    FitLongEdge2048,
    FitLongEdge3840,
    CustomLongEdge(u32),
    CustomPercentage(u8),
}

impl ExportScaleMode {
    /// Converts this UI scale mode into the pure `rraw_export::ExportResizeConfig`.
    #[must_use]
    pub const fn to_resize_config(self) -> rraw_export::ExportResizeConfig {
        match self {
            Self::Original => rraw_export::ExportResizeConfig::Original,
            Self::Percent75 => rraw_export::ExportResizeConfig::Percentage(75),
            Self::Percent50 => rraw_export::ExportResizeConfig::Percentage(50),
            Self::FitLongEdge2048 => rraw_export::ExportResizeConfig::LongEdge(2048),
            Self::FitLongEdge3840 => rraw_export::ExportResizeConfig::LongEdge(3840),
            Self::CustomLongEdge(px) => rraw_export::ExportResizeConfig::LongEdge(px),
            Self::CustomPercentage(pct) => rraw_export::ExportResizeConfig::Percentage(pct),
        }
    }

    /// Language-aware display label for export scale mode.
    #[must_use]
    pub fn label_lang(&self, lang: Language) -> &'static str {
        match self {
            Self::Original => Key::ExportScaleOriginal.translate(lang),
            Self::Percent75 => "75%",
            Self::Percent50 => "50%",
            Self::FitLongEdge2048 => Key::ExportScale2048.translate(lang),
            Self::FitLongEdge3840 => "3840 px (4K UHD)",
            Self::CustomLongEdge(_) => Key::ExportScaleCustomLongEdge.translate(lang),
            Self::CustomPercentage(_) => Key::ExportScaleCustomPercent.translate(lang),
        }
    }
}

/// Tool family categorization for organized darkroom palette grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ToolFamily {
    #[default]
    All,
    Light,
    Color,
    Detail,
    Geometry,
    LocalMasks,
    Timelapse,
}

impl ToolFamily {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Geometry,
        Self::LocalMasks,
    ];

    #[must_use]
    pub fn label_lang(self, lang: Language) -> &'static str {
        match self {
            Self::All => Key::FamilyAll.translate(lang),
            Self::Light => Key::FamilyLight.translate(lang),
            Self::Color => Key::FamilyColor.translate(lang),
            Self::Detail => Key::FamilyDetail.translate(lang),
            Self::Geometry => Key::FamilyGeometry.translate(lang),
            Self::LocalMasks => Key::FamilyLocalMasks.translate(lang),
            Self::Timelapse => Key::FamilyTimelapse.translate(lang),
        }
    }

    #[must_use]
    pub fn short_label_lang(self, lang: Language) -> &'static str {
        match self {
            Self::All => Key::FamilyAllShort.translate(lang),
            Self::Light => Key::FamilyLightShort.translate(lang),
            Self::Color => Key::FamilyColorShort.translate(lang),
            Self::Detail => Key::FamilyDetailShort.translate(lang),
            Self::Geometry => Key::FamilyGeometryShort.translate(lang),
            Self::LocalMasks => Key::FamilyLocalMasksShort.translate(lang),
            Self::Timelapse => Key::FamilyTimelapseShort.translate(lang),
        }
    }
}

/// Selected sub-tab / mode in the Optical Corrections inspector section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OpticalCorrectionTab {
    #[default]
    Profile,
    Manual,
}

/// Identifiers for customizable darkroom inspector sections that can be reordered by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DarkroomSection {
    ExposureTone,
    AiSemanticMasks,
    ToneCurves,
    WhiteBalanceColor,
    SoftProofing,
    Timelapse,
    Crop,
    Straighten,
    Geometry,
    DetailDenoise,
    OpticalCorrections,
    Effects,
    Spots,
    #[serde(other)]
    LegacyOther,
}

impl DarkroomSection {
    pub const ALL: [Self; 13] = [
        Self::ExposureTone,
        Self::ToneCurves,
        Self::WhiteBalanceColor,
        Self::SoftProofing,
        Self::DetailDenoise,
        Self::Crop,
        Self::Straighten,
        Self::Geometry,
        Self::OpticalCorrections,
        Self::Effects,
        Self::Spots,
        Self::AiSemanticMasks,
        Self::Timelapse,
    ];

    #[must_use]
    pub const fn is_toggleable(self) -> bool {
        !matches!(self, Self::Timelapse | Self::LegacyOther)
    }

    #[must_use]
    pub const fn family(self) -> ToolFamily {
        match self {
            Self::ExposureTone | Self::ToneCurves | Self::Effects => ToolFamily::Light,
            Self::WhiteBalanceColor | Self::SoftProofing => ToolFamily::Color,
            Self::DetailDenoise => ToolFamily::Detail,
            Self::Crop | Self::Straighten | Self::Geometry | Self::OpticalCorrections => {
                ToolFamily::Geometry
            }
            Self::AiSemanticMasks | Self::Spots => ToolFamily::LocalMasks,
            Self::Timelapse => ToolFamily::Timelapse,
            Self::LegacyOther => ToolFamily::All,
        }
    }

    #[must_use]
    pub fn title_lang(self, lang: Language) -> &'static str {
        match self {
            Self::ExposureTone => Key::SectionExposureTone.translate(lang),
            Self::AiSemanticMasks => Key::SectionAiSemanticMasks.translate(lang),
            Self::ToneCurves => Key::SectionToneCurves.translate(lang),
            Self::WhiteBalanceColor => Key::SectionWhiteBalanceColor.translate(lang),
            Self::SoftProofing => Key::SectionSoftProofing.translate(lang),
            Self::Timelapse => Key::SectionTimelapse.translate(lang),
            Self::Crop => Key::SectionCrop.translate(lang),
            Self::Straighten => Key::SectionStraighten.translate(lang),
            Self::Geometry => Key::SectionGeometry.translate(lang),
            Self::DetailDenoise => Key::SectionDetailDenoise.translate(lang),
            Self::OpticalCorrections => Key::SectionOpticalCorrections.translate(lang),
            Self::Effects => Key::SectionEffects.translate(lang),
            Self::Spots => Key::SectionSpots.translate(lang),
            Self::LegacyOther => "Autre",
        }
    }
}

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
    /// Persisted thumbnail card width in the Lighttable Grid.
    pub grid_thumb_size: Option<f32>,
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
            grid_thumb_size: None,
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

/// Pre-computed 256-bin RGB/Luminance histogram and 64x64 Rec.709 Cb/Cr vectorscope.
#[derive(Debug, Clone)]
pub struct HistogramData {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub lum: [u32; 256],
    pub max_count: u32,
    pub shadow_clipped: u32,
    pub highlight_clipped: u32,
    /// Number of pixels exceeding the active Soft Proof target profile gamut.
    pub out_of_gamut_count: u32,
    /// 64x64 Rec.709 Cb/Cr vectorscope bin counts (row-major: `vy * 64 + vx`).
    pub vectorscope: Vec<u32>,
}

impl HistogramData {
    /// Accumulates a normalized `[0.0, 1.0]` RGB sample into a 64x64 vectorscope grid.
    #[inline]
    pub fn accumulate_vectorscope_bin(bins: &mut [u32], r: f32, g: f32, b: f32) {
        let rn = r.clamp(0.0, 1.0);
        let gn = g.clamp(0.0, 1.0);
        let bn = b.clamp(0.0, 1.0);
        let y = 0.2126 * rn + 0.7152 * gn + 0.0722 * bn;
        let cb = (bn - y) / 1.8556;
        let cr = (rn - y) / 1.5748;
        let vx = ((cb + 0.5).clamp(0.0, 1.0) * 63.0 + 0.5) as usize;
        let vy = ((0.5 - cr).clamp(0.0, 1.0) * 63.0 + 0.5) as usize;
        let idx = vy.min(63) * 64 + vx.min(63);
        if let Some(slot) = bins.get_mut(idx) {
            *slot = slot.saturating_add(1);
        }
    }
}

impl Default for HistogramData {
    fn default() -> Self {
        Self {
            r: [0; 256],
            g: [0; 256],
            b: [0; 256],
            lum: [0; 256],
            max_count: 1,
            shadow_clipped: 0,
            highlight_clipped: 0,
            out_of_gamut_count: 0,
            vectorscope: vec![0; 4096],
        }
    }
}

/// Active custom 3D CLUT state.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomClutState {
    pub name: String,
    pub path: Option<std::path::PathBuf>,
    pub lut: std::sync::Arc<rraw_color::ColorLut3d>,
    pub strength: f32,
}

/// Per-section enable/disable toggles for non-destructive single-click bypass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionToggles {
    #[serde(default = "default_true_bool")]
    pub exposure_tone: bool,
    #[serde(default = "default_true_bool")]
    pub tone_curves: bool,
    #[serde(default = "default_true_bool")]
    pub white_balance: bool,
    #[serde(default = "default_true_bool")]
    pub detail_denoise: bool,
    #[serde(default = "default_true_bool")]
    pub optics: bool,
    #[serde(default = "default_true_bool")]
    pub effects: bool,
    #[serde(default = "default_true_bool")]
    pub spots: bool,
    #[serde(default = "default_true_bool")]
    pub masks: bool,
}

impl Default for SectionToggles {
    fn default() -> Self {
        Self {
            exposure_tone: true,
            tone_curves: true,
            white_balance: true,
            detail_denoise: true,
            optics: true,
            effects: true,
            spots: true,
            masks: true,
        }
    }
}

impl SectionToggles {
    /// Returns all section toggles disabled for untouched raw baseline.
    #[must_use]
    pub const fn untouched_raw() -> Self {
        Self {
            exposure_tone: false,
            tone_curves: false,
            white_balance: false,
            detail_denoise: false,
            optics: false,
            effects: false,
            spots: false,
            masks: false,
        }
    }
}

/// Darkroom grading parameters bound to reactive egui sliders.
#[derive(Debug, Clone, PartialEq)]
pub struct DarkroomGradingState {
    pub preset: GradingPreset,
    pub tone: ToneGradingParams,
    pub color: ColorGradingParams,
    pub denoise_sharpen: DenoiseSharpenParams,
    pub optics: OpticsGradingParams,
    pub effects: EffectsGradingParams,
    pub geometry: GeometryGradingParams,
    pub tone_curves: rraw_core::curves::ToneCurvesRecipe,
    pub custom_clut: Option<CustomClutState>,
    pub masks: MaskGradingState,
    pub soft_proof: rraw_color::SoftProofConfig,
    pub smart_lighting: rraw_core::SmartLightingParams,
    pub section_toggles: SectionToggles,
}

impl DarkroomGradingState {
    /// Creates a completely untouched raw sensor grading state with all corrections disabled.
    ///
    /// Used for the "Avant" / Original reference view in before-and-after split comparisons.
    #[must_use]
    pub fn untouched_raw() -> Self {
        Self {
            preset: GradingPreset::AsShot,
            tone: ToneGradingParams::untouched_raw(),
            color: ColorGradingParams::untouched_raw(),
            denoise_sharpen: DenoiseSharpenParams::untouched_raw(),
            optics: OpticsGradingParams::untouched_raw(),
            effects: EffectsGradingParams::untouched_raw(),
            geometry: GeometryGradingParams::untouched_raw(),
            tone_curves: rraw_core::curves::ToneCurvesRecipe::default(),
            custom_clut: None,
            masks: MaskGradingState::default(),
            soft_proof: rraw_color::SoftProofConfig::default(),
            smart_lighting: rraw_core::SmartLightingParams {
                mode: rraw_core::SmartLightingMode::Off,
                intensity: 0.0,
                custom_shadow_lift: 0.0,
                custom_highlight_compression: 0.0,
            },
            section_toggles: SectionToggles::default(),
        }
    }

    /// Returns whether the given darkroom section is currently enabled.
    #[must_use]
    pub const fn is_section_enabled(&self, section: DarkroomSection) -> bool {
        match section {
            DarkroomSection::ExposureTone => self.section_toggles.exposure_tone,
            DarkroomSection::ToneCurves => self.section_toggles.tone_curves,
            DarkroomSection::WhiteBalanceColor => self.section_toggles.white_balance,
            DarkroomSection::SoftProofing => self.soft_proof.enabled,
            DarkroomSection::DetailDenoise => self.section_toggles.detail_denoise,
            DarkroomSection::Crop => self.geometry.crop_enabled,
            DarkroomSection::Straighten => self.geometry.straighten_enabled,
            DarkroomSection::Geometry => self.geometry.geometry_enabled,
            DarkroomSection::OpticalCorrections => self.section_toggles.optics,
            DarkroomSection::Effects => self.section_toggles.effects,
            DarkroomSection::Spots => self.section_toggles.spots,
            DarkroomSection::AiSemanticMasks => self.section_toggles.masks,
            DarkroomSection::Timelapse | DarkroomSection::LegacyOther => true,
        }
    }

    /// Enables or disables the given darkroom section without discarding its slider values.
    pub fn set_section_enabled(&mut self, section: DarkroomSection, enabled: bool) {
        match section {
            DarkroomSection::ExposureTone => self.section_toggles.exposure_tone = enabled,
            DarkroomSection::ToneCurves => self.section_toggles.tone_curves = enabled,
            DarkroomSection::WhiteBalanceColor => self.section_toggles.white_balance = enabled,
            DarkroomSection::SoftProofing => self.soft_proof.enabled = enabled,
            DarkroomSection::DetailDenoise => self.section_toggles.detail_denoise = enabled,
            DarkroomSection::Crop => self.geometry.crop_enabled = enabled,
            DarkroomSection::Straighten => self.geometry.straighten_enabled = enabled,
            DarkroomSection::Geometry => self.geometry.geometry_enabled = enabled,
            DarkroomSection::OpticalCorrections => self.section_toggles.optics = enabled,
            DarkroomSection::Effects => self.section_toggles.effects = enabled,
            DarkroomSection::Spots => self.section_toggles.spots = enabled,
            DarkroomSection::AiSemanticMasks => self.section_toggles.masks = enabled,
            DarkroomSection::Timelapse | DarkroomSection::LegacyOther => {}
        }
    }

    /// Resolves a render-ready grading state with any disabled sections bypassed.
    #[must_use]
    pub fn resolved_for_render(&self) -> std::borrow::Cow<'_, Self> {
        if self.section_toggles == SectionToggles::default() && self.geometry.straighten_enabled {
            return std::borrow::Cow::Borrowed(self);
        }

        let mut out = self.clone();

        if !self.section_toggles.exposure_tone {
            out.tone = ToneGradingParams::untouched_raw();
            out.smart_lighting = Self::untouched_raw().smart_lighting;
        }
        if !self.section_toggles.tone_curves {
            out.tone_curves = rraw_core::curves::ToneCurvesRecipe::default();
        }
        if !self.section_toggles.white_balance {
            out.color = ColorGradingParams::untouched_raw();
            out.custom_clut = None;
        }
        if !self.section_toggles.detail_denoise {
            out.denoise_sharpen = DenoiseSharpenParams::untouched_raw();
        }
        if !self.geometry.straighten_enabled {
            out.geometry.rotation_degrees = 0.0;
            out.geometry.flip_horizontal = false;
            out.geometry.flip_vertical = false;
        }
        if !self.section_toggles.optics {
            out.optics = OpticsGradingParams::untouched_raw();
        }
        if !self.section_toggles.effects {
            out.effects = EffectsGradingParams::untouched_raw();
        }
        if !self.section_toggles.spots {
            out.masks.spots.clear();
        }
        if !self.section_toggles.masks {
            out.masks.local_masks.clear();
            out.masks.semantic_masks.clear();
        }

        std::borrow::Cow::Owned(out)
    }

    /// Returns a mutable reference to the semantic mask layer for `category`, creating it if absent.
    pub fn upsert_semantic_mask(
        &mut self,
        category: rraw_core::SemanticMaskCategory,
    ) -> &mut SemanticMaskLayer {
        self.masks.upsert_semantic_mask(category)
    }

    /// Removes the semantic mask layer for `category` if present.
    pub fn remove_semantic_mask(&mut self, category: rraw_core::SemanticMaskCategory) {
        self.masks.remove_semantic_mask(category);
    }

    /// Converts all configured local and semantic mask layers into `rraw_core::Stage6MasksParams` for GPU Stage 6.
    #[must_use]
    pub fn to_stage6_masks_params(&self) -> rraw_core::Stage6MasksParams {
        let mut masks = Vec::new();
        for mask in &self.masks.local_masks {
            if !mask.enabled {
                continue;
            }
            match &mask.kind {
                LocalMaskKind::LinearGradient { start, end } => {
                    masks.push(rraw_core::GeometricMask {
                        id: mask.id.clone(),
                        kind: rraw_core::MaskKind::LinearGradient {
                            start: *start,
                            end: *end,
                        },
                        exposure_offset_ev: mask.exposure_ev,
                        temperature_shift: mask.temperature_shift,
                        invert: mask.invert,
                        feather: mask.feather.clamp(0.05, 1.0),
                        opacity: mask.opacity,
                        enabled: mask.enabled,
                        parametric: mask.parametric.clone(),
                    });
                }
                LocalMaskKind::RadialGradient {
                    center,
                    radius,
                    rotation_deg,
                } => {
                    masks.push(rraw_core::GeometricMask {
                        id: mask.id.clone(),
                        kind: rraw_core::MaskKind::RadialGradient {
                            center: *center,
                            radius: *radius,
                            rotation_deg: *rotation_deg,
                        },
                        exposure_offset_ev: mask.exposure_ev,
                        temperature_shift: mask.temperature_shift,
                        invert: mask.invert,
                        feather: mask.feather.clamp(0.05, 1.0),
                        opacity: mask.opacity,
                        enabled: mask.enabled,
                        parametric: mask.parametric.clone(),
                    });
                }
                LocalMaskKind::FreehandBrush { dabs, .. } => {
                    for (dab_idx, dab) in dabs.iter().enumerate() {
                        if dab.erase {
                            continue;
                        }
                        masks.push(rraw_core::GeometricMask {
                            id: format!("{}_{dab_idx}", mask.id),
                            kind: rraw_core::MaskKind::RadialGradient {
                                center: dab.pos,
                                radius: [dab.radius, dab.radius],
                                rotation_deg: 0.0,
                            },
                            exposure_offset_ev: mask.exposure_ev,
                            temperature_shift: mask.temperature_shift,
                            invert: mask.invert,
                            feather: mask.feather.clamp(0.05, 1.0),
                            opacity: (mask.opacity * dab.flow).clamp(0.0, 1.0),
                            enabled: mask.enabled,
                            parametric: mask.parametric.clone(),
                        });
                    }
                }
            }
        }
        for layer in &self.masks.semantic_masks {
            masks.push(rraw_core::GeometricMask {
                id: format!("ai_{}", layer.category.id_str()),
                kind: rraw_core::MaskKind::SemanticAi {
                    category: layer.category,
                    invert: layer.invert,
                    feather: layer.feather,
                },
                exposure_offset_ev: layer.exposure_ev,
                temperature_shift: layer.temperature_shift,
                invert: layer.invert,
                feather: layer.feather,
                opacity: layer.opacity,
                enabled: layer.enabled,
                parametric: rraw_core::ParametricQualifier::default(),
            });
        }
        rraw_core::Stage6MasksParams { masks }
    }
}

impl Default for DarkroomGradingState {
    fn default() -> Self {
        Self {
            preset: GradingPreset::AsShot,
            tone: ToneGradingParams::default(),
            color: ColorGradingParams::default(),
            denoise_sharpen: DenoiseSharpenParams::default(),
            optics: OpticsGradingParams::default(),
            effects: EffectsGradingParams::default(),
            geometry: GeometryGradingParams::default(),
            tone_curves: rraw_core::curves::ToneCurvesRecipe::default(),
            custom_clut: None,
            masks: MaskGradingState::default(),
            soft_proof: rraw_color::SoftProofConfig::default(),
            smart_lighting: rraw_core::SmartLightingParams {
                mode: rraw_core::SmartLightingMode::Slight,
                intensity: 1.0,
                custom_shadow_lift: 0.0,
                custom_highlight_compression: 0.0,
            },
            section_toggles: SectionToggles::default(),
        }
    }
}

/// Selects which parameter groups are copied during a selective recipe paste (`Cmd+Shift+V`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectivePasteMask {
    pub tone_and_preset: bool,
    pub color_and_lut: bool,
    pub tone_curves: bool,
    pub effects: bool,
    pub denoise_sharpen: bool,
    pub optics: bool,
    pub geometry: bool,
    pub masks: bool,
}

impl Default for SelectivePasteMask {
    fn default() -> Self {
        Self {
            tone_and_preset: true,
            color_and_lut: true,
            tone_curves: true,
            effects: true,
            denoise_sharpen: false,
            optics: false,
            geometry: false,
            masks: false,
        }
    }
}

impl SelectivePasteMask {
    /// Returns a mask with all grading groups enabled.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            tone_and_preset: true,
            color_and_lut: true,
            tone_curves: true,
            effects: true,
            denoise_sharpen: true,
            optics: true,
            geometry: true,
            masks: true,
        }
    }

    /// Returns a mask with all grading groups disabled.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            tone_and_preset: false,
            color_and_lut: false,
            tone_curves: false,
            effects: false,
            denoise_sharpen: false,
            optics: false,
            geometry: false,
            masks: false,
        }
    }

    /// Returns `true` if at least one parameter group is selected.
    #[must_use]
    pub const fn any_selected(&self) -> bool {
        self.tone_and_preset
            || self.color_and_lut
            || self.tone_curves
            || self.effects
            || self.denoise_sharpen
            || self.optics
            || self.geometry
            || self.masks
    }
}

/// In-memory recipe clipboard storing an immutable `Arc` snapshot of grading state.
#[derive(Debug, Clone, PartialEq)]
pub struct GradingRecipeClipboard {
    pub snapshot: std::sync::Arc<DarkroomGradingState>,
}

impl GradingRecipeClipboard {
    /// Creates a new snapshot from the provided `DarkroomGradingState`.
    #[must_use]
    pub fn from_grading(grading: &DarkroomGradingState) -> Self {
        Self {
            snapshot: std::sync::Arc::new(grading.clone()),
        }
    }

    /// Applies the default color and tone recipe to target `DarkroomGradingState`,
    /// leaving photo-dependent geometry, masks, optical corrections, and denoise intact.
    pub fn apply_to_grading(&self, grading: &mut DarkroomGradingState) {
        self.apply_selective_to_grading(grading, &SelectivePasteMask::default());
    }

    /// Applies only the parameter groups enabled in `mask` onto `grading`.
    pub fn apply_selective_to_grading(
        &self,
        grading: &mut DarkroomGradingState,
        mask: &SelectivePasteMask,
    ) {
        if mask.tone_and_preset {
            grading.preset = self.snapshot.preset;
            grading.tone = self.snapshot.tone.clone();
            grading.smart_lighting = self.snapshot.smart_lighting.clone();
            grading.section_toggles.exposure_tone = self.snapshot.section_toggles.exposure_tone;
        }
        if mask.color_and_lut {
            grading.color = self.snapshot.color.clone();
            grading.custom_clut = self.snapshot.custom_clut.clone();
            grading.section_toggles.white_balance = self.snapshot.section_toggles.white_balance;
        }
        if mask.tone_curves {
            grading.tone_curves = self.snapshot.tone_curves.clone();
            grading.section_toggles.tone_curves = self.snapshot.section_toggles.tone_curves;
        }
        if mask.effects {
            grading.effects.creative_vignette_amount =
                self.snapshot.effects.creative_vignette_amount;
            grading.effects.creative_vignette_midpoint =
                self.snapshot.effects.creative_vignette_midpoint;
            grading.effects.creative_vignette_feather =
                self.snapshot.effects.creative_vignette_feather;
            grading.effects.creative_vignette_roundness =
                self.snapshot.effects.creative_vignette_roundness;
            grading.section_toggles.effects = self.snapshot.section_toggles.effects;
        }
        if mask.denoise_sharpen {
            grading.denoise_sharpen = self.snapshot.denoise_sharpen.clone();
            grading.section_toggles.detail_denoise = self.snapshot.section_toggles.detail_denoise;
        }
        if mask.optics {
            grading.optics = self.snapshot.optics.clone();
            grading.section_toggles.optics = self.snapshot.section_toggles.optics;
        }
        if mask.geometry {
            grading.geometry = self.snapshot.geometry.clone();
        }
        if mask.masks {
            grading.masks = self.snapshot.masks.clone();
            grading.section_toggles.spots = self.snapshot.section_toggles.spots;
            grading.section_toggles.masks = self.snapshot.section_toggles.masks;
        }
    }

    /// Formats a concise human-readable summary of the clipboard recipe in the requested language.
    #[must_use]
    pub fn summary(&self, lang: Language) -> String {
        let preset_name = self.snapshot.preset.name_lang(lang);
        let exp_sign = if self.snapshot.tone.exposure_ev >= 0.0 {
            "+"
        } else {
            ""
        };
        format!(
            "{} · {}{:0.2} EV · {:0.0}K",
            preset_name, exp_sign, self.snapshot.tone.exposure_ev, self.snapshot.color.kelvin
        )
    }
}

#[cfg(test)]
mod selective_paste_tests {
    use super::*;

    #[test]
    fn selective_paste_only_mutates_enabled_groups() {
        let mut target = DarkroomGradingState::default();
        let initial_optics = target.optics.vignette_amount;
        let initial_denoise = target.denoise_sharpen.luma_denoise;
        let mut source = DarkroomGradingState::default();
        source.tone.exposure_ev = 1.5;
        source.color.kelvin = 6400.0;
        source.geometry.rotation_degrees = 4.5;
        source.masks.show_local_mask_overlay = Some(1);
        source.optics.vignette_amount = initial_optics + 25.0;
        source.denoise_sharpen.luma_denoise = initial_denoise + 12.0;

        let clip = GradingRecipeClipboard::from_grading(&source);
        clip.apply_selective_to_grading(&mut target, &SelectivePasteMask::default());

        assert!((target.tone.exposure_ev - 1.5).abs() < 1e-6);
        assert!((target.color.kelvin - 6400.0).abs() < 1e-6);
        assert!((target.geometry.rotation_degrees - 0.0).abs() < 1e-6);
        assert_eq!(target.masks.show_local_mask_overlay, None);
        assert!((target.optics.vignette_amount - initial_optics).abs() < 1e-6);
        assert!((target.denoise_sharpen.luma_denoise - initial_denoise).abs() < 1e-6);

        clip.apply_selective_to_grading(&mut target, &SelectivePasteMask::all());
        assert!((target.geometry.rotation_degrees - 4.5).abs() < 1e-6);
        assert_eq!(target.masks.show_local_mask_overlay, Some(1));
        assert!((target.optics.vignette_amount - (initial_optics + 25.0)).abs() < 1e-6);
        assert!((target.denoise_sharpen.luma_denoise - (initial_denoise + 12.0)).abs() < 1e-6);
    }

    #[test]
    fn vectorscope_bin_neutral_and_chromatic() {
        let mut bins = vec![0_u32; 4096];
        HistogramData::accumulate_vectorscope_bin(&mut bins, 0.5, 0.5, 0.5);
        assert_eq!(bins[32 * 64 + 32], 1);

        let mut red_bins = vec![0_u32; 4096];
        HistogramData::accumulate_vectorscope_bin(&mut red_bins, 1.0, 0.0, 0.0);
        // Pure red has Cr = +0.5 -> vy = 0
        let total: u32 = red_bins.iter().sum();
        assert_eq!(total, 1);
        let top_row_sum: u32 = red_bins[0..64].iter().sum();
        assert_eq!(top_row_sum, 1);
    }
}

#[cfg(test)]
mod section_toggle_tests {
    use super::*;

    #[test]
    fn test_all_adjustment_sections_are_toggleable() {
        for section in DarkroomSection::ALL {
            if section == DarkroomSection::Timelapse {
                assert!(!section.is_toggleable());
                continue;
            }
            assert!(
                section.is_toggleable(),
                "expected {section:?} to be toggleable"
            );
        }
        assert!(!DarkroomSection::LegacyOther.is_toggleable());

        let mut state = DarkroomGradingState::default();
        for section in DarkroomSection::ALL {
            if !section.is_toggleable() {
                continue;
            }
            state.set_section_enabled(section, false);
            assert!(!state.is_section_enabled(section));
            state.set_section_enabled(section, true);
            assert!(state.is_section_enabled(section));
        }
    }

    #[test]
    fn test_resolved_for_render_borrows_when_all_enabled() {
        let state = DarkroomGradingState::default();
        assert!(matches!(
            state.resolved_for_render(),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn test_resolved_for_render_bypasses_disabled_sections_non_destructively() {
        let mut state = DarkroomGradingState::default();
        state.tone.exposure_ev = 1.5;
        state.color.kelvin = 7200.0;
        state.geometry.rotation_degrees = 12.0;
        state.geometry.flip_horizontal = true;
        state.effects.creative_vignette_amount = -40.0;
        state.denoise_sharpen.luma_denoise = 30.0;
        state.optics.distortion_amount = 15.0;

        for section in [
            DarkroomSection::Straighten,
            DarkroomSection::ExposureTone,
            DarkroomSection::WhiteBalanceColor,
            DarkroomSection::DetailDenoise,
            DarkroomSection::OpticalCorrections,
            DarkroomSection::Effects,
            DarkroomSection::ToneCurves,
            DarkroomSection::Spots,
            DarkroomSection::AiSemanticMasks,
        ] {
            state.set_section_enabled(section, false);
        }

        let resolved = state.resolved_for_render();
        assert_eq!(resolved.geometry.rotation_degrees, 0.0);
        assert!(!resolved.geometry.flip_horizontal);
        assert_eq!(resolved.tone.exposure_ev, 0.0);
        assert_eq!(
            resolved.smart_lighting.mode,
            rraw_core::SmartLightingMode::Off
        );
        assert_eq!(resolved.color, ColorGradingParams::untouched_raw());
        assert_eq!(
            resolved.denoise_sharpen,
            DenoiseSharpenParams::untouched_raw()
        );
        assert_eq!(resolved.optics, OpticsGradingParams::untouched_raw());
        assert_eq!(resolved.effects, EffectsGradingParams::untouched_raw());

        // Original slider values remain preserved when disabled.
        assert_eq!(state.tone.exposure_ev, 1.5);
        assert_eq!(state.geometry.rotation_degrees, 12.0);
        assert!(state.geometry.flip_horizontal);
        assert_eq!(state.color.kelvin, 7200.0);
        assert_eq!(state.effects.creative_vignette_amount, -40.0);
        assert_eq!(state.denoise_sharpen.luma_denoise, 30.0);
        assert_eq!(state.optics.distortion_amount, 15.0);
    }

    #[test]
    fn test_section_toggles_untouched_raw_preserves_enabled_defaults() {
        let toggles = SectionToggles::untouched_raw();
        assert!(!toggles.exposure_tone);
        assert!(!toggles.tone_curves);
        assert!(!toggles.white_balance);
        assert!(!toggles.detail_denoise);
        assert!(!toggles.optics);
        assert!(!toggles.effects);
        assert!(!toggles.spots);
        assert!(!toggles.masks);

        let state = DarkroomGradingState::untouched_raw();
        assert_eq!(state.section_toggles, SectionToggles::default());
        assert!(state.geometry.straighten_enabled);
    }

    #[test]
    fn test_family_section_open_state_persists_across_serialization() {
        let mut cfg = AppLayoutConfig::default();
        assert!(cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        cfg.set_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop, false);
        assert!(!cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        assert!(cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Straighten));

        let json = serde_json::to_string(&cfg).unwrap_or_default();
        let loaded: AppLayoutConfig = serde_json::from_str(&json).unwrap_or_default();
        assert!(!loaded.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        assert!(loaded.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Straighten));
    }

    #[test]
    fn legacy_flat_json_deserializes_into_decomposed_layout_config() -> Result<(), serde_json::Error>
    {
        let legacy_flat = r#"{
            "section_order": ["ExposureTone", "WhiteBalanceColor"],
            "active_tool_family": "Color",
            "active_tools_only": true,
            "filmstrip_visible": false,
            "show_canvas_hud": false,
            "language": "En",
            "last_open_directory": "/tmp/raws",
            "left_panel_width": 410,
            "pinned_folders": ["/tmp/fav"],
            "show_vectorscope": true,
            "clipping_highlights": true,
            "rating_filter": {"MinStars": 3}
        }"#;

        let cfg: AppLayoutConfig = serde_json::from_str(legacy_flat)?;
        assert_eq!(cfg.inspector.active_tool_family, ToolFamily::Color);
        assert!(cfg.inspector.active_tools_only);
        assert!(!cfg.workspace.filmstrip_visible);
        assert!(!cfg.workspace.show_canvas_hud);
        assert_eq!(cfg.workspace.language, Language::En);
        assert_eq!(cfg.workspace.left_panel_width, 410);
        assert_eq!(
            cfg.explorer.last_open_directory,
            Some(PathBuf::from("/tmp/raws"))
        );
        assert_eq!(cfg.explorer.pinned_folders, vec![PathBuf::from("/tmp/fav")]);
        assert!(cfg.viewport.show_vectorscope);
        assert!(cfg.viewport.clipping_highlights);
        assert_eq!(cfg.filters.rating_filter, RatingFilter::MinStars(3));

        // Verify serialization remains flat at the top level.
        let value = serde_json::to_value(&cfg)?;
        let obj = value.as_object();
        assert!(obj.is_some_and(|m| m.contains_key("filmstrip_visible")
            && m.contains_key("show_vectorscope")
            && !m.contains_key("workspace")));

        // Verify empty JSON object falls back cleanly to defaults.
        let empty: AppLayoutConfig = serde_json::from_str("{}")?;
        assert_eq!(empty, AppLayoutConfig::default());
        Ok(())
    }
}
