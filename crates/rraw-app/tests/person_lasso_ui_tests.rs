use rraw_app::i18n::Language;
use rraw_app::sidecar::SidecarRecipe;
use rraw_app::state::{DarkroomGradingState, LassoMaskLayer, PersonMaskLayer};
use rraw_app::ui::sections::masks::{self, MaskUiContext};
use rraw_core::{MaskBlendOp, MaskKind, PersonRegion};

#[test]
fn test_legacy_sidecar_deserialization_without_person_or_lasso_masks(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut legacy_val = serde_json::to_value(SidecarRecipe::from_state(
        &DarkroomGradingState::default(),
        3,
    ))?;
    if let Some(obj) = legacy_val.as_object_mut() {
        obj.remove("person_masks");
        obj.remove("lasso_masks");
    }
    let legacy_json = serde_json::to_string(&legacy_val)?;
    let recipe: SidecarRecipe = serde_json::from_str(&legacy_json)?;
    assert!(recipe.person_masks.is_empty());
    assert!(recipe.lasso_masks.is_empty());

    let mut state = DarkroomGradingState::default();
    state
        .masks
        .upsert_person_mask(PersonRegion::Eyes)
        .exposure_ev = 0.5;
    let mut lasso = LassoMaskLayer::new(
        "lasso_1".to_string(),
        vec![[0.2, 0.2], [0.8, 0.2], [0.8, 0.8], [0.2, 0.8]],
        Vec::new(),
    );
    lasso.exposure_ev = 0.5;
    state.masks.lasso_masks.push(lasso);
    let saved = serde_json::to_string(&SidecarRecipe::from_state(&state, 4))?;
    let reloaded: SidecarRecipe = serde_json::from_str(&saved)?;
    assert_eq!(reloaded.person_masks.len(), 1);
    assert_eq!(reloaded.person_masks[0].region, PersonRegion::Eyes);
    assert_eq!(reloaded.lasso_masks.len(), 1);

    let stage6 = state.to_stage6_masks_params();
    assert!(stage6.masks.iter().any(|m| matches!(
        m.kind,
        MaskKind::PersonAi {
            region: PersonRegion::Eyes,
            ..
        }
    )));
    assert!(stage6
        .masks
        .iter()
        .any(|m| matches!(m.kind, MaskKind::LassoAi { .. })));
    Ok(())
}

#[test]
fn test_headless_egui_person_lasso_panel_360px() {
    let ctx = egui::Context::default();
    let mut local_masks = Vec::new();
    let mut show_local = None;
    let mut active_brush = None;
    let mut semantic_masks = Vec::new();
    let mut show_sem = None;
    let mut person_masks = vec![PersonMaskLayer {
        blend_op: MaskBlendOp::Add,
        exposure_ev: 0.4,
        ..PersonMaskLayer::new(PersonRegion::Face)
    }];
    let mut show_person = None;
    let mut lasso_masks = vec![LassoMaskLayer::new(
        "lasso_1".to_string(),
        vec![[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]],
        Vec::new(),
    )];
    let mut show_lasso = None;
    let mut active_lasso = None;
    let mut picker = None;

    let mut guide_open = true;
    let mut layout_changed = false;
    for lang in [Language::En, Language::Fr] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(360.0);
            let mut mask_ctx = MaskUiContext {
                local_masks: &mut local_masks,
                show_local_mask_overlay: &mut show_local,
                active_brush_mask_idx: &mut active_brush,
                semantic_masks: &mut semantic_masks,
                show_semantic_mask_overlay: &mut show_sem,
                person_masks: &mut person_masks,
                show_person_mask_overlay: &mut show_person,
                lasso_masks: &mut lasso_masks,
                show_lasso_mask_overlay: &mut show_lasso,
                active_lasso_mask_idx: &mut active_lasso,
                active_parametric_picker: &mut picker,
                masks_ai_guide_open: &mut guide_open,
                layout_changed: &mut layout_changed,
                language: lang,
            };
            let res = masks::render(ui, &mut mask_ctx);
            assert!(!res.needs_preview_update);
        });
        assert!(!out.shapes.is_empty());
        out.textures_delta.clear();
    }
}

