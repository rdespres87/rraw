#![deny(unsafe_code)]

//! Discovery and SHA-256 verification registry for compiled CoreML `.mlmodelc` bundles.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

const MAX_PAYLOAD_SIZE: u64 = 64 * 1024 * 1024;
const MAX_BUNDLE_SIZE: u64 = 256 * 1024 * 1024;

/// Supported CoreML model roles in Rraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreMlModelKind {
    DenoiseCfa,
    DenoiseRgb,
    SharpenRgb,
    SemanticSegmenter,
    SamSegmenter,
    ContextualInpaint,
    MobileClip,
    MobileClipText,
}

impl CoreMlModelKind {
    /// All supported model kinds.
    pub const ALL: [Self; 8] = [
        Self::DenoiseCfa,
        Self::DenoiseRgb,
        Self::SharpenRgb,
        Self::SemanticSegmenter,
        Self::SamSegmenter,
        Self::ContextualInpaint,
        Self::MobileClip,
        Self::MobileClipText,
    ];

    /// Manifest key name for SHA-256 lookup.
    #[must_use]
    pub const fn manifest_key(self) -> &'static str {
        match self {
            Self::DenoiseCfa => "denoise_cfa",
            Self::DenoiseRgb => "denoise_rgb",
            Self::SharpenRgb => "sharpen_rgb",
            Self::SemanticSegmenter => "semantic_segmenter",
            Self::SamSegmenter => "sam_segmenter",
            Self::ContextualInpaint => "contextual_inpaint",
            Self::MobileClip => "mobile_clip",
            Self::MobileClipText => "mobile_clip_text",
        }
    }

    /// Expected `.mlmodelc` directory name.
    #[must_use]
    pub const fn bundle_name(self) -> &'static str {
        match self {
            Self::DenoiseCfa => "denoise_cfa.mlmodelc",
            Self::DenoiseRgb => "denoise_rgb.mlmodelc",
            Self::SharpenRgb => "sharpen_rgb.mlmodelc",
            Self::SemanticSegmenter => "semantic_segmenter.mlmodelc",
            Self::SamSegmenter => "sam_segmenter.mlmodelc",
            Self::ContextualInpaint => "contextual_inpaint.mlmodelc",
            Self::MobileClip => "mobile_clip.mlmodelc",
            Self::MobileClipText => "mobile_clip_text.mlmodelc",
        }
    }
}

/// Resolution status for a CoreML model bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelLoadStatus {
    Loaded {
        path: PathBuf,
        sha256: Option<String>,
    },
    NotFound,
    ValidationFailed(String),
}

/// Computes lowercase hex SHA-256 digest of a byte slice.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Registry of discovered `.mlmodelc` model bundles and their verification status.
#[derive(Debug, Clone, Default)]
pub struct CoreMlModelRegistry {
    statuses: HashMap<CoreMlModelKind, ModelLoadStatus>,
}

impl CoreMlModelRegistry {
    /// Discovers models from `RRAW_MODEL_DIR`, `~/Library/Application Support/rraw/models`,
    /// and `<exe>/../Resources/models`.
    #[must_use]
    pub fn discover_default() -> Self {
        let mut dirs = Vec::new();
        if let Ok(model_dir) = std::env::var("RRAW_MODEL_DIR") {
            if !model_dir.trim().is_empty() {
                dirs.push(PathBuf::from(model_dir));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Application Support/rraw/models"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                dirs.push(parent.join("../Resources/models"));
            }
        }
        Self::discover_from_dirs(&dirs)
    }

    /// Discovers and verifies models across an ordered list of directories.
    #[must_use]
    pub fn discover_from_dirs(dirs: &[PathBuf]) -> Self {
        let mut statuses = HashMap::new();
        for dir in dirs {
            let manifest = read_manifest(&dir.join("models_manifest.json"));
            for kind in CoreMlModelKind::ALL {
                if statuses.contains_key(&kind) {
                    continue;
                }
                let bundle_path = dir.join(kind.bundle_name());
                if !bundle_path.is_dir() {
                    continue;
                }
                statuses.insert(kind, verify_bundle(&bundle_path, manifest.as_ref(), kind));
            }
        }
        for kind in CoreMlModelKind::ALL {
            statuses.entry(kind).or_insert(ModelLoadStatus::NotFound);
        }
        Self { statuses }
    }

    /// Returns the load status for a model kind.
    #[must_use]
    pub fn status(&self, kind: CoreMlModelKind) -> &ModelLoadStatus {
        self.statuses
            .get(&kind)
            .unwrap_or(&ModelLoadStatus::NotFound)
    }

    /// Returns the verified `.mlmodelc` bundle path if loaded.
    #[must_use]
    pub fn loaded_path(&self, kind: CoreMlModelKind) -> Option<&Path> {
        match self.statuses.get(&kind) {
            Some(ModelLoadStatus::Loaded { path, .. }) => Some(path.as_path()),
            _ => None,
        }
    }
}

