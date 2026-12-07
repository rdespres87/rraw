use rraw_gpu::{
    expand_roi_with_halo, GpuContext, LruVramCache, RoiWindow, Stage5Params, Stage5Pipeline,
    Stage7Params, Stage7Pipeline,
};

#[test]
fn test_lru_vram_cache_budget_and_eviction() {
    // 10 MiB budget
    let budget_bytes = 10 * 1024 * 1024_u64;
    let mut cache = LruVramCache::new(budget_bytes);

    let photo_size_bytes = 3 * 1024 * 1024_u64; // 3 MiB per photo

    for i in 1..=5 {
        let photo_id = format!("photo_{i}");
        cache.insert_mock_photo(&photo_id, photo_size_bytes);
    }

    assert!(
        cache.current_vram_usage() <= budget_bytes,
        "VRAM cache usage must not exceed budget: {} > {}",
        cache.current_vram_usage(),
        budget_bytes
    );

    // Photos 1 and 2 should have been evicted to make room for photos 3, 4, 5 (3 * 3 = 9 MiB <= 10 MiB)
    assert!(!cache.contains("photo_1"));
    assert!(!cache.contains("photo_2"));
    assert!(cache.contains("photo_3"));
    assert!(cache.contains("photo_4"));
    assert!(cache.contains("photo_5"));
}

#[test]
fn test_roi_scrubbing_with_halo() {
    let image_width = 200_u32;
    let image_height = 200_u32;

    let roi = RoiWindow {
        x: 50,
        y: 50,
        width: 100,
        height: 100,
    };

    let halo_px = 32_u32;
    let expanded = expand_roi_with_halo(&roi, halo_px, image_width, image_height);

    assert_eq!(expanded.x, 18);
    assert_eq!(expanded.y, 18);
    assert_eq!(expanded.width, 164);
    assert_eq!(expanded.height, 164);

    // Corner test: clamped to (0, 0)
    let corner_roi = RoiWindow {
        x: 10,
        y: 10,
        width: 50,
        height: 50,
    };
    let corner_expanded = expand_roi_with_halo(&corner_roi, halo_px, image_width, image_height);
    assert_eq!(corner_expanded.x, 0);
    assert_eq!(corner_expanded.y, 0);
    assert_eq!(corner_expanded.width, 92);
    assert_eq!(corner_expanded.height, 92);
}

#[test]
fn test_scale_invariance_rmse_between_levels() {
    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Skipping GPU test (no adapter available): {e}");
            return;
        }
    };

    let pipeline_res = Stage5Pipeline::new(&ctx);
    assert!(pipeline_res.is_ok());
    let pipeline = match pipeline_res {
        Ok(p) => p,
        Err(_) => return,
    };

    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;
    let mut rgb_in = vec![0.5_f32; count * 3];

    // Introduce high-contrast gradient
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 3) as usize;
            let val = (x as f32 / width as f32) * 0.8 + 0.1;
            rgb_in[idx] = val;
            rgb_in[idx + 1] = val;
            rgb_in[idx + 2] = val;
        }
    }

    let params_l0 = Stage5Params {
        width,
        height,
        mipmap_level: 0,
        base_octaves: 6,
        local_contrast_strength: 0.2,
        tone_curves_lut: None,
        clut_3d: None,
        clut_3d_strength: 1.0,
        smart_lighting_shadow_lift: 0.0,
        smart_lighting_highlight_compression: 0.0,
        color_balance: rraw_core::ColorBalanceParams::default(),
        hsl_color: rraw_core::HslColorGradingParams::neutral(),
        local_detail: rraw_core::LocalDetailParams::neutral(),
        grain_halation: rraw_core::GrainHalationParams::neutral(),
        tone_equalizer: rraw_core::ToneEqualizerParams::neutral(),
    };

    let params_l2 = Stage5Params {
        width,
        height,
        mipmap_level: 2,
        base_octaves: 6,
        local_contrast_strength: 0.2,
        tone_curves_lut: None,
        clut_3d: None,
        clut_3d_strength: 1.0,
        smart_lighting_shadow_lift: 0.0,
        smart_lighting_highlight_compression: 0.0,
        color_balance: rraw_core::ColorBalanceParams::default(),
        hsl_color: rraw_core::HslColorGradingParams::neutral(),
        local_detail: rraw_core::LocalDetailParams::neutral(),
        grain_halation: rraw_core::GrainHalationParams::neutral(),
        tone_equalizer: rraw_core::ToneEqualizerParams::neutral(),
    };

    let res_l0 = pipeline.execute(&ctx, &rgb_in, &params_l0);
    assert!(res_l0.is_ok());
    let out_l0 = match res_l0 {
        Ok(res) => res,
        Err(_) => return,
    };

    let res_l2 = pipeline.execute(&ctx, &rgb_in, &params_l2);
    assert!(res_l2.is_ok());
    let out_l2 = match res_l2 {
        Ok(res) => res,
        Err(_) => return,
    };

    assert_eq!(out_l0.len(), count * 3);
    assert_eq!(out_l2.len(), count * 3);

    // Compute RMSE between L0 and L2
    let mut sse = 0.0_f64;
    for i in 0..(count * 3) {
        let diff = (out_l0[i] - out_l2[i]) as f64;
        sse += diff * diff;
    }
    let rmse = (sse / (count * 3) as f64).sqrt();

    assert!(
        rmse < 0.005,
        "Scale-invariance RMSE between L=0 and L=2 must be < 0.5% (measured: {:.4}%)",
        rmse * 100.0
    );
}