#[test]
fn test_person_mask_pink_overlay_renders_on_portrait_preview() {
    let w = 32_u32;
    let h = 32_u32;
    let mut img_buf = image::RgbImage::from_pixel(w, h, image::Rgb([70, 75, 85]));
    // Synthetic ID portrait skin patch in upper-center face region
    for y in 6..18 {
        for x in 10..22 {
            img_buf.put_pixel(x, y, image::Rgb([210, 155, 120]));
        }
    }
    let base = rraw_app::preview::BaseRgbPreview::from_rgb_image(&img_buf, w as usize);
    let mut grading = DarkroomGradingState::default();
    grading.masks.upsert_person_mask(PersonRegion::Face);
    grading.masks.show_person_mask_overlay = Some(PersonRegion::Face);

    let (img, _) = rraw_app::preview::render_preview_from_base(&base, &grading);
    let center_px = img.pixels[12 * w as usize + 16];
    assert!(
        center_px.r() > center_px.g() + 40 && center_px.b() > center_px.g(),
        "Expected pink mask overlay on face center, got {:?}",
        center_px
    );

    // Verify PersonMaskLayer EV adjustment actually changes rendered pixels on CPU preview
    grading.masks.show_person_mask_overlay = None;
    let (base_img, _) = rraw_app::preview::render_preview_from_base(&base, &grading);
    grading
        .masks
        .upsert_person_mask(PersonRegion::Face)
        .exposure_ev = 1.5;
    let (bright_img, _) = rraw_app::preview::render_preview_from_base(&base, &grading);
    let base_px = base_img.pixels[12 * w as usize + 16];
    let bright_px = bright_img.pixels[12 * w as usize + 16];
    assert!(
        bright_px.r() > base_px.r() + 25,
        "Expected PersonMaskLayer EV=+1.5 to brighten face center: base={:?} bright={:?}",
        base_px,
        bright_px
    );
}

#[test]
fn test_portrait_raster_preview_bounds_max_dimension_to_1600() {
    let img_buf = image::RgbImage::from_pixel(3000, 4000, image::Rgb([128, 128, 128]));
    let base = rraw_app::preview::BaseRgbPreview::from_rgb_image(
        &img_buf,
        rraw_app::preview::PREVIEW_PROXY_MAX_WIDTH,
    );
    assert_eq!(base.width, 1200);
    assert_eq!(base.height, 1600);
}

#[test]
fn test_sample_lasso_cached_distinguishes_interior_vertices_and_multiple_polygons() {
    // Same len=3, same first vertex [0.1, 0.1], same last vertex [0.9, 0.9],
    // but opposite middle vertex. A naive cache key drops the interior vertex.
    let tri_upper_right = [[0.1_f32, 0.1], [0.9, 0.1], [0.9, 0.9]];
    let tri_lower_left = [[0.1_f32, 0.1], [0.1, 0.9], [0.9, 0.9]];

    let w_ur_1 =
        rraw_app::preview::masks::sample_lasso_cached(&tri_upper_right, 0.8, 0.2, 0.02, false);
    assert!(
        w_ur_1 > 0.8,
        "Expected inside upper-right triangle, got {w_ur_1}"
    );

    let w_ur_2 =
        rraw_app::preview::masks::sample_lasso_cached(&tri_lower_left, 0.8, 0.2, 0.02, false);
    let w_ll_2 =
        rraw_app::preview::masks::sample_lasso_cached(&tri_lower_left, 0.2, 0.8, 0.02, false);
    assert!(
        w_ur_2 < 0.2 && w_ll_2 > 0.8,
        "Interior-vertex cache collision detected: ur={w_ur_2}, ll={w_ll_2}"
    );
}

