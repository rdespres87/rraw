#![forbid(unsafe_code)]

use rraw_color::DisplayTransform;
use serde::{Deserialize, Serialize};

/// White balance and display color transform parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorGradingParams {
    pub kelvin: f32,
    pub tint: f32,
    pub display_transform: DisplayTransform,
    pub is_monochrome: bool,
    pub color_balance: rraw_core::ColorBalanceParams,
    pub hsl_color: rraw_core::HslColorGradingParams,
    pub dcp_profile_enabled: bool,
    pub dcp_profile_path: Option<String>,
}

impl Default for ColorGradingParams {
    fn default() -> Self {
        Self {
            kelvin: 5500.0,
            tint: 0.0,
            display_transform: DisplayTransform::AgX,
            is_monochrome: false,
            color_balance: rraw_core::ColorBalanceParams::default(),
            hsl_color: rraw_core::HslColorGradingParams::neutral(),
            dcp_profile_enabled: false,
            dcp_profile_path: None,
        }
    }
}

impl ColorGradingParams {
    /// Untouched raw baseline.
    #[must_use]
    pub fn untouched_raw() -> Self {
        Self {
            kelvin: 5500.0,
            tint: 0.0,
            display_transform: DisplayTransform::AgX,
            is_monochrome: false,
            color_balance: rraw_core::ColorBalanceParams::default(),
            hsl_color: rraw_core::HslColorGradingParams::neutral(),
            dcp_profile_enabled: false,
            dcp_profile_path: None,
        }
    }

    /// Returns true if white balance deviates from D55 daylight, monochrome is active,
    /// or 3-way color balance / HSL / Point Color / DCP profile is non-neutral.
    #[must_use]
    pub fn is_active(&self) -> bool {
        (self.kelvin - 5500.0).abs() > 1e-2
            || self.tint.abs() > 1e-2
            || self.is_monochrome
            || !self.color_balance.is_neutral()
            || !self.hsl_color.is_neutral()
            || (self.dcp_profile_enabled && self.dcp_profile_path.is_some())
    }
}

/// Serialized color recipe for sidecars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorRecipeParams {
    pub kelvin: f32,
    pub tint: f32,
    pub display_transform: String,
    #[serde(default)]
    pub is_monochrome: bool,
    #[serde(default)]
    pub color_balance: rraw_core::ColorBalanceParams,
    #[serde(default)]
    pub hsl_color: rraw_core::HslColorGradingParams,
    #[serde(default)]
    pub dcp_profile_enabled: bool,
    #[serde(default)]
    pub dcp_profile_path: Option<String>,
}

impl From<&ColorGradingParams> for ColorRecipeParams {
    fn from(c: &ColorGradingParams) -> Self {
        Self {
            kelvin: c.kelvin,
            tint: c.tint,
            display_transform: match c.display_transform {
                DisplayTransform::AgX => "AgX".to_string(),
                DisplayTransform::OpenDrt => "OpenDrt".to_string(),
            },
            is_monochrome: c.is_monochrome,
            color_balance: c.color_balance,
            hsl_color: c.hsl_color,
            dcp_profile_enabled: c.dcp_profile_enabled,
            dcp_profile_path: c.dcp_profile_path.clone(),
        }
    }
}

impl ColorRecipeParams {
    pub fn apply_to(&self, target: &mut ColorGradingParams) {
        target.kelvin = self.kelvin;
        target.tint = self.tint;
        target.display_transform = if self.display_transform == "OpenDrt" {
            DisplayTransform::OpenDrt
        } else {
            DisplayTransform::AgX
        };
        target.is_monochrome = self.is_monochrome;
        target.color_balance = self.color_balance;
        target.hsl_color = self.hsl_color;
        target.dcp_profile_enabled = self.dcp_profile_enabled;
        target.dcp_profile_path = self.dcp_profile_path.clone();
    }
}
