use super::*;

#[test]
fn test_hit_test_crop_handle_corners_edges_center_and_outside() {
    let rect = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(300.0, 250.0));
    let m = 14.0;

    assert_eq!(
        hit_test_crop_handle(Pos2::new(105.0, 105.0), rect, m),
        CropDragHandle::TopLeft
    );
    assert_eq!(
        hit_test_crop_handle(Pos2::new(296.0, 246.0), rect, m),
        CropDragHandle::BottomRight
    );
    assert_eq!(
        hit_test_crop_handle(Pos2::new(200.0, 102.0), rect, m),
        CropDragHandle::Top
    );
    assert_eq!(
        hit_test_crop_handle(Pos2::new(298.0, 175.0), rect, m),
        CropDragHandle::Right
    );
    assert_eq!(
        hit_test_crop_handle(Pos2::new(200.0, 175.0), rect, m),
        CropDragHandle::Center
    );
    assert_eq!(
        hit_test_crop_handle(Pos2::new(20.0, 20.0), rect, m),
        CropDragHandle::None
    );
}

#[test]
fn test_apply_crop_drag_delta_center_pan_clamped() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.2,
        crop_right: 0.7,
        crop_top: 0.2,
        crop_bottom: 0.6,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::Center, 0.5, -0.5, 1000.0, 800.0);
    assert!((geom.crop_left - 0.5).abs() < 1e-5);
    assert!((geom.crop_right - 1.0).abs() < 1e-5);
    assert!(geom.crop_top.abs() < 1e-5);
    assert!((geom.crop_bottom - 0.4).abs() < 1e-5);
}

#[test]
fn test_apply_crop_drag_delta_bottom_right_respects_min_size() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.2,
        crop_right: 0.8,
        crop_top: 0.2,
        crop_bottom: 0.8,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(
        &mut geom,
        CropDragHandle::BottomRight,
        -0.9,
        -0.9,
        1000.0,
        1000.0,
    );
    assert!((geom.crop_right - 0.25).abs() < 1e-5);
    assert!((geom.crop_bottom - 0.25).abs() < 1e-5);
}

#[test]
fn test_apply_crop_drag_delta_ignores_zero_dimensions() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.2,
        crop_right: 0.8,
        crop_top: 0.2,
        crop_bottom: 0.8,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::BottomRight, 0.1, 0.1, 0.0, 100.0);
    assert!((geom.crop_right - 0.8).abs() < 1e-5);
    assert!(geom.crop_right.is_finite() && geom.crop_bottom.is_finite());
}

#[test]
fn test_apply_crop_drag_delta_right_edge_aspect_clamps_without_panic() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.1,
        crop_right: 0.5,
        crop_top: 0.1,
        crop_bottom: 0.7,
        crop_aspect: crate::state::CropAspectRatio::Square1x1,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::Right, 0.5, 0.0, 1500.0, 1000.0);
    assert!(geom.crop_top >= 0.0);
    assert!(geom.crop_bottom <= 1.0);
    assert!(geom.crop_left >= 0.0);
    assert!(geom.crop_right <= 1.0);
    assert!(geom.crop_right - geom.crop_left >= 0.05);
    assert!(geom.crop_bottom - geom.crop_top >= 0.05);
}

#[test]
fn test_apply_crop_drag_delta_bottom_edge_aspect_clamps_without_panic() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.1,
        crop_right: 0.7,
        crop_top: 0.1,
        crop_bottom: 0.5,
        crop_aspect: crate::state::CropAspectRatio::Ratio16x9,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::Bottom, 0.0, 0.5, 1000.0, 1500.0);
    assert!(geom.crop_left >= 0.0);
    assert!(geom.crop_right <= 1.0);
    assert!(geom.crop_top >= 0.0);
    assert!(geom.crop_bottom <= 1.0);
}

