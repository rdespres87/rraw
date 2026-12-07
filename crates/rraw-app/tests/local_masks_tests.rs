#![forbid(unsafe_code)]

use rraw_app::state::{DarkroomGradingState, LocalMaskLayer, SidecarRecipe};

#[test]
fn test_linear_gradient_mask_weights() {
    // Linear gradient from top (y=0.0) to bottom (y=1.0)
    let mask = LocalMaskLayer::new_linear("Sky Gradient", [0.5, 0.0], [0.5, 1.0]);

    // Top: start of gradient should have weight ~ 0.0
    let w_top = mask.evaluate_weight(0.5, 0.0);
    assert!(w_top < 0.05, "Top should have near-zero weight: {w_top}");

    // Bottom: end of gradient should have weight ~ 1.0
    let w_bottom = mask.evaluate_weight(0.5, 1.0);
    assert!(
        w_bottom > 0.95,
        "Bottom should have near-full weight: {w_bottom}"
    );

    // Midpoint: weight should be around 0.5
    let w_mid = mask.evaluate_weight(0.5, 0.5);
    assert!(
        (w_mid - 0.5).abs() < 0.1,
        "Midpoint weight should be near 0.5: {w_mid}"
    );

    // Inverted mask: top should be near 1.0, bottom near 0.0
    let mut inv_mask = mask.clone();
    inv_mask.invert = true;
    assert!(inv_mask.evaluate_weight(0.5, 0.0) > 0.95);
    assert!(inv_mask.evaluate_weight(0.5, 1.0) < 0.05);
}

#[test]
fn test_radial_gradient_mask_weights() {
    // Radial gradient centered at [0.5, 0.5] with radius [0.3, 0.3]
    let mask = LocalMaskLayer::new_radial("Face Spotlight", [0.5, 0.5], [0.3, 0.3]);

    // Exact center should be 1.0
    let w_center = mask.evaluate_weight(0.5, 0.5);
    assert!(
        (w_center - 1.0).abs() < 1e-4,
        "Center should have full weight: {w_center}"
    );

    // Well outside the radius (e.g. at [0.9, 0.9]) should be 0.0
    let w_outside = mask.evaluate_weight(0.9, 0.9);
    assert!(
        w_outside < 1e-4,
        "Outside radius should have zero weight: {w_outside}"
    );

    // Inverted radial mask: center is 0.0, outside is 1.0
    let mut inv_mask = mask.clone();
    inv_mask.invert = true;
    assert!(inv_mask.evaluate_weight(0.5, 0.5) < 1e-4);
    assert!((inv_mask.evaluate_weight(0.9, 0.9) - 1.0).abs() < 1e-4);
}

#[test]
fn test_local_mask_neutral_and_disabled_state() {
    let mut mask = LocalMaskLayer::new_linear("Neutral Mask", [0.0, 0.0], [1.0, 1.0]);
    assert!(mask.is_neutral(), "Default new mask must be neutral");

    mask.exposure_ev = 1.0;
    assert!(
        !mask.is_neutral(),
        "Mask with non-zero exposure is not neutral"
    );

    mask.enabled = false;
    assert!(mask.is_neutral(), "Disabled mask must be neutral");
    assert_eq!(mask.evaluate_weight(0.5, 0.5), 0.0);
}

#[test]
fn test_local_masks_sidecar_recipe_roundtrip() {
    let mut grading = DarkroomGradingState::default();
    let mut mask1 = LocalMaskLayer::new_linear("Linear Sky", [0.5, 0.0], [0.5, 0.4]);
    mask1.exposure_ev = -1.5;
    mask1.contrast = 20.0;
    mask1.temperature_shift = -15.0;

    let mut mask2 = LocalMaskLayer::new_radial("Subject Light", [0.5, 0.6], [0.25, 0.35]);
    mask2.exposure_ev = 0.8;
    mask2.saturation = 10.0;

    grading.masks.local_masks.push(mask1);
    grading.masks.local_masks.push(mask2);

    let recipe = SidecarRecipe::from_state(&grading, 5);
    let mut restored = DarkroomGradingState::default();
    recipe.apply_to(&mut restored);

    assert_eq!(restored.masks.local_masks.len(), 2);
    assert_eq!(restored.masks.local_masks[0].name, "Linear Sky");
    assert!((restored.masks.local_masks[0].exposure_ev - (-1.5)).abs() < 1e-4);
    assert_eq!(restored.masks.local_masks[1].name, "Subject Light");
    assert!((restored.masks.local_masks[1].exposure_ev - 0.8).abs() < 1e-4);
}

