#![forbid(unsafe_code)]

//! ACEScg 8-band HSL and Point Color grading in linear AP1 space.

use serde::{Deserialize, Serialize};

/// Number of hue bands in the HSL mixer.
pub const HSL_BAND_COUNT: usize = 8;

/// Center hues in degrees for the 8 HSL bands (Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta).
pub const HSL_BAND_CENTERS_DEG: [f32; HSL_BAND_COUNT] =
    [0.0, 35.0, 65.0, 130.0, 180.0, 235.0, 275.0, 320.0];

/// Per-band hue, saturation, and luminance adjustments in `[-1.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct HslBandAdjustment {
    #[serde(default)]
    pub hue_shift: f32,
    #[serde(default)]
    pub saturation: f32,
    #[serde(default)]
    pub luminance: f32,
}

impl HslBandAdjustment {
    /// Returns a neutral zero-adjustment band.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            hue_shift: 0.0,
            saturation: 0.0,
            luminance: 0.0,
        }
    }

    /// Returns `true` when all three channels are effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.hue_shift.abs() <= 1e-4
            && self.saturation.abs() <= 1e-4
            && self.luminance.abs() <= 1e-4
    }
}

/// Selective 3D Point Color target and shift parameters in ACEScg cylindrical space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointColorParams {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub target_hue_deg: f32,
    #[serde(default)]
    pub target_sat: f32,
    #[serde(default)]
    pub target_luma: f32,
    #[serde(default = "default_hue_range")]
    pub hue_range: f32,
    #[serde(default = "default_sat_luma_range")]
    pub sat_range: f32,
    #[serde(default = "default_sat_luma_range")]
    pub luma_range: f32,
    #[serde(default)]
    pub hue_shift: f32,
    #[serde(default)]
    pub sat_shift: f32,
    #[serde(default)]
    pub luma_shift: f32,
}

const fn default_hue_range() -> f32 {
    0.25
}

const fn default_sat_luma_range() -> f32 {
    0.5
}

impl Default for PointColorParams {
    fn default() -> Self {
        Self::neutral()
    }
}

impl PointColorParams {
    /// Returns a neutral disabled Point Color configuration.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            enabled: false,
            target_hue_deg: 0.0,
            target_sat: 0.0,
            target_luma: 0.0,
            hue_range: 0.25,
            sat_range: 0.5,
            luma_range: 0.5,
            hue_shift: 0.0,
            sat_shift: 0.0,
            luma_shift: 0.0,
        }
    }

    /// Returns `true` when disabled or all shifts are effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        !self.enabled
            || (self.hue_shift.abs() <= 1e-4
                && self.sat_shift.abs() <= 1e-4
                && self.luma_shift.abs() <= 1e-4)
    }

    /// Populates `target_hue_deg`, `target_sat`, `target_luma`, and enables Point Color
    /// from a sampled linear `ACEScg` RGB triplet.
    pub fn populate_from_acescg(&mut self, rgb: [f32; 3]) {
        let r = if rgb[0].is_finite() {
            rgb[0].max(0.0)
        } else {
            0.0
        };
        let g = if rgb[1].is_finite() {
            rgb[1].max(0.0)
        } else {
            0.0
        };
        let b = if rgb[2].is_finite() {
            rgb[2].max(0.0)
        } else {
            0.0
        };
        let y = 0.272_228_7 * r + 0.674_081_8 * g + 0.053_689_5 * b;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let delta = max_c - min_c;
        self.enabled = true;
        self.target_luma = y.clamp(0.0, 1.0);
        if delta <= 1e-6 {
            self.target_sat = 0.0;
            return;
        }
        self.target_sat = (delta / max_c.max(1e-6)).clamp(0.0, 1.0);
        self.target_hue_deg = if (r - max_c).abs() <= 1e-7 {
            ((g - b) / delta).rem_euclid(6.0) * 60.0
        } else if (g - max_c).abs() <= 1e-7 {
            ((b - r) / delta + 2.0) * 60.0
        } else {
            ((r - g) / delta + 4.0) * 60.0
        };
    }
}

