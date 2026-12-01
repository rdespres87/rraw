//! Versioned `.rraw.json` recipe DAG, canonical serialization, and stage-scoped cache hashing.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::CoreError;

mod masks;
mod stages;
#[cfg(test)]
mod tests;

pub use masks::*;
pub use stages::*;

/// Current supported `.rraw.json` schema version.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Unique identifier for a recipe or virtual copy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecipeId(pub String);

impl Default for RecipeId {
    fn default() -> Self {
        Self("default".to_string())
    }
}

impl fmt::Display for RecipeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// 256-bit cryptographically secure deterministic hash for pipeline cache stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StageHash(pub [u8; 32]);

impl StageHash {
    /// Empty / zero hash sentinel value.
    pub const ZERO: Self = Self([0u8; 32]);

    /// Formats the 32-byte hash as a 64-character lowercase hexadecimal string.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(64);
        for byte in self.0 {
            use std::fmt::Write;
            let _ = write!(s, "{byte:02x}");
        }
        s
    }

    /// Parses a 64-character hexadecimal string into a `StageHash`.
    pub fn from_hex(hex: &str) -> Result<Self, CoreError> {
        if hex.len() != 64 {
            return Err(CoreError::InvalidStageHashHex(format!(
                "expected 64 hex characters, got {}",
                hex.len()
            )));
        }

        let mut bytes = [0u8; 32];
        let (chunks, _) = hex.as_bytes().as_chunks::<2>();
        for (i, chunk) in chunks.iter().enumerate() {
            let s = std::str::from_utf8(chunk)
                .map_err(|e| CoreError::InvalidStageHashHex(format!("utf-8 decode error: {e}")))?;
            bytes[i] = u8::from_str_radix(s, 16).map_err(|e| {
                CoreError::InvalidStageHashHex(format!("hex parse error for `{s}`: {e}"))
            })?;
        }

        Ok(Self(bytes))
    }
}

impl fmt::Display for StageHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_hex())
    }
}

/// Directed Acyclic Graph (DAG) recipe defining complete non-destructive photo development.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    /// Schema format version for backwards and forwards compatibility.
    pub schema_version: u32,
    /// Unique identifier of this recipe instance or virtual copy.
    pub id: RecipeId,
    /// Stage 1: Sensor calibration, defect repair, CFA denoising.
    pub stage1_sensor: Stage1SensorParams,
    /// Stage 2: White balance, demosaic, highlight reconstruction.
    pub stage2_demosaic: Stage2DemosaicParams,
    /// Stage 3: Richardson-Lucy capture sharpening.
    pub stage3_sharpen: Stage3SharpenParams,
    /// Stage 4: Optical geometry, CA, vignetting.
    pub stage4_optics: Stage4OpticsParams,
    /// Stage 5: ACEScg scene colorimetry and tonal mastering.
    pub stage5_grading: Stage5GradingParams,
    /// Stage 6: Post-warp geometric and parametric local masks.
    pub stage6_masks: Stage6MasksParams,
    /// Stage 7: Display Rendering Transform and display encoding.
    pub stage7_display: Stage7DisplayParams,
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: RecipeId::default(),
            stage1_sensor: Stage1SensorParams::default(),
            stage2_demosaic: Stage2DemosaicParams::default(),
            stage3_sharpen: Stage3SharpenParams::default(),
            stage4_optics: Stage4OpticsParams::default(),
            stage5_grading: Stage5GradingParams::default(),
            stage6_masks: Stage6MasksParams::default(),
            stage7_display: Stage7DisplayParams::default(),
        }
    }
}

impl Recipe {
    /// Computes deterministic cache hash for `Cache L0` (Stage 1 signed CFA buffer).
    ///
    /// Depends strictly on: `source_id` + `stage1_sensor`.
    #[must_use]
    pub fn hash_l0(&self, source_id: &str) -> StageHash {
        let mut hasher = Sha256::new();
        hasher.update(b"RRAW_CACHE_L0_V1");
        hasher.update((source_id.len() as u64).to_le_bytes());
        hasher.update(source_id.as_bytes());

        // Serialize stage1_sensor to canonical json bytes
        if let Ok(bytes) = serde_json::to_vec(&self.stage1_sensor) {
            hasher.update(&bytes);
        }

        StageHash(hasher.finalize().into())
    }

