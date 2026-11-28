//! Versioned `.rraw.json` recipe DAG, canonical serialization, and stage-scoped cache hashing.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{CoreError, WhiteBalanceMultipliers};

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

/// Range specification for ACEScg parametric color qualifiers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParametricRange {
    pub min_val: f32,
    pub max_val: f32,
    pub feather: f32,
}

/// Strategy for combining a nested parametric qualifier weight with a mask layer's base weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParametricCombineMode {
    /// Multiply the base weight by the qualifier weight (intersection).
    #[default]
    And,
    /// Multiply the base weight by the complement of the qualifier weight (set difference).
    Subtract,
}

/// Optional nested L/C/h parametric qualifier attached to a local or semantic mask layer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParametricQualifier {
    /// Master switch; when `false` the qualifier is inert.
    #[serde(default)]
    pub enabled: bool,
    /// Optional luminance range (Y in ACEScg).
    #[serde(default)]
    pub luminance: Option<ParametricRange>,
    /// Optional relative-chroma range in `[0.0, 1.0]`.
    #[serde(default)]
    pub chroma: Option<ParametricRange>,
    /// Optional hue range in degrees `[0.0, 360.0)`.
    #[serde(default)]
    pub hue_deg: Option<ParametricRange>,
    /// How the qualifier weight is combined with the base weight.
    #[serde(default)]
    pub combine_mode: ParametricCombineMode,
}

