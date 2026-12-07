use serde::{Deserialize, Serialize};

use crate::i18n::{Key, Language};

/// Navigation tabs in the left panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LeftPanelTab {
    #[default]
    Explorer,
    Presets,
    Exif,
    History,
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

/// Top-level workspace mode (`Develop` single-photo darkroom, `Compare` multi-image culling, or `Grid` lighttable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppViewMode {
    #[default]
    Develop,
    Compare,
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
    ContactSheetPdf,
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
    Effects,
    Geometry,
    LocalMasks,
    Timelapse,
}

impl ToolFamily {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Effects,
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
            Self::Effects => Key::FamilyEffects.translate(lang),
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
            Self::Effects => Key::FamilyEffectsShort.translate(lang),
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
    ToneEqualizer,
    LocalMasks,
    AiSemanticMasks,
    ToneCurves,
    WhiteBalanceColor,
    ColorWheels,
    HslColor,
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
    pub const ALL: [Self; 17] = [
        Self::ExposureTone,
        Self::ToneEqualizer,
        Self::ToneCurves,
        Self::WhiteBalanceColor,
        Self::ColorWheels,
        Self::HslColor,
        Self::SoftProofing,
        Self::DetailDenoise,
        Self::Crop,
        Self::Straighten,
        Self::Geometry,
        Self::OpticalCorrections,
        Self::Effects,
        Self::Spots,
        Self::LocalMasks,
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
            Self::ExposureTone | Self::ToneEqualizer | Self::ToneCurves => ToolFamily::Light,
            Self::Effects => ToolFamily::Effects,
            Self::WhiteBalanceColor | Self::ColorWheels | Self::HslColor | Self::SoftProofing => {
                ToolFamily::Color
            }
            Self::DetailDenoise => ToolFamily::Detail,
            Self::Crop | Self::Straighten | Self::Geometry | Self::OpticalCorrections => {
                ToolFamily::Geometry
            }
            Self::LocalMasks | Self::AiSemanticMasks | Self::Spots => ToolFamily::LocalMasks,
            Self::Timelapse => ToolFamily::Timelapse,
            Self::LegacyOther => ToolFamily::All,
        }
    }

    #[must_use]
    pub fn title_lang(self, lang: Language) -> &'static str {
        match self {
            Self::ExposureTone => Key::SectionExposureTone.translate(lang),
            Self::ToneEqualizer => Key::SectionToneEqualizer.translate(lang),
            Self::LocalMasks => Key::SectionLocalMasks.translate(lang),
            Self::AiSemanticMasks => Key::SectionAiSemanticMasks.translate(lang),
            Self::ToneCurves => Key::SectionToneCurves.translate(lang),
            Self::WhiteBalanceColor => Key::SectionWhiteBalanceColor.translate(lang),
            Self::ColorWheels => Key::SectionColorWheels.translate(lang),
            Self::HslColor => crate::i18n::tc(lang, "SectionHslColor"),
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
