#![forbid(unsafe_code)]

//! Granular AI person-region and freehand lasso mask controls for the masks inspector.

use egui::{Color32, Ui};
use rraw_core::PersonRegion;

use super::{labeled_slider, render_mask_blend_selector, MaskUiContext};
use crate::i18n::Key;
use crate::state::{LassoMaskLayer, PersonMaskLayer};
use crate::ui::sections::SectionOutput;

fn adjust_index_on_remove(slot: &mut Option<usize>, removed: usize) {
    if let Some(cur) = *slot {
        if cur == removed {
            *slot = None;
        } else if cur > removed {
            *slot = Some(cur - 1);
        }
    }
}

/// Renders the granular AI person-region and freehand lasso mask controls (`360.0 px` panel).
pub(super) fn render_person_and_lasso_section(
    ui: &mut Ui,
    ctx: &mut MaskUiContext<'_>,
    out: &mut SectionOutput,
) -> bool {
    let t = |k: Key| k.translate(ctx.language);
    let mut changed = false;

    ui.separator();
    ui.label(t(Key::PersonMaskTitle));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for region in PersonRegion::ALL {
            let label = PersonMaskLayer::region_label_lang(region, ctx.language);
            let exists = ctx.person_masks.iter().any(|m| m.region == region);
            let tip = if exists {
                t(Key::MaskAiDeselectTooltip)
            } else {
                t(Key::MaskAiSelectTooltip)
            };
            if ui
                .selectable_label(exists, label)
                .on_hover_text(tip)
                .clicked()
            {
                if exists {
                    ctx.person_masks.retain(|m| m.region != region);
                    if *ctx.show_person_mask_overlay == Some(region) {
                        *ctx.show_person_mask_overlay = None;
                    }
                } else {
                    ctx.person_masks.push(PersonMaskLayer::new(region));
                    *ctx.show_person_mask_overlay = Some(region);
                }
                out.needs_preview_update = true;
                changed = true;
            }
        }
    });

    let mut remove_region: Option<PersonRegion> = None;
    for layer in ctx.person_masks.iter_mut() {
        ui.add_space(4.0);
        egui::Frame::group(ui.style())
            .fill(Color32::from_rgb(33, 36, 42))
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(
                            &mut layer.enabled,
                            egui::RichText::new(PersonMaskLayer::region_label_lang(
                                layer.region,
                                ctx.language,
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
                            remove_region = Some(layer.region);
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let overlay_active = *ctx.show_person_mask_overlay == Some(layer.region);
                    if ui
                        .selectable_label(overlay_active, "👁")
                        .on_hover_text(t(Key::InspectorAiOverlayTooltip))
                        .clicked()
                    {
                        *ctx.show_person_mask_overlay = if overlay_active {
                            None
                        } else {
                            Some(layer.region)
                        };
                        out.needs_preview_update = true;
                        ui.ctx().request_repaint();
                    }
                    if ui
                        .checkbox(&mut layer.invert, t(Key::InspectorParamInvertMask))
                        .on_hover_text(t(Key::InspectorAiInvertTooltip))
                        .changed()
                    {
                        changed = true;
                    }
                });
                if layer.enabled {
                    changed |= render_mask_blend_selector(ui, &mut layer.blend_op, ctx.language);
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
                        0.02..=0.5,
                        Some(0.01),
                    );
                    changed |= labeled_slider(
                        ui,
                        t(Key::InspectorParamMaskOpacity),
                        &mut layer.opacity,
                        0.0..=1.0,
                        Some(0.01),
                    );
                }
            });
    }
    if let Some(region) = remove_region {
        ctx.person_masks.retain(|m| m.region != region);
        if *ctx.show_person_mask_overlay == Some(region) {
            *ctx.show_person_mask_overlay = None;
        }
        changed = true;
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(t(Key::LassoMaskTitle));
        if ui
            .button(t(Key::LassoMaskAdd))
            .on_hover_text(t(Key::LassoAddTooltip))
            .clicked()
        {
            let id = format!("lasso_{}", ctx.lasso_masks.len() + 1);
            ctx.lasso_masks
                .push(LassoMaskLayer::new(id, Vec::new(), Vec::new()));
            let idx = ctx.lasso_masks.len() - 1;
            *ctx.show_lasso_mask_overlay = Some(idx);
            *ctx.active_lasso_mask_idx = Some(idx);
            *ctx.active_brush_mask_idx = None;
            *ctx.active_parametric_picker = None;
            out.needs_preview_update = true;
            changed = true;
        }
    });

    let mut remove_idx: Option<usize> = None;
    for (idx, layer) in ctx.lasso_masks.iter_mut().enumerate() {
        ui.add_space(4.0);
        egui::Frame::group(ui.style())
            .fill(Color32::from_rgb(33, 36, 42))
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let pos_cnt = layer.prompts.iter().filter(|p| p.positive).count();
                    let neg_cnt = layer.prompts.len().saturating_sub(pos_cnt);
                    let title = match (!layer.points.is_empty(), !layer.prompts.is_empty()) {
                        (true, true) => {
                            format!(
                                "{} ({} pts, +{pos_cnt}/-{neg_cnt})",
                                layer.id,
                                layer.points.len()
                            )
                        }
                        (true, false) => format!("{} ({} pts)", layer.id, layer.points.len()),
                        (false, true) => format!("{} (SAM +{pos_cnt}/-{neg_cnt})", layer.id),
                        (false, false) => format!("{} (0 pts)", layer.id),
                    };
                    if ui
                        .checkbox(&mut layer.enabled, egui::RichText::new(title).strong())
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
                            remove_idx = Some(idx);
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let draw_active = *ctx.active_lasso_mask_idx == Some(idx);
                    if ui
                        .selectable_label(draw_active, "✏️")
                        .on_hover_text(t(Key::LassoDrawTooltip))
                        .clicked()
                    {
                        *ctx.active_lasso_mask_idx = if draw_active { None } else { Some(idx) };
                        if !draw_active {
                            *ctx.active_brush_mask_idx = None;
                            *ctx.active_parametric_picker = None;
                            *ctx.show_lasso_mask_overlay = Some(idx);
                            out.needs_preview_update = true;
                        }
                    }
                    let overlay_active = *ctx.show_lasso_mask_overlay == Some(idx);
                    if ui
                        .selectable_label(overlay_active, "👁")
                        .on_hover_text(t(Key::InspectorAiOverlayTooltip))
                        .clicked()
                    {
                        *ctx.show_lasso_mask_overlay =
                            if overlay_active { None } else { Some(idx) };
                        out.needs_preview_update = true;
                        ui.ctx().request_repaint();
                    }
                    if !layer.prompts.is_empty()
                        && ui
                            .small_button("↩")
                            .on_hover_text(crate::i18n::tc(ctx.language, "Lasso.UndoPointTooltip"))
                            .clicked()
                    {
                        layer.prompts.pop();
                        out.needs_preview_update = true;
                        changed = true;
                    }
                    if layer.has_geometry()
                        && ui
                            .small_button("🗑")
                            .on_hover_text(crate::i18n::tc(ctx.language, "Lasso.ClearTooltip"))
                            .clicked()
                    {
                        layer.points.clear();
                        layer.prompts.clear();
                        out.needs_preview_update = true;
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
                if *ctx.active_lasso_mask_idx == Some(idx) {
                    ui.label(
                        egui::RichText::new(crate::i18n::tc(ctx.language, "Lasso.Hint"))
                            .small()
                            .color(Color32::from_rgb(160, 175, 195)),
                    );
                }
                if layer.enabled {
                    changed |= render_mask_blend_selector(ui, &mut layer.blend_op, ctx.language);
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
                        0.02..=0.5,
                        Some(0.01),
                    );
                    changed |= labeled_slider(
                        ui,
                        t(Key::InspectorParamMaskOpacity),
                        &mut layer.opacity,
                        0.0..=1.0,
                        Some(0.01),
                    );
                }
            });
    }
    if let Some(idx) = remove_idx {
        ctx.lasso_masks.remove(idx);
        adjust_index_on_remove(ctx.show_lasso_mask_overlay, idx);
        adjust_index_on_remove(ctx.active_lasso_mask_idx, idx);
        changed = true;
    }

    changed
}