impl ParametricQualifier {
    /// Returns `true` when the qualifier is enabled and at least one range is set.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.luminance.is_some() || self.chroma.is_some() || self.hue_deg.is_some())
    }

    /// Evaluates the qualifier for a single ACEScg linear-light pixel.
    ///
    /// Returns a weight in `[0.0, 1.0]` where `1.0` means fully inside all
    /// active ranges and `0.0` means fully outside.
    #[must_use]
    pub fn evaluate_acescg(&self, r: f32, g: f32, b: f32) -> f32 {
        if !self.is_active() {
            return 1.0;
        }

        let mut p = 1.0_f32;

        // Luminance (ACEScg AP1)
        let y_aces = 0.2722287 * r + 0.6740818 * g + 0.0536895 * b;
        if let Some(l) = &self.luminance {
            let f = l.feather.max(1e-6);
            let w_low = ((y_aces - (l.min_val - f)) / f).clamp(0.0, 1.0);
            let w_high = (((l.max_val + f) - y_aces) / f).clamp(0.0, 1.0);
            p *= w_low * w_high;
        }

        // Chroma & Hue
        let rc = r.max(0.0);
        let gc = g.max(0.0);
        let bc = b.max(0.0);
        let max_c = rc.max(gc).max(bc);
        let min_c = rc.min(gc).min(bc);
        let delta = max_c - min_c;

        if let Some(c) = &self.chroma {
            let chroma = if max_c > 1e-6 {
                (delta / max_c).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let f = c.feather.max(1e-6);
            let w_low = ((chroma - (c.min_val - f)) / f).clamp(0.0, 1.0);
            let w_high = (((c.max_val + f) - chroma) / f).clamp(0.0, 1.0);
            p *= w_low * w_high;
        }

        if let Some(h_range) = &self.hue_deg {
            if delta <= 1e-6 {
                p = 0.0;
            } else if (h_range.max_val - h_range.min_val).abs() < 360.0 - 1e-3 {
                let raw = if (max_c - rc).abs() < 1e-7 {
                    (gc - bc) / delta
                } else if (max_c - gc).abs() < 1e-7 {
                    (bc - rc) / delta + 2.0
                } else {
                    (rc - gc) / delta + 4.0
                };
                let h_deg = (raw * 60.0).rem_euclid(360.0);

                let min_h = h_range.min_val.rem_euclid(360.0);
                let max_h = h_range.max_val.rem_euclid(360.0);
                let span = if max_h >= min_h {
                    max_h - min_h
                } else {
                    360.0 - min_h + max_h
                };
                let half_span = span * 0.5;
                let center = (min_h + half_span).rem_euclid(360.0);

                let mut diff = (h_deg - center).abs();
                if diff > 180.0 {
                    diff = 360.0 - diff;
                }

                let dist_outside = (diff - half_span).max(0.0);
                let w_h = 1.0 - (dist_outside / h_range.feather.max(1e-4)).clamp(0.0, 1.0);
                p *= w_h;
            }
        }

        p.clamp(0.0, 1.0)
    }

    /// Combines the qualifier weight with a base weight according to `combine_mode`.
    #[must_use]
    pub fn combine_weight(&self, base_weight: f32, r: f32, g: f32, b: f32) -> f32 {
        if !self.is_active() {
            return base_weight;
        }
        let pq = self.evaluate_acescg(r, g, b);
        match self.combine_mode {
            ParametricCombineMode::And => (base_weight * pq).clamp(0.0, 1.0),
            ParametricCombineMode::Subtract => (base_weight * (1.0 - pq)).clamp(0.0, 1.0),
        }
    }

    /// Computes ACEScg AP1 `(luminance, chroma, hue_deg)` from linear RGB.
    ///
    /// Non-finite inputs are sanitized to `0.0`. Returns `None` for `hue_deg`
    /// when the input is achromatic (`delta <= 1e-6`).
    #[must_use]
    pub fn sample_acescg_lch(r: f32, g: f32, b: f32) -> (f32, f32, Option<f32>) {
        let r = if r.is_finite() { r } else { 0.0 };
        let g = if g.is_finite() { g } else { 0.0 };
        let b = if b.is_finite() { b } else { 0.0 };
        let l = (0.2722287 * r + 0.6740818 * g + 0.0536895 * b).max(0.0);
        let rc = r.max(0.0);
        let gc = g.max(0.0);
        let bc = b.max(0.0);
        let max_c = rc.max(gc).max(bc);
        let min_c = rc.min(gc).min(bc);
        let delta = max_c - min_c;

        let chroma = if max_c > 1e-6 {
            (delta / max_c).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let hue = if delta > 1e-6 {
            let h = if (max_c - rc).abs() < 1e-7 {
                60.0 * ((gc - bc) / delta)
            } else if (max_c - gc).abs() < 1e-7 {
                60.0 * ((bc - rc) / delta) + 120.0
            } else {
                60.0 * ((rc - gc) / delta) + 240.0
            };
            Some(h.rem_euclid(360.0))
        } else {
            None
        };

        (l, chroma, hue)
    }

    /// Populates qualifier ranges from an ACEScg linear-RGB sample with default feather widths.
    pub fn populate_from_acescg(&mut self, r: f32, g: f32, b: f32) {
        let (l, c, h) = Self::sample_acescg_lch(r, g, b);

        self.enabled = true;
        self.luminance = Some(ParametricRange {
            min_val: (l - 0.15).max(0.0),
            max_val: (l + 0.15).min(2.0),
            feather: 0.10,
        });
        self.chroma = Some(ParametricRange {
            min_val: (c - 0.20).max(0.0),
            max_val: (c + 0.20).min(1.0),
            feather: 0.10,
        });
        self.hue_deg = h.map(|deg| ParametricRange {
            min_val: (deg - 20.0).rem_euclid(360.0),
            max_val: (deg + 20.0).rem_euclid(360.0),
            feather: 15.0,
        });
    }
}

/// Semantic category for AI-driven segmentation masks (CoreML / Neural Engine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticMaskCategory {
    /// Primary salient foreground subject (person, animal, vehicle, object).
    #[default]
    Subject,
    /// Sky and atmospheric region.
    Sky,
    /// Non-subject background environment ($1.0 - \alpha_{\text{subject}}$).
    Background,
    /// Portrait skin and facial region for selective skin-tone grading.
    Portrait,
}

impl SemanticMaskCategory {
    /// Ordered list of all 4 supported AI semantic segmentation categories.
    pub const ALL: [Self; 4] = [Self::Subject, Self::Sky, Self::Background, Self::Portrait];

    /// Packed 4-channel RGBA buffer channel index (`0 = R/Subject`, `1 = G/Sky`, `2 = B/Background`, `3 = A/Portrait`).
    #[must_use]
    pub const fn channel_index(self) -> usize {
        match self {
            Self::Subject => 0,
            Self::Sky => 1,
            Self::Background => 2,
            Self::Portrait => 3,
        }
    }