#[test]
fn test_gpu_histogram_and_clipping_reduction() {
    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Skipping GPU test (no adapter available): {e}");
            return;
        }
    };

    let pipeline_res = Stage7Pipeline::new(&ctx);
    assert!(pipeline_res.is_ok());
    let pipeline = match pipeline_res {
        Ok(p) => p,
        Err(_) => return,
    };

    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;
    let mut rgb_in = vec![0.5_f32; count * 3];

    // Ramp with some clipped values above 1.0 (into headroom H = 2.0)
    for i in 0..count {
        let val = (i as f32 / count as f32) * 2.5; // goes up to 2.5 (clipped above H=2.0)
        rgb_in[i * 3] = val;
        rgb_in[i * 3 + 1] = val;
        rgb_in[i * 3 + 2] = val;
    }

    let params = Stage7Params {
        width,
        height,
        headroom: 2.0,
    };

    let res7 = pipeline.execute(&ctx, &rgb_in, &params);
    assert!(res7.is_ok());
    let (display_rgb, histogram, has_clipping) = match res7 {
        Ok(res) => res,
        Err(_) => return,
    };

    assert_eq!(display_rgb.len(), count * 3);
    assert_eq!(histogram.len(), 256);
    assert!(
        has_clipping,
        "Clipping alert should be triggered for values above headroom H=2.0"
    );

    let total_hist_samples: u32 = histogram.iter().sum();
    assert_eq!(total_hist_samples, count as u32);
}