#[test]
fn test_lasso_with_person_mask_and_rotation_stays_in_post_warp_uv_space() {
    let w = 64_u32;
    let h = 64_u32;
    let img_buf = image::RgbImage::from_pixel(w, h, image::Rgb([110, 110, 110]));
    let base = rraw_app::preview::BaseRgbPreview::from_rgb_image(&img_buf, w as usize);

    // Small lasso box centered around post-warp UV (0.25, 0.25)
    let lasso_box = vec![[0.15_f32, 0.15], [0.35, 0.15], [0.35, 0.35], [0.15, 0.35]];
    let mut grading = DarkroomGradingState::default();
    grading.geometry.rotation_degrees = 45.0;
    let mut lasso = LassoMaskLayer::new("lasso_rot".to_owned(), lasso_box, Vec::new());
    lasso.feather = 0.02;
    lasso.exposure_ev = 1.5;
    grading.masks.lasso_masks.push(lasso);

    let (without_person, _) = rraw_app::preview::render_preview_from_base(&base, &grading);

    // Adding a tiny person mask adjustment must keep lasso coordinates in post-warp space
    // rather than mistakenly evaluating lasso in unwarped semantic UV space.
    grading
        .masks
        .upsert_person_mask(PersonRegion::Hair)
        .exposure_ev = 0.01;
    let (with_person, _) = rraw_app::preview::render_preview_from_base(&base, &grading);

    let px_without = without_person.pixels[16 * w as usize + 16];
    let px_with = with_person.pixels[16 * w as usize + 16];
    assert!(
        px_with.r().abs_diff(px_without.r()) <= 8,
        "Lasso must remain in post-warp UV space when person mask is active: without={px_without:?}, with={px_with:?}"
    );
}

#[test]
fn test_stage6_masks_params_includes_sam_prompt_only_lasso() {
    let mut state = DarkroomGradingState::default();
    let mut sam_only = LassoMaskLayer::new(
        "sam_prompt_only".to_owned(),
        Vec::new(),
        vec![rraw_core::SamPointPrompt {
            x: 0.3,
            y: 0.5,
            positive: true,
        }],
    );
    sam_only.exposure_ev = 1.25;
    state.masks.lasso_masks.push(sam_only);

    let stage6 = state.to_stage6_masks_params();
    assert!(
        stage6
            .masks
            .iter()
            .any(|m| matches!(m.kind, MaskKind::LassoAi { .. })),
        "Expected SAM prompt-only LassoMaskLayer to emit MaskKind::LassoAi in Stage6 params"
    );
}

#[test]
fn test_sam_lasso_prompts_segment_subject_on_cpu_and_gpu() {
    let w = 64_u32;
    let h = 64_u32;
    let mut img_buf = image::RgbImage::from_pixel(w, h, image::Rgb([35, 40, 48]));
    for y in 16..48 {
        for x in 10..28 {
            img_buf.put_pixel(x, y, image::Rgb([220, 175, 140]));
        }
    }
    let base = rraw_app::preview::BaseRgbPreview::from_rgb_image(&img_buf, w as usize);

    let mut grading = DarkroomGradingState::default();
    let mut sam_layer = LassoMaskLayer::new(
        "sam_subject".to_owned(),
        Vec::new(),
        vec![
            rraw_core::SamPointPrompt {
                x: 19.0 / 64.0,
                y: 0.5,
                positive: true,
            },
            rraw_core::SamPointPrompt {
                x: 50.0 / 64.0,
                y: 0.5,
                positive: false,
            },
        ],
    );
    sam_layer.feather = 0.04;
    sam_layer.exposure_ev = 1.5;
    grading.masks.lasso_masks.push(sam_layer);

    let (cpu_baseline, _) =
        rraw_app::preview::render_preview_from_base(&base, &DarkroomGradingState::default());
    let (cpu_masked, _) = rraw_app::preview::render_preview_from_base(&base, &grading);
    let fg_delta = cpu_masked.pixels[32 * w as usize + 19]
        .r()
        .saturating_sub(cpu_baseline.pixels[32 * w as usize + 19].r());
    let bg_delta = cpu_masked.pixels[32 * w as usize + 50]
        .r()
        .saturating_sub(cpu_baseline.pixels[32 * w as usize + 50].r());
    assert!(
        fg_delta > 20 && bg_delta <= 6,
        "CPU SAM prompt mask must brighten positive object (delta={fg_delta}) and spare negative background (delta={bg_delta})"
    );

    let mut gpu_engine = rraw_app::preview::GpuPreviewEngine::new();
    let (gpu_masked, _, _, _) = gpu_engine.render_preview_profiled(&base, &grading, true);
    let gpu_fg_delta = gpu_masked.pixels[32 * w as usize + 19]
        .r()
        .saturating_sub(cpu_baseline.pixels[32 * w as usize + 19].r());
    let gpu_bg_delta = gpu_masked.pixels[32 * w as usize + 50]
        .r()
        .saturating_sub(cpu_baseline.pixels[32 * w as usize + 50].r());
    assert!(
        gpu_fg_delta > 20 && gpu_bg_delta <= 6,
        "GPU SAM prompt mask must brighten positive object (delta={gpu_fg_delta}) and spare negative background (delta={gpu_bg_delta})"
    );
}

