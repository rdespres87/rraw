#![forbid(unsafe_code)]

use rraw_core::{SpotMode, SpotPatch};
use rraw_gpu::{
    execute_stages5_to_7_fused_with_workspace, FusedPreviewRequest, FusedWorkspace, GpuContext,
    SpotParams, SpotPipeline, Stage5Pipeline, Stage6Pipeline, Stage7Params, Stage7Pipeline,
};

#[test]
fn spot_clone_replaces_target_with_source_color() -> Result<(), Box<dyn std::error::Error>> {
    let Ok(ctx) = GpuContext::new_headless() else {
        return Ok(());
    };

    let mut img = vec![0.18_f32; 32 * 32 * 3];
    for y in 4..12 {
        for x in 4..12 {
            let i = (y * 32 + x) * 3;
            img[i] = 0.9;
            img[i + 1] = 0.2;
            img[i + 2] = 0.1;
        }
    }

    let spot_pipe = SpotPipeline::new(&ctx)?;
    let s5 = Stage5Pipeline::new(&ctx)?;
    let s6 = Stage6Pipeline::new(&ctx)?;
    let s7 = Stage7Pipeline::new(&ctx)?;
    let mut ws = FusedWorkspace::new();

    let spot = SpotPatch {
        id: "c1".into(),
        target_uv: [0.75, 0.75],
        source_uv: [0.25, 0.25],
        radius: 0.12,
        feather: 0.0,
        mode: SpotMode::Clone,
        enabled: true,
    };
    let spot_params = SpotParams {
        width: 32,
        height: 32,
        spots: vec![spot],
    };

    let req = FusedPreviewRequest {
        linear_rgb: &img,
        stage_spots: Some((&spot_pipe, &spot_params)),
        stage5: None,
        stage6: None,
        stage7: Stage7Params {
            width: 32,
            height: 32,
            headroom: 1.0,
        },
    };
    let out = execute_stages5_to_7_fused_with_workspace(&mut ws, &ctx, &s5, &s6, &s7, &req)?;

    let ti = (24 * 32 + 24) * 3;
    assert!(out.drt_rgb[ti] > out.drt_rgb[ti + 1]);
    assert!(out.drt_rgb[ti] > out.drt_rgb[ti + 2]);
    assert!((out.drt_rgb[0] - out.drt_rgb[1]).abs() < 0.01);
    Ok(())
}

#[test]
fn spot_heal_adapts_luminance_to_target_neighborhood() -> Result<(), Box<dyn std::error::Error>> {
    let Ok(ctx) = GpuContext::new_headless() else {
        return Ok(());
    };

    let mut img = vec![0.0_f32; 32 * 32 * 3];
    for y in 0..32 {
        for x in 0..32 {
            let i = (y * 32 + x) * 3;
            let v = if x < 16 { 0.4 } else { 0.1 };
            img[i] = v;
            img[i + 1] = v;
            img[i + 2] = v;
        }
    }
    let di = (24 * 32 + 24) * 3;
    img[di] = 0.9;
    img[di + 1] = 0.9;
    img[di + 2] = 0.9;

    let spot_pipe = SpotPipeline::new(&ctx)?;
    let s5 = Stage5Pipeline::new(&ctx)?;
    let s6 = Stage6Pipeline::new(&ctx)?;
    let s7 = Stage7Pipeline::new(&ctx)?;
    let mut ws = FusedWorkspace::new();

    let spot = SpotPatch {
        id: "h1".into(),
        target_uv: [0.75, 0.75],
        source_uv: [0.25, 0.25],
        radius: 0.08,
        feather: 0.3,
        mode: SpotMode::Heal,
        enabled: true,
    };
    let spot_params = SpotParams {
        width: 32,
        height: 32,
        spots: vec![spot],
    };

    let req = FusedPreviewRequest {
        linear_rgb: &img,
        stage_spots: Some((&spot_pipe, &spot_params)),
        stage5: None,
        stage6: None,
        stage7: Stage7Params {
            width: 32,
            height: 32,
            headroom: 1.0,
        },
    };
    let out = execute_stages5_to_7_fused_with_workspace(&mut ws, &ctx, &s5, &s6, &s7, &req)?;

    let ti = (24 * 32 + 24) * 3;
    assert!(
        out.drt_rgb[ti] < 0.25,
        "expected healed pixel < 0.25, got {}",
        out.drt_rgb[ti]
    );
    Ok(())
}
