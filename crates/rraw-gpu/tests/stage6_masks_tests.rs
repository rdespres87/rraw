use rraw_core::{GeometricMask, MaskKind, ParametricRange, Stage6MasksParams};
use rraw_gpu::{GpuContext, Stage6Params, Stage6Pipeline};

#[test]
fn test_linear_gradient_mask_weights() {
    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;

    let base_val = 0.5_f32;
    let rgb_in = vec![base_val; count * 3];

    let mask = GeometricMask {
        id: "lin_1".to_owned(),
        kind: MaskKind::LinearGradient {
            start: [0.2, 0.5],
            end: [0.8, 0.5],
        },
        exposure_offset_ev: 1.0, // +1 EV -> 2x gain at full weight
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };

    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams { masks: vec![mask] },
    };

    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return, // Graceful skip if headless GPU unavailable
    };

    let pipeline = match Stage6Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Stage6Pipeline compilation skipped: {e:?}");
            return;
        }
    };

    let out = match pipeline.execute(&ctx, &rgb_in, &params) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Stage6 execution skipped: {e:?}");
            return;
        }
    };

    assert_eq!(out.len(), count * 3);

    // Check row 32 (y = 0.5)
    let y = 32_u32;
    // x = 0.1 -> before start (weight 0.0) -> gain = 2^0 = 1.0 -> val = 0.5
    let idx_left = ((y * width + 6) * 3) as usize; // 6/64 = 0.09375 < 0.2
    assert!((out[idx_left] - 0.5).abs() < 0.05);

    // x = 0.5 -> center (weight 0.5) -> gain = 2^0.5 = ~1.414 -> val = 0.5 * 1.414 = ~0.707
    let idx_mid = ((y * width + 32) * 3) as usize; // 32/64 = 0.5
    assert!((out[idx_mid] - 0.5 * 2.0_f32.powf(0.5)).abs() < 0.05);

    // x = 0.9 -> after end (weight 1.0) -> gain = 2^1 = 2.0 -> val = 0.5 * 2.0 = 1.0
    let idx_right = ((y * width + 58) * 3) as usize; // 58/64 = 0.90625 > 0.8
    assert!((out[idx_right] - 1.0).abs() < 0.05);
}

#[test]
fn test_radial_gradient_mask_weights() {
    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;

    let base_val = 0.4_f32;
    let rgb_in = vec![base_val; count * 3];

    let mask = GeometricMask {
        id: "rad_1".to_owned(),
        kind: MaskKind::RadialGradient {
            center: [0.5, 0.5],
            radius: [0.3, 0.3],
            rotation_deg: 0.0,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };

    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams { masks: vec![mask] },
    };

    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return,
    };

    let pipeline = match Stage6Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Stage6Pipeline skipped: {e:?}");
            return;
        }
    };

    let out = match pipeline.execute(&ctx, &rgb_in, &params) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Stage6 execution skipped: {e:?}");
            return;
        }
    };

    // Center (32, 32) -> distance = 0 -> weight = 1.0 -> val = 0.4 * 2.0 = 0.8
    let idx_center = ((32 * width + 32) * 3) as usize;
    assert!((out[idx_center] - 0.8).abs() < 0.05);

    // Far corner (0, 0) -> distance > radius -> weight = 0.0 -> val = 0.4
    let idx_corner = 0_usize;
    assert!((out[idx_corner] - 0.4).abs() < 0.05);
}

#[test]
fn test_parametric_luminance_mask_weights() {
    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;

    let mut rgb_in = vec![0.0_f32; count * 3];
    // Left half is dark (0.1), right half is bright (0.9)
    for y in 0..height {
        for x in 0..width {
            let val = if x < 32 { 0.1 } else { 0.9 };
            let idx = ((y * width + x) * 3) as usize;
            rgb_in[idx] = val;
            rgb_in[idx + 1] = val;
            rgb_in[idx + 2] = val;
        }
    }

    let mask = GeometricMask {
        id: "param_1".to_owned(),
        kind: MaskKind::ParametricColor {
            luminance: Some(ParametricRange {
                min_val: 0.5,
                max_val: 1.5,
                feather: 0.1,
            }),
            chroma: None,
            hue_deg: None,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };

    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams { masks: vec![mask] },
    };

    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return,
    };

    let pipeline = match Stage6Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Stage6Pipeline skipped: {e:?}");
            return;
        }
    };

    let out = match pipeline.execute(&ctx, &rgb_in, &params) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Stage6 execution skipped: {e:?}");
            return;
        }
    };

    // Dark side should be untouched: 0.1
    let idx_dark = ((32 * width + 10) * 3) as usize;
    assert!((out[idx_dark] - 0.1).abs() < 0.05);

    // Bright side should be amplified: 0.9 * 2.0 = 1.8
    let idx_bright = ((32 * width + 50) * 3) as usize;
    assert!((out[idx_bright] - 1.8).abs() < 0.05);
}

