use serde::{Deserialize, Serialize};

use crate::WhiteBalanceMultipliers;

/// Denoising mode for raw CFA sensor data (Stage 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CfaDenoiseMode {
    /// GPU Generalized Anscombe Transform (GAT) À-Trous wavelets (real-time 120 Hz).
    InteractiveWavelet {
        /// Wavelet detail threshold multiplier.
        threshold: f32,
    },
    /// Asynchronous studio-grade Apple Neural Engine / CoreML denoiser (504x504 tiles).
    NeuralCoreMl,
    /// Denoising bypass.
    Disabled,
}

impl Default for CfaDenoiseMode {
    fn default() -> Self {
        Self::InteractiveWavelet { threshold: 1.0 }
    }
}

/// Stage 1 parameter set: Sensor pre-processing, black/white points, defect repair, CFA denoising.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage1SensorParams {
    /// Additive per-channel black level offset (R, Gr, Gb, B).
    pub black_level_offset: [f32; 4],
    /// Optional manual white point override.
    pub white_level_override: Option<f32>,
    /// Statistical standard deviation threshold for hot/dead pixel detection.
    pub hot_pixel_threshold: f32,
    /// Denoising mode.
    pub cfa_denoise_mode: CfaDenoiseMode,
}

impl Default for Stage1SensorParams {
    fn default() -> Self {
        Self {
            black_level_offset: [0.0; 4],
            white_level_override: None,
            hot_pixel_threshold: 4.0,
            cfa_denoise_mode: CfaDenoiseMode::default(),
        }
    }
}

/// Supported demosaicing algorithms (Stage 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemosaicAlgorithm {
    /// Residual Color Difference (high-frequency Bayer demosaicing).
    #[default]
    Rcd,
    /// Markesteijn 1-pass / 3-pass (Fujifilm 6x6 X-Trans demosaicing).
    Markesteijn,
    /// Passthrough for monochrome or diagnostic visualization.
    Passthrough,
}

/// Highlight reconstruction strategy (Stage 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightReconstructionMode {
    /// Reconstructs clipped highlights using chromatic ratio propagation.
    #[default]
    ColorRatio,
    /// Luminance blend from remaining unsaturated channels.
    Blend,
    /// Clips saturated channels strictly at physical saturation `sat_c`.
    Disabled,
}

/// Stage 2 parameter set: White balance multipliers, demosaicing, highlight reconstruction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage2DemosaicParams {
    /// Positive white balance multipliers (w_R, w_G, w_B).
    pub wb_multipliers: WhiteBalanceMultipliers,
    /// Demosaicing algorithm.
    pub demosaic_algorithm: DemosaicAlgorithm,
    /// Highlight reconstruction mode.
    pub highlight_reconstruction: HighlightReconstructionMode,
}

impl Default for Stage2DemosaicParams {
    fn default() -> Self {
        Self {
            wb_multipliers: WhiteBalanceMultipliers::UNITY,
            demosaic_algorithm: DemosaicAlgorithm::default(),
            highlight_reconstruction: HighlightReconstructionMode::default(),
        }
    }
}

/// Stage 3 parameter set: Regularized Richardson-Lucy capture sharpening.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage3SharpenParams {
    /// Number of deconvolution iterations (typically 5 to 10).
    pub iterations: u32,
    /// Deconvolution blend amount in `[0.0, 1.0]`.
    pub amount: f32,
    /// Optical Point Spread Function (PSF) standard deviation at sensor center (pixels).
    pub psf_radius_center: f32,
    /// Optical Point Spread Function (PSF) standard deviation at sensor corner (pixels).
    pub psf_radius_corner: f32,
    /// Local min/max overshoot deringing protection in `[0.0, 1.0]`.
    pub dering_amount: f32,
    /// Whether capture sharpening is active.
    pub enabled: bool,
}

impl Default for Stage3SharpenParams {
    fn default() -> Self {
        Self {
            iterations: 5,
            amount: 0.5,
            psf_radius_center: 0.8,
            psf_radius_corner: 1.2,
            dering_amount: 0.2,
            enabled: true,
        }
    }
}

/// Blending mode used for non-destructive spot removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotMode {
    /// Heal: reconstructs the target area by matching surrounding luminance and color to source texture.
    #[default]
    Heal,
    /// Clone: directly copies the source region onto the target location with feathered blending.
    Clone,
}

/// Non-destructive spot removal patch evaluated post-warp / pre-Stage-5.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpotPatch {
    /// Unique identifier for this patch.
    pub id: String,
    /// Target center in normalized `[0.0, 1.0]^2` post-warp frame coordinates.
    pub target_uv: [f32; 2],
    /// Source center in normalized `[0.0, 1.0]^2` post-warp frame coordinates.
    pub source_uv: [f32; 2],
    /// Patch radius in normalized width units (`[0.002, 0.25]`).
    pub radius: f32,
    /// Edge feathering fraction in `[0.0, 1.0]`.
    pub feather: f32,
    /// Blending mode for this patch.
    #[serde(default)]
    pub mode: SpotMode,
    /// Whether this patch is active.
    #[serde(default = "default_spot_enabled")]
    pub enabled: bool,
}

fn default_spot_enabled() -> bool {
    true
}

