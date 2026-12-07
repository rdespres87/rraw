use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rraw_coreml::{
    sha256_hex, AneConcurrencyLimiter, CoreMlEngine, CoreMlModelKind, CoreMlModelRegistry,
    ModelLoadStatus,
};

fn temp_test_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("rraw_coreml_{tag}_{ts}"));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn registry_reports_not_found_on_empty_dir() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("empty")?;
    let registry = CoreMlModelRegistry::discover_from_dirs(std::slice::from_ref(&dir));
    let status = registry.status(CoreMlModelKind::DenoiseCfa);
    assert!(matches!(status, ModelLoadStatus::NotFound));
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn registry_verifies_sha256_manifest_and_rejects_tampered() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = temp_test_dir("manifest")?;
    let model_dir = dir.join("denoise_cfa.mlmodelc");
    fs::create_dir_all(&model_dir)?;
    let mil_path = model_dir.join("model.mil");
    fs::write(&mil_path, b"fake-mil-bytes")?;
    let hex = sha256_hex(b"fake-mil-bytes");
    let manifest = format!(r#"{{"denoise_cfa":{{"sha256":"{hex}"}}}}"#);
    fs::write(dir.join("models_manifest.json"), &manifest)?;

    let registry = CoreMlModelRegistry::discover_from_dirs(std::slice::from_ref(&dir));
    let status = registry.status(CoreMlModelKind::DenoiseCfa);
    assert!(matches!(status, ModelLoadStatus::Loaded { .. }));

    let bad_manifest = r#"{"denoise_cfa":{"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    fs::write(dir.join("models_manifest.json"), bad_manifest)?;
    let registry2 = CoreMlModelRegistry::discover_from_dirs(std::slice::from_ref(&dir));
    let status2 = registry2.status(CoreMlModelKind::DenoiseCfa);
    assert!(matches!(status2, ModelLoadStatus::ValidationFailed(_)));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn ane_concurrency_limiter_caps_at_two() {
    let limiter = AneConcurrencyLimiter::new(2);
    let p1 = limiter.try_acquire();
    let p2 = limiter.try_acquire();
    assert!(p1.is_some());
    assert!(p2.is_some());
    assert!(limiter.try_acquire().is_none());
    drop(p1);
    assert!(limiter.try_acquire().is_some());
}

#[test]
fn multiscale_denoise_reduces_noise_and_preserves_edges() -> Result<(), Box<dyn std::error::Error>>
{
    let registry = CoreMlModelRegistry::discover_from_dirs(&[]);
    let engine = CoreMlEngine::with_registry(registry);

    let w = 64_usize;
    let h = 64_usize;
    let mut noisy = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let base = if x < w / 2 { 0.1 } else { 0.9 };
            let noise = (((x * 7 + y * 13) % 17) as f32 / 100.0) - 0.08;
            noisy[y * w + x] = base + noise;
        }
    }

    let denoised = engine.run_tile_denoise(&noisy, w, h)?;
    assert_eq!(denoised.len(), 4096);
    assert!(denoised.iter().all(|v| v.is_finite()));

    let left_noisy: Vec<f32> = (0..h)
        .flat_map(|y| noisy[y * w..y * w + 28].iter().copied())
        .collect();
    let left_den: Vec<f32> = (0..h)
        .flat_map(|y| denoised[y * w..y * w + 28].iter().copied())
        .collect();
    let var = |v: &[f32]| -> f32 {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32
    };
    assert!(var(&left_den) < var(&left_noisy));

    let mean = |v: &[f32]| -> f32 { v.iter().sum::<f32>() / v.len() as f32 };
    let right: Vec<f32> = (0..h)
        .flat_map(|y| denoised[y * w + 36..y * w + 64].iter().copied())
        .collect();
    let left: Vec<f32> = (0..h)
        .flat_map(|y| denoised[y * w..y * w + 28].iter().copied())
        .collect();
    assert!(mean(&right) - mean(&left) > 0.65);
    Ok(())
}

#[test]
fn registry_discovers_denoise_rgb_with_sha256() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("registry_rgb")?;
    let model_dir = dir.join("denoise_rgb.mlmodelc");
    fs::create_dir_all(&model_dir)?;
    let mil_bytes = b"fake-rgb-mil";
    fs::write(model_dir.join("model.mil"), mil_bytes)?;
    let sha = sha256_hex(mil_bytes);
    let manifest = format!(r#"{{"denoise_rgb":{{"sha256":"{sha}"}}}}"#);
    fs::write(dir.join("models_manifest.json"), &manifest)?;

    let registry = CoreMlModelRegistry::discover_from_dirs(std::slice::from_ref(&dir));
    let status = registry.status(CoreMlModelKind::DenoiseRgb);
    assert!(matches!(status, ModelLoadStatus::Loaded { .. }));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn run_tile_denoise_automatically_tiles_arbitrary_dimensions(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CoreMlModelRegistry::discover_from_dirs(&[]);
    let engine = CoreMlEngine::with_registry(registry);

    let w = 600_usize;
    let h = 520_usize;
    let mut noisy = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let base = if x < 300 { 0.1 } else { 0.9 };
            let noise = (((x * 7 + y * 13) % 100) as f32 / 100.0) * 0.15 - 0.075;
            noisy[y * w + x] = base + noise;
        }
    }
    let result = engine.run_tile_denoise(&noisy, w, h)?;
    assert_eq!(result.len(), w * h);
    assert!(result.iter().all(|v| v.is_finite()));

    let left_in: Vec<f32> = (0..h)
        .flat_map(|y| noisy[y * w..y * w + 280].iter().copied())
        .collect();
    let left_out: Vec<f32> = (0..h)
        .flat_map(|y| result[y * w..y * w + 280].iter().copied())
        .collect();
    let var = |v: &[f32]| -> f32 {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32
    };
    assert!(var(&left_out) < var(&left_in));

    let mean = |v: &[f32]| -> f32 { v.iter().sum::<f32>() / v.len() as f32 };
    let right_out: Vec<f32> = (0..h)
        .flat_map(|y| result[y * w + 320..y * w + w].iter().copied())
        .collect();
    assert!(mean(&right_out) - mean(&left_out) > 0.65);
    Ok(())
}

