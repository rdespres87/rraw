use serde::{Deserialize, Serialize};

use crate::grading::*;
use crate::i18n::Language;
use crate::mask_layers::*;
use crate::presets::*;

use super::enums::DarkroomSection;

/// Pre-computed 256-bin RGB/Luminance histogram and 64x64 Rec.709 Cb/Cr vectorscope.
#[derive(Debug, Clone)]
pub struct HistogramData {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub lum: [u32; 256],
    pub max_count: u32,
    pub shadow_clipped: u32,
    pub highlight_clipped: u32,
    /// Number of pixels exceeding the active Soft Proof target profile gamut.
    pub out_of_gamut_count: u32,
    /// 64x64 Rec.709 Cb/Cr vectorscope bin counts (row-major: `vy * 64 + vx`).
    pub vectorscope: Vec<u32>,
}

impl HistogramData {
    /// Accumulates a normalized `[0.0, 1.0]` RGB sample into a 64x64 vectorscope grid.
    #[inline]
    pub fn accumulate_vectorscope_bin(bins: &mut [u32], r: f32, g: f32, b: f32) {
        let rn = r.clamp(0.0, 1.0);
        let gn = g.clamp(0.0, 1.0);
        let bn = b.clamp(0.0, 1.0);
        let y = 0.2126 * rn + 0.7152 * gn + 0.0722 * bn;
        let cb = (bn - y) / 1.8556;
        let cr = (rn - y) / 1.5748;
        let vx = ((cb + 0.5).clamp(0.0, 1.0) * 63.0 + 0.5) as usize;
        let vy = ((0.5 - cr).clamp(0.0, 1.0) * 63.0 + 0.5) as usize;
        let idx = vy.min(63) * 64 + vx.min(63);
        if let Some(slot) = bins.get_mut(idx) {
            *slot = slot.saturating_add(1);
        }
    }
}

impl Default for HistogramData {
    fn default() -> Self {
        Self {
            r: [0; 256],
            g: [0; 256],
            b: [0; 256],
            lum: [0; 256],
            max_count: 1,
            shadow_clipped: 0,
            highlight_clipped: 0,
            out_of_gamut_count: 0,
            vectorscope: vec![0; 4096],
        }
    }
}

/// Active custom 3D CLUT state.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomClutState {
    pub name: String,
    pub path: Option<std::path::PathBuf>,
    pub lut: std::sync::Arc<rraw_color::ColorLut3d>,
    pub strength: f32,
}

/// Per-section enable/disable toggles for non-destructive single-click bypass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionToggles {
    #[serde(default = "default_true_bool")]
    pub exposure_tone: bool,
    #[serde(default = "default_true_bool")]
    pub tone_equalizer: bool,
    #[serde(default = "default_true_bool")]
    pub tone_curves: bool,
    #[serde(default = "default_true_bool")]
    pub white_balance: bool,
    #[serde(default = "default_true_bool")]
    pub color_wheels: bool,
    #[serde(default = "default_true_bool")]
    pub hsl_color: bool,
    #[serde(default = "default_true_bool")]
    pub detail_denoise: bool,
    #[serde(default = "default_true_bool")]
    pub optics: bool,
    #[serde(default = "default_true_bool")]
    pub effects: bool,
    #[serde(default = "default_true_bool")]
    pub spots: bool,
    #[serde(default = "default_true_bool")]
    pub local_masks: bool,
    #[serde(default = "default_true_bool")]
    pub masks: bool,
}

impl Default for SectionToggles {
    fn default() -> Self {
        Self {
            exposure_tone: true,
            tone_equalizer: true,
            tone_curves: true,
            white_balance: true,
            color_wheels: true,
            hsl_color: true,
            detail_denoise: true,
            optics: true,
            effects: true,
            spots: true,
            local_masks: true,
            masks: true,
        }
    }
}