#[test]
fn test_stage5_gpu_tone_curves_matches_cpu_reference() {
    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Skipping GPU test (no adapter available): {e}");
            return;
        }
    };

    let pipeline_res = Stage5Pipeline::new(&ctx);
    assert!(pipeline_res.is_ok());
    let pipeline = match pipeline_res {
        Ok(p) => p,
        Err(_) => return,
    };

    let width = 32_u32;
    let height = 32_u32;
    let count = (width * height) as usize;
    let mut rgb_in = vec![0.0_f32; count * 3];

    for i in 0..count {
        let t = i as f32 / count as f32;
        rgb_in[i * 3] = t;
        rgb_in[i * 3 + 1] = t * 0.8;
        rgb_in[i * 3 + 2] = (1.0 - t).max(0.0);
    }

    // Create an S-curve contrast recipe
    let mut recipe = rraw_core::curves::ToneCurvesRecipe::default();
    if let Ok(p1) = rraw_core::curves::CurvePoint::new(0.25, 0.15) {
        recipe.combined_rgb.add_point(p1);
    }
    if let Ok(p2) = rraw_core::curves::CurvePoint::new(0.75, 0.85) {
        recipe.combined_rgb.add_point(p2);
    }
    let lut = rraw_color::curves::generate_1d_lut_1024(&recipe);

    // Compute CPU reference
    let mut cpu_out = vec![0.0_f32; count * 3];
    for i in 0..count {
        let in_pix = glam::Vec3::new(rgb_in[i * 3], rgb_in[i * 3 + 1], rgb_in[i * 3 + 2]);
        let out_pix = rraw_color::curves::apply_tone_curves_lut(in_pix, &lut);
        cpu_out[i * 3] = out_pix.x;
        cpu_out[i * 3 + 1] = out_pix.y;
        cpu_out[i * 3 + 2] = out_pix.z;
    }

    // Execute GPU with local_contrast_strength = 0.0 to isolate tone curves
    let params = Stage5Params {
        width,
        height,
        mipmap_level: 0,
        base_octaves: 0,
        local_contrast_strength: 0.0,
        tone_curves_lut: Some(lut),
        clut_3d: None,
        clut_3d_strength: 1.0,
        smart_lighting_shadow_lift: 0.0,
        smart_lighting_highlight_compression: 0.0,
        color_balance: rraw_core::ColorBalanceParams::default(),
        hsl_color: rraw_core::HslColorGradingParams::neutral(),
        local_detail: rraw_core::LocalDetailParams::neutral(),
        grain_halation: rraw_core::GrainHalationParams::neutral(),
        tone_equalizer: rraw_core::ToneEqualizerParams::neutral(),
    };

    let gpu_res = pipeline.execute(&ctx, &rgb_in, &params);
    assert!(gpu_res.is_ok());
    let gpu_out = match gpu_res {
        Ok(res) => res,
        Err(_) => return,
    };

    assert_eq!(gpu_out.len(), count * 3);

    // Verify GPU and CPU match within float tolerance (< 1e-4 RMSE)
    let mut sse = 0.0_f64;
    for i in 0..(count * 3) {
        let diff = (gpu_out[i] - cpu_out[i]) as f64;
        sse += diff * diff;
    }
    let rmse = (sse / (count * 3) as f64).sqrt();
    assert!(
        rmse < 1e-4,
        "GPU vs CPU tone curve RMSE must be < 1e-4 (measured: {rmse:e})"
    );
}

#[test]
fn test_stage5_gpu_3d_clut_matches_cpu_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Skipping GPU test (no adapter available): {e}");
            return Ok(());
        }
    };

    let pipeline_res = Stage5Pipeline::new(&ctx);
    assert!(pipeline_res.is_ok());
    let pipeline = match pipeline_res {
        Ok(p) => p,
        Err(_) => return Ok(()),
    };

    let width = 32_u32;
    let height = 32_u32;
    let count = (width * height) as usize;
    let mut rgb_in = vec![0.0_f32; count * 3];

    for i in 0..count {
        let u = (i % width as usize) as f32 / (width as f32 - 1.0);
        let v = (i / width as usize) as f32 / (height as f32 - 1.0);
        rgb_in[i * 3] = u;
        rgb_in[i * 3 + 1] = v;
        rgb_in[i * 3 + 2] = (1.0 - u * 0.5 - v * 0.5).clamp(0.0, 1.0);
    }

    // Generate a 17x17x17 Classic Chrome 3D CLUT
    let clut = rraw_color::ColorLut3d::generate_film_profile(
        rraw_color::FilmSimulationProfile::ClassicChrome,
        17,
    )?;

    // Compute CPU reference using trilinear interpolation
    let mut cpu_out = vec![0.0_f32; count * 3];
    for i in 0..count {
        let in_pix = glam::Vec3::new(rgb_in[i * 3], rgb_in[i * 3 + 1], rgb_in[i * 3 + 2]);
        let out_pix = clut.sample_trilinear(in_pix);
        cpu_out[i * 3] = out_pix.x;
        cpu_out[i * 3 + 1] = out_pix.y;
        cpu_out[i * 3 + 2] = out_pix.z;
    }

    // Execute GPU with local_contrast_strength = 0.0 to isolate 3D CLUT
    let params = Stage5Params::new(width, height, 0, 0, 0.0).with_clut_3d(clut.clone(), 1.0);

    let gpu_res = pipeline.execute(&ctx, &rgb_in, &params);
    assert!(gpu_res.is_ok());
    let gpu_out = match gpu_res {
        Ok(res) => res,
        Err(_) => return Ok(()),
    };

    assert_eq!(gpu_out.len(), count * 3);

    // Verify GPU and CPU match within float tolerance (< 2e-3 RMSE due to half-float precision)
    let mut sse = 0.0_f64;
    for i in 0..(count * 3) {
        let diff = (gpu_out[i] - cpu_out[i]) as f64;
        sse += diff * diff;
    }
    let rmse = (sse / (count * 3) as f64).sqrt();
    assert!(
        rmse < 2e-3,
        "GPU vs CPU 3D CLUT RMSE must be < 2e-3 (measured: {rmse:e})"
    );

    // Test with strength = 0.5 (blended 50%)
    let params_half = Stage5Params::new(width, height, 0, 0, 0.0).with_clut_3d(clut, 0.5);
    let gpu_half = pipeline.execute(&ctx, &rgb_in, &params_half)?;
    for i in 0..(count * 3) {
        let expected = rgb_in[i] * 0.5 + cpu_out[i] * 0.5;
        let diff = (gpu_half[i] - expected).abs();
        assert!(
            diff < 3e-3,
            "Index {i}: diff {diff} exceeds tolerance at 50% blend"
        );
    }

    Ok(())
}