fn read_manifest(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn verify_bundle(
    bundle_path: &Path,
    manifest: Option<&Value>,
    kind: CoreMlModelKind,
) -> ModelLoadStatus {
    if !bundle_within_size_limit(bundle_path, MAX_BUNDLE_SIZE) {
        return ModelLoadStatus::ValidationFailed(
            "model bundle exceeds 256 MiB safety limit".to_string(),
        );
    }
    let expected_sha = manifest
        .and_then(|m| m.get(kind.manifest_key()))
        .and_then(|v| v.get("sha256"))
        .and_then(|v| v.as_str())
        .map(str::to_ascii_lowercase);

    let actual_sha = read_bounded_payload(bundle_path).map(|bytes| sha256_hex(&bytes));
    match (expected_sha, actual_sha) {
        (Some(exp), Some(act)) if exp == act => ModelLoadStatus::Loaded {
            path: bundle_path.to_path_buf(),
            sha256: Some(act),
        },
        (Some(exp), Some(act)) => {
            ModelLoadStatus::ValidationFailed(format!("sha256 mismatch: expected {exp}, got {act}"))
        }
        (Some(_), None) => ModelLoadStatus::ValidationFailed(
            "payload file missing or exceeds 64 MiB limit".to_string(),
        ),
        (None, act) => ModelLoadStatus::Loaded {
            path: bundle_path.to_path_buf(),
            sha256: act,
        },
    }
}

fn read_bounded_payload(bundle_path: &Path) -> Option<Vec<u8>> {
    for candidate in ["model.mil", "coremldata.bin"] {
        let p = bundle_path.join(candidate);
        if let Ok(meta) = fs::metadata(&p) {
            if meta.is_file() && meta.len() <= MAX_PAYLOAD_SIZE {
                if let Ok(mut file) = fs::File::open(&p) {
                    let mut buf = Vec::with_capacity(meta.len() as usize);
                    if file.read_to_end(&mut buf).is_ok() {
                        return Some(buf);
                    }
                }
            }
        }
    }
    None
}

fn bundle_within_size_limit(bundle_path: &Path, limit: u64) -> bool {
    let Ok(entries) = fs::read_dir(bundle_path) else {
        return false;
    };
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
                if total > limit {
                    return false;
                }
            }
        }
    }
    true
}

/// Returns the default per-user CoreML model directory (`~/Library/Application Support/rraw/models`).
#[must_use]
pub fn default_user_models_dir() -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join("Library/Application Support/rraw/models"))
}

/// Verifies `.mlmodelc` bundles in `src_dir` against `models_manifest.json` (if present)
/// and installs them into `dest_dir`.
pub fn install_models_from_dir(
    src_dir: &Path,
    dest_dir: &Path,
) -> Result<usize, crate::descriptor::CoreMlError> {
    use crate::descriptor::CoreMlError;

    if !src_dir.is_dir() {
        return Err(CoreMlError::ModelNotFound(format!(
            "source directory does not exist: {}",
            src_dir.display()
        )));
    }

    let manifest_path = src_dir.join("models_manifest.json");
    let manifest = read_manifest(&manifest_path);

    fs::create_dir_all(dest_dir)
        .map_err(|e| CoreMlError::ModelNotFound(format!("failed to create dest dir: {e}")))?;

    let mut installed_count = 0usize;
    for kind in CoreMlModelKind::ALL {
        let bundle_path = src_dir.join(kind.bundle_name());
        if bundle_path.is_dir() {
            match verify_bundle(&bundle_path, manifest.as_ref(), kind) {
                ModelLoadStatus::ValidationFailed(msg) => {
                    return Err(CoreMlError::InvalidInput(msg));
                }
                ModelLoadStatus::Loaded { .. } => {
                    let target = dest_dir.join(kind.bundle_name());
                    if target.exists() {
                        fs::remove_dir_all(&target).map_err(|e| {
                            CoreMlError::ModelNotFound(format!("failed to remove old bundle: {e}"))
                        })?;
                    }
                    copy_dir_recursive(&bundle_path, &target).map_err(|e| {
                        CoreMlError::ModelNotFound(format!("failed to copy bundle: {e}"))
                    })?;
                    installed_count += 1;
                }
                ModelLoadStatus::NotFound => {}
            }
        }
    }

    if installed_count == 0 {
        return Err(CoreMlError::ModelNotFound(
            "no valid .mlmodelc bundles found in source directory".to_string(),
        ));
    }

    if manifest_path.is_file() {
        let dest_manifest = dest_dir.join("models_manifest.json");
        fs::copy(&manifest_path, &dest_manifest)
            .map_err(|e| CoreMlError::ModelNotFound(format!("failed to copy manifest: {e}")))?;
    }

    Ok(installed_count)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}
