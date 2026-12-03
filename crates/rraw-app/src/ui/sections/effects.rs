#![forbid(unsafe_code)]

//! Creative visual effects, film grain, halation, bloom, and post-crop vignetting inspector section.

use egui::Ui;

use super::SectionOutput;
use crate::grading::EffectsGradingParams;
use crate::i18n::{Key, Language};

fn slider_changed(
    ui: &mut Ui,
    label: &str,
    val: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> bool {
    ui.label(label);
    ui.add(egui::Slider::new(val, range).show_value(true))
        .changed()
}

/// Renders the Effects darkroom section with independent enable/disable toggles per effect.
pub fn render(
    ui: &mut Ui,
    effects: &mut EffectsGradingParams,
    cur_lang: Language,
) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |key: Key| key.translate(cur_lang);

    // 1. Creative Vignetting
    let mut changed = ui
        .checkbox(
            &mut effects.vignette_enabled,
            egui::RichText::new(t(Key::InspectorCreativeVignetteTitle)).strong(),
        )
        .changed();
    ui.add_enabled_ui(effects.vignette_enabled, |ui| {
        changed |= slider_changed(
            ui,
            t(Key::InspectorParamVignetteAmount),
            &mut effects.creative_vignette_amount,
            -100.0..=100.0,
        );
        if effects.creative_vignette_amount.abs() > 0.1 {
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamVignetteMidpoint),
                &mut effects.creative_vignette_midpoint,
                10.0..=90.0,
            );
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamVignetteFeather),
                &mut effects.creative_vignette_feather,
                10.0..=90.0,
            );
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamVignetteRoundness),
                &mut effects.creative_vignette_roundness,
                -100.0..=100.0,
            );
        }
    });

    ui.separator();

    // 2. Film Grain (ACEScg)
    let gh = &mut effects.grain_halation;
    changed |= ui
        .checkbox(
            &mut gh.grain_enabled,
            egui::RichText::new(t(Key::InspectorFilmGrainTitle)).strong(),
        )
        .changed();
    ui.add_enabled_ui(gh.grain_enabled, |ui| {
        changed |= slider_changed(
            ui,
            t(Key::InspectorParamGrainAmount),
            &mut gh.grain_amount,
            0.0..=100.0,
        );
        if gh.grain_amount > 0.1 {
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamGrainSize),
                &mut gh.grain_size,
                0.0..=100.0,
            );
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamGrainRoughness),
                &mut gh.grain_roughness,
                0.0..=100.0,
            );
        }
    });

    ui.separator();

    // 3. Halation (ACEScg)
    changed |= ui
        .checkbox(
            &mut gh.halation_enabled,
            egui::RichText::new(t(Key::InspectorHalationTitle)).strong(),
        )
        .changed();
    ui.add_enabled_ui(gh.halation_enabled, |ui| {
        changed |= slider_changed(
            ui,
            t(Key::InspectorParamHalationStrength),
            &mut gh.halation_strength,
            0.0..=100.0,
        );
        if gh.halation_strength > 0.1 {
            changed |= slider_changed(
                ui,
                t(Key::InspectorParamHalationThreshold),
                &mut gh.halation_threshold,
                0.0..=100.0,
            );
        }
    });

    ui.separator();

    // 4. Bloom (ACEScg)
    changed |= ui
        .checkbox(
            &mut gh.bloom_enabled,
            egui::RichText::new(t(Key::InspectorBloomTitle)).strong(),
        )
        .changed();
    ui.add_enabled_ui(gh.bloom_enabled, |ui| {
        changed |= slider_changed(
            ui,
            t(Key::InspectorParamBloomStrength),
            &mut gh.bloom_strength,
            0.0..=100.0,
        );
    });

    if changed {
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    ui.separator();

    if ui.button(t(Key::InspectorResetEffects)).clicked() {
        *effects = EffectsGradingParams::default();
        out.mark_custom_preset = true;
        out.needs_preview_update = true;
        ui.ctx().request_repaint();
    }

    out
}