    /// Canonical short identifier string.
    #[must_use]
    pub const fn id_str(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Sky => "sky",
            Self::Background => "background",
            Self::Portrait => "portrait",
        }
    }

    /// Parses a semantic category from its identifier string.
    #[must_use]
    pub fn from_id_str(s: &str) -> Option<Self> {
        match s {
            "subject" | "Subject" => Some(Self::Subject),
            "sky" | "Sky" => Some(Self::Sky),
            "background" | "Background" => Some(Self::Background),
            "portrait" | "Portrait" => Some(Self::Portrait),
            _ => None,
        }
    }
}

const fn default_half_f32() -> f32 {
    0.5
}

/// Geometric mask specification defined in `[0.0, 1.0]²` post-warp coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MaskKind {
    /// Linear directional gradient in normalized `[0, 1]²` coordinates.
    LinearGradient {
        /// Starting point `[x, y]` in `[0, 1]²`.
        start: [f32; 2],
        /// Ending point `[x, y]` in `[0, 1]²`.
        end: [f32; 2],
    },
    /// Radial elliptical gradient in normalized `[0, 1]²` coordinates.
    RadialGradient {
        /// Center position `[x, y]` in `[0, 1]²`.
        center: [f32; 2],
        /// Semi-axes radii `[rx, ry]`.
        radius: [f32; 2],
        /// Rotation angle in degrees.
        rotation_deg: f32,
    },
    /// ACEScg parametric color qualifier (Luminance, Chroma, Hue).
    ParametricColor {
        /// Luminance range in ACEScg space ($Y \in [0, \infty)$).
        luminance: Option<ParametricRange>,
        /// Chroma range in ACEScg space ($C \in [0, \infty)$).
        chroma: Option<ParametricRange>,
        /// Hue angle range in degrees ($H \in [0, 360)$).
        hue_deg: Option<ParametricRange>,
    },
    /// CoreML AI semantic segmentation mask (Subject, Sky, Background, Portrait).
    SemanticAi {
        /// Semantic class to isolate.
        category: SemanticMaskCategory,
        /// Whether to invert the semantic probability map ($1.0 - p$).
        #[serde(default)]
        invert: bool,
        /// Edge feathering / soft threshold transition width in `[0.0, 1.0]`.
        #[serde(default = "default_half_f32")]
        feather: f32,
    },
}

/// Local adjustment mask record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometricMask {
    /// Unique identifier for this mask.
    pub id: String,
    /// Geometric shape in `[0, 1]²` post-warp frame.
    pub kind: MaskKind,
    /// Exposure adjustment applied inside this mask in EV.
    pub exposure_offset_ev: f32,
    /// Local color temperature shift applied inside this mask (`[-100.0, 100.0]`).
    #[serde(default)]
    pub temperature_shift: f32,
    /// Whether to invert the geometric mask weight (`1.0 - w`).
    #[serde(default)]
    pub invert: bool,
    /// Smoothstep feather in `[0.05, 1.0]`. When `0.0` (legacy default), uses linear falloff.
    #[serde(default)]
    pub feather: f32,
    /// Mask opacity in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Whether this mask is currently active.
    pub enabled: bool,
    /// Optional nested L/C/h parametric qualifier gating this mask's weight.
    #[serde(default)]
    pub parametric: ParametricQualifier,
}

