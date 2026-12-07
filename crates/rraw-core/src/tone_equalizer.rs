//! 8-band EV Tone Equalizer in linear ACEScg space.
#![forbid(unsafe_code)]

/// Number of tonal EV bands in the Tone Equalizer.
pub const TONE_EQUALIZER_BANDS: usize = 8;

/// Band center positions in stops (EV) from `-8 EV` to `0 EV`.
pub const TONE_EQUALIZER_CENTERS_EV: [f32; TONE_EQUALIZER_BANDS] =
    [-7.5, -6.5, -5.5, -4.5, -3.5, -2.5, -1.5, -0.5];

const TONE_EQUALIZER_SIGMA_EV: f32 = 0.85;

const fn default_true() -> bool {
    true
}

const fn default_smoothing() -> f32 {
    0.5
}

/// 8-zone EV Tone Equalizer parameters (`-8 EV` to `0 EV`) with guided smoothing.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToneEqualizerParams {
    /// Enables or bypasses the Tone Equalizer in one click.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Per-band exposure offsets in EV (clamped to `[-3.0, 3.0]`).
    #[serde(default)]
    pub bands_ev: [f32; TONE_EQUALIZER_BANDS],
    /// Spatial guided-luminance smoothing strength in `[0.0, 1.0]` for halo prevention.
    #[serde(default = "default_smoothing")]
    pub smoothing: f32,
}

impl Default for ToneEqualizerParams {
    fn default() -> Self {
        Self::neutral()
    }
}

impl ToneEqualizerParams {
    /// Returns a neutral Tone Equalizer configuration (0 EV on all bands).
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            enabled: true,
            bands_ev: [0.0; TONE_EQUALIZER_BANDS],
            smoothing: 0.5,
        }
    }

    /// Returns `true` when disabled or all finite band offsets are effectively zero.
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        if !self.enabled {
            return true;
        }
        self.bands_ev
            .iter()
            .all(|b| !b.is_finite() || b.abs() <= 1e-4)
    }
}

/// Evaluates the multiplicative linear ACEScg gain for a guided luminance value.
#[must_use]
pub fn eval_tone_equalizer_gain(guided_luma: f32, params: &ToneEqualizerParams) -> f32 {
    if params.is_neutral() || !guided_luma.is_finite() {
        return 1.0;
    }
    let luma = guided_luma.max(1e-6);
    let ev = luma.log2().clamp(-8.0, 0.0);
    let mut sum_w = 0.0f32;
    let mut sum_wb = 0.0f32;
    for (i, &center) in TONE_EQUALIZER_CENTERS_EV.iter().enumerate() {
        let raw_band = params.bands_ev[i];
        if !raw_band.is_finite() {
            continue;
        }
        let band = raw_band.clamp(-3.0, 3.0);
        let d = (ev - center) / TONE_EQUALIZER_SIGMA_EV;
        let w = (-0.5 * d * d).exp();
        sum_w += w;
        sum_wb += w * band;
    }
    let delta_ev = if sum_w > 0.0 { sum_wb / sum_w } else { 0.0 };
    delta_ev.clamp(-4.0, 4.0).exp2()
}

/// Applies the 8-band Tone Equalizer in linear `ACEScg`, preserving non-negativity and finiteness.
#[must_use]
pub fn apply_tone_equalizer_acescg(
    rgb: [f32; 3],
    guided_luma: f32,
    params: &ToneEqualizerParams,
) -> [f32; 3] {
    let gain = eval_tone_equalizer_gain(guided_luma, params);
    let c0 = if rgb[0].is_finite() { rgb[0] } else { 0.0 };
    let c1 = if rgb[1].is_finite() { rgb[1] } else { 0.0 };
    let c2 = if rgb[2].is_finite() { rgb[2] } else { 0.0 };
    [
        (c0 * gain).max(0.0),
        (c1 * gain).max(0.0),
        (c2 * gain).max(0.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_tone_equalizer_is_identity() {
        let p = ToneEqualizerParams::neutral();
        let out = apply_tone_equalizer_acescg([0.5, 0.3, 0.8], 0.5, &p);
        assert_eq!(out, [0.5, 0.3, 0.8]);
    }

    #[test]
    fn disabled_tone_equalizer_is_identity() {
        let p = ToneEqualizerParams {
            enabled: false,
            bands_ev: [1.5; TONE_EQUALIZER_BANDS],
            smoothing: 0.5,
        };
        let out = apply_tone_equalizer_acescg([0.5, 0.3, 0.8], 0.5, &p);
        assert_eq!(out, [0.5, 0.3, 0.8]);
    }

    #[test]
    fn uniform_band_shift_produces_exact_ev_gain() {
        let p = ToneEqualizerParams {
            enabled: true,
            bands_ev: [1.0; TONE_EQUALIZER_BANDS],
            smoothing: 0.5,
        };
        let gain = eval_tone_equalizer_gain(0.5, &p);
        assert!((gain - 2.0).abs() < 1e-4);
    }

    #[test]
    fn shadow_band_boosts_dark_luma_without_shifting_highlights() {
        let mut bands = [0.0; TONE_EQUALIZER_BANDS];
        bands[0] = 2.0; // -7.5 EV
        let p = ToneEqualizerParams {
            enabled: true,
            bands_ev: bands,
            smoothing: 0.5,
        };
        let dark_gain = eval_tone_equalizer_gain(2.0_f32.powf(-7.5), &p);
        let bright_gain = eval_tone_equalizer_gain(0.8, &p);
        assert!(
            dark_gain > 2.2,
            "expected shadow gain > 2.2, got {dark_gain}"
        );
        assert!(
            (bright_gain - 1.0).abs() < 1e-3,
            "expected highlight gain ~1.0, got {bright_gain}"
        );
    }

    #[test]
    fn non_finite_and_negative_inputs_stay_finite_and_non_negative() {
        let p = ToneEqualizerParams {
            enabled: true,
            bands_ev: [2.0; TONE_EQUALIZER_BANDS],
            smoothing: 0.5,
        };
        let out = apply_tone_equalizer_acescg([f32::NAN, -1.0, f32::INFINITY], -5.0, &p);
        assert!(out[0].is_finite() && out[0] >= 0.0);
        assert!(out[1].is_finite() && out[1] >= 0.0);
        assert!(out[2].is_finite() && out[2] >= 0.0);
    }
}
