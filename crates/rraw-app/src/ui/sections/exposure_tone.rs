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

    render_basic_tone_card(ui, tone, cur_lang, &mut out);
    ui.add_space(6.0);
    render_smart_lighting_card(ui, smart_lighting, cur_lang, &mut out);

    ui.add_space(4.0);

    if ui.button(t(Key::InspectorResetTone)).clicked() {
        reset_tone_defaults(tone, smart_lighting);
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    out
}

fn render_basic_tone_card(
    ui: &mut Ui,
    tone: &mut ToneGradingParams,
    cur_lang: Language,
    out: &mut SectionOutput,
) {
    let t = |key: Key| key.translate(cur_lang);
    let bypass_id = ui.scope_id().with("basic_tone_bypass");
    let stash_id = ui.scope_id().with("basic_tone_stash");
    let mut enabled = !ui.data(|d| d.get_temp::<bool>(bypass_id).unwrap_or(false));

    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut enabled,
                        egui::RichText::new(crate::i18n::tc(cur_lang, "ExposureToneBasicTitle"))
                            .strong(),
                    )
                    .changed()
                {
                    if enabled {
                        if let Some(s) = ui.data(|d| d.get_temp::<[f32; 5]>(stash_id)) {
                            tone.exposure_ev = s[0];
                            tone.contrast = s[1];
                            tone.highlights = s[2];
                            tone.shadows = s[3];
                            tone.blacks = s[4];
                        }
                        ui.data_mut(|d| d.insert_temp(bypass_id, false));
                    } else {
                        let snap = [
                            tone.exposure_ev,
                            tone.contrast,
                            tone.highlights,
                            tone.shadows,
                            tone.blacks,
                        ];
                        ui.data_mut(|d| {
                            d.insert_temp(stash_id, snap);
                            d.insert_temp(bypass_id, true);
                        });
                        tone.exposure_ev = 0.0;
                        tone.contrast = 0.0;
                        tone.highlights = 0.0;
                        tone.shadows = 0.0;
                        tone.blacks = 0.0;
                    }
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });
            ui.add_space(2.0);

            for (label_key, field, range) in [
                (
                    Key::InspectorParamExposure,
                    &mut tone.exposure_ev,
                    -5.0..=5.0,
                ),
                (
                    Key::InspectorParamContrast,
                    &mut tone.contrast,
                    -100.0..=100.0,
                ),
                (
                    Key::InspectorParamHighlights,
                    &mut tone.highlights,
                    -100.0..=100.0,
                ),
                (
                    Key::InspectorParamShadows,
                    &mut tone.shadows,
                    -100.0..=100.0,
                ),
                (Key::InspectorParamBlacks, &mut tone.blacks, -100.0..=100.0),
            ] {
                ui.label(t(label_key));
                let resp =
                    ui.add_enabled(enabled, egui::Slider::new(field, range).show_value(true));
                if resp.double_clicked() {
                    *field = 0.0;
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                } else if resp.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            }
        });
}

fn render_smart_lighting_card(
    ui: &mut Ui,
    smart_lighting: &mut SmartLightingParams,
    cur_lang: Language,
    out: &mut SectionOutput,
) {
    let t = |key: Key| key.translate(cur_lang);
    let stash_id = ui.scope_id().with("smart_lighting_card_stash");
    let mut card_enabled = smart_lighting.mode != SmartLightingMode::Off;

    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut card_enabled,
                        egui::RichText::new(t(Key::InspectorSmartLightingTitle)).strong(),
                    )
                    .on_hover_text(t(Key::InspectorSmartLightingTooltip))
                    .changed()
                {
                    if card_enabled {
                        if let Some(prev) = ui.data(|d| d.get_temp::<SmartLightingParams>(stash_id))
                        {
                            if prev.mode != SmartLightingMode::Off {
                                *smart_lighting = prev;
                            } else {
                                smart_lighting.mode = SmartLightingMode::Slight;
                            }
                        } else {
                            smart_lighting.mode = SmartLightingMode::Slight;
                        }
                    } else {
                        ui.data_mut(|d| d.insert_temp(stash_id, smart_lighting.clone()));
                        smart_lighting.mode = SmartLightingMode::Off;
                    }
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });

            let cur_mode = smart_lighting.mode;
            let mut new_mode = cur_mode;
            ui.horizontal_wrapped(|ui| {
                for (mode, label_key) in [
                    (SmartLightingMode::Off, Key::InspectorSmartLightingModeOff),
                    (
                        SmartLightingMode::Slight,
                        Key::InspectorSmartLightingModeSlight,
                    ),
                    (
                        SmartLightingMode::Medium,
                        Key::InspectorSmartLightingModeMedium,
                    ),
                    (
                        SmartLightingMode::Strong,
                        Key::InspectorSmartLightingModeStrong,
                    ),
                    (
                        SmartLightingMode::Custom,
                        Key::InspectorSmartLightingModeCustom,
                    ),
                ] {
                    if ui
                        .selectable_label(cur_mode == mode, t(label_key))
                        .clicked()
                    {
                        new_mode = mode;
                    }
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
                    render_smart_lighting_custom_slider(
                        ui,
                        (t(Key::InspectorSmartLightingShadowLift), "sl_shadow_lift"),
                        &mut smart_lighting.custom_shadow_lift,
                        0.50,
                        out,
                    );
                    render_smart_lighting_custom_slider(
                        ui,
                        (
                            t(Key::InspectorSmartLightingHighlightComp),
                            "sl_highlight_comp",
                        ),
                        &mut smart_lighting.custom_highlight_compression,
                        0.30,
                        out,
                    );
                }
            }
        });
}

fn render_smart_lighting_custom_slider(
    ui: &mut Ui,
    (label, id_salt): (&str, &str),
    value: &mut f32,
    default_on_value: f32,
    out: &mut SectionOutput,
) {
    let mut enabled = *value > 0.0;
    let stash_id = ui.scope_id().with(("smart_lighting_stash", id_salt));
    if ui.checkbox(&mut enabled, label).changed() {
        if enabled {
            let restored = ui
                .data(|d| d.get_temp::<f32>(stash_id))
                .filter(|v| *v > 0.0)
                .unwrap_or(default_on_value);
            *value = restored;
        } else {
            if *value > 0.0 {
                ui.data_mut(|d| d.insert_temp(stash_id, *value));
            }
            *value = 0.0;
        }
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    let mut pct = *value * 100.0;
    let resp = ui.add_enabled(
        enabled,
        egui::Slider::new(&mut pct, 0.0..=100.0)
            .suffix(" %")
            .show_value(true),
    );
    if resp.double_clicked() {
        if *value > 0.0 {
            ui.data_mut(|d| d.insert_temp(stash_id, *value));
        }
        *value = 0.0;
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    } else if resp.changed() {
        *value = (pct / 100.0).clamp(0.0, 1.0);
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }
}

/// Resets exposure/tone sliders and smart lighting to their default values.
pub(crate) fn reset_tone_defaults(
    tone: &mut ToneGradingParams,
    smart_lighting: &mut SmartLightingParams,
) {
    tone.exposure_ev = 0.0;
    tone.contrast = 0.0;
    tone.highlights = 0.0;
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