#[test]
fn test_stage5_gpu_smart_lighting_scale_invariance_and_chromaticity(
) -> Result<(), rraw_gpu::GpuError> {
    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };

    let pipeline = match Stage5Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(_) => return Ok(()),
    };

    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;

    let mut rgb_in = vec![0.0_f32; count * 3];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 3) as usize;
            // Ramp with distinct non-neutral R, G, B channels
            let t = (x as f32 / width as f32) * 0.9 + 0.05;
            rgb_in[idx] = t * 1.2;
            rgb_in[idx + 1] = t * 0.9;
            rgb_in[idx + 2] = t * 0.6;
        }
    }

    // Test scale-invariance L=0 vs L=2 with smart lighting active
    let params_l0 = Stage5Params::new(width, height, 0, 6, 0.2).with_smart_lighting(0.5, 0.4);
    let params_l2 = Stage5Params::new(width, height, 2, 6, 0.2).with_smart_lighting(0.5, 0.4);

    let out_l0 = pipeline.execute(&ctx, &rgb_in, &params_l0)?;
    let out_l2 = pipeline.execute(&ctx, &rgb_in, &params_l2)?;

    // Chromaticity check on out_l0: R/G and B/G ratios preserved within 2e-3
    for i in 0..count {
        let r_in = rgb_in[i * 3];
        let g_in = rgb_in[i * 3 + 1];
        let b_in = rgb_in[i * 3 + 2];
        let r_out = out_l0[i * 3];
        let g_out = out_l0[i * 3 + 1];
        let b_out = out_l0[i * 3 + 2];

        if g_in > 1e-4 && g_out > 1e-4 {
            let in_rg = r_in / g_in;
            let out_rg = r_out / g_out;
            assert!(
                (in_rg - out_rg).abs() < 2e-3,
                "Chromaticity R/G shift at pixel {i}"
            );

            let in_bg = b_in / g_in;
            let out_bg = b_out / g_out;
            assert!(
                (in_bg - out_bg).abs() < 2e-3,
                "Chromaticity B/G shift at pixel {i}"
            );
        }
    }

    // Scale-invariance RMSE check
    let mut sse = 0.0_f64;
    for i in 0..(count * 3) {
        let diff = (out_l0[i] - out_l2[i]) as f64;
        sse += diff * diff;
    }
    let rmse = (sse / (count * 3) as f64).sqrt();
    assert!(
        rmse < 0.015,
        "Scale-invariance RMSE must be < 1.5% (measured: {rmse})"
    );

    Ok(())
}

