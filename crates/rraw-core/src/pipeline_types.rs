use std::fmt;

use crate::{BayerOrigin, CfaPattern, CoreError, NoiseProfile, Stage0Token};

/// Signed Stage 1 (`Cache L0`) CFA buffer preserving negative read-noise samples (`< 0.0`).
#[derive(Debug, Clone, PartialEq)]
pub struct SignedCfaBuffer {
    width: usize,
    height: usize,
    pattern: CfaPattern,
    samples: std::sync::Arc<[f32]>,
}

impl SignedCfaBuffer {
    /// Creates a signed CFA buffer without clamping values below `0.0`.
    pub fn new(
        width: usize,
        height: usize,
        pattern: CfaPattern,
        samples: Vec<f32>,
    ) -> Result<Self, CoreError> {
        let Some(expected) = width.checked_mul(height) else {
            return Err(CoreError::InvalidDimensions { width, height });
        };
        if expected == 0 {
            return Err(CoreError::InvalidDimensions { width, height });
        }
        if samples.len() != expected {
            return Err(CoreError::BufferLengthMismatch {
                expected,
                actual: samples.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pattern,
            samples: samples.into(),
        })
    }

    /// Creates a signed CFA buffer from a pre-allocated `Arc<[f32]>` without heap copy (zero-copy).
    pub fn from_arc(
        width: usize,
        height: usize,
        pattern: CfaPattern,
        samples: std::sync::Arc<[f32]>,
    ) -> Result<Self, CoreError> {
        let Some(expected) = width.checked_mul(height) else {
            return Err(CoreError::InvalidDimensions { width, height });
        };
        if expected == 0 {
            return Err(CoreError::InvalidDimensions { width, height });
        }
        if samples.len() != expected {
            return Err(CoreError::BufferLengthMismatch {
                expected,
                actual: samples.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pattern,
            samples,
        })
    }
}

impl Default for SignedCfaBuffer {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
            samples: std::sync::Arc::new([0.0]),
        }
    }
}

impl SignedCfaBuffer {
    /// Sensor buffer width in pixels.
    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    /// Sensor buffer height in pixels.
    #[must_use]
    pub const fn height(&self) -> usize {
        self.height
    }

    /// CFA mosaic layout of the sensor buffer.
    #[must_use]
    pub const fn pattern(&self) -> CfaPattern {
        self.pattern
    }

    /// Signed normalized CFA sample slice (`< 0.0` preserved).
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Reference to the underlying shared `Arc<[f32]>` for zero-copy buffer sharing across threads and pipelines.
    #[must_use]
    pub fn samples_arc(&self) -> &std::sync::Arc<[f32]> {
        &self.samples
    }

    /// Exact memory allocation size of this buffer in bytes.
    #[must_use]
    pub fn allocation_size_bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }
}

/// Pre-demosaic white-balance channel multipliers `(w_R, w_G, w_B)`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WhiteBalanceMultipliers {
    r: f32,
    g: f32,
    b: f32,
}

impl WhiteBalanceMultipliers {
    /// Neutral 1.0 white-balance multipliers.
    pub const UNITY: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
    };

    /// Validates strictly positive finite white-balance multipliers.
    pub fn new(r: f32, g: f32, b: f32) -> Result<Self, CoreError> {
        for (field, value) in [("wb_r", r), ("wb_g", g), ("wb_b", b)] {
            if !value.is_finite() || value <= 0.0 {
                return Err(CoreError::InvalidPhysicalValue { field, value });
            }
        }
        Ok(Self { r, g, b })
    }

    /// Red channel white-balance multiplier.
    #[must_use]
    pub const fn r(self) -> f32 {
        self.r
    }

    /// Green channel white-balance multiplier.
    #[must_use]
    pub const fn g(self) -> f32 {
        self.g
    }

    /// Blue channel white-balance multiplier.
    #[must_use]
    pub const fn b(self) -> f32 {
        self.b
    }
}

impl Default for WhiteBalanceMultipliers {
    fn default() -> Self {
        Self::UNITY
    }
}

