use std::sync::{Arc, OnceLock, RwLock};

struct AneRgbCache {
    width: usize,
    height: usize,
    fingerprint: u64,
    data: Arc<[[f32; 3]]>,
}

static ANE_DENOISE_CACHE: OnceLock<RwLock<Option<AneRgbCache>>> = OnceLock::new();
static ANE_SHARPEN_CACHE: OnceLock<RwLock<Option<AneRgbCache>>> = OnceLock::new();

fn sample_rgb_fingerprint(samples: &[[f32; 3]]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0001_0000_01b3;
    let mut h = FNV_OFFSET ^ (samples.len() as u64).wrapping_mul(FNV_PRIME);
    let n = samples.len();
    let count = n.min(64);
    for i in 0..count {
        let idx = if n <= 64 { i } else { i * n / 64 };
        for &v in &samples[idx] {
            h ^= v.to_bits() as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

fn get_or_compute_ane_cached<F>(
    slot: &OnceLock<RwLock<Option<AneRgbCache>>>,
    samples: &[[f32; 3]],
    width: usize,
    height: usize,
    compute: F,
) -> Option<Arc<[[f32; 3]]>>
where
    F: FnOnce() -> Option<Vec<[f32; 3]>>,
{
    let fp = sample_rgb_fingerprint(samples);
    let lock = slot.get_or_init(|| RwLock::new(None));

    if let Ok(guard) = lock.read() {
        if let Some(c) = guard.as_ref() {
            if c.width == width && c.height == height && c.fingerprint == fp {
                return Some(Arc::clone(&c.data));
            }
        }
    }

    let vec = compute()?;
    let arc: Arc<[[f32; 3]]> = Arc::from(vec);
    if let Ok(mut guard) = lock.write() {
        *guard = Some(AneRgbCache {
            width,
            height,
            fingerprint: fp,
            data: Arc::clone(&arc),
        });
    }
    Some(arc)
}

fn get_or_compute_ane_rgb(
    samples: &[[f32; 3]],
    width: usize,
    height: usize,
) -> Option<Arc<[[f32; 3]]>> {
    get_or_compute_ane_cached(&ANE_DENOISE_CACHE, samples, width, height, || {
        let engine = rraw_coreml::CoreMlEngine::new();
        if !engine.has_loaded_model(rraw_coreml::CoreMlModelKind::DenoiseRgb) {
            return None;
        }
        engine.run_rgb_denoise(samples, width, height).ok()
    })
}

fn get_or_compute_ane_sharpen_rgb(
    samples: &[[f32; 3]],
    width: usize,
    height: usize,
) -> Option<Arc<[[f32; 3]]>> {
    get_or_compute_ane_cached(&ANE_SHARPEN_CACHE, samples, width, height, || {
        let engine = rraw_coreml::CoreMlEngine::new();
        engine.run_rgb_sharpen(samples, width, height).ok()
    })
}

/// Blend original and denoised RGB, suppressing chroma noise at full strength
/// while preserving fine luminance detail via a reduced luma blend weight.
pub(super) fn blend_ane_rgb_chroma_first(
    orig: [f32; 3],
    denoised: [f32; 3],
    strength: f32,
) -> [f32; 3] {
    let s = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let san_orig = |v: f32| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
    let sanitized_orig = [san_orig(orig[0]), san_orig(orig[1]), san_orig(orig[2])];
    let san_den = |v: f32, fallback: f32| {
        if !v.is_finite() {
            fallback
        } else {
            v.max(0.0)
        }
    };
    let sanitized_denoised = [
        san_den(denoised[0], sanitized_orig[0]),
        san_den(denoised[1], sanitized_orig[1]),
        san_den(denoised[2], sanitized_orig[2]),
    ];

    let luma = |rgb: &[f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let orig_y = luma(&sanitized_orig);
    let denoised_y = luma(&sanitized_denoised);

    let luma_alpha = s * 0.55;
    let target_y = orig_y * (1.0 - luma_alpha) + denoised_y * luma_alpha;
    let chroma_alpha = s;

    [
        (target_y
            + (sanitized_orig[0] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[0] - denoised_y) * chroma_alpha)
            .max(0.0),
        (target_y
            + (sanitized_orig[1] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[1] - denoised_y) * chroma_alpha)
            .max(0.0),
        (target_y
            + (sanitized_orig[2] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[2] - denoised_y) * chroma_alpha)
            .max(0.0),
    ]
}

/// Applies Apple Neural Engine / CoreML structure-preserving luminance denoising to linear RGB samples.
pub(super) fn apply_ane_neural_denoise_rgb(
    samples: &mut [[f32; 3]],
    width: usize,
    height: usize,
    strength: f32,
) {
    if width == 0
        || height == 0
        || samples.is_empty()
        || samples.len() != width.saturating_mul(height)
        || strength <= 1e-4
    {
        return;
    }

    if let Some(denoised_rgb) = get_or_compute_ane_rgb(samples, width, height) {
        for (sample, &denoised) in samples.iter_mut().zip(denoised_rgb.iter()) {
            *sample = blend_ane_rgb_chroma_first(*sample, denoised, strength);
        }
        return;
    }

    let count = samples.len();
    let mut luma = Vec::with_capacity(count);
    for &[r, g, b] in samples.iter() {
        let r_v = if r.is_finite() { r.max(0.0) } else { 0.0 };
        let g_v = if g.is_finite() { g.max(0.0) } else { 0.0 };
        let b_v = if b.is_finite() { b.max(0.0) } else { 0.0 };
        luma.push(0.2126 * r_v + 0.7152 * g_v + 0.0722 * b_v);
    }

    let mut cb = Vec::with_capacity(count);
    let mut cr = Vec::with_capacity(count);
    for (i, &[r, _, b]) in samples.iter().enumerate() {
        let l = luma[i];
        cr.push(if r.is_finite() { r.max(0.0) - l } else { 0.0 });
        cb.push(if b.is_finite() { b.max(0.0) - l } else { 0.0 });
    }

    let engine = rraw_coreml::CoreMlEngine::new();
    let denoised_luma = engine.run_tile_denoise(&luma, width, height);
    let denoised_cr = engine.run_tile_denoise(&cr, width, height);
    let denoised_cb = engine.run_tile_denoise(&cb, width, height);

    if let Ok(dl_buf) = denoised_luma {
        let cr_buf = denoised_cr.ok();
        let cb_buf = denoised_cb.ok();
        for (i, sample) in samples.iter_mut().enumerate() {
            if let Some(&dl) = dl_buf.get(i) {
                let orig_l = luma[i];
                let safe_dl = if dl.is_finite() { dl.max(0.0) } else { orig_l };
                let target_l = (orig_l + (safe_dl - orig_l) * strength).max(0.0);
                let target_cr = cr_buf
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .filter(|v| v.is_finite())
                    .map_or(cr[i], |&dcr| cr[i] + (dcr - cr[i]) * strength);
                let target_cb = cb_buf
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .filter(|v| v.is_finite())
                    .map_or(cb[i], |&dcb| cb[i] + (dcb - cb[i]) * strength);

                let new_r = (target_l + target_cr).max(0.0);
                let new_b = (target_l + target_cb).max(0.0);
                let new_g = ((target_l - 0.2126 * new_r - 0.0722 * new_b) / 0.7152).max(0.0);
                sample[0] = new_r;
                sample[1] = new_g;
                sample[2] = new_b;
            }
        }
    }
}

/// Transfers neural luminance sharpening while preserving original chrominance.
pub(super) fn blend_ane_rgb_luma_sharpen(
    orig: [f32; 3],
    sharpened: [f32; 3],
    strength: f32,
) -> [f32; 3] {
    let s = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let san = |v: f32| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
    let o = [san(orig[0]), san(orig[1]), san(orig[2])];
    let san_sh = |v: f32, fallback: f32| if v.is_finite() { v.max(0.0) } else { fallback };
    let sh = [
        san_sh(sharpened[0], o[0]),
        san_sh(sharpened[1], o[1]),
        san_sh(sharpened[2], o[2]),
    ];
    let orig_y = 0.2126 * o[0] + 0.7152 * o[1] + 0.0722 * o[2];
    let sharp_y = 0.2126 * sh[0] + 0.7152 * sh[1] + 0.0722 * sh[2];
    let target_y = (orig_y + (sharp_y - orig_y) * s).max(0.0);
    if orig_y > 1e-6 {
        let scale = (target_y / orig_y).clamp(0.0, 4.0);
        [o[0] * scale, o[1] * scale, o[2] * scale]
    } else {
        [target_y; 3]
    }
}

/// Applies Apple Neural Engine / CoreML deblurring & sharpening to linear RGB samples.
pub(super) fn apply_ane_neural_sharpen_rgb(
    samples: &mut [[f32; 3]],
    width: usize,
    height: usize,
    strength: f32,
) {
    if width == 0
        || height == 0
        || samples.is_empty()
        || samples.len() != width.saturating_mul(height)
        || strength <= 1e-4
    {
        return;
    }

    if let Some(sharpened_rgb) = get_or_compute_ane_sharpen_rgb(samples, width, height) {
        for (sample, &sharpened) in samples.iter_mut().zip(sharpened_rgb.iter()) {
            *sample = blend_ane_rgb_luma_sharpen(*sample, sharpened, strength);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ane_cache_returns_shared_arc_on_hit() {
        let slot: OnceLock<RwLock<Option<AneRgbCache>>> = OnceLock::new();
        let samples = [[0.25_f32, 0.5, 0.75]; 4];
        let mut calls = 0_usize;
        let first = get_or_compute_ane_cached(&slot, &samples, 2, 2, || {
            calls += 1;
            Some(samples.to_vec())
        });
        let second = get_or_compute_ane_cached(&slot, &samples, 2, 2, || {
            calls += 1;
            Some(samples.to_vec())
        });
        assert_eq!(calls, 1);
        assert!(first.is_some() && second.is_some());
        if let (Some(a), Some(b)) = (first, second) {
            assert!(Arc::ptr_eq(&a, &b));
        }
    }
}
