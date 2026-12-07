#![forbid(unsafe_code)]

//! AI semantic masks and local geometric/brush masks inspector section.

mod local;
mod person_lasso;
mod semantic;

use std::ops::RangeInclusive;

use egui::Ui;
use rraw_core::{PersonRegion, SemanticMaskCategory};

use super::SectionOutput;
use crate::i18n::{Key, Language};
use crate::state::{LassoMaskLayer, LocalMaskLayer, PersonMaskLayer, SemanticMaskLayer};

/// Mutable mask state and language context for the AI Semantic & Local Masks inspector section.
pub struct MaskUiContext<'a> {
    pub local_masks: &'a mut Vec<LocalMaskLayer>,
    pub show_local_mask_overlay: &'a mut Option<usize>,
    pub active_brush_mask_idx: &'a mut Option<usize>,
    pub semantic_masks: &'a mut Vec<SemanticMaskLayer>,
    pub show_semantic_mask_overlay: &'a mut Option<SemanticMaskCategory>,
    pub person_masks: &'a mut Vec<PersonMaskLayer>,
    pub show_person_mask_overlay: &'a mut Option<PersonRegion>,
    pub lasso_masks: &'a mut Vec<LassoMaskLayer>,
    pub show_lasso_mask_overlay: &'a mut Option<usize>,
    pub active_lasso_mask_idx: &'a mut Option<usize>,
    pub active_parametric_picker: &'a mut Option<usize>,
    pub masks_ai_guide_open: &'a mut bool,
    pub layout_changed: &'a mut bool,
    pub language: Language,
}

pub(super) fn labeled_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: Option<f64>,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label);
        let mut slider = egui::Slider::new(value, range).show_value(true);
        if let Some(s) = step {
            slider = slider.step_by(s);
        }
        if ui.add(slider).changed() {
            changed = true;
        }
    });
    changed
}

pub(super) fn render_mask_blend_selector(
    ui: &mut Ui,
    blend_op: &mut rraw_core::MaskBlendOp,
    lang: Language,
) -> bool {
    let t = |key: Key| key.translate(lang);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let ops = [
            (rraw_core::MaskBlendOp::Add, Key::MaskBlendAdd),
            (rraw_core::MaskBlendOp::Subtract, Key::MaskBlendSubtract),
            (rraw_core::MaskBlendOp::Intersect, Key::MaskBlendIntersect),
        ];
        for (op, label_key) in ops {
            if ui
                .selectable_label(*blend_op == op, t(label_key))
                .on_hover_text(t(Key::MaskBlendTooltip))
                .clicked()
                && *blend_op != op
            {
                *blend_op = op;
                changed = true;
            }
        }
    });
    changed
}

/// Renders only the geometric, brush, and range masks darkroom section.
pub fn render_local_masks(ui: &mut Ui, ctx: &mut MaskUiContext<'_>) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let changed = local::render_geometric_masks_section(ui, ctx);
    if changed {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }
    out
}

/// Renders only the AI semantic, person, and interactive SAM/lasso masks darkroom section.
pub fn render_ai_masks(ui: &mut Ui, ctx: &mut MaskUiContext<'_>) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |key: Key| key.translate(ctx.language);

    let engine = rraw_coreml::CoreMlEngine::new();
    let sem_loaded = engine.has_loaded_model(rraw_coreml::CoreMlModelKind::SemanticSegmenter);
    let sam_loaded = engine.has_loaded_model(rraw_coreml::CoreMlModelKind::SamSegmenter);
    let (badge_text, badge_color) = if sem_loaded && sam_loaded {
        (
            t(Key::AiModelsStatusAne),
            egui::Color32::from_rgb(90, 220, 140),
        )
    } else {
        (
            t(Key::AiModelsStatusCpu),
            egui::Color32::from_rgb(160, 165, 175),
        )
    };
    ui.horizontal(|ui| {
        if ui
            .small_button(egui::RichText::new(badge_text).small().color(badge_color))
            .on_hover_text(t(Key::AiModelsBadgeTooltip))
            .clicked()
        {
            out.open_models_modal = true;
        }
    });

    let mut changed = semantic::render_ai_semantic_masks_section(ui, ctx, &mut out);
    changed |= person_lasso::render_person_and_lasso_section(ui, ctx, &mut out);

    if changed {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }
    out
}

/// Renders both local geometric/brush and AI semantic/contour mask subsections.
pub fn render(ui: &mut Ui, ctx: &mut MaskUiContext<'_>) -> SectionOutput {
    let local_out = render_local_masks(ui, ctx);
    let ai_out = render_ai_masks(ui, ctx);
    SectionOutput {
        mark_custom_preset: local_out.mark_custom_preset || ai_out.mark_custom_preset,
        needs_preview_update: local_out.needs_preview_update || ai_out.needs_preview_update,
        save_sidecar: local_out.save_sidecar || ai_out.save_sidecar,
        open_models_modal: local_out.open_models_modal || ai_out.open_models_modal,
    }
}
