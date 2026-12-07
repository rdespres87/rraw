#![forbid(unsafe_code)]

use crate::app::RrawApp;
use crate::state::*;
use crate::ui::sections;

impl RrawApp {
    /// Returns true if a darkroom section contains non-default adjustment values.
    #[must_use]
    pub fn is_section_active(&self, section: DarkroomSection) -> bool {
        if !self.session.grading.is_section_enabled(section) {
            return false;
        }
        match section {
            DarkroomSection::ExposureTone => {
                self.session.grading.tone.exposure_ev != 0.0
                    || self.session.grading.tone.contrast != 0.0
                    || self.session.grading.tone.highlights != 0.0
                    || self.session.grading.tone.shadows != 0.0
                    || self.session.grading.tone.blacks != 0.0
                    || self.session.grading.tone.saturation != 0.0
                    || self.session.grading.tone.vibrance != 0.0
                    || self.session.grading.smart_lighting.mode
                        != rraw_core::SmartLightingMode::Slight
                    || (self.session.grading.smart_lighting.intensity - 1.0).abs() > 0.01
                    || self.session.grading.smart_lighting.custom_shadow_lift != 0.0
                    || self
                        .session
                        .grading
                        .smart_lighting
                        .custom_highlight_compression
                        != 0.0
            }
            DarkroomSection::ToneEqualizer => {
                !self.session.grading.tone.tone_equalizer.is_neutral()
            }
            DarkroomSection::ToneCurves => !self.session.grading.tone_curves.is_identity(),
            DarkroomSection::WhiteBalanceColor => {
                (self.session.grading.color.kelvin - 5500.0).abs() > 1.0
                    || self.session.grading.color.tint != 0.0
                    || self.session.grading.custom_clut.is_some()
                    || self.session.grading.color.is_monochrome
            }
            DarkroomSection::ColorWheels => !self.session.grading.color.color_balance.is_neutral(),
            DarkroomSection::HslColor => !self.session.grading.color.hsl_color.is_neutral(),
            DarkroomSection::SoftProofing => self.session.grading.soft_proof.enabled,
            DarkroomSection::DetailDenoise => {
                self.session.grading.denoise_sharpen.is_active()
                    || !self.session.grading.tone.local_detail.is_neutral()
            }
            DarkroomSection::Crop => self.session.grading.geometry.crop_enabled,
            DarkroomSection::Straighten => {
                self.session.grading.geometry.rotation_degrees != 0.0
                    || self.session.grading.geometry.flip_horizontal
                    || self.session.grading.geometry.flip_vertical
            }
            DarkroomSection::Geometry => {
                self.session.grading.geometry.keystone_vertical != 0.0
                    || self.session.grading.geometry.keystone_horizontal != 0.0
            }
            DarkroomSection::OpticalCorrections => {
                self.session.grading.optics.optical_tab
                    != crate::state::OpticalCorrectionTab::Profile
                    || !self.session.grading.optics.lens_profile_auto
                    || (self.session.grading.optics.lens_distortion_strength - 100.0).abs() > 0.01
                    || (self.session.grading.optics.lens_vignette_strength - 100.0).abs() > 0.01
                    || (self.session.grading.optics.lens_ca_strength - 100.0).abs() > 0.01
                    || self.session.grading.optics.distortion_amount != 0.0
                    || self.session.grading.optics.defringe_purple_amount != 0.0
                    || self.session.grading.optics.defringe_green_amount != 0.0
                    || (self.session.grading.optics.defringe_threshold - 0.08).abs() > 0.005
                    || self.session.grading.optics.defringe_preview_mask
                    || (self.session.grading.optics.vignette_amount - 50.0).abs() > 0.01
            }
            DarkroomSection::Effects => self.session.grading.effects.is_active(),
            DarkroomSection::Spots => !self.session.grading.masks.spots.is_empty(),
            DarkroomSection::LocalMasks => !self.session.grading.masks.local_masks.is_empty(),
            DarkroomSection::AiSemanticMasks => {
                !self.session.grading.masks.semantic_masks.is_empty()
                    || !self.session.grading.masks.person_masks.is_empty()
                    || !self.session.grading.masks.lasso_masks.is_empty()
            }
            DarkroomSection::Timelapse => false,
            DarkroomSection::LegacyOther => false,
        }
    }