#[test]
fn run_rgb_denoise_processes_arbitrary_dimensions_and_preserves_edges(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CoreMlModelRegistry::discover_from_dirs(&[]);
    let engine = CoreMlEngine::with_registry(registry);

    let w = 600_usize;
    let h = 520_usize;
    let mut noisy = vec![[0.0_f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let base = if x < 300 { 0.1 } else { 0.9 };
            let noise = (((x * 7 + y * 13) % 100) as f32 / 100.0) * 0.15 - 0.075;
            noisy[y * w + x] = [base + noise, base + noise * 0.8, base + noise * 0.6];
        }
    }
    let result = engine.run_rgb_denoise(&noisy, w, h)?;
    assert_eq!(result.len(), w * h);
    assert!(result.iter().all(|px| px.iter().all(|v| v.is_finite())));

    let c0_in: Vec<f32> = (0..h)
        .flat_map(|y| noisy[y * w..y * w + 280].iter().map(|px| px[0]))
        .collect();
    let c0_out: Vec<f32> = (0..h)
        .flat_map(|y| result[y * w..y * w + 280].iter().map(|px| px[0]))
        .collect();
    let var = |v: &[f32]| -> f32 {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32
    };
    assert!(var(&c0_out) < var(&c0_in));

    let mean = |v: &[f32]| -> f32 { v.iter().sum::<f32>() / v.len() as f32 };
    let c0_right: Vec<f32> = (0..h)
        .flat_map(|y| result[y * w + 320..y * w + w].iter().map(|px| px[0]))
        .collect();
    assert!(mean(&c0_right) - mean(&c0_out) > 0.65);
    Ok(())
}

