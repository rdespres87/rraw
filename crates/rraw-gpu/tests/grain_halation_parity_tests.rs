#![forbid(unsafe_code)]

use glam::Vec3;
use rraw_color::apply_grain_halation_acescg;
use rraw_color::colorchecker::delta_e_00_acescg;
use rraw_core::GrainHalationParams;
use rraw_gpu::{GpuContext, Stage5Params, Stage5Pipeline};
use std::time::Instant;

/// Verifies CPU and GPU parity (`DeltaE_00 < 0.5`) on an ACEScg luminance ramp with highlight impulse.
#[test]
fn stage5_grain_halation_cpu_gpu_parity() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let width: u32 = 64;
    let height: u32 = 32;
    let mut input: Vec<[f32; 3]> = Vec::with_capacity((width * height) as usize);

    for y in 0..height {
        for x in 0..width {
            let t = (x as f32 / (width - 1) as f32 + y as f32 / (height - 1) as f32) * 0.5;
            let lum = t * 2.5;
            input.push([lum, lum, lum]);
        }
    }

    input[(16 * width + 32) as usize] = [4.0, 4.0, 4.0];

    let params = GrainHalationParams {
        grain_amount: 45.0,
        grain_size: 35.0,
        grain_roughness: 55.0,
        halation_strength: 50.0,
        halation_threshold: 45.0,
        bloom_strength: 30.0,
        seed: 12345,
        ..GrainHalationParams::neutral()
    };

    let cpu_output = apply_grain_halation_acescg(&input, width, height, &params);
    let flat_input: Vec<f32> = input.iter().flat_map(|p| p.iter().copied()).collect();
    let stage5 = Stage5Pipeline::new(&ctx)?;
    let stage5_params = Stage5Params::new(width, height, 0, 0, 0.0).with_grain_halation(params);
    let gpu_flat = stage5.execute(&ctx, &flat_input, &stage5_params)?;

    let mut max_diff: f32 = 0.0;
    let mut max_de: f32 = 0.0;
    let (gpu_chunks, _) = gpu_flat.as_chunks::<3>();
    for (c, &g) in cpu_output.iter().zip(gpu_chunks.iter()) {
        for ch in 0..3 {
            max_diff = max_diff.max((c[ch] - g[ch]).abs());
        }
        let de = delta_e_00_acescg(Vec3::from_array(g), Vec3::from_array(*c));
        max_de = max_de.max(de);
    }

    assert!(
        max_diff < 1e-4,
        "CPU/GPU parity failed: max absolute diff = {max_diff}"
    );
    assert!(
        max_de < 0.5,
        "CPU/GPU DeltaE_00 parity failed: max DeltaE_00 = {max_de}"
    );

    Ok(())
}

/// Verifies GPU grain determinism for identical seeds and distinctness across different seeds.
#[test]
fn stage5_grain_seed_determinism_gpu() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let stage5 = Stage5Pipeline::new(&ctx)?;

    let width: u32 = 64;
    let height: u32 = 32;
    let flat_input = vec![0.5f32; (width * height * 3) as usize];

    let params_777 = GrainHalationParams {
        grain_amount: 45.0,
        grain_size: 35.0,
        grain_roughness: 55.0,
        halation_strength: 50.0,
        halation_threshold: 45.0,
        bloom_strength: 30.0,
        seed: 777,
        ..GrainHalationParams::neutral()
    };
    let params_778 = GrainHalationParams {
        seed: 778,
        ..params_777
    };

    let sp_777 = Stage5Params::new(width, height, 0, 0, 0.0).with_grain_halation(params_777);
    let out_a = stage5.execute(&ctx, &flat_input, &sp_777)?;
    let out_b = stage5.execute(&ctx, &flat_input, &sp_777)?;
    assert_eq!(
        out_a, out_b,
        "identical seed must yield bit-exact GPU output"
    );

    let sp_778 = Stage5Params::new(width, height, 0, 0, 0.0).with_grain_halation(params_778);
    let out_c = stage5.execute(&ctx, &flat_input, &sp_778)?;
    assert_ne!(
        out_a, out_c,
        "different seeds must produce distinct GPU grain"
    );

    Ok(())
}

/// Verifies Stage 5 GPU execution budget for a 1600x1066 frame with grain, halation, and bloom.
#[test]
fn stage5_grain_halation_gpu_latency_budget() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let stage5 = Stage5Pipeline::new(&ctx)?;

    let width: u32 = 1600;
    let height: u32 = 1066;
    let flat_input = vec![0.5f32; (width * height * 3) as usize];

    let params = GrainHalationParams {
        grain_amount: 45.0,
        grain_size: 35.0,
        grain_roughness: 55.0,
        halation_strength: 50.0,
        halation_threshold: 45.0,
        bloom_strength: 30.0,
        seed: 12345,
        ..GrainHalationParams::neutral()
    };
    let sp = Stage5Params::new(width, height, 0, 0, 0.0).with_grain_halation(params);

    let _ = stage5.execute(&ctx, &flat_input, &sp)?;

    let start = Instant::now();
    let _ = stage5.execute(&ctx, &flat_input, &sp)?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    // Allow headroom in debug builds or virtualized CI runners; enforce 50 ms in release on bare metal.
    let max_allowed_ms = if cfg!(debug_assertions) || std::env::var("CI").is_ok() {
        250.0
    } else {
        50.0
    };
    assert!(
        elapsed_ms < max_allowed_ms,
        "Stage 5 GPU latency too high: {elapsed_ms:.2} ms (budget {max_allowed_ms:.1} ms)"
    );

    Ok(())
}
