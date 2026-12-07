#![forbid(unsafe_code)]

//! Core domain types, mathematical invariants, and cross-crate traits for Rraw.

use thiserror::Error;

pub mod build_info;
pub mod color_balance;
pub mod curves;
pub mod demosaic;
pub mod denoise;
pub mod hsl_color;
pub mod local_detail;
pub mod profiling;
pub mod recipe;
pub mod tone_equalizer;

pub use build_info::*;
pub use color_balance::*;
pub use curves::*;
pub use demosaic::*;
pub use denoise::*;
pub use hsl_color::*;
pub use local_detail::*;
pub use profiling::*;
pub use recipe::*;
pub use tone_equalizer::*;

pub mod pipeline_types;
#[cfg(test)]
mod tests;

pub use pipeline_types::*;

/// Typed error returned by `rraw-core` invariant constructors and validators.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CoreError {
    /// Image or buffer dimensions were zero or overflowed element count.
    #[error("invalid buffer dimensions: {width}x{height}")]
    InvalidDimensions { width: usize, height: usize },
    /// Sample slice length did not match `width * height`.
    #[error("buffer length mismatch: expected {expected} samples, got {actual}")]
    BufferLengthMismatch { expected: usize, actual: usize },
    /// A physical parameter violated finiteness or positivity constraints.
    #[error("invalid physical value for `{field}`: {value}")]
    InvalidPhysicalValue { field: &'static str, value: f32 },
    /// Recipe serialization failed.
    #[error("recipe serialization error: {0}")]
    SerializationError(String),
    /// Recipe deserialization failed.
    #[error("recipe deserialization error: {0}")]
    DeserializationError(String),
    /// Recipe schema version is not supported.
    #[error("unsupported recipe schema version: expected {expected}, got {actual}")]
    UnsupportedSchemaVersion { expected: u32, actual: u32 },
    /// Invalid hex string for stage hash.
    #[error("invalid stage hash hex string: {0}")]
    InvalidStageHashHex(String),
}

/// Color filter channel at a sensor photosite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CfaColor {
    Red,
    Green,
    Blue,
}

impl CfaColor {
    /// Canonical channel index (`Red = 0`, `Green = 1`, `Blue = 2`).
    #[must_use]
    pub const fn channel_index(self) -> usize {
        match self {
            Self::Red => 0,
            Self::Green => 1,
            Self::Blue => 2,
        }
    }
}

/// Canonical 2x2 Bayer mosaic origin arrangements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BayerOrigin {
    Rggb,
    Bggr,
    Grbg,
    Gbrg,
}

/// Color Filter Array (CFA) layout supported across sensor pipelines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CfaPattern {
    Bayer(BayerOrigin),
    XTrans([[CfaColor; 6]; 6]),
}

impl CfaPattern {
    /// Standard Fujifilm 6x6 X-Trans CFA matrix.
    #[must_use]
    pub const fn fujifilm_xtrans() -> Self {
        use CfaColor::{Blue as B, Green as G, Red as R};
        Self::XTrans([
            [G, B, G, G, R, G],
            [R, G, R, B, G, B],
            [G, B, G, G, R, G],
            [G, R, G, G, B, G],
            [B, G, B, R, G, R],
            [G, R, G, G, B, G],
        ])
    }

    /// Horizontal repeating period of the CFA pattern.
    #[must_use]
    pub const fn period_x(&self) -> usize {
        match self {
            Self::Bayer(_) => 2,
            Self::XTrans(_) => 6,
        }
    }

    /// Vertical repeating period of the CFA pattern.
    #[must_use]
    pub const fn period_y(&self) -> usize {
        match self {
            Self::Bayer(_) => 2,
            Self::XTrans(_) => 6,
        }
    }

    /// Returns the CFA color at sensor coordinates `(x, y)`.
    #[must_use]
    pub const fn color_at(&self, x: usize, y: usize) -> CfaColor {
        match self {
            Self::Bayer(origin) => {
                let cx = x & 1;
                let cy = y & 1;
                match (origin, cy, cx) {
                    (BayerOrigin::Rggb, 0, 0) => CfaColor::Red,
                    (BayerOrigin::Rggb, 0, 1) | (BayerOrigin::Rggb, 1, 0) => CfaColor::Green,
                    (BayerOrigin::Rggb, 1, 1) => CfaColor::Blue,
                    (BayerOrigin::Bggr, 0, 0) => CfaColor::Blue,
                    (BayerOrigin::Bggr, 0, 1) | (BayerOrigin::Bggr, 1, 0) => CfaColor::Green,
                    (BayerOrigin::Bggr, 1, 1) => CfaColor::Red,
                    (BayerOrigin::Grbg, 0, 0) | (BayerOrigin::Grbg, 1, 1) => CfaColor::Green,
                    (BayerOrigin::Grbg, 0, 1) => CfaColor::Red,
                    (BayerOrigin::Grbg, 1, 0) => CfaColor::Blue,
                    (BayerOrigin::Gbrg, 0, 0) | (BayerOrigin::Gbrg, 1, 1) => CfaColor::Green,
                    (BayerOrigin::Gbrg, 0, 1) => CfaColor::Blue,
                    (BayerOrigin::Gbrg, 1, 0) => CfaColor::Red,
                    (_, _, _) => CfaColor::Green,
                }
            }
            Self::XTrans(matrix) => matrix[y % 6][x % 6],
        }
    }
}