#[test]
fn install_models_from_dir_verifies_sha256_and_copies() -> Result<(), Box<dyn std::error::Error>> {
    let src = temp_test_dir("install_src")?;
    let dst = temp_test_dir("install_dst")?;

    let model_dir = src.join("denoise_rgb.mlmodelc");
    fs::create_dir_all(&model_dir)?;
    let mil_path = model_dir.join("model.mil");
    let mil_bytes = b"fake-rgb-mil";
    fs::write(&mil_path, mil_bytes)?;

    let expected_sha = sha256_hex(mil_bytes);
    let manifest = format!(r#"{{"denoise_rgb":{{"sha256":"{expected_sha}"}}}}"#);
    fs::write(src.join("models_manifest.json"), manifest)?;

    let installed = rraw_coreml::install_models_from_dir(&src, &dst)?;
    assert!(installed >= 1);
    assert!(rraw_coreml::default_user_models_dir()
        .is_some_and(|p| p.ends_with("Library/Application Support/rraw/models")));
    assert!(dst.join("denoise_rgb.mlmodelc/model.mil").is_file());
    assert!(dst.join("models_manifest.json").is_file());

    let tampered = r#"{"denoise_rgb":{"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    fs::write(src.join("models_manifest.json"), tampered)?;
    assert!(rraw_coreml::install_models_from_dir(&src, &dst).is_err());

    let _ = fs::remove_dir_all(&src);
    let _ = fs::remove_dir_all(&dst);
    Ok(())
}

#[test]
fn plan_rgb_tiles_snaps_border_tiles_without_padding() {
    let geom = rraw_core::TileGeometry::default();
    let tiles = rraw_coreml::plan_rgb_tiles(1600, 1067, geom);
    assert!(!tiles.is_empty());
    assert!(tiles.iter().all(|t| t.pad_right == 0 && t.pad_bottom == 0));
    assert!(tiles.iter().all(|t| t.origin_x + geom.tile_size <= 1600));
    assert!(tiles.iter().all(|t| t.origin_y + geom.tile_size <= 1067));
    assert!(tiles.iter().any(|t| t.origin_x + geom.tile_size == 1600));
    assert!(tiles.iter().any(|t| t.origin_y + geom.tile_size == 1067));
}

#[test]
fn registry_discovers_sharpen_rgb_with_sha256() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("sharpen_rgb_ok")?;
    let model_dir = dir.join("sharpen_rgb.mlmodelc");
    fs::create_dir_all(&model_dir)?;
    let mil_bytes = b"fake-sharpen-mil";
    fs::write(model_dir.join("model.mil"), mil_bytes)?;
    let sha = sha256_hex(mil_bytes);
    let manifest = format!(r#"{{"sharpen_rgb":{{"sha256":"{sha}"}}}}"#);
    fs::write(dir.join("models_manifest.json"), &manifest)?;

    let registry = CoreMlModelRegistry::discover_from_dirs(std::slice::from_ref(&dir));
    let status = registry.status(CoreMlModelKind::SharpenRgb);
    assert!(matches!(
        status,
        ModelLoadStatus::Loaded { sha256: Some(ref s), .. } if s == &sha
    ));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn run_rgb_sharpen_boosts_blurred_edge_and_preserves_flat_field(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CoreMlModelRegistry::discover_from_dirs(&[]);
    let engine = CoreMlEngine::with_registry(registry);

    let w = 64_usize;
    let h = 48_usize;
    let mut img = vec![[0.0_f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let v = if x < 31 {
                0.2
            } else if x == 31 {
                0.4
            } else if x == 32 {
                0.6
            } else {
                0.8
            };
            img[y * w + x] = [v, v, v];
        }
    }

    let out = engine.run_rgb_sharpen(&img, w, h)?;
    assert_eq!(out.len(), w * h);
    assert!(out
        .iter()
        .all(|px| px.iter().all(|v| v.is_finite() && *v >= 0.0)));
    assert!((out[24 * w][0] - 0.2).abs() < 1e-4);

    let in_step = img[24 * w + 33][0] - img[24 * w + 30][0];
    let out_step = out[24 * w + 33][0] - out[24 * w + 30][0];
    assert!(
        out_step > in_step,
        "expected sharpened edge step ({out_step}) > input step ({in_step})"
    );
    assert!(engine.run_rgb_sharpen(&[], 0, 10).is_err());
    Ok(())
}

#[test]
fn semantic_and_sam_segmentation_respect_unit_bounds_and_prompts(
) -> Result<(), Box<dyn std::error::Error>> {
    // Verify fallback path (empty registry) and real ANE path (if models installed).
    let empty_engine = CoreMlEngine::with_registry(CoreMlModelRegistry::discover_from_dirs(&[]));
    let engines = [empty_engine, CoreMlEngine::new()];

    let w = 64_usize;
    let h = 48_usize;
    let mut img = vec![[0.15_f32, 0.25, 0.65]; w * h];
    for y in 12..36 {
        for x in 20..44 {
            img[y * w + x] = [0.85, 0.35, 0.25];
        }
    }

    for engine in &engines {
        let sem = engine.run_segmentation(&img, w, h)?;
        assert_eq!(sem.width, w);
        assert_eq!(sem.height, h);
        for i in 0..(w * h) {
            let s = sem.subject[i];
            let bg = sem.background[i];
            assert!(s.is_finite() && (0.0..=1.0).contains(&s));
            assert!(sem.sky[i].is_finite() && (0.0..=1.0).contains(&sem.sky[i]));
            assert!(sem.portrait[i].is_finite() && (0.0..=1.0).contains(&sem.portrait[i]));
            assert!((s + bg - 1.0).abs() < 1e-4, "partition of unity broken");
        }

        let prompts = [
            rraw_core::SamPointPrompt {
                x: 0.5,
                y: 0.5,
                positive: true,
            },
            rraw_core::SamPointPrompt {
                x: 0.1,
                y: 0.1,
                positive: false,
            },
        ];
        let token = rraw_core::Stage0Token {
            photo_id: rraw_core::PhotoId(1),
            epoch: rraw_core::Stage0Epoch(1),
        };
        let sam = engine.run_sam_segmentation(&img, w, h, &prompts, &[], token)?;
        assert_eq!(sam.probabilities.len(), w * h);
        assert!(sam
            .probabilities
            .iter()
            .all(|&p| p.is_finite() && (0.0..=1.0).contains(&p)));
        let center_p = sam.probabilities[(h / 2) * w + (w / 2)];
        let corner_p = sam.probabilities[2 * w + 2];
        assert!(
            center_p > corner_p,
            "positive prompt at center ({center_p}) should exceed negative prompt at corner ({corner_p})"
        );
    }

    // Verify real ANE SemanticSegmenter detects overcast gray sky when installed.
    let real_engine = CoreMlEngine::new();
    if real_engine.has_loaded_model(CoreMlModelKind::SemanticSegmenter) {
        let mut sky_scene = vec![[0.30_f32, 0.31, 0.33]; w * h];
        for y in (h / 2)..h {
            for x in 0..w {
                sky_scene[y * w + x] = [0.24, 0.17, 0.13];
            }
        }
        let sem = real_engine.run_segmentation(&sky_scene, w, h)?;
        let top_sky = sem.sky[4 * w + (w / 2)];
        assert!(
            top_sky > 0.75,
            "ANE semantic_segmenter must detect overcast gray sky (got {top_sky})"
        );
    }
    Ok(())
}