impl SectionToggles {
    /// Returns all section toggles disabled for untouched raw baseline.
    #[must_use]
    pub const fn untouched_raw() -> Self {
        Self {
            exposure_tone: false,
            tone_equalizer: false,
            tone_curves: false,
            white_balance: false,
            color_wheels: false,
            hsl_color: false,
            detail_denoise: false,
            optics: false,
            effects: false,
            spots: false,
            local_masks: false,
            masks: false,
        }
    }
}

/// Darkroom grading parameters bound to reactive egui sliders.
#[derive(Debug, Clone, PartialEq)]
pub struct DarkroomGradingState {
    pub preset: GradingPreset,
    pub tone: ToneGradingParams,
    pub color: ColorGradingParams,
    pub denoise_sharpen: DenoiseSharpenParams,
    pub optics: OpticsGradingParams,
    pub effects: EffectsGradingParams,
    pub geometry: GeometryGradingParams,
    pub tone_curves: rraw_core::curves::ToneCurvesRecipe,
    pub custom_clut: Option<CustomClutState>,
    pub masks: MaskGradingState,
    pub soft_proof: rraw_color::SoftProofConfig,
    pub smart_lighting: rraw_core::SmartLightingParams,
    pub section_toggles: SectionToggles,
}

impl DarkroomGradingState {
    /// Creates a completely untouched raw sensor grading state with all corrections disabled.
    ///
    /// Used for the "Avant" / Original reference view in before-and-after split comparisons.
    #[must_use]
    pub fn untouched_raw() -> Self {
        Self {
            preset: GradingPreset::AsShot,
            tone: ToneGradingParams::untouched_raw(),
            color: ColorGradingParams::untouched_raw(),
            denoise_sharpen: DenoiseSharpenParams::untouched_raw(),
            optics: OpticsGradingParams::untouched_raw(),
            effects: EffectsGradingParams::untouched_raw(),
            geometry: GeometryGradingParams::untouched_raw(),
            tone_curves: rraw_core::curves::ToneCurvesRecipe::default(),
            custom_clut: None,
            masks: MaskGradingState::default(),
            soft_proof: rraw_color::SoftProofConfig::default(),
            smart_lighting: rraw_core::SmartLightingParams {
                mode: rraw_core::SmartLightingMode::Off,
                intensity: 0.0,
                custom_shadow_lift: 0.0,
                custom_highlight_compression: 0.0,
            },
            section_toggles: SectionToggles::default(),
        }
    }

    /// Returns whether the given darkroom section is currently enabled.
    #[must_use]
    pub const fn is_section_enabled(&self, section: DarkroomSection) -> bool {
        match section {
            DarkroomSection::ExposureTone => self.section_toggles.exposure_tone,
            DarkroomSection::ToneEqualizer => self.section_toggles.tone_equalizer,
            DarkroomSection::ToneCurves => self.section_toggles.tone_curves,
            DarkroomSection::WhiteBalanceColor => self.section_toggles.white_balance,
            DarkroomSection::ColorWheels => self.section_toggles.color_wheels,
            DarkroomSection::HslColor => self.section_toggles.hsl_color,
            DarkroomSection::SoftProofing => self.soft_proof.enabled,
            DarkroomSection::DetailDenoise => self.section_toggles.detail_denoise,
            DarkroomSection::Crop => self.geometry.crop_enabled,
            DarkroomSection::Straighten => self.geometry.straighten_enabled,
            DarkroomSection::Geometry => self.geometry.geometry_enabled,
            DarkroomSection::OpticalCorrections => self.section_toggles.optics,
            DarkroomSection::Effects => self.section_toggles.effects,
            DarkroomSection::Spots => self.section_toggles.spots,
            DarkroomSection::LocalMasks => self.section_toggles.local_masks,
            DarkroomSection::AiSemanticMasks => self.section_toggles.masks,
            DarkroomSection::Timelapse | DarkroomSection::LegacyOther => true,
        }
    }

