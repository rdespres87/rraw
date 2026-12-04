#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

pub const fn default_color_denoise() -> f32 {
    25.0
}

pub const fn default_ane_strength() -> f32 {
    50.0
}

pub const fn default_classical_denoise_enabled() -> bool {
    true
}

/// Demosaicing algorithm selection for Stage 2 RAW reconstruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemosaicAlgorithm {
    /// Fast Hamilton-Adams / directional gradient demosaicing (120 Hz default).
    #[default]
    FastHamiltonAdams,
    /// Ratio Corrected Demosaicing (high-precision Bayer).
    Rcd,
    /// Markesteijn 3-Pass (high-precision Fujifilm X-Trans).
    Markesteijn3Pass,
}

impl DemosaicAlgorithm {
    /// Maps this UI/recipe selection to the core `rraw_core::DemosaicMethod`.
    #[must_use]
    pub const fn to_core_method(self) -> rraw_core::DemosaicMethod {
        match self {
            Self::FastHamiltonAdams => rraw_core::DemosaicMethod::EdgeAwareAdaptive,
            Self::Rcd => rraw_core::DemosaicMethod::Rcd,
            Self::Markesteijn3Pass => rraw_core::DemosaicMethod::Markesteijn3Pass,
        }
    }

    /// Returns `true` when a high-precision demosaicing algorithm is active.
    #[must_use]
    pub const fn is_high_precision(self) -> bool {
        !matches!(self, Self::FastHamiltonAdams)
    }

    /// Toggles between fast Hamilton-Adams and the sensor-appropriate high-precision mode.
    pub fn toggle_high_precision(&mut self, is_xtrans: bool) {
        if self.is_high_precision() {
            *self = Self::FastHamiltonAdams;
        } else {
            *self = if is_xtrans {
                Self::Markesteijn3Pass
            } else {
                Self::Rcd
            };
        }
    }
}

/// Noise reduction and capture sharpening parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DenoiseSharpenParams {
    pub wavelet_denoise_sigma: f32,
    #[serde(default = "default_color_denoise")]
    pub color_denoise: f32,
    #[serde(default)]
    pub luma_denoise: f32,
    pub capture_sharpening_amount: f32,
    #[serde(default)]
    pub ane_neural_denoise: bool,
    #[serde(default = "default_ane_strength")]
    pub ane_denoise_strength: f32,
    #[serde(default)]
    pub ane_neural_sharpen: bool,
    #[serde(default = "default_ane_strength")]
    pub ane_sharpen_strength: f32,
    #[serde(default = "default_classical_denoise_enabled")]
    pub classical_denoise_enabled: bool,
    #[serde(default)]
    pub demosaic_algorithm: DemosaicAlgorithm,
}

impl Default for DenoiseSharpenParams {
    fn default() -> Self {
        Self {
            wavelet_denoise_sigma: 1.0,
            color_denoise: 25.0,
            luma_denoise: 0.0,
            capture_sharpening_amount: 0.5,
            ane_neural_denoise: false,
            ane_denoise_strength: 50.0,
            ane_neural_sharpen: false,
            ane_sharpen_strength: 50.0,
            classical_denoise_enabled: true,
            demosaic_algorithm: DemosaicAlgorithm::FastHamiltonAdams,
        }
    }
}

impl DenoiseSharpenParams {
    /// Untouched raw baseline (zero denoise and sharpening).
    #[must_use]
    pub const fn untouched_raw() -> Self {
        Self {
            wavelet_denoise_sigma: 0.0,
            color_denoise: 0.0,
            luma_denoise: 0.0,
            capture_sharpening_amount: 0.0,
            ane_neural_denoise: false,
            ane_denoise_strength: 0.0,
            ane_neural_sharpen: false,
            ane_sharpen_strength: 0.0,
            classical_denoise_enabled: false,
            demosaic_algorithm: DemosaicAlgorithm::FastHamiltonAdams,
        }
    }

    /// Returns true if custom denoise or sharpening is configured.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.classical_denoise_enabled
            || (self.wavelet_denoise_sigma - 1.0).abs() > 1e-4
            || (self.color_denoise - 25.0).abs() > 1e-4
            || self.luma_denoise.abs() > 1e-4
            || (self.capture_sharpening_amount - 0.5).abs() > 1e-4
            || self.ane_neural_denoise
            || self.ane_neural_sharpen
            || self.demosaic_algorithm != DemosaicAlgorithm::default()
    }
}