/// Per-channel physical saturation ceiling `sat_c = 1.0 * w_c` passed to HLR.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelSaturation {
    r: f32,
    g: f32,
    b: f32,
}

impl ChannelSaturation {
    /// Computes validated `sat_c = 1.0 * w_c` without clamping to `1.0`.
    pub fn from_wb(wb: WhiteBalanceMultipliers) -> Result<Self, CoreError> {
        let validated = WhiteBalanceMultipliers::new(wb.r, wb.g, wb.b)?;
        Ok(Self {
            r: 1.0 * validated.r,
            g: 1.0 * validated.g,
            b: 1.0 * validated.b,
        })
    }

    /// Red channel physical saturation ceiling `sat_R = 1.0 * w_R`.
    #[must_use]
    pub const fn r(self) -> f32 {
        self.r
    }

    /// Green channel physical saturation ceiling `sat_G = 1.0 * w_G`.
    #[must_use]
    pub const fn g(self) -> f32 {
        self.g
    }

    /// Blue channel physical saturation ceiling `sat_B = 1.0 * w_B`.
    #[must_use]
    pub const fn b(self) -> f32 {
        self.b
    }

    /// Minimum channel saturation ceiling (`min_c sat_c`).
    #[must_use]
    pub fn min_channel(self) -> f32 {
        self.r.min(self.g).min(self.b)
    }

    /// Maximum channel saturation ceiling (`max_c sat_c`).
    #[must_use]
    pub fn max_channel(self) -> f32 {
        self.r.max(self.g).max(self.b)
    }
}

/// Fixed swapchain surface pixel format contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceFormat {
    Rgba16Float,
}

/// Display surface specification shared across GPU and macOS EDR layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceSpec;

impl SurfaceSpec {
    /// The `wgpu::SurfaceConfiguration` format MUST remain permanently fixed
    /// at `Rgba16Float` regardless of SDR/XDR display transitions.
    pub const EDR_SURFACE_FORMAT: SurfaceFormat = SurfaceFormat::Rgba16Float;
}

/// Live and hardware-maximum EDR display headroom values polled from `NSScreen`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadroomSample {
    active_headroom: f32,
    potential_headroom: f32,
}

impl HeadroomSample {
    /// Normalizes a headroom reading, ensuring `1.0 <= active_headroom <= potential_headroom`.
    #[must_use]
    pub fn new(active_headroom: f32, potential_headroom: f32) -> Self {
        let safe_active = if active_headroom.is_finite() && active_headroom >= 1.0 {
            active_headroom
        } else {
            1.0
        };
        let safe_potential = if potential_headroom.is_finite() && potential_headroom >= safe_active
        {
            potential_headroom
        } else {
            safe_active
        };
        Self {
            active_headroom: safe_active,
            potential_headroom: safe_potential,
        }
    }

    /// Live available headroom (`>= 1.0`, `1.0` on SDR monitors, up to `16.0` on XDR).
    #[must_use]
    pub const fn active_headroom(self) -> f32 {
        self.active_headroom
    }

    /// Panel hardware peak headroom (`>= active_headroom`).
    #[must_use]
    pub const fn potential_headroom(self) -> f32 {
        self.potential_headroom
    }
}

/// Safe abstraction over macOS display headroom queries (`NSScreen` / `CAMetalLayer`).
pub trait DisplayHeadroomProvider: Send + Sync {
    /// Returns the instantaneous SDR/EDR headroom available on the current display.
    fn current_headroom(&self) -> HeadroomSample;
}

/// CoreML / ANE tile geometry preserving both Bayer (2x2) and X-Trans (6x6) CFA phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileGeometry {
    pub tile_size: usize,
    pub overlap: usize,
}

impl TileGeometry {
    /// Default CoreML tile width and height (`504 = 252 * 2 = 84 * 6`).
    pub const TILE_SIZE: usize = 504;
    /// Default cosine overlap margin (`48 = 24 * 2 = 8 * 6`).
    pub const TILE_OVERLAP: usize = 48;
    /// Common phase alignment period dividing both Bayer (`2`) and X-Trans (`6`).
    pub const CFA_PHASE_ALIGNMENT: usize = 6;
    /// Canonical CoreML ANE tile configuration.
    pub const COREML: Self = Self {
        tile_size: Self::TILE_SIZE,
        overlap: Self::TILE_OVERLAP,
    };

