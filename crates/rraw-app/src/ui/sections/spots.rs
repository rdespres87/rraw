#![forbid(unsafe_code)]

//! Non-destructive spot removal and healing inspector section.

use crate::i18n::{Key, Language};
use crate::ui::sections::SectionOutput;
use rraw_core::{SpotMode, SpotPatch};

/// Context for the non-destructive spot-removal inspector section.
pub struct SpotUiContext<'a> {
    pub spots: &'a mut Vec<SpotPatch>,
    pub active_spot_idx: &'a mut Option<usize>,
    pub spot_tool_active: &'a mut bool,
    pub language: Language,
}

/// Renders the spot-removal section: tool toggle, add/clear actions, and per-spot cards.
pub fn render(ui: &mut egui::Ui, ctx: &mut SpotUiContext<'_>) -> SectionOutput {
    let mut out = SectionOutput::default();
    let lang = ctx.language;
    let t = |key: Key| key.translate(lang);

    ui.horizontal(|ui| {
        let label = if *ctx.spot_tool_active {
            t(Key::SpotsToolActive)
        } else {
            t(Key::SpotsToolActivate)
        };
        if ui.selectable_label(*ctx.spot_tool_active, label).clicked() {
            *ctx.spot_tool_active = !*ctx.spot_tool_active;
        }
    });

    ui.horizontal(|ui| {
        if ui.button(t(Key::SpotsAdd)).clicked() {
            ctx.spots.push(SpotPatch::new(
                format!("spot_{}", ctx.spots.len() + 1),
                [0.5, 0.5],
                [0.58, 0.45],
                0.025,
            ));
            *ctx.active_spot_idx = Some(ctx.spots.len() - 1);
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            out.save_sidecar = true;
        }
        if !ctx.spots.is_empty() && ui.button(t(Key::SpotsClearAll)).clicked() {
            ctx.spots.clear();
            *ctx.active_spot_idx = None;
            out = SectionOutput::custom_and_preview();
            out.save_sidecar = true;
        }
    });

    if ctx.spots.is_empty() {
        ui.label(egui::RichText::new(t(Key::SpotsEmptyHint)).weak());
        return out;
    }

    let mut remove_idx: Option<usize> = None;

    for (i, spot) in ctx.spots.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut spot.enabled, format!("#{}", i + 1))
                    .changed()
                {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    out.save_sidecar = true;
                }

                if ui
                    .selectable_label(spot.mode == SpotMode::Heal, t(Key::SpotsModeHeal))
                    .clicked()
                {
                    spot.mode = SpotMode::Heal;
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    out.save_sidecar = true;
                }
                if ui
                    .selectable_label(spot.mode == SpotMode::Clone, t(Key::SpotsModeClone))
                    .clicked()
                {
                    spot.mode = SpotMode::Clone;
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    out.save_sidecar = true;
                }
                if ui
                    .selectable_label(spot.mode == SpotMode::AiInpaint, t(Key::SpotsModeAiInpaint))
                    .clicked()
                {
                    spot.mode = SpotMode::AiInpaint;
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    out.save_sidecar = true;
                }

                if ui.button("🗑").clicked() {
                    remove_idx = Some(i);
                }
            });

            ui.horizontal(|ui| {
                ui.label(t(Key::SpotsRadius));
                let resp = ui.add(egui::Slider::new(&mut spot.radius, 0.002..=0.15));
                if resp.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                }
                if resp.drag_stopped() || resp.clicked() {
                    out.save_sidecar = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label(t(Key::SpotsFeather));
                let resp = ui.add(egui::Slider::new(&mut spot.feather, 0.0..=1.0));
                if resp.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                }
                if resp.drag_stopped() || resp.clicked() {
                    out.save_sidecar = true;
                }
            });
        });
    }

    if let Some(rm) = remove_idx {
        ctx.spots.remove(rm);
        *ctx.active_spot_idx = ctx.active_spot_idx.and_then(|idx| {
            if idx == rm {
                None
            } else if idx > rm {
                Some(idx - 1)
            } else {
                Some(idx)
            }
        });
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        out.save_sidecar = true;
    }

    out
}
