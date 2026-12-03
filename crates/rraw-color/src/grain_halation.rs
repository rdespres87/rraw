#![forbid(unsafe_code)]

//! Deterministic ACEScg (AP1) film grain, halation, and bloom reference implementation.

use rraw_core::GrainHalationParams;

/// Deterministic PCG hash function.
#[must_use]
pub fn pcg_hash(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28).wrapping_add(4))) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// Hashes a 2D integer lattice coordinate with seed and channel to `[-1.0, 1.0]`.
fn hash_2d(ix: i32, iy: i32, seed: u32, ch: u32) -> f32 {
    let h = pcg_hash(
        (ix as u32).wrapping_mul(374_761_393)
            ^ (iy as u32).wrapping_mul(668_265_263)
            ^ seed.wrapping_mul(1_442_695_041)
            ^ ch.wrapping_mul(2_246_822_519),
    );
    ((h as f32) / 4_294_967_295.0) * 2.0 - 1.0
}

/// Bilinear value noise with smoothstep interpolation.
fn value_noise_2d(fx: f32, fy: f32, seed: u32, ch: u32) -> f32 {
    let ix = fx.floor() as i32;
    let iy = fy.floor() as i32;
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);

    let v00 = hash_2d(ix, iy, seed, ch);
    let v10 = hash_2d(ix + 1, iy, seed, ch);
    let v01 = hash_2d(ix, iy + 1, seed, ch);
    let v11 = hash_2d(ix + 1, iy + 1, seed, ch);

    let top = v00 + (v10 - v00) * sx;
    let bottom = v01 + (v11 - v01) * sx;
    top + (bottom - top) * sy
}

/// Samples two-octave film grain noise at pixel coordinates.
fn sample_grain_noise(x: u32, y: u32, seed: u32, ch: u32, size: f32, roughness: f32) -> f32 {
    let cell_px = 1.5 + (size.clamp(0.0, 100.0) / 100.0) * 4.5;
    let rough_w = (roughness.clamp(0.0, 100.0) / 100.0) * 0.6;
    let n1 = value_noise_2d(x as f32 / cell_px, y as f32 / cell_px, seed, ch);
    let n2 = value_noise_2d(
        x as f32 / (cell_px * 0.5),
        y as f32 / (cell_px * 0.5),
        seed ^ 0x9e37_79b9,
        ch,
    );
    (n1 + rough_w * n2) / (1.0 + rough_w)
}

/// Applies deterministic ACEScg (AP1) film grain to a single pixel.
#[must_use]
pub fn apply_grain_pixel(rgb: [f32; 3], x: u32, y: u32, params: &GrainHalationParams) -> [f32; 3] {
    let eff_amount = params.effective_grain_amount();
    if eff_amount <= 0.01 {
        return rgb;
    }

    let y_luma = (0.2722287 * rgb[0] + 0.6740818 * rgb[1] + 0.0536895 * rgb[2]).max(0.0);
    let y_norm = y_luma / (1.0 + y_luma);
    let black_taper = (y_luma / 1e-4).clamp(0.0, 1.0);
    let density_env = (0.15 + 0.85 * 4.0 * y_norm * (1.0 - y_norm)) * black_taper;
    let amp = (eff_amount.clamp(0.0, 100.0) / 100.0) * 0.65 * density_env;

    let n_luma = sample_grain_noise(
        x,
        y,
        params.seed,
        0,
        params.grain_size,
        params.grain_roughness,
    );
    let nr = 0.7 * n_luma
        + 0.3
            * sample_grain_noise(
                x,
                y,
                params.seed,
                1,
                params.grain_size,
                params.grain_roughness,
            );
    let ng = 0.7 * n_luma
        + 0.3
            * sample_grain_noise(
                x,
                y,
                params.seed,
                2,
                params.grain_size,
                params.grain_roughness,
            );
    let nb = 0.7 * n_luma
        + 0.3
            * sample_grain_noise(
                x,
                y,
                params.seed,
                3,
                params.grain_size,
                params.grain_roughness,
            );

    [
        (rgb[0].max(0.0) * (1.0 + amp * nr)).max(0.0),
        (rgb[1].max(0.0) * (1.0 + amp * ng)).max(0.0),
        (rgb[2].max(0.0) * (1.0 + amp * nb)).max(0.0),
    ]
}