    /// Resets all parameters of a specific darkroom section back to standard defaults.
    pub fn reset_section(&mut self, section: DarkroomSection) {
        if !matches!(
            section,
            DarkroomSection::LocalMasks | DarkroomSection::AiSemanticMasks
        ) {
            self.session.grading.masks.active_brush_mask_idx = None;
            self.session.grading.masks.active_lasso_mask_idx = None;
        }
        self.record_undo_snapshot();
        match section {
            DarkroomSection::ExposureTone => {
                self.session.grading.tone.exposure_ev = 0.0;
                self.session.grading.tone.contrast = 0.0;
                self.session.grading.tone.highlights = 0.0;
                self.session.grading.tone.shadows = 0.0;
                self.session.grading.tone.blacks = 0.0;
                self.session.grading.tone.saturation = 0.0;
                self.session.grading.tone.vibrance = 0.0;
                self.session.grading.smart_lighting =
                    DarkroomGradingState::default().smart_lighting;
            }
            DarkroomSection::ToneEqualizer => {
                self.session.grading.tone.tone_equalizer =
                    rraw_core::ToneEqualizerParams::neutral();
            }
            DarkroomSection::ToneCurves => {
                self.session.grading.tone_curves = rraw_core::curves::ToneCurvesRecipe::default();
            }
            DarkroomSection::WhiteBalanceColor => {
                self.session.grading.color.kelvin = 5500.0;
                self.session.grading.color.tint = 0.0;
                self.session.grading.custom_clut = None;
                self.session.grading.color.is_monochrome = false;
                self.session.grading.color.display_transform = rraw_color::DisplayTransform::AgX;
            }
            DarkroomSection::ColorWheels => {
                self.session.grading.color.color_balance = rraw_core::ColorBalanceParams::default();
            }
            DarkroomSection::HslColor => {
                self.session.grading.color.hsl_color = rraw_core::HslColorGradingParams::neutral();
            }
            DarkroomSection::SoftProofing => {
                self.session.grading.soft_proof.enabled = false;
                self.session.grading.soft_proof.show_gamut_warning = false;
            }
            DarkroomSection::DetailDenoise => {
                self.session.grading.denoise_sharpen =
                    crate::grading::DenoiseSharpenParams::default();
            }
            DarkroomSection::Crop => {
                self.session.grading.geometry.crop_enabled = false;
                self.session.grading.geometry.crop_left = 0.0;
                self.session.grading.geometry.crop_top = 0.0;
                self.session.grading.geometry.crop_right = 1.0;
                self.session.grading.geometry.crop_bottom = 1.0;
            }
            DarkroomSection::Straighten => {
                self.session.grading.geometry.straighten_enabled = true;
                self.session.grading.geometry.rotation_degrees = 0.0;
                self.session.grading.geometry.flip_horizontal = false;
                self.session.grading.geometry.flip_vertical = false;
            }
            DarkroomSection::Geometry => {
                self.session.grading.geometry.geometry_enabled = true;
                self.session.grading.geometry.keystone_vertical = 0.0;
                self.session.grading.geometry.keystone_horizontal = 0.0;
                self.session.grading.geometry.auto_crop_geometry = true;
            }
            DarkroomSection::OpticalCorrections => {
                self.session.grading.optics.optical_tab =
                    crate::state::OpticalCorrectionTab::Profile;
                self.session.grading.optics.lens_profile_auto = true;
                self.session.grading.optics.lens_distortion_strength = 100.0;
                self.session.grading.optics.lens_vignette_strength = 100.0;
                self.session.grading.optics.lens_ca_strength = 100.0;
                self.session.grading.optics.distortion_correction = true;
                self.session.grading.optics.distortion_amount = 0.0;
                self.session.grading.optics.chromatic_aberration_correction = true;
                self.session.grading.optics.defringe_purple_amount = 0.0;
                self.session.grading.optics.defringe_green_amount = 0.0;
                self.session.grading.optics.defringe_threshold = 0.08;
                self.session.grading.optics.defringe_preview_mask = false;
                self.session.grading.optics.vignette_correction = true;
                self.session.grading.optics.vignette_amount = 50.0;
            }
            DarkroomSection::Effects => {
                self.session.grading.effects = EffectsGradingParams::default();
            }
            DarkroomSection::Spots => {
                self.session.grading.masks.spots.clear();
                self.session.grading.masks.active_spot_idx = None;
                self.session.grading.masks.spot_tool_active = false;
            }
            DarkroomSection::LocalMasks => {
                self.session.grading.masks.local_masks.clear();
                self.session.grading.masks.active_brush_mask_idx = None;
                self.session.grading.masks.active_parametric_picker = None;
                self.session.grading.masks.show_local_mask_overlay = None;
            }
            DarkroomSection::AiSemanticMasks => {
                self.session.grading.masks.semantic_masks.clear();
                self.session.grading.masks.person_masks.clear();
                self.session.grading.masks.lasso_masks.clear();
                self.session.grading.masks.active_lasso_mask_idx = None;
                self.session.grading.masks.show_semantic_mask_overlay = None;
                self.session.grading.masks.show_person_mask_overlay = None;
                self.session.grading.masks.show_lasso_mask_overlay = None;
            }
            DarkroomSection::Timelapse | DarkroomSection::LegacyOther => {}
        }
        if !matches!(
            section,
            DarkroomSection::Crop | DarkroomSection::SoftProofing
        ) {
            self.session.grading.set_section_enabled(section, true);
        }

        self.session.grading.preset = GradingPreset::Custom;
        self.session.current_preset = GradingPreset::Custom;
        self.session.needs_preview_update = true;
        self.save_current_photo_sidecar();
    }

