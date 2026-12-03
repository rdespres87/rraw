use super::*;

#[test]
fn default_recipe_round_trips_canonical_json() -> Result<(), CoreError> {
    let recipe = Recipe::default();
    let json = recipe.to_canonical_json()?;
    let parsed = Recipe::from_canonical_json(&json)?;
    assert_eq!(recipe.to_canonical_json()?, parsed.to_canonical_json()?);
    Ok(())
}

#[test]
fn from_canonical_json_rejects_bad_version_and_syntax() {
    let bad_ver = format!(r#"{{"schema_version":{}}}"#, CURRENT_SCHEMA_VERSION + 1);
    let mut full_bad = Recipe::default()
        .to_canonical_json()
        .unwrap_or_default()
        .replace(
            &format!(r#""schema_version": {}"#, CURRENT_SCHEMA_VERSION),
            &format!(r#""schema_version": {}"#, CURRENT_SCHEMA_VERSION + 1),
        );
    if full_bad.is_empty() {
        full_bad = bad_ver;
    }
    assert!(matches!(
        Recipe::from_canonical_json(&full_bad),
        Err(CoreError::UnsupportedSchemaVersion { .. })
    ));
    assert!(matches!(
        Recipe::from_canonical_json("not valid json {{{"),
        Err(CoreError::DeserializationError(_))
    ));
}

#[test]
fn stage_hashes_are_deterministic_and_hex_round_trips() -> Result<(), CoreError> {
    let a = Recipe::default();
    let b = Recipe::default();
    assert_eq!(a.hash_l0("src"), b.hash_l0("src"));
    assert_eq!(a.hash_l1("src"), b.hash_l1("src"));
    assert_eq!(a.hash_l2(), b.hash_l2());
    assert_eq!(a.hash_display("src", 1.0), b.hash_display("src", 1.0));
    assert_ne!(a.hash_l0("src_a"), a.hash_l0("src_b"));

    let hex = a.hash_l0("src").to_hex();
    assert_eq!(StageHash::from_hex(&hex)?, a.hash_l0("src"));
    assert!(StageHash::from_hex("bad").is_err());
    Ok(())
}

#[test]
fn clipboard_transfers_only_color_tone_fields() {
    let src = Stage5GradingParams {
        exposure_ev: 1.5,
        contrast: -0.3,
        highlights: 0.7,
        shadows: -0.2,
        whites: 0.1,
        blacks: -0.1,
        saturation: 1.2,
        vibrance: 0.8,
        ..Default::default()
    };

    let clip = ColorToneRecipeClipboard::from_stage5(&src);
    let mut dst = Stage5GradingParams::default();
    clip.apply_to_stage5(&mut dst);

    assert_eq!(dst.exposure_ev, 1.5);
    assert_eq!(dst.contrast, -0.3);
    assert_eq!(dst.highlights, 0.7);
    assert_eq!(dst.shadows, -0.2);
    assert_eq!(dst.whites, 0.1);
    assert_eq!(dst.blacks, -0.1);
    assert_eq!(dst.saturation, 1.2);
    assert_eq!(dst.vibrance, 0.8);
}

#[test]
fn chromatic_acescg_sample_populates_and_scores_one() {
    let (r, g, b) = (0.5f32, 0.2f32, 0.1f32);
    let mut q = ParametricQualifier::default();
    q.populate_from_acescg(r, g, b);

    assert!(q.enabled);
    assert!(q.hue_deg.is_some());
    let score = q.evaluate_acescg(r, g, b);
    assert!((score - 1.0).abs() < 1e-4, "expected ~1.0, got {score}");
}

#[test]
fn achromatic_gray_sample_has_no_hue_and_scores_one() {
    let (r, g, b) = (0.5f32, 0.5f32, 0.5f32);
    let mut q = ParametricQualifier::default();
    q.populate_from_acescg(r, g, b);

    assert!(q.enabled);
    assert!(q.hue_deg.is_none(), "hue_deg should be None for gray");
    let score = q.evaluate_acescg(r, g, b);
    assert!((score - 1.0).abs() < 1e-4, "expected ~1.0, got {score}");
}

#[test]
fn non_finite_acescg_sample_sanitizes_without_nan() {
    let mut q = ParametricQualifier::default();
    q.populate_from_acescg(f32::NAN, f32::INFINITY, -0.2);

    assert!(q.enabled);
    assert!(q
        .luminance
        .is_some_and(|l| l.min_val.is_finite() && l.max_val.is_finite()));
    assert!(q
        .chroma
        .is_some_and(|c| c.min_val.is_finite() && c.max_val.is_finite()));
}

#[test]
fn grain_halation_params_default_and_serde_legacy_compat() -> Result<(), Box<dyn std::error::Error>>
{
    let p = super::GrainHalationParams::default();
    assert!(p.is_neutral());
    let legacy: super::Stage5GradingParams = serde_json::from_str(
        r#"{"exposure_ev":0.0,"contrast":0.0,"highlights":0.0,"shadows":0.0,"whites":0.0,"blacks":0.0,"saturation":0.0,"vibrance":0.0,"laplacian_local_contrast":0.0}"#,
    )?;
    assert_eq!(legacy.grain_halation, super::GrainHalationParams::neutral());
    Ok(())
}