    /// Enables or disables the given darkroom section without discarding its slider values.
    pub fn set_section_enabled(&mut self, section: DarkroomSection, enabled: bool) {
        match section {
            DarkroomSection::ExposureTone => self.section_toggles.exposure_tone = enabled,
            DarkroomSection::ToneEqualizer => self.section_toggles.tone_equalizer = enabled,
            DarkroomSection::ToneCurves => self.section_toggles.tone_curves = enabled,
            DarkroomSection::WhiteBalanceColor => self.section_toggles.white_balance = enabled,
            DarkroomSection::ColorWheels => self.section_toggles.color_wheels = enabled,
            DarkroomSection::HslColor => self.section_toggles.hsl_color = enabled,
            DarkroomSection::SoftProofing => self.soft_proof.enabled = enabled,
            DarkroomSection::DetailDenoise => self.section_toggles.detail_denoise = enabled,
            DarkroomSection::Crop => self.geometry.crop_enabled = enabled,
            DarkroomSection::Straighten => self.geometry.straighten_enabled = enabled,
            DarkroomSection::Geometry => self.geometry.geometry_enabled = enabled,
            DarkroomSection::OpticalCorrections => self.section_toggles.optics = enabled,
            DarkroomSection::Effects => self.section_toggles.effects = enabled,
            DarkroomSection::Spots => self.section_toggles.spots = enabled,
            DarkroomSection::LocalMasks => self.section_toggles.local_masks = enabled,
            DarkroomSection::AiSemanticMasks => self.section_toggles.masks = enabled,
            DarkroomSection::Timelapse | DarkroomSection::LegacyOther => {}
        }
    }

    /// Resolves a render-ready grading state with any disabled sections bypassed.
    #[must_use]
    pub fn resolved_for_render(&self) -> std::borrow::Cow<'_, Self> {
        if self.section_toggles == SectionToggles::default() && self.geometry.straighten_enabled {
            return std::borrow::Cow::Borrowed(self);
        }

        let mut out = self.clone();

        if !self.section_toggles.exposure_tone {
            let preserved_te = out.tone.tone_equalizer;
            out.tone = ToneGradingParams::untouched_raw();
            out.tone.tone_equalizer = preserved_te;
            out.smart_lighting = Self::untouched_raw().smart_lighting;
        }
        if !self.section_toggles.tone_equalizer {
            out.tone.tone_equalizer.enabled = false;
        }
        if !self.section_toggles.tone_curves {
            out.tone_curves = rraw_core::curves::ToneCurvesRecipe::default();
        }
        if !self.section_toggles.white_balance {
            let preserved_hsl = out.color.hsl_color;
            let preserved_cb = out.color.color_balance;
            out.color = ColorGradingParams::untouched_raw();
            out.color.hsl_color = preserved_hsl;
            out.color.color_balance = preserved_cb;
            out.custom_clut = None;
        }
        if !self.section_toggles.color_wheels {
            out.color.color_balance = rraw_core::ColorBalanceParams::default();
        }
        if !self.section_toggles.hsl_color {
            out.color.hsl_color = rraw_core::HslColorGradingParams::neutral();
        }
        if !self.section_toggles.detail_denoise {
            out.denoise_sharpen = DenoiseSharpenParams::untouched_raw();
        }
        if !self.geometry.straighten_enabled {
            out.geometry.rotation_degrees = 0.0;
            out.geometry.flip_horizontal = false;
            out.geometry.flip_vertical = false;
        }
        if !self.section_toggles.optics {
            out.optics = OpticsGradingParams::untouched_raw();
        }
        if !self.section_toggles.effects {
            out.effects = EffectsGradingParams::untouched_raw();
        }
        if !self.section_toggles.spots {
            out.masks.spots.clear();
        }
        if !self.section_toggles.local_masks {
            out.masks.local_masks.clear();
        }
        if !self.section_toggles.masks {
            out.masks.semantic_masks.clear();
            out.masks.person_masks.clear();
            out.masks.lasso_masks.clear();
        }