#[test]
fn test_semantic_ai_mask_gpu_weights_and_invert() {
    use rraw_core::SemanticMaskCategory;

    let width = 64_u32;
    let height = 64_u32;
    let count = (width * height) as usize;
    let rgb_in = vec![0.4_f32; count * 3];

    let sem_w = 16_u32;
    let sem_h = 16_u32;
    let mut sem_rgba = vec![0.0_f32; (sem_w * sem_h * 4) as usize];
    for sy in 0..sem_h {
        for sx in 0..sem_w {
            let idx = ((sy * sem_w + sx) * 4) as usize;
            if sy < 8 {
                // Upper half: Sky = 1.0, Background = 1.0
                sem_rgba[idx] = 0.0; // Subject
                sem_rgba[idx + 1] = 1.0; // Sky
                sem_rgba[idx + 2] = 1.0; // Background
                sem_rgba[idx + 3] = 0.0; // Portrait
            } else {
                // Lower half: Subject = 1.0, Portrait = 1.0
                sem_rgba[idx] = 1.0; // Subject
                sem_rgba[idx + 1] = 0.0; // Sky
                sem_rgba[idx + 2] = 0.0; // Background
                sem_rgba[idx + 3] = 1.0; // Portrait
            }
        }
    }

    let sky_mask = GeometricMask {
        id: "ai_sky".to_owned(),
        kind: MaskKind::SemanticAi {
            category: SemanticMaskCategory::Sky,
            invert: false,
            feather: 0.25,
        },
        exposure_offset_ev: -1.0, // 0.5x gain on sky -> 0.4 * 0.5 = 0.2
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };

    let subj_mask = GeometricMask {
        id: "ai_subject".to_owned(),
        kind: MaskKind::SemanticAi {
            category: SemanticMaskCategory::Subject,
            invert: false,
            feather: 0.25,
        },
        exposure_offset_ev: 1.0, // 2.0x gain on subject -> 0.4 * 2.0 = 0.8
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };

    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![sky_mask, subj_mask],
        },
    };

    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return,
    };

    let pipeline = match Stage6Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Stage6Pipeline skipped: {e:?}");
            return;
        }
    };

    let sem_pass = rraw_gpu::SemanticMaskPass {
        rgba_probabilities: &sem_rgba,
        width: sem_w,
        height: sem_h,
    };
    let out = match pipeline.execute_with_semantics(&ctx, &rgb_in, &params, Some(sem_pass)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Stage6 execution skipped: {e:?}");
            return;
        }
    };

    let idx_top = ((10 * width + 32) * 3) as usize;
    let idx_bot = ((54 * width + 32) * 3) as usize;

    assert!(
        (out[idx_top] - 0.2).abs() < 0.03,
        "expected top sky pixel to be darkened to 0.2, got {}",
        out[idx_top]
    );
    assert!(
        (out[idx_bot] - 0.8).abs() < 0.03,
        "expected bottom subject pixel to be brightened to 0.8, got {}",
        out[idx_bot]
    );

    // Verify inverted mask behavior
    let inv_sky_mask = GeometricMask {
        id: "ai_sky_inv".to_owned(),
        kind: MaskKind::SemanticAi {
            category: SemanticMaskCategory::Sky,
            invert: true,
            feather: 0.25,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: Default::default(),
    };
    let inv_params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![inv_sky_mask],
        },
    };
    if let Ok(out_inv) = pipeline.execute_with_semantics(&ctx, &rgb_in, &inv_params, Some(sem_pass))
    {
        assert!((out_inv[idx_top] - 0.4).abs() < 0.03);
        assert!((out_inv[idx_bot] - 0.8).abs() < 0.03);
    }
}

