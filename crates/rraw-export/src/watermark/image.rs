#![forbid(unsafe_code)]

//! Image watermark loader with strict path confinement.

use std::path::{Component, Path, PathBuf};

use crate::ExportError;

/// Validates that `path` contains no parent-directory traversal (`..`) and,
/// when `allowed_root` is provided, resolves strictly inside `allowed_root`.
pub fn validate_confined_path(
    path: &Path,
    allowed_root: Option<&Path>,
) -> Result<PathBuf, ExportError> {
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ExportError::PathTraversal(format!(
            "parent directory traversal is forbidden: {}",
            path.display()
        )));
    }

    let canonical_path = path.canonicalize().map_err(ExportError::Io)?;

    if let Some(root) = allowed_root {
        let canonical_root = root.canonicalize().map_err(ExportError::Io)?;
        if !canonical_path.starts_with(&canonical_root) {
            return Err(ExportError::PathTraversal(format!(
                "path '{}' escapes allowed root '{}'",
                canonical_path.display(),
                canonical_root.display()
            )));
        }
    }

    Ok(canonical_path)
}

/// Loads and scales an RGBA8 watermark image from `path`, enforcing path confinement.
pub fn load_watermark_rgba(
    path: &Path,
    target_img_w: u32,
    scale: f32,
    allowed_root: Option<&Path>,
) -> Result<(u32, u32, Vec<u8>), ExportError> {
    let canonical = validate_confined_path(path, allowed_root)?;
    let rgba = image::open(&canonical)
        .map_err(|e| ExportError::EncodingError(format!("Failed to open watermark image: {e}")))?
        .to_rgba8();

    let src_w = rgba.width();
    let src_h = rgba.height();
    if src_w == 0 || src_h == 0 || target_img_w == 0 {
        return Err(ExportError::InvalidWatermark(
            "watermark or target image has zero dimensions".to_owned(),
        ));
    }

    let target_w = ((target_img_w as f32) * scale.clamp(0.02, 0.8))
        .round()
        .max(1.0) as u32;
    let target_h = ((src_h as f32) * (target_w as f32 / src_w as f32))
        .round()
        .max(1.0) as u32;

    let resized = image::imageops::resize(
        &rgba,
        target_w,
        target_h,
        image::imageops::FilterType::Triangle,
    );

    Ok((target_w, target_h, resized.into_raw()))
}