impl SpotPatch {
    /// Creates a new spot patch with default `Heal` mode and `0.4` feathering.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        target_uv: [f32; 2],
        source_uv: [f32; 2],
        radius: f32,
    ) -> Self {
        Self {
            id: id.into(),
            target_uv: [target_uv[0].clamp(0.0, 1.0), target_uv[1].clamp(0.0, 1.0)],
            source_uv: [source_uv[0].clamp(0.0, 1.0), source_uv[1].clamp(0.0, 1.0)],
            radius: radius.clamp(0.002, 0.25),
            feather: 0.4,
            mode: SpotMode::Heal,
            enabled: true,
        }
    }
}

/// Stage 4 parameter set: Optical geometry, chromatic aberration, and vignetting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage4OpticsParams {
    /// Radial distortion 3rd-order polynomial coefficient k1.
    pub distortion_k1: f32,
    /// Radial distortion 5th-order polynomial coefficient k2.
    pub distortion_k2: f32,
    /// Lateral chromatic aberration red scaling factor.
    pub lateral_ca_red: f32,
    /// Lateral chromatic aberration blue scaling factor.
    pub lateral_ca_blue: f32,
    /// Radial vignetting compensation amount in `[0.0, 1.0]`.
    pub vignette_amount: f32,
    /// Radial vignetting midpoint normalized radius.
    pub vignette_radius: f32,
    /// Selected lens profile identifier (e.g. Lensfun or Adobe LCP).
    pub lens_profile_name: Option<String>,
    /// Non-destructive spot removal / healing patches evaluated post-warp / pre-Stage-5.
    #[serde(default)]
    pub spots: Vec<SpotPatch>,
}

impl Default for Stage4OpticsParams {
    fn default() -> Self {
        Self {
            distortion_k1: 0.0,
            distortion_k2: 0.0,
            lateral_ca_red: 0.0,
            lateral_ca_blue: 0.0,
            vignette_amount: 0.0,
            vignette_radius: 1.0,
            lens_profile_name: None,
            spots: Vec::new(),
        }
    }
}

/// Smart Lighting mode for scene-aware dynamic range and local tone mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartLightingMode {
    #[default]
    Off,
    Slight,
    Medium,
    Strong,
    Custom,
}

/// Smart Lighting parameter set for adaptive dynamic range and local tone mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartLightingParams {
    pub mode: SmartLightingMode,
    #[serde(default = "default_intensity_1_0")]
    pub intensity: f32,
    #[serde(default)]
    pub custom_shadow_lift: f32,
    #[serde(default)]
    pub custom_highlight_compression: f32,
}

fn default_intensity_1_0() -> f32 {
    1.0
}

impl Default for SmartLightingParams {
    fn default() -> Self {
        Self {
            mode: SmartLightingMode::Off,
            intensity: 1.0,
            custom_shadow_lift: 0.0,
            custom_highlight_compression: 0.0,
        }
    }
}

impl SmartLightingParams {
    /// Returns `true` when Smart Lighting is enabled (`mode != Off` and `intensity > 0.0`).
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.mode, SmartLightingMode::Off) && self.intensity > 0.0
    }
}

/// Stage 5 parameter set: Scene colorimetry, exposure, and tone grading (ACEScg AP1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage5GradingParams {
    /// Scene exposure adjustment in Exposure Values (EV / stops).
    pub exposure_ev: f32,
    /// Global contrast adjustment.
    pub contrast: f32,
    /// Highlight recovery adjustment in `[-1.0, 1.0]`.
    pub highlights: f32,
    /// Shadow lift adjustment in `[-1.0, 1.0]`.
    pub shadows: f32,
    /// White clip adjustment.
    pub whites: f32,
    /// Black floor adjustment.
    pub blacks: f32,
    /// Color saturation.
    pub saturation: f32,
    /// Color vibrance (selective saturation).
    pub vibrance: f32,
    /// Laplacian pyramid multi-scale local contrast amount.
    pub laplacian_local_contrast: f32,
    /// Multi-channel parametric tone curves.
    #[serde(default)]
    pub tone_curves: crate::curves::ToneCurvesRecipe,
    /// Scene-aware Smart Lighting adaptive dynamic range and local tone mapping.
    #[serde(default)]
    pub smart_lighting: SmartLightingParams,
}

impl Default for Stage5GradingParams {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            laplacian_local_contrast: 0.0,
            tone_curves: crate::curves::ToneCurvesRecipe::default(),
            smart_lighting: SmartLightingParams::default(),
        }
    }
}

/// Tone mapping transform algorithm (Stage 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMapperKind {
    /// AgX robust color-preserving tone mapper with EDR shoulder extension.
    #[default]
    AgX,
    /// OpenDRT spectral-preserving display rendering transform.
    OpenDrt,
}

/// Target display color space for Stage 7 output rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputColorSpace {
    /// Apple Display P3 wide color gamut.
    #[default]
    DisplayP3,
    /// Standard sRGB / Rec.709 color gamut.
    Srgb,
    /// ITU-R BT.2020 wide color gamut.
    Rec2020,
}

/// Stage 7 parameter set: Display Rendering Transform (DRT) and output encoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage7DisplayParams {
    /// Display rendering transform algorithm.
    pub tone_mapper: ToneMapperKind,
    /// Creative look or curve name.
    pub look: String,
    /// Target output color space.
    pub output_color_space: OutputColorSpace,
    /// Spatial dithering flag to eliminate 8-bit / 10-bit display banding.
    pub dither_enabled: bool,
}

impl Default for Stage7DisplayParams {
    fn default() -> Self {
        Self {
            tone_mapper: ToneMapperKind::default(),
            look: "default".to_string(),
            output_color_space: OutputColorSpace::default(),
            dither_enabled: true,
        }
    }
}
