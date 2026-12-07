//! Dedicated domain controller managing batch export options, modals and timelapse sequence configuration.

use crate::state::{ExportBitDepth, ExportFormatChoice, ExportScaleMode, ExportTargetMode};
use std::path::PathBuf;

/// Mutually exclusive modal dialog state for the application shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModalDialog {
    /// Export & timelapse modal dialog (`Cmd+Shift+E`).
    Export,
    /// Keyboard shortcuts cheat sheet modal (`F1`).
    Shortcuts,
    /// Application "About" version modal.
    About,
    /// CoreML / Apple Neural Engine AI models status & folder manager modal.
    Models,
}

/// Timelapse-specific sequence export parameters (frame rate, temporal deflicker, Holy Grail ramping).
#[derive(Debug, Clone)]
pub struct TimelapseExportConfig {
    /// Frame rate for timelapse sequence export.
    pub fps: rraw_export::TimelapseFrameRate,
    /// Temporal exposure deflicker configuration for timelapse export.
    pub deflicker: rraw_export::TimelapseDeflickerConfig,
    /// Whether to interpolate exposure & white balance keyframes across the sequence.
    pub keyframe_ramping: bool,
    /// Base filename prefix for numbered timelapse sequence output (`<prefix>_00001.<ext>`).
    pub sequence_prefix: String,
}

impl Default for TimelapseExportConfig {
    fn default() -> Self {
        Self {
            fps: rraw_export::TimelapseFrameRate::Fps24,
            deflicker: rraw_export::TimelapseDeflickerConfig::default(),
            keyframe_ramping: false,
            sequence_prefix: "timelapse".to_string(),
        }
    }
}

/// Source kind for the export watermark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatermarkSourceMode {
    /// Text rendered with the built-in bitmap font.
    Text,
    /// Raster PNG image loaded from disk.
    Image,
}

/// Persistent user configuration for single, batch, and timelapse image exports.
#[derive(Debug, Clone)]
pub struct ExportBatchConfig {
    /// Selected output format for photo export.
    pub format: ExportFormatChoice,
    /// JPEG quality parameter (1-100).
    pub jpeg_quality: u8,
    /// Bit depth for raster export (8-bit or 16-bit).
    pub bit_depth: ExportBitDepth,
    /// Scaling mode applied during export.
    pub scale_mode: ExportScaleMode,
    /// Custom long-edge pixel value used when `scale_mode` is `CustomLongEdge`.
    pub custom_long_edge_px: u32,
    /// Custom percentage value (`1..=100`) used when `scale_mode` is `CustomPercentage`.
    pub custom_percentage: u8,
    /// Whether to compute and emit ISO 21496-1 Gain Map HDR metadata (`.hdrgm.xmp` + `.tmap`).
    pub hdr_gain_map: bool,
    /// Automatically enable ANE neural denoising during export for photos at or above `auto_ane_iso_threshold`.
    pub auto_ane_denoise_above_iso: bool,
    /// ISO threshold above which export automatically enables ANE neural denoising.
    pub auto_ane_iso_threshold: u32,
    /// Custom export destination folder, if chosen by user.
    pub custom_dir: Option<PathBuf>,
    /// Whether to create a subfolder in the photo directory upon export.
    pub use_subfolder: bool,
    /// Name of the subfolder for exported files.
    pub subfolder: String,
    /// Suffix appended to the exported filename.
    pub suffix: String,
    /// Whether export applies to all selected photos in batch or current photo.
    pub batch_selection: bool,
    /// Target export mode (Single photo, Batch selection, or Timelapse sequence).
    pub target_mode: ExportTargetMode,
    /// Timelapse sequence configuration.
    pub timelapse: TimelapseExportConfig,
    /// Whether a watermark is applied to exported images.
    pub watermark_enabled: bool,
    /// Watermark source mode (text or PNG image).
    pub watermark_mode: WatermarkSourceMode,
    /// Text rendered as watermark when `watermark_mode` is `Text`.
    pub watermark_text: String,
    /// Path to a PNG watermark image when `watermark_mode` is `Image`.
    pub watermark_image_path: Option<PathBuf>,
    /// Watermark opacity in `[0.0, 1.0]`.
    pub watermark_opacity: f32,
    /// Relative watermark width scale in `[0.02, 0.8]`.
    pub watermark_scale: f32,
    /// Watermark anchor position.
    pub watermark_anchor: rraw_export::WatermarkAnchor,
    /// Optional multi-target preset group name (`archive_web`, `client_delivery`).
    pub active_preset_group: Option<String>,
    /// Number of columns for PDF contact sheet export (`1..=8`).
    pub contact_sheet_columns: usize,
    /// Number of rows for PDF contact sheet export (`1..=10`).
    pub contact_sheet_rows: usize,
    /// Header title for PDF contact sheet export.
    pub contact_sheet_title: String,
}

