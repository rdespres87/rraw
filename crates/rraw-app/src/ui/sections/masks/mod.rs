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

/// Renders the AI Semantic & Local geometric/brush masks darkroom section.
pub fn render(ui: &mut Ui, ctx: &mut MaskUiContext<'_>) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let mut changed = local::render_geometric_masks_section(ui, ctx);
    changed |= semantic::render_ai_semantic_masks_section(ui, ctx, &mut out);
    changed |= person_lasso::render_person_and_lasso_section(ui, ctx, &mut out);

    if changed {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    out
}