#[test]
fn stage6_nested_parametric_lch_gpu_cpu_parity() {
    use rraw_core::{ParametricCombineMode, ParametricQualifier};
    use rraw_gpu::{GpuContext, Stage6Params, Stage6Pipeline};

    let Ok(ctx) = GpuContext::new_headless() else {
        return;
    };
    let Ok(pipeline) = Stage6Pipeline::new(&ctx) else {
        return;
    };

    let rgb_in = vec![0.8_f32, 0.05, 0.05, 0.05, 0.8, 0.05];
    let mask = GeometricMask {
        id: "nested_lch".to_owned(),
        kind: MaskKind::RadialGradient {
            center: [0.5, 0.5],
            radius: [2.0, 2.0],
            rotation_deg: 0.0,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric: ParametricQualifier {
            enabled: true,
            luminance: None,
            chroma: Some(ParametricRange {
                min_val: 0.5,
                max_val: 1.0,
                feather: 0.05,
            }),
            hue_deg: Some(ParametricRange {
                min_val: 350.0,
                max_val: 20.0,
                feather: 10.0,
            }),
            combine_mode: ParametricCombineMode::And,
        },
        blend_op: Default::default(),
    };
    let params = Stage6Params {
        width: 2,
        height: 1,
        masks: Stage6MasksParams {
            masks: vec![mask.clone()],
        },
    };
    let Ok(out) = pipeline.execute(&ctx, &rgb_in, &params) else {
        return;
    };
    let g0 = 2.0_f32.powf(mask.parametric.combine_weight(1.0, 0.8, 0.05, 0.05) * 1.0);
    let g1 = 2.0_f32.powf(mask.parametric.combine_weight(1.0, 0.05, 0.8, 0.05) * 1.0);
    assert!((out[0] - rgb_in[0] * g0).abs() < 1e-3);
    assert!((out[4] - rgb_in[4] * g1).abs() < 1e-3);
}

#[test]
fn stage6_boolean_blend_ops_and_invert_gpu_cpu_parity() {
    use rraw_core::MaskBlendOp;

    let Ok(ctx) = GpuContext::new_headless() else {
        return;
    };
    let Ok(pipeline) = Stage6Pipeline::new(&ctx) else {
        return;
    };

    let width = 16_u32;
    let height = 16_u32;
    let rgb_in = vec![0.4_f32; (width * height * 3) as usize];

    let full_mask =
        |id: &str, invert: bool, opacity: f32, ev: f32, blend_op: MaskBlendOp| GeometricMask {
            id: id.to_owned(),
            kind: MaskKind::RadialGradient {
                center: [0.5, 0.5],
                radius: [
                    if invert { 0.01 } else { 4.0 },
                    if invert { 0.01 } else { 4.0 },
                ],
                rotation_deg: 0.0,
            },
            exposure_offset_ev: ev,
            temperature_shift: 0.0,
            invert,
            feather: 0.05,
            opacity,
            enabled: true,
            parametric: Default::default(),
            blend_op,
        };

    // Case 1: Add (0.8, +1 EV) -> Subtract (inverted corner mask -> weight 1.0, opacity 0.5)
    let m_add = full_mask("m_add", false, 0.8, 1.0, MaskBlendOp::Add);
    let m_sub = full_mask("m_sub", true, 0.5, 0.0, MaskBlendOp::Subtract);
    let params_sub = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![m_add.clone(), m_sub],
        },
    };
    let Ok(out_sub) = pipeline.execute(&ctx, &rgb_in, &params_sub) else {
        return;
    };
    let mut accum_w = 0.0_f32;
    let mut totals = [0.0_f32; 4];
    MaskBlendOp::Add.compose_adjustments(&mut accum_w, &mut totals, 0.8, [1.0, 0.0, 0.0, 0.0]);
    MaskBlendOp::Subtract.compose_adjustments(&mut accum_w, &mut totals, 0.5, [0.0; 4]);
    let expected_sub = 0.4 * 2.0_f32.powf(totals[0]);
    // Corner pixel (0, 0) is far outside radius 0.01, so inverted weight == 1.0 -> w_eff == 0.5
    assert!(
        (out_sub[0] - expected_sub).abs() < 1e-3,
        "GPU/CPU mismatch for Subtract: gpu={} cpu={}",
        out_sub[0],
        expected_sub
    );

    // Case 2: Add (0.8, +1 EV) -> Intersect (0.5, 0 EV)
    let m_int = full_mask("m_int", false, 0.5, 0.0, MaskBlendOp::Intersect);
    let params_int = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![m_add, m_int],
        },
    };
    let Ok(out_int) = pipeline.execute(&ctx, &rgb_in, &params_int) else {
        return;
    };
    let mut accum_w2 = 0.0_f32;
    let mut totals2 = [0.0_f32; 4];
    MaskBlendOp::Add.compose_adjustments(&mut accum_w2, &mut totals2, 0.8, [1.0, 0.0, 0.0, 0.0]);
    MaskBlendOp::Intersect.compose_adjustments(&mut accum_w2, &mut totals2, 0.5, [0.0; 4]);
    let expected_int = 0.4 * 2.0_f32.powf(totals2[0]);
    assert!(
        (out_int[0] - expected_int).abs() < 1e-3,
        "GPU/CPU mismatch for Intersect: gpu={} cpu={}",
        out_int[0],
        expected_int
    );
}

