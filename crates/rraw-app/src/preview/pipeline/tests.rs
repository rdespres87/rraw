use super::*;
use rraw_optics::{MatchedLens, OpticalCorrectionModel};

fn make_matched_lens(k1: f32, v1: f32) -> MatchedLens {
    let mut model = OpticalCorrectionModel::default();
    model.distortion.k1 = k1;
    model.vignette.v1 = v1;
    MatchedLens {
        profile_name: "Test Lens".to_string(),
        maker: "TestMaker".to_string(),
        model,
        is_exact_match: true,
    }
}

fn make_test_base(
    matched_lens: Option<MatchedLens>,
) -> Result<BaseRgbPreview, rraw_core::CoreError> {
    let cfa = rraw_core::SignedCfaBuffer::new(
        2,
        2,
        rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
        vec![0.0; 4],
    )?;
    let mut base = BaseRgbPreview::from_cfa(&cfa);
    base.matched_lens = matched_lens;
    base.focal_length_mm = Some(50.0);
    base.aperture_f_number = Some(2.8);
    Ok(base)
}

#[test]
fn profile_auto_disabled_returns_zero() -> Result<(), rraw_core::CoreError> {
    let base = make_test_base(Some(make_matched_lens(0.12, -0.35)))?;
    let mut grading = DarkroomGradingState::default();
    grading.optics.optical_tab = OpticalCorrectionTab::Profile;
    grading.optics.lens_profile_auto = false;
    assert_eq!(
        resolve_optical_distortion_and_vignette(&base, &grading),
        (0.0, 0.0)
    );
    Ok(())
}

#[test]
fn profile_matched_lens_applies_scaled_distortion_and_vignette() -> Result<(), rraw_core::CoreError>
{
    let base = make_test_base(Some(make_matched_lens(0.10, -0.40)))?;
    let mut grading = DarkroomGradingState::default();
    grading.optics.optical_tab = OpticalCorrectionTab::Profile;
    grading.optics.lens_profile_auto = true;
    grading.optics.lens_distortion_strength = 50.0;
    grading.optics.lens_vignette_strength = 75.0;
    let (k_dist, v_gain) = resolve_optical_distortion_and_vignette(&base, &grading);
    assert!((k_dist - 0.05).abs() < 1e-6);
    assert!((v_gain - (-0.30)).abs() < 1e-6);
    Ok(())
}

#[test]
fn profile_unknown_override_falls_back_to_matched_lens_and_caches_miss(
) -> Result<(), rraw_core::CoreError> {
    let base = make_test_base(Some(make_matched_lens(0.20, 0.40)))?;
    let mut grading = DarkroomGradingState::default();
    grading.optics.optical_tab = OpticalCorrectionTab::Profile;
    grading.optics.lens_profile_auto = true;
    grading.optics.lens_distortion_strength = 100.0;
    grading.optics.lens_vignette_strength = 100.0;
    grading.optics.lens_profile_override = Some("Nonexistent Lens 999mm".to_string());

    let first = resolve_optical_distortion_and_vignette(&base, &grading);
    let second = resolve_optical_distortion_and_vignette(&base, &grading);
    assert!((first.0 - 0.20).abs() < 1e-6);
    assert!((first.1 - 0.40).abs() < 1e-6);
    assert_eq!(first, second);
    Ok(())
}

#[test]
fn manual_tab_applies_scaled_distortion_and_vignette() -> Result<(), rraw_core::CoreError> {
    let base = make_test_base(None)?;
    let mut grading = DarkroomGradingState::default();
    grading.optics.optical_tab = OpticalCorrectionTab::Manual;
    grading.optics.distortion_correction = true;
    grading.optics.distortion_amount = 50.0;
    grading.optics.vignette_correction = true;
    grading.optics.vignette_amount = -40.0;

    let (k_dist, v_gain) = resolve_optical_distortion_and_vignette(&base, &grading);
    assert!((k_dist - 0.075).abs() < 1e-6);
    assert!((v_gain - (-0.26)).abs() < 1e-6);
    Ok(())
}

fn make_left_half_subject_base() -> Result<crate::preview::BaseRgbPreview, rraw_core::CoreError> {
    let mut base = make_test_base(None)?;
    let w = 8;
    let h = 4;
    base.width = w;
    base.height = h;
    base.samples_rgb = vec![[0.2_f32; 3]; w * h].into();
    let mut subject = vec![0.0_f32; w * h];
    let mut background = vec![1.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let s = if x < w / 2 { 1.0_f32 } else { 0.0_f32 };
            subject[idx] = s;
            background[idx] = 1.0 - s;
        }
    }
    base.semantic_masks = std::sync::Arc::new(rraw_ai::SemanticMaskSet {
        width: w,
        height: h,
        subject,
        sky: vec![0.0_f32; w * h],
        background,
        portrait: vec![0.0_f32; w * h],
    });
    Ok(base)
}