        std::borrow::Cow::Owned(out)
    }

    /// Returns a mutable reference to the semantic mask layer for `category`, creating it if absent.
    pub fn upsert_semantic_mask(
        &mut self,
        category: rraw_core::SemanticMaskCategory,
    ) -> &mut SemanticMaskLayer {
        self.masks.upsert_semantic_mask(category)
    }

    /// Removes the semantic mask layer for `category` if present.
    pub fn remove_semantic_mask(&mut self, category: rraw_core::SemanticMaskCategory) {
        self.masks.remove_semantic_mask(category);
    }

    /// Converts all configured local and semantic mask layers into `rraw_core::Stage6MasksParams` for GPU Stage 6.
    #[must_use]
    pub fn to_stage6_masks_params(&self) -> rraw_core::Stage6MasksParams {
        let mut masks = Vec::new();
        for mask in &self.masks.local_masks {
            if !mask.enabled {
                continue;
            }
            match &mask.kind {
                LocalMaskKind::LinearGradient { start, end } => {
                    masks.push(rraw_core::GeometricMask {
                        id: mask.id.clone(),
                        kind: rraw_core::MaskKind::LinearGradient {
                            start: *start,
                            end: *end,
                        },
                        exposure_offset_ev: mask.exposure_ev,
                        temperature_shift: mask.temperature_shift,
                        invert: mask.invert,
                        feather: mask.feather.clamp(0.05, 1.0),
                        opacity: mask.opacity,
                        enabled: mask.enabled,
                        parametric: mask.parametric.clone(),
                        blend_op: mask.blend_op,
                    });
                }
                LocalMaskKind::RadialGradient {
                    center,
                    radius,
                    rotation_deg,
                } => {
                    masks.push(rraw_core::GeometricMask {
                        id: mask.id.clone(),
                        kind: rraw_core::MaskKind::RadialGradient {
                            center: *center,
                            radius: *radius,
                            rotation_deg: *rotation_deg,
                        },
                        exposure_offset_ev: mask.exposure_ev,
                        temperature_shift: mask.temperature_shift,
                        invert: mask.invert,
                        feather: mask.feather.clamp(0.05, 1.0),
                        opacity: mask.opacity,
                        enabled: mask.enabled,
                        parametric: mask.parametric.clone(),
                        blend_op: mask.blend_op,
                    });
                }
                LocalMaskKind::FreehandBrush { dabs, .. } => {
                    for (dab_idx, dab) in dabs.iter().enumerate() {
                        if dab.erase {
                            continue;
                        }
                        masks.push(rraw_core::GeometricMask {
                            id: format!("{}_{dab_idx}", mask.id),
                            kind: rraw_core::MaskKind::RadialGradient {
                                center: dab.pos,
                                radius: [dab.radius, dab.radius],
                                rotation_deg: 0.0,
                            },
                            exposure_offset_ev: mask.exposure_ev,
                            temperature_shift: mask.temperature_shift,
                            invert: mask.invert,
                            feather: mask.feather.clamp(0.05, 1.0),
                            opacity: (mask.opacity * dab.flow).clamp(0.0, 1.0),
                            enabled: mask.enabled,
                            parametric: mask.parametric.clone(),
                            blend_op: rraw_core::MaskBlendOp::Add,
                        });
                    }
                }
                LocalMaskKind::RangeMask => {
                    masks.push(rraw_core::GeometricMask {
                        id: mask.id.clone(),
                        kind: rraw_core::MaskKind::ParametricColor {
                            luminance: None,
                            chroma: None,
                            hue_deg: None,
                        },
                        exposure_offset_ev: mask.exposure_ev,
                        temperature_shift: mask.temperature_shift,
                        invert: mask.invert,
                        feather: mask.feather.clamp(0.05, 1.0),
                        opacity: mask.opacity,
                        enabled: mask.enabled,
                        parametric: mask.parametric.clone(),
                        blend_op: mask.blend_op,
                    });
                }
            }
        }
        for layer in &self.masks.semantic_masks {
            masks.push(rraw_core::GeometricMask {
                id: format!("ai_{}", layer.category.id_str()),
                kind: rraw_core::MaskKind::SemanticAi {
                    category: layer.category,
                    invert: layer.invert,
                    feather: layer.feather,
                },
                exposure_offset_ev: layer.exposure_ev,
                temperature_shift: layer.temperature_shift,
                invert: layer.invert,
                feather: layer.feather,
                opacity: layer.opacity,
                enabled: layer.enabled,
                parametric: rraw_core::ParametricQualifier::default(),
                blend_op: layer.blend_op,
            });
        }
        for layer in &self.masks.person_masks {
            if layer.is_neutral() {
                continue;
            }
            masks.push(rraw_core::GeometricMask {
                id: format!("person_{}", layer.region.id_str()),
                kind: rraw_core::MaskKind::PersonAi {
                    region: layer.region,
                    invert: layer.invert,
                    feather: layer.feather,
                },
                exposure_offset_ev: layer.exposure_ev,
                temperature_shift: layer.temperature_shift,
                invert: layer.invert,
                feather: layer.feather,
                opacity: layer.opacity,
                enabled: layer.enabled,
                parametric: rraw_core::ParametricQualifier::default(),
                blend_op: layer.blend_op,
            });
        }
        for layer in &self.masks.lasso_masks {
            if !layer.is_stage6_renderable() {
                continue;
            }
            masks.push(rraw_core::GeometricMask {
                id: layer.id.clone(),
                kind: rraw_core::MaskKind::LassoAi {
                    points: layer.points.clone(),
                    prompts: layer.prompts.clone(),
                    invert: layer.invert,
                    feather: layer.feather,
                },
                exposure_offset_ev: layer.exposure_ev,
                temperature_shift: layer.temperature_shift,
                invert: layer.invert,
                feather: layer.feather,
                opacity: layer.opacity,
                enabled: layer.enabled,
                parametric: rraw_core::ParametricQualifier::default(),
                blend_op: layer.blend_op,
            });
        }
        rraw_core::Stage6MasksParams { masks }
    }
}

