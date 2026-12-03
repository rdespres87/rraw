#![forbid(unsafe_code)]

//! Export profiles, presets, and output path confinement.

use std::path::{Component, Path, PathBuf};

use crate::watermark::{WatermarkAnchor, WatermarkSpec};
use crate::{ExportError, ExportFormat};

/// High-level export target profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ExportProfile {
    Web,
    Print,
    Client,
}

/// Reusable export preset bundling profile, format, quality, resize, and watermark.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportPreset {
    pub name: String,
    pub profile: ExportProfile,
    pub format: ExportFormat,
    pub jpeg_quality: u8,
    pub max_long_edge_px: Option<u32>,
    pub watermark: Option<WatermarkSpec>,
}

impl ExportPreset {
    /// Returns the built-in export presets (`web`, `print`, `client`).
    #[must_use]
    pub fn builtin_presets() -> Vec<Self> {
        vec![
            Self {
                name: "web".to_owned(),
                profile: ExportProfile::Web,
                format: ExportFormat::Jpeg,
                jpeg_quality: 85,
                max_long_edge_px: Some(2048),
                watermark: None,
            },
            Self {
                name: "print".to_owned(),
                profile: ExportProfile::Print,
                format: ExportFormat::Tiff16,
                jpeg_quality: 100,
                max_long_edge_px: None,
                watermark: None,
            },
            Self {
                name: "client".to_owned(),
                profile: ExportProfile::Client,
                format: ExportFormat::Jpeg,
                jpeg_quality: 92,
                max_long_edge_px: Some(3840),
                watermark: Some(WatermarkSpec::Text {
                    text: "PROOF".to_owned(),
                    opacity: 0.35,
                    scale: 0.18,
                    anchor: WatermarkAnchor::BottomRight,
                    margin_px: 24,
                    color_rgb: [255, 255, 255],
                }),
            },
        ]
    }

    /// Finds a built-in preset by case-insensitive name.
    #[must_use]
    pub fn find_by_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        Self::builtin_presets()
            .into_iter()
            .find(|preset| preset.name.to_ascii_lowercase() == lower)
    }

    /// Validates that `candidate` (a possibly non-existent output file path) stays strictly
    /// within `output_root` without parent-directory traversal or symlink escape.
    pub fn validate_output_path(
        output_root: &Path,
        candidate: &Path,
    ) -> Result<PathBuf, ExportError> {
        if candidate
            .components()
            .any(|comp| matches!(comp, Component::ParentDir))
        {
            return Err(ExportError::PathTraversal(format!(
                "output path contains parent directory traversal: {}",
                candidate.display()
            )));
        }

        let canonical_root = output_root.canonicalize().map_err(ExportError::Io)?;
        let joined = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            canonical_root.join(candidate)
        };

        let file_name = joined.file_name().ok_or_else(|| {
            ExportError::PathTraversal("output path missing file name".to_owned())
        })?;
        let parent = joined
            .parent()
            .ok_or_else(|| ExportError::PathTraversal("output path missing parent".to_owned()))?;

        let canonical_parent = if parent.exists() {
            parent.canonicalize().map_err(ExportError::Io)?
        } else {
            // Walk up to the nearest existing ancestor to reject symlink escapes.
            let mut ancestor = parent;
            while !ancestor.exists() {
                ancestor = ancestor.parent().ok_or_else(|| {
                    ExportError::PathTraversal("no existing ancestor for output path".to_owned())
                })?;
            }
            let canon_anc = ancestor.canonicalize().map_err(ExportError::Io)?;
            if !canon_anc.starts_with(&canonical_root) {
                return Err(ExportError::PathTraversal(format!(
                    "output path '{}' escapes output root '{}'",
                    joined.display(),
                    canonical_root.display()
                )));
            }
            return Ok(joined);
        };

        if !canonical_parent.starts_with(&canonical_root) {
            return Err(ExportError::PathTraversal(format!(
                "output path '{}' escapes output root '{}'",
                joined.display(),
                canonical_root.display()
            )));
        }

        Ok(canonical_parent.join(file_name))
    }
}
