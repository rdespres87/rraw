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

/// Named group of export presets executed sequentially for multi-target output.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportPresetGroup {
    pub name: String,
    pub presets: Vec<ExportPreset>,
}

impl ExportPresetGroup {
    /// Returns built-in multi-target preset groups (`archive_web`, `client_delivery`).
    #[must_use]
    pub fn builtin_groups() -> Vec<Self> {
        let builtins = ExportPreset::builtin_presets();
        let by_name = |target: &str| {
            builtins
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(target))
                .cloned()
        };
        let print = by_name("print");
        let web = by_name("web");
        let client = by_name("client");
        vec![
            Self {
                name: "archive_web".to_owned(),
                presets: [print.clone(), web.clone()].into_iter().flatten().collect(),
            },
            Self {
                name: "client_delivery".to_owned(),
                presets: [print, client, web].into_iter().flatten().collect(),
            },
        ]
    }

    /// Finds a built-in preset group by case-insensitive name.
    #[must_use]
    pub fn find_group_by_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        Self::builtin_groups()
            .into_iter()
            .find(|g| g.name.to_ascii_lowercase() == lower)
    }

    /// Resolves `<output_root>/<stem>_<preset.name>.<ext>` with path-traversal validation.
    pub fn resolve_target_path(
        &self,
        output_root: &Path,
        stem: &str,
        preset: &ExportPreset,
    ) -> Result<PathBuf, ExportError> {
        let ext = preset.format.extension();
        let candidate = output_root.join(format!("{stem}_{}.{ext}", preset.name));
        ExportPreset::validate_output_path(output_root, &candidate)
    }
}

/// Summary of a multi-target export run for one or more source images.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiTargetReport {
    pub completed: Vec<PathBuf>,
    pub cancelled: bool,
}

/// Executes every preset in `group` for a single linear `[0, 1]` RGB image, checking `cancel` before each target.
pub fn execute_multi_target_for_image(
    stem: &str,
    src_width: usize,
    src_height: usize,
    rgb_linear: &[f32],
    group: &ExportPresetGroup,
    output_root: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<MultiTargetReport, ExportError> {
    let mut completed = Vec::with_capacity(group.presets.len());
    let mut cancelled = false;

    for preset in &group.presets {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            cancelled = true;
            break;
        }

        let (tw, th) = match preset.max_long_edge_px {
            Some(max_edge) if src_width.max(src_height) > max_edge as usize && max_edge > 0 => {
                let scale = max_edge as f64 / src_width.max(src_height) as f64;
                (
                    ((src_width as f64 * scale).round() as usize).max(1),
                    ((src_height as f64 * scale).round() as usize).max(1),
                )
            }
            _ => (src_width, src_height),
        };

        let mut pixels = if (tw, th) != (src_width, src_height) {
            crate::resize_rgb_bilinear(rgb_linear, src_width, src_height, tw, th)
        } else {
            rgb_linear.to_vec()
        };

        if let Some(wm) = &preset.watermark {
            let mut u8_px: Vec<u8> = pixels
                .iter()
                .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            crate::apply_watermark_rgb8(&mut u8_px, tw as u32, th as u32, wm, None)?;
            pixels = u8_px.iter().map(|&v| f32::from(v) / 255.0).collect();
        }

        let out_path = group.resolve_target_path(output_root, stem, preset)?;
        let job = crate::BatchExportJob::new(out_path.clone(), tw, th, preset.format, pixels)
            .with_jpeg_quality(preset.jpeg_quality);
        crate::BatchExportQueue::process_single_job(&job)?;
        completed.push(out_path);
    }

    Ok(MultiTargetReport {
        completed,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn multi_target_respects_cooperative_cancellation_mid_batch(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let tmp = std::env::temp_dir().join(format!("rraw_multi_cancel_{}", std::process::id()));
        std::fs::create_dir_all(&tmp)?;
        let group = ExportPresetGroup::find_group_by_name("archive_web")
            .ok_or("archive_web group missing")?;
        let cancel = AtomicBool::new(true);
        let rgb = vec![0.5_f32; 8 * 8 * 3];

        let report = execute_multi_target_for_image("sample", 8, 8, &rgb, &group, &tmp, &cancel)?;
        assert!(report.cancelled);
        assert!(report.completed.is_empty());

        cancel.store(false, Ordering::Release);
        let report_ok =
            execute_multi_target_for_image("sample", 8, 8, &rgb, &group, &tmp, &cancel)?;
        assert!(!report_ok.cancelled);
        assert_eq!(report_ok.completed.len(), 2);
        assert!(report_ok.completed.iter().all(|p| p.exists()));
        let _ = std::fs::remove_dir_all(&tmp);
        Ok(())
    }
}