#[test]
fn semantic_mask_follows_horizontal_flip_in_cpu_pipeline() -> Result<(), rraw_core::CoreError> {
    let base = make_left_half_subject_base()?;
    let mut grading = DarkroomGradingState::default();
    grading.geometry.geometry_enabled = true;
    grading.geometry.flip_horizontal = true;
    let mut layer = crate::state::SemanticMaskLayer::new(rraw_core::SemanticMaskCategory::Subject);
    layer.exposure_ev = 2.0;
    grading.masks.semantic_masks.push(layer);

    let (img, _) = crate::preview::render_preview_from_base(&base, &grading);
    let row = base.height / 2;
    let left_px = img.pixels[row * base.width + 1];
    let right_px = img.pixels[row * base.width + (base.width - 2)];
    assert!(
        right_px.r() > left_px.r().saturating_add(20),
        "expected right_px ({}) > left_px ({}) after horizontal flip",
        right_px.r(),
        left_px.r()
    );
    Ok(())
}

#[test]
fn semantic_mask_overlay_follows_horizontal_flip() -> Result<(), rraw_core::CoreError> {
    let base = make_left_half_subject_base()?;
    let mut grading = DarkroomGradingState::default();
    grading.geometry.geometry_enabled = true;
    grading.geometry.flip_horizontal = true;
    grading.masks.show_semantic_mask_overlay = Some(rraw_core::SemanticMaskCategory::Subject);

    let (img, _) = crate::preview::render_preview_from_base(&base, &grading);
    let row = base.height / 2;
    let left_px = img.pixels[row * base.width + 1];
    let right_px = img.pixels[row * base.width + (base.width - 2)];
    assert!(
        right_px.r() > left_px.r().saturating_add(20),
        "expected overlay right_px.r ({}) > left_px.r ({})",
        right_px.r(),
        left_px.r()
    );
    assert!(
        right_px.g() < left_px.g().saturating_sub(20),
        "expected overlay right_px.g ({}) < left_px.g ({})",
        right_px.g(),
        left_px.g()
    );
    Ok(())
}

#[test]
fn ane_chroma_first_blend_suppresses_color_noise_at_full_strength() {
    let out = super::ane_cache::blend_ane_rgb_chroma_first([0.70, 0.40, 0.50], [0.4710; 3], 1.0);
    for i in 0..3 {
        for j in (i + 1)..3 {
            assert!(
                (out[i] - out[j]).abs() < 1e-3,
                "ch{i}={:.6} ch{j}={:.6}",
                out[i],
                out[j]
            );
        }
    }
}

#[test]
fn ane_chroma_first_blend_preserves_luma_detail_over_uniform_blend() {
    let out = super::ane_cache::blend_ane_rgb_chroma_first([0.60; 3], [0.20; 3], 1.0);
    assert!(out.iter().all(|c| *c > 0.30 && *c < 0.50), "got {out:?}");
    let zero = super::ane_cache::blend_ane_rgb_chroma_first([0.60; 3], [0.20; 3], 0.0);
    assert!(zero.iter().all(|c| (c - 0.60).abs() < 1e-6), "got {zero:?}");
    let nf = super::ane_cache::blend_ane_rgb_chroma_first([f32::NAN; 3], [f32::INFINITY; 3], 1.0);
    assert!(nf.iter().all(|c| c.is_finite()), "got {nf:?}");
}

#[test]
fn ane_luma_sharpen_blend_transfers_luma_and_preserves_chroma() {
    let orig = [0.60_f32, 0.40, 0.25];
    let sharpened = [0.80_f32, 0.55, 0.40];
    let out = super::ane_cache::blend_ane_rgb_luma_sharpen(orig, sharpened, 1.0);
    let orig_ratio = orig[1] / orig[0];
    let out_ratio = out[1] / out[0];
    assert!(
        (orig_ratio - out_ratio).abs() < 1e-5,
        "hue ratio G/R shifted: {orig_ratio} -> {out_ratio}"
    );
    assert!(out[0] > orig[0] && out[1] > orig[1] && out[2] > orig[2]);

    // Regression: dark-edge undershoot on green-heavy camera-space pixels must not clip R/B to 0.
    let cam_orig = [0.05_f32, 0.10, 0.05];
    let cam_sharp = [0.01_f32, 0.02, 0.01];
    let cam_out = super::ane_cache::blend_ane_rgb_luma_sharpen(cam_orig, cam_sharp, 1.0);
    assert!(cam_out[0] > 0.0 && cam_out[2] > 0.0);
    assert!((cam_out[1] / cam_out[0] - 2.0).abs() < 1e-4);

    let zero = super::ane_cache::blend_ane_rgb_luma_sharpen(orig, sharpened, 0.0);
    assert!(zero
        .iter()
        .zip(orig.iter())
        .all(|(a, b)| (a - b).abs() < 1e-6));

    let nf = super::ane_cache::blend_ane_rgb_luma_sharpen([f32::NAN; 3], [f32::INFINITY; 3], 1.0);
    assert!(nf.iter().all(|c| c.is_finite()));
}