impl Default for DarkroomGradingState {
    fn default() -> Self {
        Self {
            preset: GradingPreset::AsShot,
            tone: ToneGradingParams::default(),
            color: ColorGradingParams::default(),
            denoise_sharpen: DenoiseSharpenParams::default(),
            optics: OpticsGradingParams::default(),
            effects: EffectsGradingParams::default(),
            geometry: GeometryGradingParams::default(),
            tone_curves: rraw_core::curves::ToneCurvesRecipe::default(),
            custom_clut: None,
            masks: MaskGradingState::default(),
            soft_proof: rraw_color::SoftProofConfig::default(),
            smart_lighting: rraw_core::SmartLightingParams {
                mode: rraw_core::SmartLightingMode::Slight,
                intensity: 1.0,
                custom_shadow_lift: 0.0,
                custom_highlight_compression: 0.0,
            },
            section_toggles: SectionToggles::default(),
        }
    }
}

/// Selects which parameter groups are copied during a selective recipe paste (`Cmd+Shift+V`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectivePasteMask {
    pub tone_and_preset: bool,
    pub color_and_lut: bool,
    pub tone_curves: bool,
    pub effects: bool,
    pub denoise_sharpen: bool,
    pub optics: bool,
    pub geometry: bool,
    pub masks: bool,
}

impl Default for SelectivePasteMask {
    fn default() -> Self {
        Self {
            tone_and_preset: true,
            color_and_lut: true,
            tone_curves: true,
            effects: true,
            denoise_sharpen: false,
            optics: false,
            geometry: false,
            masks: false,
        }
    }
}

impl SelectivePasteMask {
    /// Returns a mask with all grading groups enabled.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            tone_and_preset: true,
            color_and_lut: true,
            tone_curves: true,
            effects: true,
            denoise_sharpen: true,
            optics: true,
            geometry: true,
            masks: true,
        }
    }

    /// Returns a mask with all grading groups disabled.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            tone_and_preset: false,
            color_and_lut: false,
            tone_curves: false,
            effects: false,
            denoise_sharpen: false,
            optics: false,
            geometry: false,
            masks: false,
        }
    }

    /// Returns `true` if at least one parameter group is selected.
    #[must_use]
    pub const fn any_selected(&self) -> bool {
        self.tone_and_preset
            || self.color_and_lut
            || self.tone_curves
            || self.effects
            || self.denoise_sharpen
            || self.optics
            || self.geometry
            || self.masks
    }
}