impl Default for ExportBatchConfig {
    fn default() -> Self {
        Self {
            format: ExportFormatChoice::Jpeg,
            jpeg_quality: 92,
            bit_depth: ExportBitDepth::Bits8,
            scale_mode: ExportScaleMode::Original,
            custom_long_edge_px: 1920,
            custom_percentage: 80,
            hdr_gain_map: false,
            auto_ane_denoise_above_iso: false,
            auto_ane_iso_threshold: 3200,
            custom_dir: None,
            use_subfolder: true,
            subfolder: "Export".to_string(),
            suffix: String::new(),
            batch_selection: false,
            target_mode: ExportTargetMode::CurrentPhoto,
            timelapse: TimelapseExportConfig::default(),
            watermark_enabled: false,
            watermark_mode: WatermarkSourceMode::Text,
            watermark_text: "RRAW".to_string(),
            watermark_image_path: None,
            watermark_opacity: 0.4,
            watermark_scale: 0.18,
            watermark_anchor: rraw_export::WatermarkAnchor::BottomRight,
            active_preset_group: None,
            contact_sheet_columns: 3,
            contact_sheet_rows: 4,
            contact_sheet_title: "Rraw Contact Sheet".to_string(),
        }
    }
}

impl ExportBatchConfig {
    /// Returns the active `WatermarkSpec` if watermark is enabled and configured.
    #[must_use]
    pub fn active_watermark_spec(&self) -> Option<rraw_export::WatermarkSpec> {
        if !self.watermark_enabled {
            return None;
        }
        match self.watermark_mode {
            WatermarkSourceMode::Text => {
                if self.watermark_text.trim().is_empty() {
                    return None;
                }
                Some(rraw_export::WatermarkSpec::Text {
                    text: self.watermark_text.clone(),
                    opacity: self.watermark_opacity.clamp(0.0, 1.0),
                    scale: self.watermark_scale.clamp(0.02, 0.8),
                    anchor: self.watermark_anchor,
                    margin_px: 24,
                    color_rgb: [255, 255, 255],
                })
            }
            WatermarkSourceMode::Image => {
                self.watermark_image_path
                    .as_ref()
                    .map(|path| rraw_export::WatermarkSpec::Image {
                        path: path.clone(),
                        opacity: self.watermark_opacity.clamp(0.0, 1.0),
                        scale: self.watermark_scale.clamp(0.02, 0.8),
                        anchor: self.watermark_anchor,
                        margin_px: 24,
                    })
            }
        }
    }

