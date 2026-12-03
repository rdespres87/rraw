#![forbid(unsafe_code)]

//! Parametric L/C/h qualifiers and AI semantic mask cards for the masks inspector.

use egui::{Color32, Ui};
use rraw_core::SemanticMaskCategory;

use super::{labeled_slider, render_mask_blend_selector, MaskUiContext};
use crate::i18n::{Key, Language};
use crate::state::SemanticMaskLayer;
use crate::ui::sections::SectionOutput;

fn render_parametric_range(
    ui: &mut Ui,
    label: &str,
    range: &mut Option<rraw_core::ParametricRange>,
    default_range: (f32, f32, f32),
    bounds: std::ops::RangeInclusive<f32>,
    feather_bounds: std::ops::RangeInclusive<f32>,
    lang: Language,
) -> bool {
    let t = |k: Key| k.translate(lang);
    let mut changed = false;
    let mut active = range.is_some();
    if ui.checkbox(&mut active, label).changed() {
        changed = true;
        if active && range.is_none() {
            *range = Some(rraw_core::ParametricRange {
                min_val: default_range.0,
                max_val: default_range.1,
                feather: default_range.2,
            });
        } else if !active {
            *range = None;
        }
    }
    if let Some(r) = range {
        changed |= labeled_slider(
            ui,
            t(Key::InspectorParametricMin),
            &mut r.min_val,
            bounds.clone(),
            Some(0.01),
        );
        changed |= labeled_slider(
            ui,
            t(Key::InspectorParametricMax),
            &mut r.max_val,
            bounds,
            Some(0.01),
        );
        changed |= labeled_slider(
            ui,
            t(Key::InspectorParametricFeather),
            &mut r.feather,
            feather_bounds,
            Some(0.01),
        );
    }
    changed
}

pub(super) fn render_parametric_qualifier_controls(
    ui: &mut Ui,
    parametric: &mut rraw_core::ParametricQualifier,
    mask_idx: usize,
    active_picker: &mut Option<usize>,
    lang: Language,
) -> bool {
    let t = |k: Key| k.translate(lang);
    let mut changed = false;
    egui::CollapsingHeader::new(t(Key::InspectorParametricQualifierTitle))
        .id_salt(("mask_parametric_qualifier", mask_idx))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut parametric.enabled, t(Key::InspectorParametricEnable))
                    .changed()
                {
                    changed = true;
                }
                let is_picking = *active_picker == Some(mask_idx);
                if ui
                    .selectable_label(
                        is_picking,
                        format!("💧 {}", t(Key::InspectorParametricEyedropper)),
                    )
                    .on_hover_text(t(Key::InspectorParametricEyedropperActive))
                    .clicked()
                {
                    *active_picker = if is_picking { None } else { Some(mask_idx) };
                }
            });
            if parametric.enabled {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_value(
                            &mut parametric.combine_mode,
                            rraw_core::ParametricCombineMode::And,
                            t(Key::InspectorParametricCombineAnd),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .selectable_value(
                            &mut parametric.combine_mode,
                            rraw_core::ParametricCombineMode::Subtract,
                            t(Key::InspectorParametricCombineSubtract),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
                changed |= render_parametric_range(
                    ui,
                    t(Key::InspectorParametricLuma),
                    &mut parametric.luminance,
                    (0.2, 0.8, 0.1),
                    0.0..=2.0,
                    0.01..=0.5,
                    lang,
                );
                changed |= render_parametric_range(
                    ui,
                    t(Key::InspectorParametricChroma),
                    &mut parametric.chroma,
                    (0.2, 1.0, 0.1),
                    0.0..=1.0,
                    0.01..=0.5,
                    lang,
                );
                changed |= render_parametric_range(
                    ui,
                    t(Key::InspectorParametricHue),
                    &mut parametric.hue_deg,
                    (0.0, 60.0, 15.0),
                    0.0..=360.0,
                    1.0..=60.0,
                    lang,
                );
            }
        });
    changed
}

