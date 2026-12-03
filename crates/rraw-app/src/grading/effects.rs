#![forbid(unsafe_code)]

//! Creative effects parameters (creative vignetting, styling).

use serde::{Deserialize, Serialize};

pub const fn default_midpoint() -> f32 {
    50.0
}

pub const fn default_feather() -> f32 {
    50.0
}

const fn default_true_bool() -> bool {
    true
}

/// Creative effects (creative vignetting, film grain, halation, bloom).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectsGradingParams {
    #[serde(default = "default_true_bool")]
    pub vignette_enabled: bool,
    #[serde(default)]
    pub creative_vignette_amount: f32,
    #[serde(default = "default_midpoint")]
    pub creative_vignette_midpoint: f32,
    #[serde(default = "default_feather")]
    pub creative_vignette_feather: f32,
    #[serde(default)]
    pub creative_vignette_roundness: f32,
    #[serde(default)]
    pub grain_halation: rraw_core::GrainHalationParams,
}

impl Default for EffectsGradingParams {
    fn default() -> Self {
        Self {
            vignette_enabled: true,
            creative_vignette_amount: 0.0,
            creative_vignette_midpoint: 50.0,
            creative_vignette_feather: 50.0,
            creative_vignette_roundness: 0.0,
            grain_halation: rraw_core::GrainHalationParams::neutral(),
        }
    }
}

impl EffectsGradingParams {
    /// Untouched raw baseline (all creative effects at zero / neutral).
    #[must_use]
    pub const fn untouched_raw() -> Self {
        Self {
            vignette_enabled: true,
            creative_vignette_amount: 0.0,
            creative_vignette_midpoint: 50.0,
            creative_vignette_feather: 50.0,
            creative_vignette_roundness: 0.0,
            grain_halation: rraw_core::GrainHalationParams::neutral(),
        }
    }

    /// Returns `true` if any enabled creative effect parameter is modified from its neutral state.
    #[must_use]
    pub fn is_active(&self) -> bool {
        (self.vignette_enabled && self.creative_vignette_amount.abs() > 0.01)
            || !self.grain_halation.is_neutral()
    }
}