    /// Validates a phase-aligned tile geometry where `tile_size > overlap` and both
    /// are positive multiples of [`Self::CFA_PHASE_ALIGNMENT`] (`6`).
    pub fn new(tile_size: usize, overlap: usize) -> Result<Self, AiError> {
        if tile_size == 0
            || overlap >= tile_size
            || !tile_size.is_multiple_of(Self::CFA_PHASE_ALIGNMENT)
            || !overlap.is_multiple_of(Self::CFA_PHASE_ALIGNMENT)
        {
            return Err(AiError::InvalidInput(format!(
                "invalid tile geometry: tile_size={tile_size}, overlap={overlap}"
            )));
        }
        Ok(Self { tile_size, overlap })
    }

    /// Effective tile step (`tile_size - overlap`), guaranteed divisible by `6` when valid.
    #[must_use]
    pub const fn stride(self) -> usize {
        self.tile_size.saturating_sub(self.overlap)
    }

    /// Returns `true` when tile size and overlap preserve the given CFA period.
    #[must_use]
    pub const fn preserves_phase(pattern: &CfaPattern) -> bool {
        Self::COREML.preserves_pattern(pattern)
    }

    /// Returns `true` when this geometry preserves `pattern` periodicity on every tile origin.
    #[must_use]
    pub const fn preserves_pattern(self, pattern: &CfaPattern) -> bool {
        let px = pattern.period_x();
        let py = pattern.period_y();
        self.tile_size > 0
            && self.overlap < self.tile_size
            && self.tile_size.is_multiple_of(px)
            && self.tile_size.is_multiple_of(py)
            && self.overlap.is_multiple_of(px)
            && self.overlap.is_multiple_of(py)
    }
}

impl Default for TileGeometry {
    fn default() -> Self {
        Self::COREML
    }
}

/// Error returned by neural tile denoisers (`rraw-ai`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    Cancelled(Stage0Token),
    InvalidDimensions { width: usize, height: usize },
    InvalidInput(String),
    Backend(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled(token) => {
                write!(
                    f,
                    "AI inference cancelled for photo {} epoch {}",
                    token.photo_id.0, token.epoch.0
                )
            }
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid tile denoiser dimensions: {width}x{height}")
            }
            Self::InvalidInput(msg) => write!(f, "invalid AI denoiser input: {msg}"),
            Self::Backend(msg) => write!(f, "AI denoiser backend failure: {msg}"),
        }
    }
}

impl std::error::Error for AiError {}

/// Borrowed Stage 1 input bundle passed to [`TileDenoiser::denoise_cfa`].
#[derive(Debug, Clone, Copy)]
pub struct TileDenoiseRequest<'a> {
    pub cfa_signed: &'a [f32],
    pub width: usize,
    pub height: usize,
    pub pattern: CfaPattern,
    pub noise: &'a NoiseProfile,
    pub token: Stage0Token,
}

impl SignedCfaBuffer {
    /// Builds a borrowed [`TileDenoiseRequest`] referencing this signed CFA buffer.
    #[must_use]
    pub fn as_denoise_request<'a>(
        &'a self,
        noise: &'a NoiseProfile,
        token: Stage0Token,
    ) -> TileDenoiseRequest<'a> {
        TileDenoiseRequest {
            cfa_signed: &self.samples,
            width: self.width,
            height: self.height,
            pattern: self.pattern,
            noise,
            token,
        }
    }
}

/// Safe contract for asynchronous tiled CFA denoising (`rraw-ai`).
pub trait TileDenoiser: Send + Sync {
    /// Denoises a signed normalized CFA buffer, checking `is_cancelled` per tile.
    fn denoise_cfa(
        &self,
        request: &TileDenoiseRequest<'_>,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<f32>, AiError>;
}