#[test]
fn test_apply_crop_drag_delta_center_pan_handles_float_overshoot() {
    let mut geom = GeometryGradingParams {
        crop_left: 0.0,
        crop_right: 1.002,
        crop_top: 0.0,
        crop_bottom: 1.002,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::Center, 0.1, 0.1, 1000.0, 1000.0);
    assert!(geom.crop_left >= 0.0);
    assert!(geom.crop_top >= 0.0);
    assert!(geom.crop_right <= 1.002 + 1e-5);
    assert!(geom.crop_bottom <= 1.002 + 1e-5);
}

#[test]
fn test_drag_bottom_right_auto_switches_to_portrait_and_back_to_landscape() {
    let mut geom = GeometryGradingParams {
        crop_enabled: true,
        crop_aspect: crate::state::CropAspectRatio::Original,
        crop_left: 0.0,
        crop_right: 1.0,
        crop_top: 0.0,
        crop_bottom: 1.0,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(
        &mut geom,
        CropDragHandle::BottomRight,
        -0.6,
        0.0,
        3000.0,
        2000.0,
    );
    assert!(geom.crop_aspect_inverted);
    let portrait_aspect =
        (geom.crop_right - geom.crop_left) * 3000.0 / ((geom.crop_bottom - geom.crop_top) * 2000.0);
    assert!((portrait_aspect - 2.0 / 3.0).abs() < 1e-4);

    apply_crop_drag_delta(
        &mut geom,
        CropDragHandle::BottomRight,
        0.55,
        0.0,
        3000.0,
        2000.0,
    );
    assert!(!geom.crop_aspect_inverted);
    let landscape_aspect =
        (geom.crop_right - geom.crop_left) * 3000.0 / ((geom.crop_bottom - geom.crop_top) * 2000.0);
    assert!((landscape_aspect - 3.0 / 2.0).abs() < 1e-4);
}

#[test]
fn test_drag_edge_right_auto_switches_to_portrait() {
    let mut geom = GeometryGradingParams {
        crop_enabled: true,
        crop_aspect: crate::state::CropAspectRatio::Original,
        crop_left: 0.1,
        crop_right: 0.9,
        crop_top: 0.1,
        crop_bottom: 0.9,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(&mut geom, CropDragHandle::Right, -0.5, 0.0, 3000.0, 2000.0);
    assert!(geom.crop_aspect_inverted);
    let aspect =
        (geom.crop_right - geom.crop_left) * 3000.0 / ((geom.crop_bottom - geom.crop_top) * 2000.0);
    assert!((aspect - 2.0 / 3.0).abs() < 1e-4);
}

#[test]
fn test_corner_drag_vertical_only_resizes_locked_aspect() {
    let mut geom = GeometryGradingParams {
        crop_enabled: true,
        crop_aspect: crate::state::CropAspectRatio::Original,
        crop_left: 0.0,
        crop_right: 1.0,
        crop_top: 0.0,
        crop_bottom: 1.0,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta(
        &mut geom,
        CropDragHandle::BottomRight,
        0.0,
        -0.3,
        3000.0,
        2000.0,
    );
    assert!((geom.crop_bottom - 0.7).abs() < 1e-4);
    assert!((geom.crop_right - 0.7).abs() < 1e-4);
}

#[test]
fn test_pointer_drag_from_portrait_to_landscape_in_small_increments() {
    let mut geom = GeometryGradingParams {
        crop_enabled: true,
        crop_aspect: crate::state::CropAspectRatio::Original,
        crop_aspect_inverted: true,
        crop_left: 0.0,
        crop_right: 4.0 / 9.0,
        crop_top: 0.0,
        crop_bottom: 1.0,
        ..GeometryGradingParams::default()
    };
    apply_crop_drag_delta_with_pointer(
        &mut geom,
        CropDragHandle::BottomRight,
        0.02,
        -0.2,
        3000.0,
        2000.0,
        Some((0.75, 0.70)),
    );
    assert!(!geom.crop_aspect_inverted);
    let aspect =
        (geom.crop_right - geom.crop_left) * 3000.0 / ((geom.crop_bottom - geom.crop_top) * 2000.0);
    assert!((aspect - 1.5).abs() < 1e-4);
}