    /// Computes deterministic cache hash for `Cache L1` (Stage 3 linear camera RGB + mipmaps).
    ///
    /// Depends strictly on: `hash_l0` + `stage2_demosaic` + `stage3_sharpen`.
    #[must_use]
    pub fn hash_l1(&self, source_id: &str) -> StageHash {
        let l0 = self.hash_l0(source_id);
        let mut hasher = Sha256::new();
        hasher.update(b"RRAW_CACHE_L1_V1");
        hasher.update(l0.0);

        if let Ok(bytes) = serde_json::to_vec(&self.stage2_demosaic) {
            hasher.update(&bytes);
        }
        if let Ok(bytes) = serde_json::to_vec(&self.stage3_sharpen) {
            hasher.update(&bytes);
        }

        StageHash(hasher.finalize().into())
    }

    /// Computes deterministic cache hash for `Cache L2` (Stage 4 optics warp UV LUT).
    ///
    /// Depends strictly on: `stage4_optics`.
    #[must_use]
    pub fn hash_l2(&self) -> StageHash {
        let mut hasher = Sha256::new();
        hasher.update(b"RRAW_CACHE_L2_V1");

        if let Ok(bytes) = serde_json::to_vec(&self.stage4_optics) {
            hasher.update(&bytes);
        }

        StageHash(hasher.finalize().into())
    }

    /// Computes deterministic cache hash for the display output / viewport texture.
    ///
    /// Depends on: `hash_l1` + `hash_l2` + `stage5_grading` + `stage6_masks` + `stage7_display` + `display_headroom`.
    #[must_use]
    pub fn hash_display(&self, source_id: &str, display_headroom: f32) -> StageHash {
        let l1 = self.hash_l1(source_id);
        let l2 = self.hash_l2();

        let mut hasher = Sha256::new();
        hasher.update(b"RRAW_CACHE_DISPLAY_V1");
        hasher.update(l1.0);
        hasher.update(l2.0);

        if let Ok(bytes) = serde_json::to_vec(&self.stage5_grading) {
            hasher.update(&bytes);
        }
        if let Ok(bytes) = serde_json::to_vec(&self.stage6_masks) {
            hasher.update(&bytes);
        }
        if let Ok(bytes) = serde_json::to_vec(&self.stage7_display) {
            hasher.update(&bytes);
        }

        hasher.update(display_headroom.to_bits().to_le_bytes());

        StageHash(hasher.finalize().into())
    }

    /// Serializes the recipe into canonical formatted JSON.
    pub fn to_canonical_json(&self) -> Result<String, CoreError> {
        serde_json::to_string_pretty(self).map_err(|e| CoreError::SerializationError(e.to_string()))
    }

    /// Deserializes and validates a recipe from JSON.
    pub fn from_canonical_json(json: &str) -> Result<Self, CoreError> {
        let recipe: Self = serde_json::from_str(json)
            .map_err(|e| CoreError::DeserializationError(e.to_string()))?;

        if recipe.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(CoreError::UnsupportedSchemaVersion {
                expected: CURRENT_SCHEMA_VERSION,
                actual: recipe.schema_version,
            });
        }

        Ok(recipe)
    }
}

/// Snapshot of core colorimetric and tonal grading parameters for clipboard and batch transfer.
///
/// Strictly isolates creative tone curves, exposure, contrast, highlights, shadows,
/// whites, blacks, saturation, and vibrance from photo-dependent optics, crop, denoise, and local masks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorToneRecipeClipboard {
    pub exposure_ev: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub tone_curves: crate::curves::ToneCurvesRecipe,
}

impl ColorToneRecipeClipboard {
    /// Creates a clipboard snapshot from `Stage5GradingParams`.
    #[must_use]
    pub fn from_stage5(stage5: &Stage5GradingParams) -> Self {
        Self {
            exposure_ev: stage5.exposure_ev,
            contrast: stage5.contrast,
            highlights: stage5.highlights,
            shadows: stage5.shadows,
            whites: stage5.whites,
            blacks: stage5.blacks,
            saturation: stage5.saturation,
            vibrance: stage5.vibrance,
            tone_curves: stage5.tone_curves.clone(),
        }
    }

    /// Applies clipboard parameters onto target `Stage5GradingParams`, preserving
    /// other stage fields like laplacian local contrast.
    pub fn apply_to_stage5(&self, stage5: &mut Stage5GradingParams) {
        stage5.exposure_ev = self.exposure_ev;
        stage5.contrast = self.contrast;
        stage5.highlights = self.highlights;
        stage5.shadows = self.shadows;
        stage5.whites = self.whites;
        stage5.blacks = self.blacks;
        stage5.saturation = self.saturation;
        stage5.vibrance = self.vibrance;
        stage5.tone_curves = self.tone_curves.clone();
    }
}