#[test]
fn test_freehand_brush_mask_painting_and_erasing() {
    let mut brush_mask = LocalMaskLayer::new_brush("Dodge & Burn Brush", 0.15, 0.8);
    // Empty brush has zero weight everywhere
    assert_eq!(brush_mask.evaluate_weight(0.5, 0.5), 0.0);

    // Paint a dab at [0.5, 0.5]
    assert!(brush_mask.add_brush_dab(0.5, 0.5));
    // Redundant dab at exact same position is skipped
    assert!(!brush_mask.add_brush_dab(0.5, 0.5));

    let w_center = brush_mask.evaluate_weight(0.5, 0.5);
    assert!(
        (w_center - 0.8).abs() < 1e-4,
        "Painted center should have flow weight 0.8: {w_center}"
    );
    assert_eq!(
        brush_mask.evaluate_weight(0.9, 0.9),
        0.0,
        "Far outside brush radius must be 0.0"
    );

    // Switch to erase mode and erase at [0.5, 0.5]
    brush_mask.set_brush_erase_mode(true);
    // Move slightly or force dab
    assert!(brush_mask.add_brush_dab_forced(0.5, 0.5));
    let w_after_erase = brush_mask.evaluate_weight(0.5, 0.5);
    assert!(
        w_after_erase < 1e-4,
        "Erased center must drop back to 0.0: {w_after_erase}"
    );
}

#[test]
fn test_freehand_brush_fine_precision_radius_and_zoomed_bounds() {
    // Ultra-fine brush (e.g. 0.002 = 0.2% of photo width, ideal when zoomed at 200%-400%)
    let mut fine_brush = LocalMaskLayer::new_brush("Eyelash Detail Brush", 0.002, 1.0);
    assert!(fine_brush.add_brush_dab(0.5000, 0.5000));

    // At center, weight is 1.0
    let w_center = fine_brush.evaluate_weight(0.5000, 0.5000);
    assert!((w_center - 1.0).abs() < 1e-4);

    // Just 0.003 away (outside 0.002 radius), weight drops strictly to 0.0
    let w_outside = fine_brush.evaluate_weight(0.5030, 0.5000);
    assert_eq!(
        w_outside, 0.0,
        "Points outside ultra-fine radius must be strictly 0.0"
    );
}

#[test]
fn test_boolean_mask_blend_ops_and_invert_composition() {
    use rraw_ai::SemanticMaskSet;
    use rraw_app::preview::eval_all_mask_adjustments;
    use rraw_core::{MaskBlendOp, SemanticMaskCategory};

    let sem = SemanticMaskSet {
        width: 2,
        height: 2,
        subject: vec![1.0; 4],
        sky: vec![0.0; 4],
        background: vec![0.0; 4],
        portrait: vec![0.0; 4],
    };

    let mut base = LocalMaskLayer::new_radial("Base", [0.5, 0.5], [2.0, 2.0]);
    base.exposure_ev = 1.0;
    base.opacity = 0.8;
    base.blend_op = MaskBlendOp::Add;

    // Neutral cutout mask (0 EV, 0 contrast, etc.) must NOT be skipped when Subtract/Intersect!
    let mut cutout = LocalMaskLayer::new_radial("Cutout", [0.5, 0.5], [2.0, 2.0]);
    cutout.opacity = 0.2;
    cutout.blend_op = MaskBlendOp::Subtract;
    assert!(!cutout.is_neutral());

    let (ev, _, _, _) = eval_all_mask_adjustments(
        &sem,
        &[],
        &[base.clone(), cutout],
        0.5,
        0.5,
        [0.5, 0.5, 0.5],
    );
    assert!(
        (ev - 0.6).abs() < 1e-4,
        "expected 0.6 EV after Subtract, got {ev}"
    );

    // Intersect with SemanticMaskLayer (subject = 1.0, invert = false, opacity = 0.5)
    let mut sem_int = rraw_app::mask_layers::SemanticMaskLayer::new(SemanticMaskCategory::Subject);
    sem_int.blend_op = MaskBlendOp::Intersect;
    sem_int.opacity = 0.5;
    assert!(!sem_int.is_neutral());

    let (ev_int, _, _, _) =
        eval_all_mask_adjustments(&sem, &[sem_int], &[base], 0.5, 0.5, [0.5, 0.5, 0.5]);
    assert!(
        (ev_int - 0.4).abs() < 1e-4,
        "expected 0.4 EV after Intersect, got {ev_int}"
    );
}

#[test]
fn range_mask_parametric_and_invert_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    let mut layer = LocalMaskLayer::new_range("Range 1");
    assert_eq!(layer.kind, rraw_app::mask_layers::LocalMaskKind::RangeMask);
    assert!(layer.parametric.enabled);
    layer.exposure_ev = 1.0;
    layer.parametric.populate_from_acescg(0.5, 0.5, 0.5);

    let base_w = layer.evaluate_weight(0.25, 0.75);
    assert!((base_w - 1.0).abs() < 1e-5);

    let w_match = layer.effective_weight(base_w, [0.5, 0.5, 0.5]);
    assert!(w_match > 0.9, "expected high match weight, got {w_match}");

    let w_miss = layer.effective_weight(base_w, [0.01, 0.01, 0.01]);
    assert!(w_miss < 0.1, "expected low miss weight, got {w_miss}");

    layer.invert = true;
    let w_inv_match = layer.effective_weight(base_w, [0.5, 0.5, 0.5]);
    assert!(
        (w_inv_match - (1.0 - w_match)).abs() < 1e-5,
        "expected inverted match weight"
    );

    let json = serde_json::to_string(&layer)?;
    let decoded: LocalMaskLayer = serde_json::from_str(&json)?;
    assert_eq!(
        decoded.kind,
        rraw_app::mask_layers::LocalMaskKind::RangeMask
    );
    assert!(decoded.invert);
    Ok(())
}