    /// Applies an `ExportPreset` to the current export configuration.
    pub fn apply_preset(&mut self, preset: &rraw_export::ExportPreset) {
        self.active_preset_group = None;
        self.format = match preset.format {
            rraw_export::ExportFormat::Jpeg | rraw_export::ExportFormat::Jpeg8Chroma444 => {
                ExportFormatChoice::Jpeg
            }
            rraw_export::ExportFormat::Png8 => {
                self.bit_depth = ExportBitDepth::Bits8;
                ExportFormatChoice::Png
            }
            rraw_export::ExportFormat::Png16 => {
                self.bit_depth = ExportBitDepth::Bits16;
                ExportFormatChoice::Png
            }
            rraw_export::ExportFormat::Tiff8 => {
                self.bit_depth = ExportBitDepth::Bits8;
                ExportFormatChoice::Tiff
            }
            rraw_export::ExportFormat::Tiff16 => {
                self.bit_depth = ExportBitDepth::Bits16;
                ExportFormatChoice::Tiff
            }
            rraw_export::ExportFormat::Avif10 | rraw_export::ExportFormat::Avif12 => {
                ExportFormatChoice::Avif
            }
            rraw_export::ExportFormat::JpegXl10 => {
                self.bit_depth = ExportBitDepth::Bits8;
                ExportFormatChoice::Jxl
            }
            rraw_export::ExportFormat::JpegXl16 => {
                self.bit_depth = ExportBitDepth::Bits16;
                ExportFormatChoice::Jxl
            }
        };
        self.jpeg_quality = preset.jpeg_quality;
        if let Some(edge) = preset.max_long_edge_px {
            self.scale_mode = ExportScaleMode::CustomLongEdge(edge);
            self.custom_long_edge_px = edge;
        } else {
            self.scale_mode = ExportScaleMode::Original;
        }
        match &preset.watermark {
            Some(rraw_export::WatermarkSpec::Text {
                text,
                opacity,
                scale,
                anchor,
                ..
            }) => {
                self.watermark_enabled = true;
                self.watermark_mode = WatermarkSourceMode::Text;
                self.watermark_text = text.clone();
                self.watermark_image_path = None;
                self.watermark_opacity = *opacity;
                self.watermark_scale = *scale;
                self.watermark_anchor = *anchor;
            }
            Some(rraw_export::WatermarkSpec::Image {
                path,
                opacity,
                scale,
                anchor,
                ..
            }) => {
                self.watermark_enabled = true;
                self.watermark_mode = WatermarkSourceMode::Image;
                self.watermark_image_path = Some(path.clone());
                self.watermark_opacity = *opacity;
                self.watermark_scale = *scale;
                self.watermark_anchor = *anchor;
            }
            None => {
                self.watermark_enabled = false;
            }
        }
    }
}

/// Live asynchronous runtime telemetry for an active or completed background export job.
#[derive(Debug, Clone, Default)]
pub struct ExportRuntimeStats {
    /// Whether an asynchronous export background task is currently executing.
    pub is_exporting: bool,
    /// Progress fraction of background export task `[0.0, 1.0]`.
    pub progress: f32,
    /// Detailed status message displayed during export.
    pub progress_label: String,
    /// Status message from latest export operation: `(message, is_success)`.
    pub status: Option<(String, bool)>,
}

/// Batch export, modal dialogs and timelapse sequence controller.
#[derive(Debug, Clone)]
pub struct ExportBatchController {
    /// Active top-level modal dialog (mutually exclusive via typed transitions).
    pub active_dialog: Option<ActiveModalDialog>,
    /// Whether the export modal dialog is open.
    pub show_export_dialog: bool,
    /// Whether the keyboard shortcuts cheat sheet dialog is open.
    pub show_shortcuts_dialog: bool,
    /// Whether the "About" version dialog is open.
    pub show_about_dialog: bool,
    /// Whether the AI Models manager dialog is open.
    pub show_models_dialog: bool,
    /// User-selected export format, destination, scaling, and timelapse settings.
    pub config: ExportBatchConfig,
    /// Asynchronous background export progress and completion status.
    pub stats: ExportRuntimeStats,
}

impl Default for ExportBatchController {
    fn default() -> Self {
        Self::new()
    }
}

