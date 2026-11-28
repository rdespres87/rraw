//! Color balance in ACEScg space with AP1 luma-neutral tint.
#![forbid(unsafe_code)]

/// AP1 (Rec. 2020 / ACEScg) luma coefficients.
const AP1_LUMA: [f32; 3] = [0.2722287, 0.6740818, 0.0536895];

/// A single color-balance wheel (shadows, midtones, or highlights).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct ColorBalanceWheel {
    /// Hue in degrees (0–360).
    #[serde(default)]
    pub hue_deg: f32,
    /// Chroma magnitude (0–1).
    #[serde(default)]
    pub chroma: f32,
    /// Luma offset (−1 to 1).
    #[serde(default)]
    pub luma: f32,
}

impl ColorBalanceWheel {
    /// Returns `true` when both chroma and luma are effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.chroma.abs() <= 1e-4 && self.luma.abs() <= 1e-4
    }

    /// Converts the wheel to an AP1 luma-neutral RGB tint vector.
    #[must_use]
    pub fn to_ap1_luma_neutral_tint(&self) -> [f32; 3] {
        let c = self.chroma.clamp(0.0, 1.0);
        if c <= 1e-6 {
            return [0.0, 0.0, 0.0];
        }
        let rad = self.hue_deg.to_radians();
        let r_raw = rad.cos();
        let g_raw = (rad - std::f32::consts::TAU / 3.0).cos();
        let b_raw = (rad + std::f32::consts::TAU / 3.0).cos();
        let luma_shift = AP1_LUMA[0] * r_raw + AP1_LUMA[1] * g_raw + AP1_LUMA[2] * b_raw;
        [
            (r_raw - luma_shift) * c,
            (g_raw - luma_shift) * c,
            (b_raw - luma_shift) * c,
        ]
    }
}

/// Three-wheel color balance parameters (shadows, midtones, highlights).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct ColorBalanceParams {
    /// Shadow-region wheel (lift / offset).
    #[serde(default)]
    pub shadows: ColorBalanceWheel,
    /// Midtone-region wheel (gamma / power).
    #[serde(default)]
    pub midtones: ColorBalanceWheel,
    /// Highlight-region wheel (gain / slope).
    #[serde(default)]
    pub highlights: ColorBalanceWheel,
}

impl ColorBalanceParams {
    /// Returns `true` when all three wheels are neutral.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.shadows.is_neutral() && self.midtones.is_neutral() && self.highlights.is_neutral()
    }

    /// Decomposes into per-channel `(slope, offset, power)` arrays for ACEScg grading.
    #[must_use]
    pub fn to_slope_offset_power(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let hi_t = self.highlights.to_ap1_luma_neutral_tint();
        let sh_t = self.shadows.to_ap1_luma_neutral_tint();
        let mid_t = self.midtones.to_ap1_luma_neutral_tint();
        let mut slope = [1.0f32; 3];
        let mut offset = [0.0f32; 3];
        let mut power = [1.0f32; 3];
        for c in 0..3 {
            slope[c] =
                (1.0 + self.highlights.luma.clamp(-1.0, 1.0) * 0.5 + hi_t[c] * 0.5).max(0.05);
            offset[c] = self.shadows.luma.clamp(-1.0, 1.0) * 0.1 + sh_t[c] * 0.1;
            power[c] = (-(self.midtones.luma.clamp(-1.0, 1.0) * 0.5 + mid_t[c] * 0.5))
                .exp2()
                .clamp(0.25, 4.0);
        }
        (slope, offset, power)
    }
}

/// Applies 3-way color balance in linear `ACEScg` using NaN-safe signed slope-offset-power.
#[must_use]
pub fn apply_color_balance_acescg(rgb: [f32; 3], params: &ColorBalanceParams) -> [f32; 3] {
    if params.is_neutral() {
        return rgb;
    }
    let (slope, offset, power) = params.to_slope_offset_power();
    let mut out = [0.0f32; 3];
    for c in 0..3 {
        let x = rgb[c] * slope[c] + offset[c];
        out[c] = if x.abs() > 1e-7 {
            x.signum() * x.abs().powf(power[c])
        } else {
            0.0
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_color_balance_is_identity() {
        let p = ColorBalanceParams::default();
        let rgb = [0.1, 0.5, 0.9];
        assert_eq!(apply_color_balance_acescg(rgb, &p), rgb);
    }

    #[test]
    fn negative_acescg_and_zero_never_produce_nan() {
        let p = ColorBalanceParams {
            shadows: ColorBalanceWheel {
                hue_deg: 210.0,
                chroma: 0.4,
                luma: -0.2,
            },
            midtones: ColorBalanceWheel {
                hue_deg: 45.0,
                chroma: 0.5,
                luma: 0.3,
            },
            highlights: ColorBalanceWheel {
                hue_deg: 120.0,
                chroma: 0.3,
                luma: 0.25,
            },
        };
        for rgb in [[-0.5, 0.0, 0.3], [0.0, -1.0, 0.0], [0.0, 0.0, 0.0]] {
            let out = apply_color_balance_acescg(rgb, &p);
            assert!(out.iter().copied().all(f32::is_finite));
        }
    }

    #[test]
    fn tint_is_ap1_luma_neutral() {
        for hue in [0.0_f32, 37.5, 120.0, 215.0, 300.0] {
            let wheel = ColorBalanceWheel {
                hue_deg: hue,
                chroma: 0.8,
                luma: 0.0,
            };
            let t = wheel.to_ap1_luma_neutral_tint();
            let luma_delta = AP1_LUMA[0] * t[0] + AP1_LUMA[1] * t[1] + AP1_LUMA[2] * t[2];
            assert!(
                luma_delta.abs() < 1e-5,
                "hue {hue} shifted AP1 luma by {luma_delta}"
            );
        }
    }
}
