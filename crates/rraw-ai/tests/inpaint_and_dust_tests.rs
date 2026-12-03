use rraw_ai::{
    detect_sensor_dust_series, dust_spots_to_patches, ContextualInpainter,
    CoreMlContextualInpainter, DustDetectorConfig, DustFrame,
};
use rraw_core::{AiError, PhotoId, SpotMode, SpotPatch, Stage0Epoch, Stage0Token};

fn make_dust_frame(k: u32) -> DustFrame {
    let w = 128;
    let h = 128;
    let mut luma = vec![0.0_f32; w * h];
    let spots: &[(f32, f32, f32)] = &[(0.30, 0.40, 0.04), (0.72, 0.65, 0.035)];
    for y in 0..h {
        for x in 0..w {
            let mut v = 0.55 + 0.15 * ((x as f32 / 128.0 + k as f32 * 0.1).sin());
            for &(cx, cy, r) in spots {
                let dx = (x as f32 + 0.5) / 128.0 - cx;
                let dy = (y as f32 + 0.5) / 128.0 - cy;
                if dx.hypot(dy) <= r {
                    v -= 0.25;
                }
            }
            luma[y * w + x] = v;
        }
    }
    DustFrame {
        photo_id: format!("p{k}"),
        camera_serial: "CAM-001".to_owned(),
        aperture_f_number: 16.0,
        width: w,
        height: h,
        luma,
    }
}

fn circle_iou(gt: (f32, f32, f32), det: (f32, f32, f32), grid: usize) -> f32 {
    let (gx, gy, gr) = gt;
    let (dx, dy, dr) = det;
    let mut inter = 0.0_f32;
    let mut a = 0.0_f32;
    let mut b = 0.0_f32;
    for y in 0..grid {
        for x in 0..grid {
            let px = (x as f32 + 0.5) / grid as f32;
            let py = (y as f32 + 0.5) / grid as f32;
            let in_a = (px - gx).hypot(py - gy) <= gr;
            let in_b = (px - dx).hypot(py - dy) <= dr;
            if in_a {
                a += 1.0;
            }
            if in_b {
                b += 1.0;
            }
            if in_a && in_b {
                inter += 1.0;
            }
        }
    }
    let union = a + b - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

#[test]
fn dust_detector_finds_fixed_spots_across_10_frames_with_high_iou() -> Result<(), AiError> {
    let frames: Vec<DustFrame> = (0..10_u32).map(make_dust_frame).collect();
    let spots = detect_sensor_dust_series(
        &frames,
        "CAM-001",
        16.0,
        DustDetectorConfig::default(),
        &|| false,
    )?;
    assert_eq!(spots.len(), 2, "expected 2 spots, got {}", spots.len());
    let gt: &[(f32, f32, f32)] = &[(0.30, 0.40, 0.04), (0.72, 0.65, 0.035)];
    for &g in gt {
        let best = spots
            .iter()
            .map(|s| circle_iou(g, (s.x, s.y, s.radius), 128))
            .fold(0.0_f32, f32::max);
        assert!(best > 0.9, "IoU too low: {best}");
    }
    let patches = dust_spots_to_patches(&spots);
    assert_eq!(patches.len(), 2);
    assert!(patches.iter().all(|p| p.mode == SpotMode::AiInpaint));
    Ok(())
}

#[test]
fn dust_detector_zero_false_positives_on_high_frequency_detail() -> Result<(), AiError> {
    let w = 128;
    let h = 128;
    let mut frames = Vec::new();
    for k in 0..10_u32 {
        let mut luma = vec![0.0_f32; w * h];
        for y in 0..h {
            for x in 0..w {
                luma[y * w + x] = if (x + y) % 2 == 0 { 0.8 } else { 0.2 };
            }
        }
        frames.push(DustFrame {
            photo_id: format!("hf{k}"),
            camera_serial: "CAM-001".to_owned(),
            aperture_f_number: 16.0,
            width: w,
            height: h,
            luma,
        });
    }
    let spots = detect_sensor_dust_series(
        &frames,
        "CAM-001",
        16.0,
        DustDetectorConfig::default(),
        &|| false,
    )?;
    assert!(spots.is_empty(), "expected no spots, got {}", spots.len());
    Ok(())
}

#[test]
fn dust_detector_and_inpaint_support_clean_cancellation() -> Result<(), AiError> {
    let frames: Vec<DustFrame> = (0..10_u32).map(make_dust_frame).collect();
    let res = detect_sensor_dust_series(
        &frames,
        "CAM-001",
        16.0,
        DustDetectorConfig::default(),
        &|| true,
    );
    assert!(matches!(res, Err(AiError::Cancelled(_))));

    let w = 64;
    let h = 64;
    let rgb = vec![[0.6_f32; 3]; w * h];
    let mut spot = SpotPatch::new("c1", [0.5, 0.5], [0.5, 0.5], 0.08);
    spot.mode = SpotMode::AiInpaint;
    let token = Stage0Token {
        photo_id: PhotoId(1),
        epoch: Stage0Epoch(1),
    };
    let res2 = CoreMlContextualInpainter::new().inpaint_patch(&rgb, w, h, &spot, token, &|| true);
    assert!(matches!(res2, Err(AiError::Cancelled(_))));
    Ok(())
}

#[test]
fn contextual_inpaint_removes_dark_spot_and_preserves_exterior() -> Result<(), AiError> {
    let w = 64;
    let h = 64;
    let mut rgb = vec![[0.6_f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let px = (x as f32 + 0.5) / w as f32;
            let py = (y as f32 + 0.5) / h as f32;
            if (px - 0.5).hypot(py - 0.5) <= 0.08 {
                rgb[y * w + x] = [0.1, 0.1, 0.1];
            }
        }
    }
    let mut spot = SpotPatch::new("s1", [0.5, 0.5], [0.5, 0.5], 0.08);
    spot.mode = SpotMode::AiInpaint;
    spot.feather = 0.5;
    let token = Stage0Token {
        photo_id: PhotoId(1),
        epoch: Stage0Epoch(1),
    };
    let out =
        CoreMlContextualInpainter::new().inpaint_patch(&rgb, w, h, &spot, token, &|| false)?;
    let center = out[32 * w + 32][0];
    assert!(center > 0.55, "center not restored: {center}");
    assert!(
        (out[0][0] - 0.6).abs() < 1e-6,
        "corner changed: {}",
        out[0][0]
    );
    Ok(())
}
