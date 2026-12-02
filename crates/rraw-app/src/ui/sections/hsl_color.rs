#![forbid(unsafe_code)]

//! ACEScg 8-band HSL mixer and Point Color inspector section.

use egui::Ui;
use rraw_core::{HslColorGradingParams, HSL_BAND_COUNT};

use super::SectionOutput;
use crate::i18n::{tc, Language};

const BAND_I18N_KEYS: [&str; HSL_BAND_COUNT] = [
    "Hsl.BandRed",
    "Hsl.BandOrange",
    "Hsl.BandYellow",
    "Hsl.BandGreen",
    "Hsl.BandAqua",
    "Hsl.BandBlue",
    "Hsl.BandPurple",
    "Hsl.BandMagenta",
];

fn pct_slider(ui: &mut Ui, label: &str, value: &mut f32, out: &mut SectionOutput) {
    ui.label(label);
    let mut pct = *value * 100.0;
    if ui
        .add(egui::Slider::new(&mut pct, -100.0..=100.0).show_value(true))
        .changed()
    {
        *value = (pct / 100.0).clamp(-1.0, 1.0);
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }
}

/// Renders the ACEScg 8-band HSL & Point Color darkroom section.
pub fn render(
    ui: &mut Ui,
    hsl: &mut HslColorGradingParams,
    picker_active: &mut bool,
    cur_lang: Language,
) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let band_idx_id = ui.scope_id().with("hsl_active_band");
    let mut active_band = ui
        .ctx()
        .data_mut(|d| d.get_temp::<usize>(band_idx_id).unwrap_or(0))
        .min(HSL_BAND_COUNT - 1);

    ui.horizontal_wrapped(|ui| {
        for (idx, key) in BAND_I18N_KEYS.iter().enumerate() {
            let selected = idx == active_band;
            if ui.selectable_label(selected, tc(cur_lang, key)).clicked() {
                active_band = idx;
                ui.ctx().data_mut(|d| d.insert_temp(band_idx_id, idx));
            }
        }
    });

    ui.add_space(4.0);
    let band = &mut hsl.bands[active_band];
    pct_slider(ui, tc(cur_lang, "Hsl.Hue"), &mut band.hue_shift, &mut out);
    pct_slider(
        ui,
        tc(cur_lang, "Hsl.Saturation"),
        &mut band.saturation,
        &mut out,
    );
    pct_slider(
        ui,
        tc(cur_lang, "Hsl.Luminance"),
        &mut band.luminance,
        &mut out,
    );

    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        if ui
            .checkbox(
                &mut hsl.point_color.enabled,
                tc(cur_lang, "Hsl.PointColorEnable"),
            )
            .changed()
        {
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            ui.ctx().request_repaint();
        }
        if ui
            .selectable_label(*picker_active, tc(cur_lang, "Hsl.PointPicker"))
            .clicked()
        {
            *picker_active = !*picker_active;
            ui.ctx().request_repaint();
        }
    });

    if hsl.point_color.enabled {
        let pc = &mut hsl.point_color;
        ui.label(tc(cur_lang, "Hsl.PointTargetHue"));
        if ui
            .add(egui::Slider::new(&mut pc.target_hue_deg, 0.0..=360.0).show_value(true))
            .changed()
        {
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            ui.ctx().request_repaint();
        }
        ui.label(tc(cur_lang, "Hsl.PointHueRange"));
        if ui
            .add(egui::Slider::new(&mut pc.hue_range, 0.05..=0.5).show_value(true))
            .changed()
        {
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            ui.ctx().request_repaint();
        }
        pct_slider(ui, tc(cur_lang, "Hsl.Hue"), &mut pc.hue_shift, &mut out);
        pct_slider(
            ui,
            tc(cur_lang, "Hsl.Saturation"),
            &mut pc.sat_shift,
            &mut out,
        );
        pct_slider(
            ui,
            tc(cur_lang, "Hsl.Luminance"),
            &mut pc.luma_shift,
            &mut out,
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_default_hsl_does_not_mutate_state() {
        let ctx = egui::Context::default();
        let mut hsl = HslColorGradingParams::neutral();
        let mut picker_active = false;
        let before = hsl;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let out = render(ui, &mut hsl, &mut picker_active, Language::Fr);
            assert_eq!(out, SectionOutput::nothing());
        });
        output.textures_delta.clear();
        assert_eq!(hsl, before);
        assert!(!picker_active);
    }
}