/// Stage 6 parameter set: Post-warp geometric and ACEScg parametric masks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stage6MasksParams {
    /// Ordered list of local adjustment masks.
    pub masks: Vec<GeometricMask>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_recipe_round_trips_canonical_json() -> Result<(), CoreError> {
        let recipe = Recipe::default();
        let json = recipe.to_canonical_json()?;
        let parsed = Recipe::from_canonical_json(&json)?;
        assert_eq!(recipe.to_canonical_json()?, parsed.to_canonical_json()?);
        Ok(())
    }

    #[test]
    fn from_canonical_json_rejects_bad_version_and_syntax() {
        let bad_ver = format!(r#"{{"schema_version":{}}}"#, CURRENT_SCHEMA_VERSION + 1);
        let mut full_bad = Recipe::default()
            .to_canonical_json()
            .unwrap_or_default()
            .replace(
                &format!(r#""schema_version": {}"#, CURRENT_SCHEMA_VERSION),
                &format!(r#""schema_version": {}"#, CURRENT_SCHEMA_VERSION + 1),
            );
        if full_bad.is_empty() {
            full_bad = bad_ver;
        }
        assert!(matches!(
            Recipe::from_canonical_json(&full_bad),
            Err(CoreError::UnsupportedSchemaVersion { .. })
        ));
        assert!(matches!(
            Recipe::from_canonical_json("not valid json {{{"),
            Err(CoreError::DeserializationError(_))
        ));
    }

    #[test]
    fn stage_hashes_are_deterministic_and_hex_round_trips() -> Result<(), CoreError> {
        let a = Recipe::default();
        let b = Recipe::default();
        assert_eq!(a.hash_l0("src"), b.hash_l0("src"));
        assert_eq!(a.hash_l1("src"), b.hash_l1("src"));
        assert_eq!(a.hash_l2(), b.hash_l2());
        assert_eq!(a.hash_display("src", 1.0), b.hash_display("src", 1.0));
        assert_ne!(a.hash_l0("src_a"), a.hash_l0("src_b"));

        let hex = a.hash_l0("src").to_hex();
        assert_eq!(StageHash::from_hex(&hex)?, a.hash_l0("src"));
        assert!(StageHash::from_hex("bad").is_err());
        Ok(())
    }

    #[test]
    fn clipboard_transfers_only_color_tone_fields() {
        let src = Stage5GradingParams {
            exposure_ev: 1.5,
            contrast: -0.3,
            highlights: 0.7,
            shadows: -0.2,
            whites: 0.1,
            blacks: -0.1,
            saturation: 1.2,
            vibrance: 0.8,
            ..Default::default()
        };

        let clip = ColorToneRecipeClipboard::from_stage5(&src);
        let mut dst = Stage5GradingParams::default();
        clip.apply_to_stage5(&mut dst);

        assert_eq!(dst.exposure_ev, 1.5);
        assert_eq!(dst.contrast, -0.3);
        assert_eq!(dst.highlights, 0.7);
        assert_eq!(dst.shadows, -0.2);
        assert_eq!(dst.whites, 0.1);
        assert_eq!(dst.blacks, -0.1);
        assert_eq!(dst.saturation, 1.2);
        assert_eq!(dst.vibrance, 0.8);
    }

    #[test]
    fn chromatic_acescg_sample_populates_and_scores_one() {
        let (r, g, b) = (0.5f32, 0.2f32, 0.1f32);
        let mut q = ParametricQualifier::default();
        q.populate_from_acescg(r, g, b);

        assert!(q.enabled);
        assert!(q.hue_deg.is_some());
        let score = q.evaluate_acescg(r, g, b);
        assert!((score - 1.0).abs() < 1e-4, "expected ~1.0, got {score}");
    }

    #[test]
    fn achromatic_gray_sample_has_no_hue_and_scores_one() {
        let (r, g, b) = (0.5f32, 0.5f32, 0.5f32);
        let mut q = ParametricQualifier::default();
        q.populate_from_acescg(r, g, b);

        assert!(q.enabled);
        assert!(q.hue_deg.is_none(), "hue_deg should be None for gray");
        let score = q.evaluate_acescg(r, g, b);
        assert!((score - 1.0).abs() < 1e-4, "expected ~1.0, got {score}");
    }

    #[test]
    fn non_finite_acescg_sample_sanitizes_without_nan() {
        let mut q = ParametricQualifier::default();
        q.populate_from_acescg(f32::NAN, f32::INFINITY, -0.2);

        assert!(q.enabled);
        assert!(q
            .luminance
            .is_some_and(|l| l.min_val.is_finite() && l.max_val.is_finite()));
        assert!(q
            .chroma
            .is_some_and(|c| c.min_val.is_finite() && c.max_val.is_finite()));
    }
}