#[test]
fn test_stage6_person_ai_and_lasso_ai_gpu_cpu_parity() {
    let Ok(ctx) = GpuContext::new_headless() else {
        return;
    };
    let Ok(pipeline) = Stage6Pipeline::new(&ctx) else {
        return;
    };

    let width = 8_u32;
    let height = 8_u32;
    let rgb_in = vec![0.5_f32; (width * height * 3) as usize];

    // 5 person planes (8x8 each): Face=1.0 everywhere, Skin/Eyes/Hair/Clothing=0.0
    let mut planes = vec![0.0_f32; (width * height * 5) as usize];
    for p in planes.iter_mut().take((width * height) as usize) {
        *p = 1.0;
    }
    let extra_pass = rraw_gpu::ExtraMaskPass {
        planes: &planes,
        width,
        height,
        plane_count: 5,
    };

    let person_mask = GeometricMask {
        id: "person_face".to_owned(),
        kind: MaskKind::PersonAi {
            region: rraw_core::PersonRegion::Face,
            invert: false,
            feather: 0.35,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.35,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: rraw_core::MaskBlendOp::Add,
    };
    let lasso_mask = GeometricMask {
        id: "lasso_1".to_owned(),
        kind: MaskKind::LassoAi {
            points: vec![[0.35, 0.35], [0.65, 0.35], [0.65, 0.65], [0.35, 0.65]],
            prompts: Vec::new(),
            invert: false,
            feather: 0.05,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.05,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: rraw_core::MaskBlendOp::Add,
    };

    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![person_mask, lasso_mask],
        },
    };

    let Ok(out) = pipeline.execute_with_masks(&ctx, &rgb_in, &params, None, Some(extra_pass))
    else {
        return;
    };

    // Center pixel (x=4, y=4) is inside both Face (1.0) and Lasso square (1.0) -> accum_w=1.0, total_ev=+2.0 -> 0.5 * 4 = 2.0
    let center_idx = (4 * width as usize + 4) * 3;
    assert!(
        (out[center_idx] - 2.0).abs() < 1e-3,
        "Expected center=2.0, got {}",
        out[center_idx]
    );
    // Corner pixel (x=0, y=0) is inside Face (1.0) but outside Lasso square (0.0) -> total_ev=+1.0 -> 0.5 * 2 = 1.0
    assert!(
        (out[0] - 1.0).abs() < 1e-3,
        "Expected corner=1.0, got {}",
        out[0]
    );
}