fn render_semantic_mask_card(
    ui: &mut Ui,
    layer: &mut SemanticMaskLayer,
    has_prior_mask: bool,
    active_overlay: &mut Option<SemanticMaskCategory>,
    lang: Language,
) -> (bool, bool) {
    let t = |key: Key| key.translate(lang);
    let mut changed = false;
    let mut remove_requested = false;

    ui.add_space(4.0);
    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(33, 36, 42))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut layer.enabled,
                        egui::RichText::new(SemanticMaskLayer::category_label_lang(
                            layer.category,
                            lang,
                        ))
                        .strong(),
                    )
                    .changed()
                {
                    changed = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✖")
                        .on_hover_text(t(Key::InspectorAiDeleteTooltip))
                        .clicked()
                    {
                        remove_requested = true;
                    }
                });
            });

            ui.horizontal_wrapped(|ui| {
                let is_overlay = *active_overlay == Some(layer.category);
                if ui
                    .selectable_label(is_overlay, "👁")
                    .on_hover_text(t(Key::InspectorAiOverlayTooltip))
                    .clicked()
                {
                    *active_overlay = if is_overlay {
                        None
                    } else {
                        Some(layer.category)
                    };
                    changed = true;
                }

                if ui
                    .checkbox(&mut layer.invert, t(Key::InspectorParamInvertMask))
                    .on_hover_text(t(Key::InspectorAiInvertTooltip))
                    .changed()
                {
                    changed = true;
                }
            });

            if has_prior_mask {
                changed |= render_mask_blend_selector(ui, &mut layer.blend_op, lang);
            } else if layer.blend_op != rraw_core::MaskBlendOp::Add {
                layer.blend_op = rraw_core::MaskBlendOp::Add;
                changed = true;
            }

            if layer.enabled {
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorParamExposure),
                    &mut layer.exposure_ev,
                    -3.0..=3.0,
                    Some(0.05),
                );
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorParamContrast),
                    &mut layer.contrast,
                    -100.0..=100.0,
                    None,
                );
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorParamSaturation),
                    &mut layer.saturation,
                    -100.0..=100.0,
                    None,
                );
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorParamKelvin),
                    &mut layer.temperature_shift,
                    -100.0..=100.0,
                    None,
                );
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorFeather),
                    &mut layer.feather,
                    0.02..=0.50,
                    None,
                );
                changed |= labeled_slider(
                    ui,
                    t(Key::InspectorParamMaskOpacity),
                    &mut layer.opacity,
                    0.0..=1.0,
                    None,
                );
            }
        });

    (changed, remove_requested)
}

pub(super) fn render_ai_semantic_masks_section(
    ui: &mut Ui,
    ctx: &mut MaskUiContext<'_>,
    out: &mut SectionOutput,
) -> bool {
    let cur_lang = ctx.language;
    let t = |key: Key| key.translate(cur_lang);
    let mut changed = false;

    ui.separator();
    ui.label(egui::RichText::new(t(Key::InspectorAiMasksTitle)).strong());
    let caps = rraw_coreml::CoreMlHardwareCapabilities::detect();
    if caps.has_ane {
        ui.label(
            egui::RichText::new(t(Key::MaskAiHardwareAne))
                .small()
                .color(Color32::from_rgb(90, 220, 140)),
        );
    }
    ui.label(
        egui::RichText::new(t(Key::InspectorAiMasksSubtitle))
            .small()
            .color(Color32::GRAY),
    );
    ui.horizontal_wrapped(|ui| {
        for cat in [
            SemanticMaskCategory::Subject,
            SemanticMaskCategory::Sky,
            SemanticMaskCategory::Background,
        ] {
            let exists = ctx.semantic_masks.iter().any(|m| m.category == cat);
            let label = SemanticMaskLayer::category_label_lang(cat, cur_lang);
            let btn_text = if exists {
                egui::RichText::new(format!("✓ {label}"))
                    .strong()
                    .color(Color32::from_rgb(110, 225, 145))
            } else {
                egui::RichText::new(label.to_string())
            };
            let tooltip = if exists {
                t(Key::MaskAiDeselectTooltip)
            } else {
                t(Key::MaskAiSelectTooltip)
            };
            if ui
                .selectable_label(exists, btn_text)
                .on_hover_text(tooltip)
                .clicked()
            {
                if exists {
                    ctx.semantic_masks.retain(|m| m.category != cat);
                    if *ctx.show_semantic_mask_overlay == Some(cat) {
                        *ctx.show_semantic_mask_overlay = None;
                    }
                } else {
                    ctx.semantic_masks.push(SemanticMaskLayer::new(cat));
                    *ctx.show_semantic_mask_overlay = Some(cat);
                }
                out.mark_custom_preset = true;
                out.needs_preview_update = true;
                ui.ctx().request_repaint();
            }
        }
    });

    let mut category_to_remove: Option<SemanticMaskCategory> = None;
    let mut active_overlay = *ctx.show_semantic_mask_overlay;

    let has_local_masks = !ctx.local_masks.is_empty();
    for (sem_idx, layer) in ctx.semantic_masks.iter_mut().enumerate() {
        let has_prior_mask = has_local_masks || sem_idx > 0;
        let (card_changed, remove_req) =
            render_semantic_mask_card(ui, layer, has_prior_mask, &mut active_overlay, cur_lang);
        changed |= card_changed;
        if remove_req {
            category_to_remove = Some(layer.category);
        }
    }

    *ctx.show_semantic_mask_overlay = active_overlay;
    if let Some(cat) = category_to_remove {
        ctx.semantic_masks.retain(|m| m.category != cat);
        if *ctx.show_semantic_mask_overlay == Some(cat) {
            *ctx.show_semantic_mask_overlay = None;
        }
        changed = true;
    }

    if !ctx.semantic_masks.is_empty() && ui.button(t(Key::InspectorResetAiMasks)).clicked() {
        ctx.semantic_masks.clear();
        *ctx.show_semantic_mask_overlay = None;
        changed = true;
    }

    changed
}