    /// Dispatches the body UI of a single darkroom inspector section.
    pub(super) fn render_darkroom_section_body(
        &mut self,
        ui: &mut egui::Ui,
        section: DarkroomSection,
        cur_lang: crate::i18n::Language,
    ) -> sections::SectionOutput {
        match section {
            DarkroomSection::ExposureTone => sections::exposure_tone::render(
                ui,
                &mut self.session.grading.tone,
                &mut self.session.grading.smart_lighting,
                cur_lang,
            ),
            DarkroomSection::WhiteBalanceColor => sections::white_balance::render(
                ui,
                &mut self.session.grading.color,
                &mut self.session.grading.tone,
                cur_lang,
            ),
            DarkroomSection::ToneEqualizer => sections::tone_equalizer::render(
                ui,
                &mut self.session.grading.tone.tone_equalizer,
                cur_lang,
            ),
            DarkroomSection::ColorWheels => sections::color_wheels::render(
                ui,
                &mut self.session.grading.color.color_balance,
                cur_lang,
            ),
            DarkroomSection::HslColor => self.with_canvas_tool_reconcile(|app| {
                sections::hsl_color::render(
                    ui,
                    &mut app.session.grading.color.hsl_color,
                    &mut app.viewport.point_color_picker_active,
                    cur_lang,
                )
            }),
            DarkroomSection::Spots => self.with_canvas_tool_reconcile(|app| {
                let mut spot_ctx = sections::spots::SpotUiContext {
                    spots: &mut app.session.grading.masks.spots,
                    active_spot_idx: &mut app.session.grading.masks.active_spot_idx,
                    spot_tool_active: &mut app.session.grading.masks.spot_tool_active,
                    language: cur_lang,
                };
                sections::spots::render(ui, &mut spot_ctx)
            }),
            DarkroomSection::LocalMasks | DarkroomSection::AiSemanticMasks => {
                let mut layout_changed = false;
                let is_local = section == DarkroomSection::LocalMasks;
                let out = self.with_canvas_tool_reconcile(|app| {
                    let mut mask_ctx = sections::masks::MaskUiContext {
                        local_masks: &mut app.session.grading.masks.local_masks,
                        show_local_mask_overlay: &mut app
                            .session
                            .grading
                            .masks
                            .show_local_mask_overlay,
                        active_brush_mask_idx: &mut app.session.grading.masks.active_brush_mask_idx,
                        semantic_masks: &mut app.session.grading.masks.semantic_masks,
                        show_semantic_mask_overlay: &mut app
                            .session
                            .grading
                            .masks
                            .show_semantic_mask_overlay,
                        person_masks: &mut app.session.grading.masks.person_masks,
                        show_person_mask_overlay: &mut app
                            .session
                            .grading
                            .masks
                            .show_person_mask_overlay,
                        lasso_masks: &mut app.session.grading.masks.lasso_masks,
                        show_lasso_mask_overlay: &mut app
                            .session
                            .grading
                            .masks
                            .show_lasso_mask_overlay,
                        active_lasso_mask_idx: &mut app.session.grading.masks.active_lasso_mask_idx,
                        active_parametric_picker: &mut app
                            .session
                            .grading
                            .masks
                            .active_parametric_picker,
                        masks_ai_guide_open: &mut app.layout_config.inspector.masks_ai_guide_open,
                        layout_changed: &mut layout_changed,
                        language: cur_lang,
                    };
                    if is_local {
                        sections::masks::render_local_masks(ui, &mut mask_ctx)
                    } else {
                        sections::masks::render_ai_masks(ui, &mut mask_ctx)
                    }
                });
                if layout_changed {
                    self.layout_config.save();
                }
                out
            }
            DarkroomSection::SoftProofing => sections::soft_proofing::render(
                ui,
                &mut self.session.grading.soft_proof,
                self.viewport.histogram.out_of_gamut_count,
                cur_lang,
            ),
            DarkroomSection::ToneCurves => {
                self.render_tone_curves_section(ui);
                sections::SectionOutput::nothing()
            }
            DarkroomSection::Crop => self.with_canvas_tool_reconcile(|app| {
                let dims = app.session.loaded_photo.as_ref().map(|p| p.dimensions);
                let mut flags = sections::crop::CropUiFlags {
                    is_crop_editing: &mut app.viewport.crop.is_editing,
                    show_grid: &mut app.viewport.crop.show_grid,
                };
                sections::crop::render(
                    ui,
                    &mut app.session.grading.geometry,
                    &mut flags,
                    dims,
                    cur_lang,
                )
            }),
            DarkroomSection::Straighten => self.with_canvas_tool_reconcile(|app| {
                sections::straighten::render(
                    ui,
                    &mut app.session.grading.geometry,
                    &mut app.viewport.geometry_tools.horizon_active,
                    &mut app.viewport.geometry_tools.horizon_start_point,
                    &mut app.status_message,
                    cur_lang,
                )
            }),
            DarkroomSection::Geometry => self.with_canvas_tool_reconcile(|app| {
                let mut tool_state = sections::geometry::ParallelLinesToolState {
                    phase: &mut app.viewport.geometry_tools.parallel_phase,
                    line1: &mut app.viewport.geometry_tools.parallel_line1,
                    line2: &mut app.viewport.geometry_tools.parallel_line2,
                    drag_start: &mut app.viewport.geometry_tools.parallel_drag_start,
                    status_message: &mut app.status_message,
                };
                sections::geometry::render(
                    ui,
                    &mut app.session.grading.geometry,
                    &mut tool_state,
                    cur_lang,
                )
            }),
            DarkroomSection::DetailDenoise => {
                let photo_iso = self.session.loaded_photo.as_ref().map(|p| p.iso);
                sections::detail_denoise::render(
                    ui,
                    &mut self.session.grading.denoise_sharpen,
                    &mut self.session.grading.tone.local_detail,
                    photo_iso,
                    cur_lang,
                )
            }
            DarkroomSection::OpticalCorrections => {
                let lens_info = self.resolve_detected_lens_info();
                sections::optics::render(ui, &mut self.session.grading.optics, lens_info, cur_lang)
            }
            DarkroomSection::Effects => {
                sections::effects::render(ui, &mut self.session.grading.effects, cur_lang)
            }
            DarkroomSection::Timelapse => {
                self.render_timelapse_controls_ui(ui, "inspector");
                if sections::timelapse::render_export_button(ui, cur_lang) {
                    self.export
                        .set_target_mode(ExportTargetMode::TimelapseSequence);
                    self.export.config.subfolder = "Timelapse".to_string();
                    self.export
                        .open_dialog(crate::controllers::export::ActiveModalDialog::Export);
                    self.export.stats.status = None;
                }
                sections::SectionOutput::nothing()
            }
            DarkroomSection::LegacyOther => sections::SectionOutput::nothing(),
        }
    }