#[test]
fn test_lasso_tool_lifecycle_escape_section_reset_and_family_switch() {
    use rraw_app::app::RrawApp;
    use rraw_app::controllers::viewport::ActiveCanvasTool;
    use rraw_app::state::{DarkroomSection, ToolFamily};

    let mut app = RrawApp::new_headless();
    app.session.grading.masks.active_lasso_mask_idx = Some(0);
    assert_eq!(app.active_canvas_tool(), ActiveCanvasTool::Lasso(0));

    assert!(app.handle_escape_key());
    assert!(app.session.grading.masks.active_lasso_mask_idx.is_none());

    app.session.grading.masks.active_lasso_mask_idx = Some(0);
    app.set_active_tool_family(ToolFamily::Light);
    assert!(app.session.grading.masks.active_lasso_mask_idx.is_none());

    app.session
        .grading
        .masks
        .upsert_person_mask(PersonRegion::Face);
    app.session
        .grading
        .masks
        .lasso_masks
        .push(LassoMaskLayer::new(
            "lasso_reset".to_owned(),
            vec![[0.2, 0.2], [0.8, 0.2], [0.8, 0.8], [0.2, 0.8]],
            Vec::new(),
        ));
    app.session.grading.masks.active_lasso_mask_idx = Some(0);
    assert!(app.is_section_active(DarkroomSection::AiSemanticMasks));

    app.reset_section(DarkroomSection::AiSemanticMasks);
    assert!(app.session.grading.masks.person_masks.is_empty());
    assert!(app.session.grading.masks.lasso_masks.is_empty());
    assert!(app.session.grading.masks.active_lasso_mask_idx.is_none());
}

#[test]
fn test_simplify_lasso_stroke_clamps_dedupes_and_protects_small_clicks() {
    use rraw_app::ui::viewport::lasso_overlay::simplify_lasso_stroke;

    // Tiny accidental 2-point click/twitch must simplify to empty so existing polygon isn't wiped
    assert!(simplify_lasso_stroke(&[[0.5, 0.5], [0.5001, 0.5001]], 160).is_empty());
    assert!(simplify_lasso_stroke(&[[0.5, 0.5], [0.6, 0.6]], 160).is_empty());

    // Valid closed stroke gets clamped and bounded within [0.0, 1.0]^2
    let raw = [
        [-0.1, 0.2],
        [0.4, 0.2],
        [0.8, 0.5],
        [0.6, 1.2],
        [0.2, 0.8],
        [0.1, 0.4],
    ];
    let out = simplify_lasso_stroke(&raw, 160);
    assert!(out.len() >= 3 && out.len() <= 160);
    assert!(out
        .iter()
        .all(|p| (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1])));
}

#[test]
fn test_failed_thumbnail_does_not_leave_pending_spinner_forever() {
    use rraw_app::app::RrawApp;

    let mut app = RrawApp::new_headless();
    let bad_path = std::path::PathBuf::from("/nonexistent/corrupt.raw");

    app.workers.request_thumbnail(bad_path.clone());
    assert!(app.workers.thumbnail_pending.contains(&bad_path));

    // Simulate worker reporting decode failure via None
    let _ = app.workers.thumbnail_sender.send((bad_path.clone(), None));
    let ctx = egui::Context::default();
    app.drain_thumbnail_results(&ctx);

    assert!(!app.workers.thumbnail_pending.contains(&bad_path));
    assert!(app.workers.thumbnail_failed.contains(&bad_path));

    // Re-requesting the failed thumbnail must be ignored instead of restarting pending spin
    app.workers.request_thumbnail(bad_path.clone());
    assert!(!app.workers.thumbnail_pending.contains(&bad_path));
}