impl ExportBatchController {
    /// Creates a default export batch controller.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active_dialog: None,
            show_export_dialog: false,
            show_shortcuts_dialog: false,
            show_about_dialog: false,
            show_models_dialog: false,
            config: ExportBatchConfig::default(),
            stats: ExportRuntimeStats::default(),
        }
    }

    /// Opens the requested modal dialog exclusively, closing any other active modal dialog.
    pub fn open_dialog(&mut self, dialog: ActiveModalDialog) {
        self.active_dialog = Some(dialog);
        self.show_export_dialog = dialog == ActiveModalDialog::Export;
        self.show_shortcuts_dialog = dialog == ActiveModalDialog::Shortcuts;
        self.show_about_dialog = dialog == ActiveModalDialog::About;
        self.show_models_dialog = dialog == ActiveModalDialog::Models;
    }

    /// Toggles the requested modal dialog exclusively.
    pub fn toggle_dialog(&mut self, dialog: ActiveModalDialog) {
        if self.active_modal_dialog() == Some(dialog) {
            self.close_all_dialogs();
        } else {
            self.open_dialog(dialog);
        }
    }

    /// Returns the currently active modal dialog, reconciling with legacy boolean flags if mutated directly.
    #[must_use]
    pub fn active_modal_dialog(&self) -> Option<ActiveModalDialog> {
        if self.show_about_dialog {
            Some(ActiveModalDialog::About)
        } else if self.show_models_dialog {
            Some(ActiveModalDialog::Models)
        } else if self.show_shortcuts_dialog {
            Some(ActiveModalDialog::Shortcuts)
        } else if self.show_export_dialog {
            Some(ActiveModalDialog::Export)
        } else {
            None
        }
    }

    /// Sets the export target mode and keeps the legacy `batch_selection` flag strictly synchronized.
    pub fn set_target_mode(&mut self, mode: ExportTargetMode) {
        self.config.target_mode = mode;
        self.config.batch_selection = matches!(
            mode,
            ExportTargetMode::BatchSelection | ExportTargetMode::TimelapseSequence
        );
    }

    /// Returns true if any modal dialog is currently open.
    #[must_use]
    pub fn is_any_dialog_open(&self) -> bool {
        self.active_modal_dialog().is_some()
    }

    /// Opens or closes a specific modal dialog while keeping `active_dialog` and boolean flags synchronized.
    pub fn set_dialog_open(&mut self, dialog: ActiveModalDialog, is_open: bool) {
        if is_open {
            self.open_dialog(dialog);
        } else {
            self.close_dialog(dialog);
        }
    }

    /// Closes a specific modal dialog and reconciles `active_dialog` with any remaining open dialog.
    pub fn close_dialog(&mut self, dialog: ActiveModalDialog) {
        match dialog {
            ActiveModalDialog::Export => self.show_export_dialog = false,
            ActiveModalDialog::Shortcuts => self.show_shortcuts_dialog = false,
            ActiveModalDialog::About => self.show_about_dialog = false,
            ActiveModalDialog::Models => self.show_models_dialog = false,
        }
        self.active_dialog = self.active_modal_dialog();
    }

    /// Closes all open modal dialogs.
    pub fn close_all_dialogs(&mut self) {
        self.active_dialog = None;
        self.show_export_dialog = false;
        self.show_shortcuts_dialog = false;
        self.show_about_dialog = false;
        self.show_models_dialog = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_watermark_spec_supports_text_and_png_image_modes() {
        let mut cfg = ExportBatchConfig {
            watermark_enabled: true,
            watermark_mode: WatermarkSourceMode::Image,
            watermark_image_path: None,
            ..ExportBatchConfig::default()
        };
        assert!(cfg.active_watermark_spec().is_none());

        let png = PathBuf::from("/tmp/logo.png");
        cfg.watermark_image_path = Some(png.clone());
        assert!(matches!(
            cfg.active_watermark_spec(),
            Some(rraw_export::WatermarkSpec::Image { path, .. }) if path == png
        ));

        cfg.watermark_mode = WatermarkSourceMode::Text;
        assert!(matches!(
            cfg.active_watermark_spec(),
            Some(rraw_export::WatermarkSpec::Text { .. })
        ));
    }
}
