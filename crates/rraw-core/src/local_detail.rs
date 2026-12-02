#![forbid(unsafe_code)]

//! Local detail (Texture, Clarity, Dehaze) parameters and ACEScg evaluation.

use serde::{Deserialize, Serialize};

/// Local micro-contrast, mid-tone clarity, and atmospheric dehaze parameters in `[-1.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct LocalDetailParams {
    #[serde(default)]
    pub texture: f32,
    #[serde(default)]
    pub clarity: f32,
    #[serde(default)]
    pub dehaze: f32,
}

impl LocalDetailParams {
    /// Returns a neutral zero-adjustment parameter set.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            texture: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
        }
    }

    /// Returns `true` when texture, clarity, and dehaze are effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.texture.abs() <= 1e-4 && self.clarity.abs() <= 1e-4 && self.dehaze.abs() <= 1e-4
    }
}

/// Applies Texture, Clarity, and Dehaze in linear `ACEScg` space given multi-scale detail bands.
#[must_use]
pub fn apply_local_detail_acescg(
    rgb: [f32; 3],
    detail_fine: [f32; 3],
    detail_mid: [f32; 3],
    base_rgb: [f32; 3],
    params: &LocalDetailParams,
) -> [f32; 3] {
    if params.is_neutral() {
        return rgb;
    }

    let texture = params.texture.clamp(-1.0, 1.0);
    let clarity = params.clarity.clamp(-1.0, 1.0);
    let dehaze = params.dehaze.clamp(-1.0, 1.0);

    let y = 0.272_228_7 * base_rgb[0].max(0.0)
        + 0.674_081_8 * base_rgb[1].max(0.0)
        + 0.053_689_5 * base_rgb[2].max(0.0);
    let y_norm = y / (1.0 + y);
    let mid_w = (4.0 * y_norm * (1.0 - y_norm)).clamp(0.15, 1.0);

    let mut out = [
        rgb[0] + detail_fine[0] * (texture * 0.45) + detail_mid[0] * (clarity * 0.55 * mid_w),
        rgb[1] + detail_fine[1] * (texture * 0.45) + detail_mid[1] * (clarity * 0.55 * mid_w),
        rgb[2] + detail_fine[2] * (texture * 0.45) + detail_mid[2] * (clarity * 0.55 * mid_w),
    ];

    if dehaze.abs() > 1e-4 {
        let dark = base_rgb[0]
            .min(base_rgb[1])
            .min(base_rgb[2])
            .clamp(0.0, 0.95);
        if dehaze > 0.0 {
            let t = (1.0 - dehaze * 0.75 * dark).max(0.15);
            let airlight = 0.95;
            for ch in &mut out {
                *ch = (*ch - airlight * (1.0 - t)) / t;
            }
        } else {
            let veil = (-dehaze) * 0.35;
            for ch in &mut out {
                *ch = *ch * (1.0 - veil) + veil * 0.85;
            }
        }
    }

    for ch in &mut out {
        *ch = if ch.is_finite() { ch.max(0.0) } else { 0.0 };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_local_detail_is_identity() {
        let params = LocalDetailParams::neutral();
        let rgb = [0.4, 0.5, 0.6];
        assert_eq!(
            apply_local_detail_acescg(rgb, [0.1; 3], [0.2; 3], rgb, &params),
            rgb
        );
    }

    #[test]
    fn texture_and_clarity_modulate_detail_bands() {
        let rgb = [0.4, 0.4, 0.4];
        let tex_pos = LocalDetailParams {
            texture: 0.8,
            ..LocalDetailParams::neutral()
        };
        let out_pos = apply_local_detail_acescg(rgb, [0.1; 3], [0.0; 3], rgb, &tex_pos);
        assert!(out_pos[0] > rgb[0]);

        let clar_neg = LocalDetailParams {
            clarity: -0.8,
            ..LocalDetailParams::neutral()
        };
        let out_neg = apply_local_detail_acescg(rgb, [0.0; 3], [0.1; 3], rgb, &clar_neg);
        assert!(out_neg[0] < rgb[0]);
    }

    #[test]
    fn dehaze_positive_and_negative_behave_monotonically() {
        let rgb = [0.25, 0.25, 0.25];
        let pos = LocalDetailParams {
            dehaze: 0.7,
            ..LocalDetailParams::neutral()
        };
        let neg = LocalDetailParams {
            dehaze: -0.7,
            ..LocalDetailParams::neutral()
        };
        let out_pos = apply_local_detail_acescg(rgb, [0.0; 3], [0.0; 3], rgb, &pos);
        let out_neg = apply_local_detail_acescg(rgb, [0.0; 3], [0.0; 3], rgb, &neg);
        assert!(out_pos[0] < rgb[0]);
        assert!(out_neg[0] > rgb[0]);
    }

    #[test]
    fn nan_and_negative_inputs_are_safe() {
        let params = LocalDetailParams {
            texture: 0.5,
            clarity: 0.5,
            dehaze: 0.5,
        };
        let out = apply_local_detail_acescg(
            [f32::NAN, -1.0, 0.5],
            [0.1; 3],
            [0.1; 3],
            [-0.2, 0.3, 0.4],
            &params,
        );
        assert!(out.iter().all(|v| v.is_finite() && *v >= 0.0));
    }

    #[test]
    fn legacy_empty_json_deserializes_neutral() -> Result<(), serde_json::Error> {
        let parsed: LocalDetailParams = serde_json::from_str("{}")?;
        assert!(parsed.is_neutral());
        Ok(())
    }
}
