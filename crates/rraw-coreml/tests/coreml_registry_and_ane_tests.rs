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