#[test]
fn lcp_profile_resolves_optical_distortion_and_vignette() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = std::env::temp_dir();
    let path = dir.join("rraw_test_lcp_profile.lcp");
    let xml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile">
      <rdf:li stCamera:FocalLength="35.0">
        <stCamera:PerspectiveModel stCamera:RadialDistortParam1="-0.12" />
        <stCamera:VignetteModel stCamera:VignetteModelParam1="-0.36" />
      </rdf:li>
    </rdf:RDF>"#;
    std::fs::write(&path, xml)?;

    let mut base = make_test_base(None)?;
    base.focal_length_mm = Some(35.0);
    let mut grading = DarkroomGradingState::default();
    grading.optics.optical_tab = OpticalCorrectionTab::Profile;
    grading.optics.lens_profile_auto = true;
    grading.optics.lcp_profile_enabled = true;
    grading.optics.lcp_profile_path = Some(path.to_string_lossy().into_owned());

    let (k1, v1) = resolve_optical_distortion_and_vignette(&base, &grading);
    let _ = std::fs::remove_file(&path);
    assert!((k1 - (-0.12)).abs() < 1e-4, "expected k1=-0.12, got {k1}");
    assert!((v1 - (-0.36)).abs() < 1e-4, "expected v1=-0.36, got {v1}");
    Ok(())
}

#[test]
fn dcp_profile_resolves_stage5_clut_and_sidecar_roundtrip() -> Result<(), Box<dyn std::error::Error>>
{
    let mut buf = Vec::new();
    buf.extend_from_slice(b"II");
    buf.extend_from_slice(&0x4352_u16.to_le_bytes());
    buf.extend_from_slice(&8_u32.to_le_bytes());
    buf.extend_from_slice(&2_u16.to_le_bytes());
    let data_off = 8 + 2 + 2 * 12 + 4;
    // Tag 50981: LookTableDims = [2, 2, 1]
    buf.extend_from_slice(&50981_u16.to_le_bytes());
    buf.extend_from_slice(&4_u16.to_le_bytes());
    buf.extend_from_slice(&3_u32.to_le_bytes());
    buf.extend_from_slice(&(data_off as u32).to_le_bytes());
    // Tag 50982: LookTableData = 12 floats
    buf.extend_from_slice(&50982_u16.to_le_bytes());
    buf.extend_from_slice(&11_u16.to_le_bytes());
    buf.extend_from_slice(&12_u32.to_le_bytes());
    buf.extend_from_slice(&((data_off + 12) as u32).to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    for d in [2_u32, 2, 1] {
        buf.extend_from_slice(&d.to_le_bytes());
    }
    for _ in 0..4 {
        for v in [0.0_f32, 1.15, 1.0] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }

    let path = std::env::temp_dir().join("rraw_test_dcp_profile.dcp");
    std::fs::write(&path, &buf)?;

    let mut grading = DarkroomGradingState::default();
    grading.color.dcp_profile_enabled = true;
    grading.color.dcp_profile_path = Some(path.to_string_lossy().into_owned());

    let clut = resolve_effective_stage5_clut(&grading);
    assert!(clut.is_some());
    if let Some((lut, strength)) = clut {
        assert_eq!(lut.size(), 33);
        assert!((strength - 1.0).abs() < 1e-6);
    }

    let recipe = crate::sidecar::SidecarRecipe::from_state(&grading, 0);
    let json = serde_json::to_string(&recipe)?;
    let decoded: crate::sidecar::SidecarRecipe = serde_json::from_str(&json)?;
    assert!(decoded.color.dcp_profile_enabled);
    assert_eq!(
        decoded.color.dcp_profile_path,
        grading.color.dcp_profile_path
    );

    let _ = std::fs::remove_file(&path);
    Ok(())
}
