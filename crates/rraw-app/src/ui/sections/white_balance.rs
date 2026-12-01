#![forbid(unsafe_code)]

//! White balance and color transform inspector section.

use egui::Ui;
use rraw_color::DisplayTransform;

use super::SectionOutput;
use crate::grading::{ColorGradingParams, ToneGradingParams};
use crate::i18n::{Key, Language};

/// Renders the White Balance & Color darkroom section.
pub fn render(
    ui: &mut Ui,
    color: &mut ColorGradingParams,
    tone: &mut ToneGradingParams,
    cur_lang: Language,
) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |key: Key| key.translate(cur_lang);

    ui.label(t(Key::InspectorParamKelvin));
    let r_k = ui.add(egui::Slider::new(&mut color.kelvin, 2000.0..=12000.0).show_value(true));
    if r_k.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamTint));
    let r_t = ui.add(egui::Slider::new(&mut color.tint, -50.0..=50.0).show_value(true));
    if r_t.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamVibrance));
    let r_vib = ui.add(egui::Slider::new(&mut tone.vibrance, -100.0..=100.0).show_value(true));
    if r_vib.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamSaturation));
    let r_sat = ui.add(egui::Slider::new(&mut tone.saturation, -100.0..=100.0).show_value(true));
    if r_sat.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamDrt));
    let drt_w = (ui.available_width() - 8.0).max(100.0);
    egui::ComboBox::from_id_salt("drt_select")
        .selected_text(format!("{:?}", color.display_transform))
        .width(drt_w)
        .show_ui(ui, |ui| {
            let c1 = ui.selectable_value(
                &mut color.display_transform,
                DisplayTransform::AgX,
                t(Key::InspectorDrtAgx),
            );
            let c2 = ui.selectable_value(
                &mut color.display_transform,
                DisplayTransform::OpenDrt,
                t(Key::InspectorDrtOpenDrt),
            );
            if c1.changed() || c2.changed() {
                out.mark_custom_preset = true;
                out.needs_preview_update = true;
                ui.ctx().request_repaint();
            }
        });

    let c_mono = ui.checkbox(&mut color.is_monochrome, t(Key::InspectorParamMonochrome));
    if c_mono.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    render_color_balance_controls(ui, &mut color.color_balance, cur_lang, &mut out);

    if ui.button(t(Key::InspectorResetColor)).clicked() {
        color.kelvin = 5500.0;
        color.tint = 0.0;
        tone.vibrance = 0.0;
        tone.saturation = 0.0;
        color.is_monochrome = false;
        color.color_balance = rraw_core::ColorBalanceParams::default();
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    out
}

fn render_color_balance_controls(
    ui: &mut Ui,
    cb: &mut rraw_core::ColorBalanceParams,
    cur_lang: Language,
    out: &mut SectionOutput,
) {
    let t = |key: Key| key.translate(cur_lang);
    ui.separator();
    ui.strong(t(Key::ColorBalanceTitle));

    for (id_salt, title_key, wheel) in [
        ("cb_shadows", Key::ColorBalanceShadows, &mut cb.shadows),
        ("cb_midtones", Key::ColorBalanceMidtones, &mut cb.midtones),
        (
            "cb_highlights",
            Key::ColorBalanceHighlights,
            &mut cb.highlights,
        ),
    ] {
        egui::CollapsingHeader::new(t(title_key))
            .id_salt(id_salt)
            .show(ui, |ui| {
                let mut changed = false;

                ui.label(t(Key::ColorBalanceHue));
                changed |= ui
                    .add(egui::Slider::new(&mut wheel.hue_deg, 0.0..=360.0).show_value(true))
                    .changed();

                ui.label(t(Key::ColorBalanceChroma));
                changed |= ui
                    .add(egui::Slider::new(&mut wheel.chroma, 0.0..=1.0).show_value(true))
                    .changed();

                ui.label(t(Key::ColorBalanceLuma));
                changed |= ui
                    .add(egui::Slider::new(&mut wheel.luma, -1.0..=1.0).show_value(true))
                    .changed();

                if changed {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });
    }
}
