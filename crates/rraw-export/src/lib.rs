#![forbid(unsafe_code)]

//! Multi-threaded batch export specifications and ISO 21496-1 Gain Map contracts.

pub mod batch;
pub mod contact_sheet;
pub mod dng;
pub mod error;
pub mod iso21496;
pub mod jxl;
pub mod preset;
pub mod resize;
pub mod timelapse;
pub mod watermark;

pub use batch::{BatchExportJob, BatchExportQueue};
pub use contact_sheet::{
    render_contact_sheet_pdf, write_contact_sheet_pdf, ContactSheetConfig, ContactSheetItem,
    ContactSheetPageSize,
};
pub use dng::{encode_linear_acescg_dng, write_linear_acescg_dng, LinearDngMetadata};
pub use error::ExportError;
pub use iso21496::{
    GainMapCalculator, GainMapReconstructor, Iso21496Params, Iso21496TmapBox, Iso21496XmpPacket,
};
pub use jxl::{encode_jxl_rgb16, encode_jxl_rgb_u16, encode_jxl_rgb_u8};
pub use preset::{
    execute_multi_target_for_image, ExportPreset, ExportPresetGroup, ExportProfile,
    MultiTargetReport,
};
pub use resize::{resize_rgb_bilinear, ExportResizeConfig};
pub use timelapse::{
    compute_deflicker_ev_offsets, compute_frame_log_luminance, format_sequence_filename,
    interpolate_keyframes, write_timelapse_manifest, TimelapseDeflickerConfig, TimelapseFrameRate,
    TimelapseKeyframe,
};
pub use watermark::{
    apply_watermark_rgb16, apply_watermark_rgb8, composite_rgba_over_rgb16,
    composite_rgba_over_rgb8, RgbTarget, RgbaOverlay, WatermarkAnchor, WatermarkSpec,
};

use rraw_color::DisplayTransform;
use rraw_core::HeadroomSample;
use rraw_gpu::RenderSurfaceState;

/// Supported raster export output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ExportFormat {
    Tiff16,
    Tiff8,
    Png16,
    Png8,
    Jpeg,
    Jpeg8Chroma444,
    Avif10,
    Avif12,
    JpegXl10,
    JpegXl16,
}

impl ExportFormat {
    /// Returns the canonical lowercase file extension for this export format.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg | Self::Jpeg8Chroma444 => "jpg",
            Self::Png8 | Self::Png16 => "png",
            Self::Tiff8 | Self::Tiff16 => "tiff",
            Self::Avif10 | Self::Avif12 => "avif",
            Self::JpegXl10 | Self::JpegXl16 => "jxl",
        }
    }
}

/// ISO 21496-1 Gain Map metadata emission mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GainMapMode {
    Disabled,
    /// Emits BOTH standardized binary payload (`tmap` ISOBMFF / `APP2` MPF) AND XMP `hdrgm:*`.
    Iso21496BinaryAndXmp,
}

/// Export configuration passed to the asynchronous batch queue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExportSpec {
    pub format: ExportFormat,
    pub display_transform: DisplayTransform,
    pub gain_map: GainMapMode,
    pub target_headroom: HeadroomSample,
}

impl ExportSpec {
    /// Creates an SDR 16-bit PNG export spec without Gain Map.
    #[must_use]
    pub fn sdr_png16(display_transform: DisplayTransform) -> Self {
        Self {
            format: ExportFormat::Png16,
            display_transform,
            gain_map: GainMapMode::Disabled,
            target_headroom: HeadroomSample::new(1.0, 1.0),
        }
    }

    /// Creates a compatible `RenderSurfaceState` matching export target headroom.
    #[must_use]
    pub const fn preview_surface_state(&self) -> RenderSurfaceState {
        RenderSurfaceState::new(self.target_headroom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rraw_core::SurfaceFormat;

    #[test]
    fn hdr_export_spec_supports_dual_iso21496_gain_map_and_rgba16float_preview() {
        let spec = ExportSpec {
            format: ExportFormat::Avif10,
            display_transform: DisplayTransform::AgX,
            gain_map: GainMapMode::Iso21496BinaryAndXmp,
            target_headroom: HeadroomSample::new(8.0, 16.0),
        };
        assert_eq!(spec.gain_map, GainMapMode::Iso21496BinaryAndXmp);
        let preview = spec.preview_surface_state();
        assert_eq!(preview.format, SurfaceFormat::Rgba16Float);
        assert!((preview.active_headroom - 8.0).abs() < f32::EPSILON);
    }
}