#[test]
fn stage5_color_balance_acescg_gpu_cpu_parity_and_nan_safety(
) -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Stage5Pipeline::new(&ctx)?;

    let mut rgb_in = vec![0.0f32; 48];
    rgb_in[0..3].copy_from_slice(&[-0.25, 0.0, 0.5]);
    rgb_in[3..6].copy_from_slice(&[0.0, -0.1, 1.5]);
    for i in 2..16 {
        let t = (i - 2) as f32 / 13.0;
        let v = 0.05 + t * 0.90;
        rgb_in[i * 3] = v;
        rgb_in[i * 3 + 1] = v;
        rgb_in[i * 3 + 2] = v;
    }

    let cb = rraw_core::ColorBalanceParams {
        shadows: rraw_core::ColorBalanceWheel {
            hue_deg: 220.0,
            chroma: 0.35,
            luma: -0.15,
        },
        midtones: rraw_core::ColorBalanceWheel {
            hue_deg: 40.0,
            chroma: 0.4,
            luma: 0.2,
        },
        highlights: rraw_core::ColorBalanceWheel {
            hue_deg: 110.0,
            chroma: 0.25,
            luma: 0.15,
        },
    };

    let params = Stage5Params::new(4, 4, 0, 0, 0.0).with_color_balance(cb);
    let rgb_out = pipeline.execute(&ctx, &rgb_in, &params)?;

    for &v in &rgb_out {
        assert!(v.is_finite(), "non-finite value in Stage5 output: {v}");
    }

    for p in 0..16 {
        let px_in = [rgb_in[p * 3], rgb_in[p * 3 + 1], rgb_in[p * 3 + 2]];
        let expected = rraw_core::apply_color_balance_acescg(px_in, &cb);
        for c in 0..3 {
            let gpu = rgb_out[p * 3 + c];
            let cpu = expected[c].max(0.0);
            assert!(
                (gpu - cpu).abs() < 1e-4,
                "pixel {p} ch {c}: gpu={gpu} cpu={cpu} diff={}",
                (gpu - cpu).abs()
            );
        }
    }

    Ok(())
}

#[test]
fn stage5_hsl_and_point_color_gpu_cpu_parity_colorchecker_24(
) -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Stage5Pipeline::new(&ctx)?;

    // 24 ColorChecker-like ACEScg patches + 8 synthetic gradient/edge patches (8x4 = 32 pixels).
    let mut rgb_in = Vec::with_capacity(32 * 3);
    for idx in 0..24 {
        let phase = (idx as f32) * 0.27;
        rgb_in.push(0.05 + 0.7 * (0.5 + 0.5 * phase.sin()));
        rgb_in.push(0.05 + 0.7 * (0.5 + 0.5 * (phase + 2.094).sin()));
        rgb_in.push(0.05 + 0.7 * (0.5 + 0.5 * (phase + 4.188).sin()));
    }
    for idx in 0..8 {
        let t = (idx as f32) / 7.0;
        rgb_in.push(t * 0.9);
        rgb_in.push(t * 0.45);
        rgb_in.push(t * 0.15);
    }

    let mut hsl = rraw_core::HslColorGradingParams::neutral();
    hsl.bands[0].hue_shift = 0.25;
    hsl.bands[3].saturation = 0.45;
    hsl.bands[5].luminance = -0.3;
    hsl.point_color = rraw_core::PointColorParams {
        enabled: true,
        target_hue_deg: 210.0,
        target_sat: 0.65,
        target_luma: 0.35,
        hue_range: 0.2,
        sat_range: 0.4,
        luma_range: 0.4,
        hue_shift: -0.2,
        sat_shift: 0.35,
        luma_shift: 0.1,
    };

    let params = Stage5Params::new(8, 4, 0, 0, 0.0).with_hsl_color(hsl);
    let rgb_out = pipeline.execute(&ctx, &rgb_in, &params)?;

    for &v in &rgb_out {
        assert!(v.is_finite() && v >= 0.0, "invalid Stage5 HSL output: {v}");
    }
    for p in 0..32 {
        let px = [rgb_in[p * 3], rgb_in[p * 3 + 1], rgb_in[p * 3 + 2]];
        let cpu = rraw_core::apply_hsl_color_acescg(px, &hsl);
        for c in 0..3 {
            let gpu = rgb_out[p * 3 + c];
            assert!(
                (gpu - cpu[c]).abs() < 1e-4,
                "HSL parity mismatch at pixel {p} ch {c}: gpu={gpu} cpu={}",
                cpu[c]
            );
        }
    }
    Ok(())
}

