#![forbid(unsafe_code)]

//! TDD and regression test suite for modular file and function decomposition.
//!
//! Validates:
//! 1. Principle of least privilege: modular sections accept dedicated sub-struct references.
//! 2. `SectionOutput` contract behavior (mark_custom_preset, needs_preview_update, save_sidecar).
//! 3. Clean delegation from `inspector.rs` without regression.

use egui::{Context, Ui, Vec2};
use rraw_app::grading::{
    ColorGradingParams, DenoiseSharpenParams, EffectsGradingParams, GeometryGradingParams,
    OpticsGradingParams, ToneGradingParams,
};
use rraw_app::i18n::Language;
use rraw_app::state::ParallelToolPhase;
use rraw_app::ui::sections::{
    crop, detail_denoise, effects, exposure_tone, geometry, masks, optics, soft_proofing,
    straighten, timelapse, white_balance,
};
use rraw_color::SoftProofConfig;
use rraw_core::SmartLightingParams;

fn with_test_ui<F: FnMut(&mut Ui)>(mut f: F) {
    let ctx = Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_min_size(Vec2::new(400.0, 800.0));
        f(ui);
    });
    out.textures_delta.clear();
}

#[test]
fn test_exposure_tone_section_least_privilege() {
    with_test_ui(|ui| {
        let mut tone = ToneGradingParams::default();
        let mut smart_lighting = SmartLightingParams::default();

        let out = exposure_tone::render(ui, &mut tone, &mut smart_lighting, Language::Fr);
        assert!(!out.mark_custom_preset);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_white_balance_section_least_privilege() {
    with_test_ui(|ui| {
        let mut color = ColorGradingParams::default();
        let mut tone = ToneGradingParams::default();

        let out = white_balance::render(ui, &mut color, &mut tone, Language::En);
        assert!(!out.mark_custom_preset);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_detail_denoise_section_least_privilege() {
    with_test_ui(|ui| {
        let mut denoise = DenoiseSharpenParams::default();
        let mut local_detail = rraw_core::LocalDetailParams::neutral();

        let out = detail_denoise::render(
            ui,
            &mut denoise,
            &mut local_detail,
            Some(1600),
            Language::Fr,
        );
        assert!(!out.mark_custom_preset);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_soft_proofing_section_least_privilege() {
    with_test_ui(|ui| {
        let mut soft_proof = SoftProofConfig::default();

        let out = soft_proofing::render(ui, &mut soft_proof, 0, Language::Fr);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_optics_section_least_privilege() {
    with_test_ui(|ui| {
        let mut opt = OpticsGradingParams::default();

        let out = optics::render(ui, &mut opt, None, Language::Fr);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_crop_section_least_privilege() {
    with_test_ui(|ui| {
        let mut geom = GeometryGradingParams::default();
        let mut is_crop_editing = false;
        let mut show_grid = true;
        let mut flags = crop::CropUiFlags {
            is_crop_editing: &mut is_crop_editing,
            show_grid: &mut show_grid,
        };

        let out = crop::render(ui, &mut geom, &mut flags, Some((6000, 4000)), Language::Fr);
        assert!(!out.needs_preview_update);
        assert!(!is_crop_editing);
    });
}

#[test]
fn test_straighten_section_least_privilege() {
    with_test_ui(|ui| {
        let mut geom = GeometryGradingParams::default();
        let mut horizon_active = false;
        let mut horizon_pt = None;
        let mut status = String::new();

        let out = straighten::render(
            ui,
            &mut geom,
            &mut horizon_active,
            &mut horizon_pt,
            &mut status,
            Language::Fr,
        );
        assert!(!out.needs_preview_update);
        assert!(!horizon_active);
    });
}

#[test]
fn test_geometry_section_least_privilege() {
    with_test_ui(|ui| {
        let mut geom = GeometryGradingParams::default();
        let mut phase = ParallelToolPhase::Inactive;
        let mut line1 = None;
        let mut line2 = None;
        let mut drag_start = None;
        let mut status = String::new();

        let mut tool_state = geometry::ParallelLinesToolState {
            phase: &mut phase,
            line1: &mut line1,
            line2: &mut line2,
            drag_start: &mut drag_start,
            status_message: &mut status,
        };

        let out = geometry::render(ui, &mut geom, &mut tool_state, Language::Fr);
        assert!(!out.needs_preview_update);
        assert_eq!(phase, ParallelToolPhase::Inactive);
    });
}

#[test]
fn test_masks_section_least_privilege() {
    with_test_ui(|ui| {
        let mut local_masks = Vec::new();
        let mut show_local_overlay = None;
        let mut active_brush_idx = None;
        let mut semantic_masks = Vec::new();
        let mut show_semantic_overlay = None;
        let mut person_masks = Vec::new();
        let mut show_person_overlay = None;
        let mut lasso_masks = Vec::new();
        let mut show_lasso_overlay = None;
        let mut active_lasso_idx = None;
        let mut active_parametric_picker = None;
        let mut guide_open = true;
        let mut layout_changed = false;

        let mut mask_ctx = masks::MaskUiContext {
            local_masks: &mut local_masks,
            show_local_mask_overlay: &mut show_local_overlay,
            active_brush_mask_idx: &mut active_brush_idx,
            semantic_masks: &mut semantic_masks,
            show_semantic_mask_overlay: &mut show_semantic_overlay,
            person_masks: &mut person_masks,
            show_person_mask_overlay: &mut show_person_overlay,
            lasso_masks: &mut lasso_masks,
            show_lasso_mask_overlay: &mut show_lasso_overlay,
            active_lasso_mask_idx: &mut active_lasso_idx,
            active_parametric_picker: &mut active_parametric_picker,
            masks_ai_guide_open: &mut guide_open,
            layout_changed: &mut layout_changed,
            language: Language::Fr,
        };
        let out = masks::render(ui, &mut mask_ctx);
        assert!(!out.mark_custom_preset);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_timelapse_section_export_button() {
    with_test_ui(|ui| {
        let clicked = timelapse::render_export_button(ui, Language::Fr);
        assert!(!clicked);
    });
}

#[test]
fn test_effects_section_least_privilege() {
    with_test_ui(|ui| {
        let mut effects = EffectsGradingParams::default();
        let out = effects::render(ui, &mut effects, Language::Fr);
        assert!(!out.mark_custom_preset);
        assert!(!out.needs_preview_update);
    });
}

#[test]
fn test_submenu_collapsing_headers_persist_across_language_switch() {
    use egui::collapsing_header::CollapsingState;

    let ctx = Context::default();
    let mut color = ColorGradingParams::default();
    let mut tone = ToneGradingParams::default();
    let mut optics_params = OpticsGradingParams::default();
    let mut local_masks = vec![rraw_app::mask_layers::LocalMaskLayer::new_linear(
        "m0",
        [0.0, 0.0],
        [1.0, 1.0],
    )];
    let mut show_local_overlay = None;
    let mut active_brush_idx = None;
    let mut semantic_masks = Vec::new();
    let mut show_semantic_overlay = None;
    let mut active_parametric_picker = None;

    let mut ids = Vec::new();
    let mut out1 = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_min_size(Vec2::new(400.0, 800.0));
        ids.push(ui.make_persistent_id("cb_shadows"));
        ids.push(ui.make_persistent_id("cb_midtones"));
        ids.push(ui.make_persistent_id("cb_highlights"));
        ids.push(ui.make_persistent_id("optics_lens_profile_search"));
        for &id in &ids {
            let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
            state.set_open(true);
            state.store(ui.ctx());
        }
        white_balance::render(ui, &mut color, &mut tone, Language::En);
        optics::render(ui, &mut optics_params, None, Language::En);
        let mut person_masks = Vec::new();
        let mut show_person_overlay = None;
        let mut lasso_masks = Vec::new();
        let mut show_lasso_overlay = None;
        let mut active_lasso_idx = None;
        let mut guide_open = true;
        let mut layout_changed = false;
        let mut mask_ctx = masks::MaskUiContext {
            local_masks: &mut local_masks,
            show_local_mask_overlay: &mut show_local_overlay,
            active_brush_mask_idx: &mut active_brush_idx,
            semantic_masks: &mut semantic_masks,
            show_semantic_mask_overlay: &mut show_semantic_overlay,
            person_masks: &mut person_masks,
            show_person_mask_overlay: &mut show_person_overlay,
            lasso_masks: &mut lasso_masks,
            show_lasso_mask_overlay: &mut show_lasso_overlay,
            active_lasso_mask_idx: &mut active_lasso_idx,
            active_parametric_picker: &mut active_parametric_picker,
            masks_ai_guide_open: &mut guide_open,
            layout_changed: &mut layout_changed,
            language: Language::En,
        };
        masks::render(ui, &mut mask_ctx);
    });
    out1.textures_delta.clear();

    let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_min_size(Vec2::new(400.0, 800.0));
        white_balance::render(ui, &mut color, &mut tone, Language::Fr);
        optics::render(ui, &mut optics_params, None, Language::Fr);
        let mut person_masks = Vec::new();
        let mut show_person_overlay = None;
        let mut lasso_masks = Vec::new();
        let mut show_lasso_overlay = None;
        let mut active_lasso_idx = None;
        let mut guide_open = true;
        let mut layout_changed = false;
        let mut mask_ctx = masks::MaskUiContext {
            local_masks: &mut local_masks,
            show_local_mask_overlay: &mut show_local_overlay,
            active_brush_mask_idx: &mut active_brush_idx,
            semantic_masks: &mut semantic_masks,
            show_semantic_mask_overlay: &mut show_semantic_overlay,
            person_masks: &mut person_masks,
            show_person_mask_overlay: &mut show_person_overlay,
            lasso_masks: &mut lasso_masks,
            show_lasso_mask_overlay: &mut show_lasso_overlay,
            active_lasso_mask_idx: &mut active_lasso_idx,
            active_parametric_picker: &mut active_parametric_picker,
            masks_ai_guide_open: &mut guide_open,
            layout_changed: &mut layout_changed,
            language: Language::Fr,
        };
        masks::render(ui, &mut mask_ctx);
    });
    out2.textures_delta.clear();

    for id in ids {
        assert!(CollapsingState::load(&ctx, id).is_some_and(|s| s.is_open()));
    }
}

#[test]
fn test_tone_equalizer_and_color_wheels_sections_and_toggle_bypass() {
    with_test_ui(|ui| {
        let mut te = rraw_core::ToneEqualizerParams::neutral();
        let te_out = rraw_app::ui::sections::tone_equalizer::render(ui, &mut te, Language::Fr);
        assert!(!te_out.mark_custom_preset);
        assert!(!te_out.needs_preview_update);

        let mut cw = rraw_core::ColorBalanceParams::default();
        let cw_out = rraw_app::ui::sections::color_wheels::render(ui, &mut cw, Language::En);
        assert!(!cw_out.mark_custom_preset);
        assert!(!cw_out.needs_preview_update);
    });

    let mut grading = rraw_app::state::DarkroomGradingState::default();
    grading.tone.tone_equalizer.bands_ev[0] = 1.5;
    grading.color.color_balance.shadows.chroma = 0.5;
    assert!(!grading
        .resolved_for_render()
        .tone
        .tone_equalizer
        .is_neutral());
    assert!(!grading
        .resolved_for_render()
        .color
        .color_balance
        .is_neutral());

    grading.set_section_enabled(rraw_app::state::DarkroomSection::ToneEqualizer, false);
    grading.set_section_enabled(rraw_app::state::DarkroomSection::ColorWheels, false);
    let bypassed = grading.resolved_for_render();
    assert!(bypassed.tone.tone_equalizer.is_neutral());
    assert!(bypassed.color.color_balance.is_neutral());
    assert!((grading.tone.tone_equalizer.bands_ev[0] - 1.5).abs() < 1e-6);
    assert!((grading.color.color_balance.shadows.chroma - 0.5).abs() < 1e-6);
}