/// Origin of a sensor `NoiseProfile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoiseProfileSource {
    /// Extracted from DNG `NoiseProfile` tag (`0xc761`).
    DngTag0xc761,
    /// Loaded from calibrated camera/ISO model tables.
    CameraTable,
    /// Estimated automatically via high-frequency wavelet MAD fallback.
    WaveletMadFallback,
}

/// Calibrated Poisson-Gaussian sensor noise parameters per RGB channel.
///
/// Models `Var(x_norm) = alpha_c * max(x_norm, 0.0) + sigma_read_c^2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseProfile {
    shot_gain_alpha: [f32; 3],
    read_variance_sigma2: [f32; 3],
    source: NoiseProfileSource,
}

impl NoiseProfile {
    /// Constructs a validated `NoiseProfile`, rejecting negative or non-finite values.
    pub fn new(
        shot_gain_alpha: [f32; 3],
        read_variance_sigma2: [f32; 3],
        source: NoiseProfileSource,
    ) -> Result<Self, CoreError> {
        for value in shot_gain_alpha {
            if !value.is_finite() || value < 0.0 {
                return Err(CoreError::InvalidPhysicalValue {
                    field: "shot_gain_alpha",
                    value,
                });
            }
        }
        for value in read_variance_sigma2 {
            if !value.is_finite() || value < 0.0 {
                return Err(CoreError::InvalidPhysicalValue {
                    field: "read_variance_sigma2",
                    value,
                });
            }
        }
        Ok(Self {
            shot_gain_alpha,
            read_variance_sigma2,
            source,
        })
    }

    /// Per-channel photon shot-noise gain (`alpha_R`, `alpha_G`, `alpha_B`).
    #[must_use]
    pub const fn shot_gain_alpha(&self) -> [f32; 3] {
        self.shot_gain_alpha
    }

    /// Per-channel electronic read-noise variance (`sigma_R^2`, `sigma_G^2`, `sigma_B^2`).
    #[must_use]
    pub const fn read_variance_sigma2(&self) -> [f32; 3] {
        self.read_variance_sigma2
    }

    /// Calibration provenance.
    #[must_use]
    pub const fn source(&self) -> NoiseProfileSource {
        self.source
    }

    /// Evaluates signal-dependent variance at a normalized intensity `x_norm`.
    #[must_use]
    pub fn variance_at(&self, color: CfaColor, normalized_signal: f32) -> f32 {
        let idx = color.channel_index();
        let positive_signal = if normalized_signal.is_finite() {
            normalized_signal.max(0.0)
        } else {
            0.0
        };
        self.shot_gain_alpha[idx] * positive_signal + self.read_variance_sigma2[idx]
    }
}

impl Default for NoiseProfile {
    fn default() -> Self {
        Self {
            shot_gain_alpha: [0.0; 3],
            read_variance_sigma2: [0.0; 3],
            source: NoiseProfileSource::CameraTable,
        }
    }
}

/// Stable identifier for an active photo instance across cache and AI workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PhotoId(pub u64);

/// Monotonic epoch counter incremented on every Stage 0 / Stage 1 mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Stage0Epoch(pub u64);

impl Stage0Epoch {
    /// Returns the next monotonic epoch token.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Composite concurrency token ensuring AI workers never commit stale tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stage0Token {
    pub photo_id: PhotoId,
    pub epoch: Stage0Epoch,
}

/// Active denoising tier backing `Cache L0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QualityTier {
    /// 120 Hz GPU À-Trous wavelet denoiser under Generalized Anscombe Transform.
    InteractiveWavelet,
    /// Asynchronous CoreML / Apple Neural Engine 504x504 tiled neural denoiser.
    NeuralCoreMl,
}

/// Culling pick status stored in DAM index and sidecars.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum PickStatus {
    #[default]
    Unflagged,
    Pick,
    Reject,
}

/// Color label tag compatible with XMP `xmp:Label`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum ColorLabel {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

/// DNG Opcode 1 (`WarpRectilinear`) geometric distortion and chromatic aberration coefficients.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DngWarpRectilinearData {
    pub planes: u32,
    pub coefficients: Vec<f64>,
}

/// Canonical immutable photo metadata extracted during RAW decode.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoMetadata {
    pub camera_make: String,
    pub camera_model: String,
    pub lens_model: Option<String>,
    pub focal_length_mm: Option<f32>,
    pub aperture_f_number: Option<f32>,
    pub iso: Option<u32>,
    pub width: usize,
    pub height: usize,
    pub black_levels: [f32; 4],
    pub white_levels: [f32; 4],
    pub cfa_pattern: CfaPattern,
    pub noise_profile: NoiseProfile,
    /// Raised when Stage 1 applies a DNG `OpcodeList2` `GainMap`, preventing
    /// redundant radial vignetting correction in Stage 4.
    pub vignette_handled_by_gainmap: bool,
    /// Decoded DNG Opcode 1 (`WarpRectilinear`) parameters for Tier 1 native lens correction.
    pub dng_warp_rectilinear: Option<DngWarpRectilinearData>,
    pub rating: u8,
    pub pick: PickStatus,
    pub label: ColorLabel,
    pub keywords: Vec<String>,
}