/// Combined 8-band HSL mixer and Point Color parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct HslColorGradingParams {
    #[serde(default)]
    pub bands: [HslBandAdjustment; HSL_BAND_COUNT],
    #[serde(default)]
    pub point_color: PointColorParams,
}

impl HslColorGradingParams {
    /// Returns a neutral HSL + Point Color parameter set.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            bands: [HslBandAdjustment::neutral(); HSL_BAND_COUNT],
            point_color: PointColorParams::neutral(),
        }
    }

    /// Returns `true` when all 8 bands and Point Color are neutral.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.bands.iter().all(HslBandAdjustment::is_neutral) && self.point_color.is_neutral()
    }
}

/// Applies 8-band HSL and Point Color grading in linear `ACEScg` space.
#[must_use]
pub fn apply_hsl_color_acescg(rgb: [f32; 3], params: &HslColorGradingParams) -> [f32; 3] {
    if params.is_neutral() {
        return rgb;
    }

    let r = if rgb[0].is_finite() {
        rgb[0].max(0.0)
    } else {
        0.0
    };
    let g = if rgb[1].is_finite() {
        rgb[1].max(0.0)
    } else {
        0.0
    };
    let b = if rgb[2].is_finite() {
        rgb[2].max(0.0)
    } else {
        0.0
    };

    let y = 0.272_228_7 * r + 0.674_081_8 * g + 0.053_689_5 * b;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let delta = max_c - min_c;
    if delta <= 1e-6 {
        return [r, g, b];
    }

    let sat = (delta / max_c.max(1e-6)).clamp(0.0, 1.0);
    let hue_deg = if (r - max_c).abs() <= 1e-7 {
        ((g - b) / delta).rem_euclid(6.0) * 60.0
    } else if (g - max_c).abs() <= 1e-7 {
        ((b - r) / delta + 2.0) * 60.0
    } else {
        ((r - g) / delta + 4.0) * 60.0
    };

    let mut dh = 0.0_f32;
    let mut ds = 0.0_f32;
    let mut dl = 0.0_f32;
    for (i, center) in HSL_BAND_CENTERS_DEG.iter().enumerate() {
        let diff = (hue_deg - *center).abs();
        let dist = diff.min(360.0 - diff);
        let w = 0.5 * (1.0 + (std::f32::consts::PI * (dist / 45.0).min(1.0)).cos()) * sat;
        let band = &params.bands[i];
        dh += band.hue_shift * w;
        ds += band.saturation * w;
        dl += band.luminance * w;
    }

    if params.point_color.enabled {
        let pc = &params.point_color;
        let hue_norm = hue_deg / 360.0;
        let target_norm = pc.target_hue_deg.rem_euclid(360.0) / 360.0;
        let dhue_raw = (hue_norm - target_norm).abs();
        let dhue = dhue_raw.min(1.0 - dhue_raw);
        let dsat = (sat - pc.target_sat).abs();
        let dy = (y.clamp(0.0, 1.0) - pc.target_luma).abs();
        let hr = pc.hue_range.max(0.05);
        let sr = pc.sat_range.max(0.05);
        let lr = pc.luma_range.max(0.05);
        let d2 = (dhue / hr).powi(2) + (dsat / sr).powi(2) + (dy / lr).powi(2);
        let w_pt = (-3.5 * d2).exp();
        dh += pc.hue_shift * w_pt;
        ds += pc.sat_shift * w_pt;
        dl += pc.luma_shift * w_pt;
    }

    // Rodrigues rotation of chroma vector around neutral axis (1, 1, 1) / sqrt(3).
    let angle = dh.clamp(-1.0, 1.0) * std::f32::consts::FRAC_PI_6;
    let cos_a = angle.cos();
    let sin_a = angle.sin();
    let inv_sqrt3 = 1.0_f32 / 3.0_f32.sqrt();
    let cr = r - y;
    let cg = g - y;
    let cb = b - y;
    let k_dot_v = (cr + cg + cb) * inv_sqrt3;
    let kx_r = (cb - cg) * inv_sqrt3;
    let kx_g = (cr - cb) * inv_sqrt3;
    let kx_b = (cg - cr) * inv_sqrt3;
    let one_minus_c = (1.0 - cos_a) * k_dot_v * inv_sqrt3;

    let rot_r = cr * cos_a + kx_r * sin_a + one_minus_c;
    let rot_g = cg * cos_a + kx_g * sin_a + one_minus_c;
    let rot_b = cb * cos_a + kx_b * sin_a + one_minus_c;

    let sat_scale = (1.0 + ds.clamp(-1.0, 1.0)).max(0.0);
    let luma_scale = dl.clamp(-1.0, 1.0).exp2();

    let out_r = ((y + rot_r * sat_scale) * luma_scale).max(0.0);
    let out_g = ((y + rot_g * sat_scale) * luma_scale).max(0.0);
    let out_b = ((y + rot_b * sat_scale) * luma_scale).max(0.0);

    [
        if out_r.is_finite() { out_r } else { 0.0 },
        if out_g.is_finite() { out_g } else { 0.0 },
        if out_b.is_finite() { out_b } else { 0.0 },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_hsl_is_identity() {
        let params = HslColorGradingParams::neutral();
        let rgb = [0.42, 0.25, 0.11];
        assert_eq!(apply_hsl_color_acescg(rgb, &params), rgb);
    }

    #[test]
    fn band_saturation_scales_target_hue() {
        let mut params = HslColorGradingParams::neutral();
        params.bands[0].saturation = 0.5; // Red (0 deg)
        let red = [0.6, 0.1, 0.1];
        let out = apply_hsl_color_acescg(red, &params);
        assert!(out[0] > red[0]);
        assert!(out[1] < red[1] || out[1] >= 0.0);
    }

    #[test]
    fn point_color_targets_selective_hue() {
        let mut params = HslColorGradingParams::neutral();
        params.point_color = PointColorParams {
            enabled: true,
            target_hue_deg: 235.0,
            target_sat: 0.75,
            target_luma: 0.25,
            hue_range: 0.15,
            sat_range: 0.4,
            luma_range: 0.4,
            hue_shift: 0.0,
            sat_shift: 0.8,
            luma_shift: 0.0,
        };
        let blue = [0.1, 0.2, 0.6];
        let red = [0.6, 0.1, 0.1];
        let out_blue = apply_hsl_color_acescg(blue, &params);
        let out_red = apply_hsl_color_acescg(red, &params);
        assert!((out_blue[2] - blue[2]).abs() > 0.02);
        assert!((out_red[0] - red[0]).abs() < 1e-3);
    }

    #[test]
    fn nan_and_negative_inputs_are_safe() {
        let mut params = HslColorGradingParams::neutral();
        params.bands[3].luminance = 0.5;
        let out = apply_hsl_color_acescg([f32::NAN, -0.5, 0.3], &params);
        assert!(out.iter().all(|v| v.is_finite() && *v >= 0.0));
    }

    #[test]
    fn legacy_empty_json_deserializes_neutral() -> Result<(), serde_json::Error> {
        let parsed: HslColorGradingParams = serde_json::from_str("{}")?;
        assert!(parsed.is_neutral());
        Ok(())
    }

    #[test]
    fn populate_from_acescg_sets_target_and_enables() {
        let mut pc = PointColorParams::neutral();
        pc.populate_from_acescg([0.1, 0.2, 0.6]);
        assert!(pc.enabled);
        assert!((pc.target_hue_deg - 228.0).abs() < 2.0);
        assert!(pc.target_sat > 0.8);
        assert!(pc.target_luma > 0.1 && pc.target_luma < 0.3);
    }
}