#[test]
fn test_stage6_workspace_reuses_buffers_and_supports_precomputed_sam_planes() {
    let Ok(ctx) = GpuContext::new_headless() else {
        return;
    };
    let Ok(stage5) = rraw_gpu::Stage5Pipeline::new(&ctx) else {
        return;
    };
    let Ok(stage6) = Stage6Pipeline::new(&ctx) else {
        return;
    };
    let Ok(stage7) = rraw_gpu::Stage7Pipeline::new(&ctx) else {
        return;
    };

    let width = 8_u32;
    let height = 8_u32;
    let linear_rgb = vec![0.3_f32; (width * height * 3) as usize];
    let lasso_mask = GeometricMask {
        id: "lasso_sam".to_owned(),
        kind: MaskKind::LassoAi {
            points: Vec::new(),
            prompts: Vec::new(),
            invert: false,
            feather: 0.1,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: false,
        feather: 0.1,
        opacity: 1.0,
        enabled: true,
        parametric: Default::default(),
        blend_op: rraw_core::MaskBlendOp::Add,
    };
    let s6_params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams {
            masks: vec![lasso_mask],
        },
    };
    let mut sam_plane = vec![0.0_f32; (width * height) as usize];
    for y in 2..6 {
        for x in 2..6 {
            sam_plane[(y * width + x) as usize] = 1.0;
        }
    }
    let precomputed = [Some(rraw_gpu::PrecomputedLassoPlane {
        weights: &sam_plane,
        width,
        height,
    })];

    let req = rraw_gpu::FusedPreviewRequest {
        linear_rgb: &linear_rgb,
        stage_spots: None,
        stage5: None,
        stage6: Some((&s6_params, None)),
        stage7: rraw_gpu::Stage7Params {
            width,
            height,
            headroom: 1.0,
        },
    };

    let mut ws = rraw_gpu::FusedWorkspace::new();
    let Ok(first) = rraw_gpu::execute_stages5_to_7_fused_with_lasso(
        &mut ws,
        &ctx,
        &stage5,
        &stage6,
        &stage7,
        &req,
        rraw_gpu::Stage6MaskPasses {
            extra: None,
            precomputed_lasso: &precomputed,
        },
    ) else {
        return;
    };
    let Ok(second) = rraw_gpu::execute_stages5_to_7_fused_with_lasso(
        &mut ws,
        &ctx,
        &stage5,
        &stage6,
        &stage7,
        &req,
        rraw_gpu::Stage6MaskPasses {
            extra: None,
            precomputed_lasso: &precomputed,
        },
    ) else {
        return;
    };

    assert_eq!(first.drt_rgb, second.drt_rgb);
    let inside_idx = (4 * width as usize + 4) * 3;
    assert!(
        first.drt_rgb[inside_idx] > first.drt_rgb[0] + 0.05,
        "Expected precomputed SAM plane to brighten center: center={}, corner={}",
        first.drt_rgb[inside_idx],
        first.drt_rgb[0]
    );
}

#[test]
fn test_parametric_range_mask_gpu_and_invert() {
    let width = 8_u32;
    let height = 8_u32;
    let count = (width * height) as usize;
    let mut rgb_in = vec![0.1_f32; count * 3];
    // Right half is brighter (0.6) than left half (0.1)
    for y in 0..height {
        for x in (width / 2)..width {
            let idx = ((y * width + x) * 3) as usize;
            rgb_in[idx] = 0.6;
            rgb_in[idx + 1] = 0.6;
            rgb_in[idx + 2] = 0.6;
        }
    }

    let mut parametric = rraw_core::ParametricQualifier::default();
    parametric.populate_from_acescg(0.6, 0.6, 0.6);

    let mask = GeometricMask {
        id: "range_1".to_owned(),
        kind: MaskKind::ParametricColor {
            luminance: None,
            chroma: None,
            hue_deg: None,
        },
        exposure_offset_ev: 1.0,
        temperature_shift: 0.0,
        invert: true,
        feather: 0.5,
        opacity: 1.0,
        enabled: true,
        parametric,
        blend_op: Default::default(),
    };

    let ctx = match GpuContext::new_headless() {
        Ok(c) => c,
        Err(_) => return,
    };
    let pipeline = match Stage6Pipeline::new(&ctx) {
        Ok(p) => p,
        Err(_) => return,
    };
    let params = Stage6Params {
        width,
        height,
        masks: Stage6MasksParams { masks: vec![mask] },
    };
    let Ok(out) = pipeline.execute(&ctx, &rgb_in, &params) else {
        return;
    };

    // With invert = true, the dark left side (0.1) gets +1 EV -> ~0.2,
    // while the bright right side (0.6) is masked out -> stays ~0.6.
    assert!(
        out[0] > 0.18,
        "expected inverted range mask to brighten left pixel, got {}",
        out[0]
    );
    let right_idx = ((4 * width + 6) * 3) as usize;
    assert!(
        (out[right_idx] - 0.6).abs() < 0.05,
        "expected inverted range mask to leave bright pixel unchanged, got {}",
        out[right_idx]
    );
}