/// Applies red-orange halation and highlight bloom to a single pixel in linear ACEScg.
#[must_use]
pub fn apply_halation_bloom_pixel<F>(
    sample_fn: F,
    x: u32,
    y: u32,
    current_rgb: [f32; 3],
    params: &GrainHalationParams,
) -> [f32; 3]
where
    F: Fn(i32, i32) -> [f32; 3],
{
    let eff_hal = params.effective_halation_strength();
    let eff_bloom = params.effective_bloom_strength();
    if eff_hal <= 0.01 && eff_bloom <= 0.01 {
        return current_rgb;
    }

    let taps: [(i32, i32, f32); 17] = [
        (0, 0, 4.0),
        (3, 0, 2.0),
        (-3, 0, 2.0),
        (0, 3, 2.0),
        (0, -3, 2.0),
        (3, 3, 1.5),
        (3, -3, 1.5),
        (-3, 3, 1.5),
        (-3, -3, 1.5),
        (8, 0, 1.0),
        (-8, 0, 1.0),
        (0, 8, 1.0),
        (0, -8, 1.0),
        (6, 6, 0.75),
        (6, -6, 0.75),
        (-6, 6, 0.75),
        (-6, -6, 0.75),
    ];

    let t_hal = 0.05 + 0.95 * (params.halation_threshold.clamp(0.0, 100.0) / 100.0);
    let t_bloom = t_hal * 0.72;

    let mut hal_acc: f32 = 0.0;
    let mut bloom_acc: [f32; 3] = [0.0; 3];

    for &(dx, dy, w) in &taps {
        let s = sample_fn(x as i32 + dx, y as i32 + dy);
        let ys = (0.2722287 * s[0] + 0.6740818 * s[1] + 0.0536895 * s[2]).max(0.0);
        hal_acc += (ys - t_hal).max(0.0) * w;
        bloom_acc[0] += (s[0] - t_bloom).max(0.0) * w;
        bloom_acc[1] += (s[1] - t_bloom).max(0.0) * w;
        bloom_acc[2] += (s[2] - t_bloom).max(0.0) * w;
    }

    let hal_avg = hal_acc / 25.0;
    let bloom_avg = [
        bloom_acc[0] / 25.0,
        bloom_acc[1] / 25.0,
        bloom_acc[2] / 25.0,
    ];

    let hal_s = (eff_hal.clamp(0.0, 100.0) / 100.0) * 1.25;
    let bloom_s = (eff_bloom.clamp(0.0, 100.0) / 100.0) * 0.95;

    [
        (current_rgb[0] + hal_avg * hal_s * 1.0 + bloom_avg[0] * bloom_s).max(0.0),
        (current_rgb[1] + hal_avg * hal_s * 0.22 + bloom_avg[1] * bloom_s).max(0.0),
        (current_rgb[2] + hal_avg * hal_s * 0.04 + bloom_avg[2] * bloom_s).max(0.0),
    ]
}

/// Applies halation, bloom, and film grain across an entire ACEScg linear frame.
#[must_use]
pub fn apply_grain_halation_acescg(
    input: &[[f32; 3]],
    width: u32,
    height: u32,
    params: &GrainHalationParams,
) -> Vec<[f32; 3]> {
    if params.is_neutral() || width == 0 || height == 0 {
        return input.to_vec();
    }

    let mut output = Vec::with_capacity((width * height) as usize);

    for y in 0..height {
        for x in 0..width {
            let sample_fn = |sx: i32, sy: i32| -> [f32; 3] {
                let sx = sx.clamp(0, (width as i32) - 1) as u32;
                let sy = sy.clamp(0, (height as i32) - 1) as u32;
                input[(sy * width + sx) as usize]
            };

            let current_rgb = input[(y * width + x) as usize];
            let halated = apply_halation_bloom_pixel(sample_fn, x, y, current_rgb, params);
            let grained = apply_grain_pixel(halated, x, y, params);
            output.push(grained);
        }
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_params_are_identity() {
        let params = GrainHalationParams::neutral();
        let input = vec![[0.5, 0.3, 0.8]; 4];
        let output = apply_grain_halation_acescg(&input, 2, 2, &params);
        assert_eq!(output.len(), 4);
        for (o, i) in output.iter().zip(input.iter()) {
            assert!((o[0] - i[0]).abs() < 1e-6);
            assert!((o[1] - i[1]).abs() < 1e-6);
            assert!((o[2] - i[2]).abs() < 1e-6);
        }
    }

    #[test]
    fn seed_determinism_and_uniqueness() {
        let params = GrainHalationParams {
            grain_amount: 50.0,
            seed: 42,
            ..GrainHalationParams::neutral()
        };
        let input = vec![[0.5, 0.5, 0.5]; 16];
        let out1 = apply_grain_halation_acescg(&input, 4, 4, &params);
        let out2 = apply_grain_halation_acescg(&input, 4, 4, &params);
        assert_eq!(out1, out2);

        let params2 = GrainHalationParams { seed: 43, ..params };
        let out3 = apply_grain_halation_acescg(&input, 4, 4, &params2);
        assert_ne!(out1, out3);
    }

    #[test]
    fn black_floor_preserved() {
        let params = GrainHalationParams {
            grain_amount: 80.0,
            halation_strength: 60.0,
            bloom_strength: 60.0,
            seed: 7,
            ..GrainHalationParams::neutral()
        };
        let input = vec![[0.0, 0.0, 0.0]; 16];
        let output = apply_grain_halation_acescg(&input, 4, 4, &params);
        for px in output {
            assert_eq!(px, [0.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn halation_bleeds_warm_red_orange() {
        let mut input = vec![[0.1, 0.1, 0.1]; 9 * 9];
        input[4 * 9 + 4] = [4.0, 4.0, 4.0];
        let params = GrainHalationParams {
            halation_strength: 80.0,
            halation_threshold: 40.0,
            ..GrainHalationParams::neutral()
        };
        let output = apply_grain_halation_acescg(&input, 9, 9, &params);
        let neighbor = output[4 * 9 + 7];
        assert!(
            neighbor[0] > 0.1,
            "red channel should receive halation bleed"
        );
        assert!(
            neighbor[0] - 0.1 > neighbor[1] - 0.1 && neighbor[1] - 0.1 > neighbor[2] - 0.1,
            "halation bleed must be warm red-orange"
        );
    }
}