    /// Resolves active lens metadata and profile badges for the Optical Corrections section.
    fn resolve_detected_lens_info(&self) -> Option<sections::optics::DetectedLensInfo> {
        let format_lens_meta = |photo: &crate::preview::LoadedPhotoView| {
            if !photo.focal_length_str.is_empty() && !photo.aperture_str.is_empty() {
                format!("{} · {}", photo.focal_length_str, photo.aperture_str)
            } else {
                photo.focal_length_str.clone()
            }
        };

        let override_opt = self.session.grading.optics.lens_profile_override.as_ref();
        let is_manual = override_opt.is_some();

        if let Some(base) = &self.session.base_preview {
            let active_matched = if let Some(override_name) = override_opt {
                let focal = base.focal_length_mm.unwrap_or(50.0);
                let aperture = base.aperture_f_number;
                rraw_optics::LensfunDatabase::global()
                    .find_lens(override_name)
                    .map(|lens| rraw_optics::MatchedLens {
                        profile_name: format!("{} {}", lens.maker, lens.model),
                        maker: lens.maker.clone(),
                        model: rraw_optics::LensfunDatabase::global()
                            .interpolate_model(lens, focal, aperture),
                        is_exact_match: true,
                    })
                    .or_else(|| base.matched_lens.clone())
            } else {
                base.matched_lens.clone()
            };

            let matched = active_matched?;
            let extra_metadata = self
                .session
                .loaded_photo
                .as_ref()
                .map(format_lens_meta)
                .unwrap_or_default();
            let is_dng = matched.maker == "DNG Embedded";
            return Some(sections::optics::DetectedLensInfo {
                name: matched.profile_name,
                is_exact: matched.is_exact_match,
                extra_metadata,
                is_manual_override: is_manual,
                is_dng_opcode: is_dng,
            });
        }

        let photo = self.session.loaded_photo.as_ref()?;
        let active_name = override_opt.unwrap_or(&photo.lens_model);
        if active_name.is_empty() {
            return None;
        }
        Some(sections::optics::DetectedLensInfo {
            name: active_name.clone(),
            is_exact: true,
            extra_metadata: format_lens_meta(photo),
            is_manual_override: is_manual,
            is_dng_opcode: false,
        })
    }

