#![forbid(unsafe_code)]

//! Exposure and basic tone grading inspector section.

use egui::Ui;
use rraw_core::{SmartLightingMode, SmartLightingParams};

use super::SectionOutput;
use crate::grading::ToneGradingParams;
use crate::i18n::{Key, Language};

/// Renders the Exposure & Tone darkroom section.
pub fn render(
    ui: &mut Ui,
    tone: &mut ToneGradingParams,
    smart_lighting: &mut SmartLightingParams,
    cur_lang: Language,
) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |key: Key| key.translate(cur_lang);

    ui.label(t(Key::InspectorParamExposure));
    let r1 = ui.add(egui::Slider::new(&mut tone.exposure_ev, -5.0..=5.0).show_value(true));
    if r1.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamContrast));
    let r2 = ui.add(egui::Slider::new(&mut tone.contrast, -100.0..=100.0).show_value(true));
    if r2.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamHighlights));
    let r3 = ui.add(egui::Slider::new(&mut tone.highlights, -100.0..=100.0).show_value(true));
    if r3.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamShadows));
    let r4 = ui.add(egui::Slider::new(&mut tone.shadows, -100.0..=100.0).show_value(true));
    if r4.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.label(t(Key::InspectorParamBlacks));
    let r5 = ui.add(egui::Slider::new(&mut tone.blacks, -100.0..=100.0).show_value(true));
    if r5.changed() {
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(t(Key::InspectorSmartLightingTitle)).strong())
            .on_hover_text(t(Key::InspectorSmartLightingTooltip));
    });

    let cur_mode = smart_lighting.mode;
    let mut new_mode = cur_mode;
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(
                cur_mode == SmartLightingMode::Off,
                t(Key::InspectorSmartLightingModeOff),
            )
            .clicked()
        {
            new_mode = SmartLightingMode::Off;
        }
        if ui
            .selectable_label(
                cur_mode == SmartLightingMode::Slight,
                t(Key::InspectorSmartLightingModeSlight),
            )
            .clicked()
        {
            new_mode = SmartLightingMode::Slight;
        }
        if ui
            .selectable_label(
                cur_mode == SmartLightingMode::Medium,
                t(Key::InspectorSmartLightingModeMedium),
            )
            .clicked()
        {
            new_mode = SmartLightingMode::Medium;
        }
        if ui
            .selectable_label(
                cur_mode == SmartLightingMode::Strong,
                t(Key::InspectorSmartLightingModeStrong),
            )
            .clicked()
        {
            new_mode = SmartLightingMode::Strong;
        }
        if ui
            .selectable_label(
                cur_mode == SmartLightingMode::Custom,
                t(Key::InspectorSmartLightingModeCustom),
            )
            .clicked()
        {
            new_mode = SmartLightingMode::Custom;
        }
    });

    if new_mode != cur_mode {
        smart_lighting.mode = new_mode;
        if smart_lighting.intensity <= 0.0 {
            smart_lighting.intensity = 1.0;
        }
        if new_mode == SmartLightingMode::Custom
            && smart_lighting.custom_shadow_lift == 0.0
            && smart_lighting.custom_highlight_compression == 0.0
        {
            smart_lighting.custom_shadow_lift = 0.50;
            smart_lighting.custom_highlight_compression = 0.30;
        }
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    if smart_lighting.is_active() {
        let mut intensity_pct = if smart_lighting.intensity <= 1.0 {
            smart_lighting.intensity * 100.0
        } else {
            smart_lighting.intensity
        };
        ui.add_space(2.0);
        ui.label(t(Key::InspectorSmartLightingIntensity));
        let r_int = ui.add(
            egui::Slider::new(&mut intensity_pct, 0.0..=100.0)
                .suffix(" %")
                .show_value(true),
        );
        if r_int.changed() {
            smart_lighting.intensity = intensity_pct / 100.0;
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            ui.ctx().request_repaint();
        }

        if smart_lighting.mode == SmartLightingMode::Custom {
            ui.label(t(Key::InspectorSmartLightingShadowLift));
            let mut shadow_pct = smart_lighting.custom_shadow_lift * 100.0;
            let r_sh = ui.add(
                egui::Slider::new(&mut shadow_pct, 0.0..=100.0)
                    .suffix(" %")
                    .show_value(true),
            );
            if r_sh.changed() {
                smart_lighting.custom_shadow_lift = shadow_pct / 100.0;
                out.mark_custom_preset = true;
                out.needs_preview_update = true;
                ui.ctx().request_repaint();
            }

            ui.label(t(Key::InspectorSmartLightingHighlightComp));
            let mut high_pct = smart_lighting.custom_highlight_compression * 100.0;
            let r_hi = ui.add(
                egui::Slider::new(&mut high_pct, 0.0..=100.0)
                    .suffix(" %")
                    .show_value(true),
            );
            if r_hi.changed() {
                smart_lighting.custom_highlight_compression = high_pct / 100.0;
                out.mark_custom_preset = true;
                out.needs_preview_update = true;
                ui.ctx().request_repaint();
            }
        }
    }

    ui.add_space(4.0);
    for (label_key, field) in [
        (
            "InspectorParamMicroDetail",
            &mut tone.local_detail.micro_detail,
        ),
        ("InspectorParamTexture", &mut tone.local_detail.texture),
        ("InspectorParamClarity", &mut tone.local_detail.clarity),
        ("InspectorParamDehaze", &mut tone.local_detail.dehaze),
    ] {
        ui.label(crate::i18n::tc(cur_lang, label_key));
        let mut pct = *field * 100.0;
        if ui
            .add(egui::Slider::new(&mut pct, -100.0..=100.0).show_value(true))
            .changed()
        {
            *field = (pct / 100.0).clamp(-1.0, 1.0);
            out.mark_custom_preset = true;
            out.needs_preview_update = true;
            ui.ctx().request_repaint();
        }
    }

    ui.add_space(4.0);

    if ui.button(t(Key::InspectorResetTone)).clicked() {
        reset_tone_defaults(tone, smart_lighting);
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    out
}

/// Resets exposure/tone sliders and smart lighting to their default values.
pub(crate) fn reset_tone_defaults(
    tone: &mut ToneGradingParams,
    smart_lighting: &mut SmartLightingParams,
) {
    tone.exposure_ev = 0.0;
    tone.contrast = 0.0;
    tone.highlights = 0.0;
    tone.local_detail = rraw_core::LocalDetailParams::neutral();
    tone.shadows = 0.0;
    tone.blacks = 0.0;
    *smart_lighting = crate::state::DarkroomGradingState::default().smart_lighting;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DarkroomGradingState;

    #[test]
    fn initial_frame_render_does_not_mutate_default_smart_lighting() {
        let mut grading = DarkroomGradingState::default();
        let before = grading.clone();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let out = render(
                ui,
                &mut grading.tone,
                &mut grading.smart_lighting,
                Language::Fr,
            );
            assert!(!out.needs_preview_update);
            assert!(!out.mark_custom_preset);
            assert!(!out.save_sidecar);
        });
        output.textures_delta.clear();
        assert_eq!(
            grading, before,
            "Rendering Exposure/Tone section with default state must not mutate grading"
        );
    }

    #[test]
    fn reset_tone_defaults_restores_smart_lighting_slight() {
        let mut tone = ToneGradingParams {
            exposure_ev: 1.5,
            contrast: 20.0,
            highlights: -15.0,
            shadows: 30.0,
            blacks: -10.0,
            ..Default::default()
        };
        let mut smart_lighting = SmartLightingParams {
            mode: SmartLightingMode::Off,
            intensity: 0.4,
            custom_shadow_lift: 0.2,
            custom_highlight_compression: 0.3,
        };
        reset_tone_defaults(&mut tone, &mut smart_lighting);
        assert_eq!(tone.exposure_ev, 0.0);
        assert_eq!(tone.contrast, 0.0);
        assert_eq!(tone.highlights, 0.0);
        assert_eq!(tone.shadows, 0.0);
        assert_eq!(tone.blacks, 0.0);
        assert_eq!(
            smart_lighting,
            DarkroomGradingState::default().smart_lighting
        );
        assert_eq!(smart_lighting.mode, SmartLightingMode::Slight);
    }
}