/// In-memory recipe clipboard storing an immutable `Arc` snapshot of grading state.
#[derive(Debug, Clone, PartialEq)]
pub struct GradingRecipeClipboard {
    pub snapshot: std::sync::Arc<DarkroomGradingState>,
}

impl GradingRecipeClipboard {
    /// Creates a new snapshot from the provided `DarkroomGradingState`.
    #[must_use]
    pub fn from_grading(grading: &DarkroomGradingState) -> Self {
        Self {
            snapshot: std::sync::Arc::new(grading.clone()),
        }
    }

    /// Applies the default color and tone recipe to target `DarkroomGradingState`,
    /// leaving photo-dependent geometry, masks, optical corrections, and denoise intact.
    pub fn apply_to_grading(&self, grading: &mut DarkroomGradingState) {
        self.apply_selective_to_grading(grading, &SelectivePasteMask::default());
    }

    /// Applies only the parameter groups enabled in `mask` onto `grading`.
    pub fn apply_selective_to_grading(
        &self,
        grading: &mut DarkroomGradingState,
        mask: &SelectivePasteMask,
    ) {
        if mask.tone_and_preset {
            grading.preset = self.snapshot.preset;
            grading.tone = self.snapshot.tone.clone();
            grading.smart_lighting = self.snapshot.smart_lighting.clone();
            grading.section_toggles.exposure_tone = self.snapshot.section_toggles.exposure_tone;
        }
        if mask.color_and_lut {
            grading.color = self.snapshot.color.clone();
            grading.custom_clut = self.snapshot.custom_clut.clone();
            grading.section_toggles.white_balance = self.snapshot.section_toggles.white_balance;
        }
        if mask.tone_curves {
            grading.tone_curves = self.snapshot.tone_curves.clone();
            grading.section_toggles.tone_curves = self.snapshot.section_toggles.tone_curves;
        }
        if mask.effects {
            grading.effects.vignette_enabled = self.snapshot.effects.vignette_enabled;
            grading.effects.creative_vignette_amount =
                self.snapshot.effects.creative_vignette_amount;
            grading.effects.creative_vignette_midpoint =
                self.snapshot.effects.creative_vignette_midpoint;
            grading.effects.creative_vignette_feather =
                self.snapshot.effects.creative_vignette_feather;
            grading.effects.creative_vignette_roundness =
                self.snapshot.effects.creative_vignette_roundness;
            grading.effects.grain_halation = self.snapshot.effects.grain_halation;
            grading.section_toggles.effects = self.snapshot.section_toggles.effects;
        }
        if mask.denoise_sharpen {
            grading.denoise_sharpen = self.snapshot.denoise_sharpen.clone();
            grading.section_toggles.detail_denoise = self.snapshot.section_toggles.detail_denoise;
        }
        if mask.optics {
            grading.optics = self.snapshot.optics.clone();
            grading.section_toggles.optics = self.snapshot.section_toggles.optics;
        }
        if mask.geometry {
            grading.geometry = self.snapshot.geometry.clone();
        }
        if mask.masks {
            grading.masks = self.snapshot.masks.clone();
            grading.section_toggles.spots = self.snapshot.section_toggles.spots;
            grading.section_toggles.local_masks = self.snapshot.section_toggles.local_masks;
            grading.section_toggles.masks = self.snapshot.section_toggles.masks;
        }
    }

    /// Formats a concise human-readable summary of the clipboard recipe in the requested language.
    #[must_use]
    pub fn summary(&self, lang: Language) -> String {
        let preset_name = self.snapshot.preset.name_lang(lang);
        let exp_sign = if self.snapshot.tone.exposure_ev >= 0.0 {
            "+"
        } else {
            ""
        };
        format!(
            "{} · {}{:0.2} EV · {:0.0}K",
            preset_name, exp_sign, self.snapshot.tone.exposure_ev, self.snapshot.color.kelvin
        )
    }
}