#[test]
fn stage5_local_detail_uniform_dehaze_parity_and_perf() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Stage5Pipeline::new(&ctx)?;

    let detail = rraw_core::LocalDetailParams {
        micro_detail: 0.5,
        texture: 0.4,
        clarity: -0.25,
        dehaze: 0.35,
    };
    let hsl = rraw_core::HslColorGradingParams::neutral();

    // Uniform 8x8 patch: detail_micro = 0, detail_fine = 0, detail_mid = 0, base_rgb = px -> exact dehaze parity.
    let mut small_in = Vec::with_capacity(64 * 3);
    for _ in 0..64 {
        small_in.extend_from_slice(&[0.32, 0.28, 0.22]);
    }
    let small_params = Stage5Params::new(8, 8, 0, 0, 0.0).with_local_detail(detail);
    let small_out = pipeline.execute(&ctx, &small_in, &small_params)?;
    let expected = rraw_core::apply_local_detail_acescg(
        [0.32, 0.28, 0.22],
        [0.0; 3],
        [0.0; 3],
        [0.0; 3],
        [0.32, 0.28, 0.22],
        &detail,
    );
    for c in 0..3 {
        assert!((small_out[c] - expected[c]).abs() < 1e-4);
    }

    // Non-uniform 8x8 impulse patch: verifies k=0 micro_detail GPU output matches soft-knee formula.
    let mut impulse_in = vec![0.4f32; 64 * 3];
    let center_idx = (3 * 8 + 3) * 3;
    impulse_in[center_idx] = 0.52;
    impulse_in[center_idx + 1] = 0.52;
    impulse_in[center_idx + 2] = 0.52;
    let micro_only = rraw_core::LocalDetailParams {
        micro_detail: 0.85,
        ..rraw_core::LocalDetailParams::neutral()
    };
    let micro_params = Stage5Params::new(8, 8, 0, 0, 0.0).with_local_detail(micro_only);
    let micro_out = pipeline.execute(&ctx, &impulse_in, &micro_params)?;
    // 5-tap cross blur at (3,3): (4 * 0.4 + 4 * 0.52) / 8 = 0.46 -> detail_micro = 0.52 - 0.46 = 0.06
    let expected_micro = rraw_core::apply_local_detail_acescg(
        [0.52, 0.52, 0.52],
        [0.06; 3],
        [0.06; 3],
        [0.0; 3],
        [0.4; 3],
        &micro_only,
    );
    for c in 0..3 {
        assert!((micro_out[center_idx + c] - expected_micro[c]).abs() < 1e-4);
    }

    // Performance check on 512x512 frame (warmed up).
    let w = 512u32;
    let h = 512u32;
    let large_in = vec![0.25f32; (w * h * 3) as usize];
    let large_params = Stage5Params::new(w, h, 0, 5, 0.2)
        .with_local_detail(detail)
        .with_hsl_color(hsl);
    let _warmup = pipeline.execute(&ctx, &large_in, &large_params)?;
    let t0 = std::time::Instant::now();
    let large_out = pipeline.execute(&ctx, &large_in, &large_params)?;
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(large_out.iter().all(|v| v.is_finite() && *v >= 0.0));
    assert!(
        elapsed_ms < 50.0,
        "Stage 5 512x512 took {elapsed_ms:.2} ms (unexpected regression)"
    );
    Ok(())
}

#[test]
fn stage5_tone_equalizer_acescg_gpu_cpu_parity_and_nan_safety(
) -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Stage5Pipeline::new(&ctx)?;

    // 4x4 uniform-luma patches across the EV range from -7.5 EV to -0.5 EV.
    let mut rgb_in = Vec::with_capacity(16 * 3);
    for i in 0..16 {
        let ev = -7.5 + (i as f32) * 0.5;
        let v = ev.exp2();
        rgb_in.extend_from_slice(&[v, v, v]);
    }

    let te = rraw_core::ToneEqualizerParams {
        enabled: true,
        bands_ev: [1.2, 0.8, 0.4, 0.0, -0.3, -0.6, -1.0, -1.5],
        smoothing: 0.0,
    };

    let params = Stage5Params::new(4, 4, 0, 0, 0.0).with_tone_equalizer(te);
    let rgb_out = pipeline.execute(&ctx, &rgb_in, &params)?;

    for &v in &rgb_out {
        assert!(v.is_finite() && v >= 0.0, "invalid Stage5 output: {v}");
    }

    for p in 0..16 {
        let px_in = [rgb_in[p * 3], rgb_in[p * 3 + 1], rgb_in[p * 3 + 2]];
        let luma = 0.2722287 * px_in[0] + 0.6740818 * px_in[1] + 0.0536895 * px_in[2];
        let expected = rraw_core::apply_tone_equalizer_acescg(px_in, luma, &te);
        for c in 0..3 {
            let gpu = rgb_out[p * 3 + c];
            let cpu = expected[c];
            assert!(
                (gpu - cpu).abs() < 1e-4,
                "pixel {p} ch {c}: gpu={gpu} cpu={cpu} diff={}",
                (gpu - cpu).abs()
            );
        }
    }

    Ok(())
}
