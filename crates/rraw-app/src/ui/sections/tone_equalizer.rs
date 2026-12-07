//! 8-band EV Tone Equalizer inspector section.
#![forbid(unsafe_code)]

use crate::i18n::{Key, Language};
use crate::ui::sections::SectionOutput;
use egui::Ui;
use rraw_core::{ToneEqualizerParams, TONE_EQUALIZER_BANDS};

const BAND_KEYS: [Key; TONE_EQUALIZER_BANDS] = [
    Key::ToneEqualizerBand0,
    Key::ToneEqualizerBand1,
    Key::ToneEqualizerBand2,
    Key::ToneEqualizerBand3,
    Key::ToneEqualizerBand4,
    Key::ToneEqualizerBand5,
    Key::ToneEqualizerBand6,
    Key::ToneEqualizerBand7,
];

/// Renders the 8-band EV Tone Equalizer controls in linear ACEScg.
pub fn render(ui: &mut Ui, params: &mut ToneEqualizerParams, cur_lang: Language) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |k: Key| k.translate(cur_lang);

    for (i, band) in params
        .bands_ev
        .iter_mut()
        .enumerate()
        .take(TONE_EQUALIZER_BANDS)
    {
        let mut val = *band;
        let resp = ui.add(
            egui::Slider::new(&mut val, -3.0..=3.0)
                .text(t(BAND_KEYS[i]))
                .show_value(true),
        );
        if resp.changed() {
            *band = val;
            out = SectionOutput::custom_and_preview();
            ui.ctx().request_repaint();
        }
    }

    let mut smoothing = params.smoothing;
    let smooth_resp = ui.add(
        egui::Slider::new(&mut smoothing, 0.0..=1.0)
            .text(t(Key::ToneEqualizerSmoothing))
            .show_value(true),
    );
    if smooth_resp.changed() {
        params.smoothing = smoothing;
        out = SectionOutput::custom_and_preview();
        ui.ctx().request_repaint();
    }

    out
}