    /// Applies post-edit grading notifications, sidecar persistence, and brush auto-deactivation.
    pub(super) fn apply_section_output(
        &mut self,
        ui: &egui::Ui,
        section: DarkroomSection,
        pre_edit_grading: DarkroomGradingState,
        pointer_down: bool,
        out: sections::SectionOutput,
    ) {
        if out.mark_custom_preset {
            self.session.grading.preset = GradingPreset::Custom;
            self.session.current_preset = GradingPreset::Custom;
        }
        if out.needs_preview_update {
            self.session.needs_preview_update = true;
            ui.ctx().request_repaint();
        }
        let grading_edited = self.session.grading != pre_edit_grading;
        if grading_edited {
            self.notify_grading_edited(pre_edit_grading, pointer_down);
            ui.ctx().request_repaint();
        } else if out.save_sidecar {
            self.save_current_photo_sidecar();
        }
        if out.open_models_modal {
            self.export
                .open_dialog(crate::controllers::export::ActiveModalDialog::Models);
        }
        if !matches!(
            section,
            DarkroomSection::LocalMasks | DarkroomSection::AiSemanticMasks
        ) && (out.needs_preview_update || grading_edited)
        {
            self.session.grading.masks.active_brush_mask_idx = None;
            self.session.grading.masks.active_lasso_mask_idx = None;
        }
    }
}
