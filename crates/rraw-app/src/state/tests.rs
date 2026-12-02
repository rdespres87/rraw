use super::*;

#[cfg(test)]
mod selective_paste_tests {
    use super::*;

    #[test]
    fn selective_paste_only_mutates_enabled_groups() {
        let mut target = DarkroomGradingState::default();
        let initial_optics = target.optics.vignette_amount;
        let initial_denoise = target.denoise_sharpen.luma_denoise;
        let mut source = DarkroomGradingState::default();
        source.tone.exposure_ev = 1.5;
        source.color.kelvin = 6400.0;
        source.geometry.rotation_degrees = 4.5;
        source.masks.show_local_mask_overlay = Some(1);
        source.optics.vignette_amount = initial_optics + 25.0;
        source.denoise_sharpen.luma_denoise = initial_denoise + 12.0;

        let clip = GradingRecipeClipboard::from_grading(&source);
        clip.apply_selective_to_grading(&mut target, &SelectivePasteMask::default());

        assert!((target.tone.exposure_ev - 1.5).abs() < 1e-6);
        assert!((target.color.kelvin - 6400.0).abs() < 1e-6);
        assert!((target.geometry.rotation_degrees - 0.0).abs() < 1e-6);
        assert_eq!(target.masks.show_local_mask_overlay, None);
        assert!((target.optics.vignette_amount - initial_optics).abs() < 1e-6);
        assert!((target.denoise_sharpen.luma_denoise - initial_denoise).abs() < 1e-6);

        clip.apply_selective_to_grading(&mut target, &SelectivePasteMask::all());
        assert!((target.geometry.rotation_degrees - 4.5).abs() < 1e-6);
        assert_eq!(target.masks.show_local_mask_overlay, Some(1));
        assert!((target.optics.vignette_amount - (initial_optics + 25.0)).abs() < 1e-6);
        assert!((target.denoise_sharpen.luma_denoise - (initial_denoise + 12.0)).abs() < 1e-6);
    }

    #[test]
    fn vectorscope_bin_neutral_and_chromatic() {
        let mut bins = vec![0_u32; 4096];
        HistogramData::accumulate_vectorscope_bin(&mut bins, 0.5, 0.5, 0.5);
        assert_eq!(bins[32 * 64 + 32], 1);

        let mut red_bins = vec![0_u32; 4096];
        HistogramData::accumulate_vectorscope_bin(&mut red_bins, 1.0, 0.0, 0.0);
        // Pure red has Cr = +0.5 -> vy = 0
        let total: u32 = red_bins.iter().sum();
        assert_eq!(total, 1);
        let top_row_sum: u32 = red_bins[0..64].iter().sum();
        assert_eq!(top_row_sum, 1);
    }
}

#[cfg(test)]
mod section_toggle_tests {
    use super::*;
    use crate::i18n::Language;
    use std::path::PathBuf;

    #[test]
    fn test_all_adjustment_sections_are_toggleable() {
        for section in DarkroomSection::ALL {
            if section == DarkroomSection::Timelapse {
                assert!(!section.is_toggleable());
                continue;
            }
            assert!(
                section.is_toggleable(),
                "expected {section:?} to be toggleable"
            );
        }
        assert!(!DarkroomSection::LegacyOther.is_toggleable());

        let mut state = DarkroomGradingState::default();
        for section in DarkroomSection::ALL {
            if !section.is_toggleable() {
                continue;
            }
            state.set_section_enabled(section, false);
            assert!(!state.is_section_enabled(section));
            state.set_section_enabled(section, true);
            assert!(state.is_section_enabled(section));
        }
    }

    #[test]
    fn test_resolved_for_render_borrows_when_all_enabled() {
        let state = DarkroomGradingState::default();
        assert!(matches!(
            state.resolved_for_render(),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn test_resolved_for_render_bypasses_disabled_sections_non_destructively() {
        let mut state = DarkroomGradingState::default();
        state.tone.exposure_ev = 1.5;
        state.color.kelvin = 7200.0;
        state.geometry.rotation_degrees = 12.0;
        state.geometry.flip_horizontal = true;
        state.effects.creative_vignette_amount = -40.0;
        state.denoise_sharpen.luma_denoise = 30.0;
        state.optics.distortion_amount = 15.0;

        for section in [
            DarkroomSection::Straighten,
            DarkroomSection::ExposureTone,
            DarkroomSection::WhiteBalanceColor,
            DarkroomSection::HslColor,
            DarkroomSection::DetailDenoise,
            DarkroomSection::OpticalCorrections,
            DarkroomSection::Effects,
            DarkroomSection::ToneCurves,
            DarkroomSection::Spots,
            DarkroomSection::AiSemanticMasks,
        ] {
            state.set_section_enabled(section, false);
        }

        let resolved = state.resolved_for_render();
        assert_eq!(resolved.geometry.rotation_degrees, 0.0);
        assert!(!resolved.geometry.flip_horizontal);
        assert_eq!(resolved.tone.exposure_ev, 0.0);
        assert_eq!(
            resolved.smart_lighting.mode,
            rraw_core::SmartLightingMode::Off
        );
        assert_eq!(resolved.color, ColorGradingParams::untouched_raw());
        assert_eq!(
            resolved.denoise_sharpen,
            DenoiseSharpenParams::untouched_raw()
        );
        assert_eq!(resolved.optics, OpticsGradingParams::untouched_raw());
        assert_eq!(resolved.effects, EffectsGradingParams::untouched_raw());

        // Original slider values remain preserved when disabled.
        assert_eq!(state.tone.exposure_ev, 1.5);
        assert_eq!(state.geometry.rotation_degrees, 12.0);
        assert!(state.geometry.flip_horizontal);
        assert_eq!(state.color.kelvin, 7200.0);
        assert_eq!(state.effects.creative_vignette_amount, -40.0);
        assert_eq!(state.denoise_sharpen.luma_denoise, 30.0);
        assert_eq!(state.optics.distortion_amount, 15.0);
    }

    #[test]
    fn test_hsl_color_toggle_and_undo_restores_resolved_render() {
        let mut session = crate::controllers::PhotoSession::new();
        session.grading.color.hsl_color.bands[0].saturation = 0.5;
        assert!(!session
            .grading
            .resolved_for_render()
            .color
            .hsl_color
            .is_neutral());

        let pre_toggle = session.grading.clone();
        session
            .grading
            .set_section_enabled(DarkroomSection::HslColor, false);
        session.notify_grading_edited(pre_toggle, false);
        assert!(session
            .grading
            .resolved_for_render()
            .color
            .hsl_color
            .is_neutral());
        assert!(!session.grading.color.hsl_color.is_neutral());

        assert!(session.undo());
        assert!(session
            .grading
            .is_section_enabled(DarkroomSection::HslColor));
        assert!(!session
            .grading
            .resolved_for_render()
            .color
            .hsl_color
            .is_neutral());
    }

    #[test]
    fn test_section_toggles_untouched_raw_preserves_enabled_defaults() {
        let toggles = SectionToggles::untouched_raw();
        assert!(!toggles.exposure_tone);
        assert!(!toggles.tone_curves);
        assert!(!toggles.white_balance);
        assert!(!toggles.detail_denoise);
        assert!(!toggles.optics);
        assert!(!toggles.effects);
        assert!(!toggles.spots);
        assert!(!toggles.masks);

        let state = DarkroomGradingState::untouched_raw();
        assert_eq!(state.section_toggles, SectionToggles::default());
        assert!(state.geometry.straighten_enabled);
    }

    #[test]
    fn test_family_section_open_state_persists_across_serialization() {
        let mut cfg = AppLayoutConfig::default();
        assert!(cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        cfg.set_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop, false);
        assert!(!cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        assert!(cfg.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Straighten));

        let json = serde_json::to_string(&cfg).unwrap_or_default();
        let loaded: AppLayoutConfig = serde_json::from_str(&json).unwrap_or_default();
        assert!(!loaded.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Crop));
        assert!(loaded.is_section_open_in_family(ToolFamily::Geometry, DarkroomSection::Straighten));
    }

    #[test]
    fn legacy_flat_json_deserializes_into_decomposed_layout_config() -> Result<(), serde_json::Error>
    {
        let legacy_flat = r#"{
            "section_order": ["ExposureTone", "WhiteBalanceColor"],
            "active_tool_family": "Color",
            "active_tools_only": true,
            "filmstrip_visible": false,
            "show_canvas_hud": false,
            "language": "En",
            "last_open_directory": "/tmp/raws",
            "left_panel_width": 410,
            "pinned_folders": ["/tmp/fav"],
            "show_vectorscope": true,
            "clipping_highlights": true,
            "rating_filter": {"MinStars": 3}
        }"#;

        let cfg: AppLayoutConfig = serde_json::from_str(legacy_flat)?;
        assert_eq!(cfg.inspector.active_tool_family, ToolFamily::Color);
        assert!(cfg.inspector.active_tools_only);
        assert!(!cfg.workspace.filmstrip_visible);
        assert!(!cfg.workspace.show_canvas_hud);
        assert_eq!(cfg.workspace.language, Language::En);
        assert_eq!(cfg.workspace.left_panel_width, 410);
        assert_eq!(
            cfg.explorer.last_open_directory,
            Some(PathBuf::from("/tmp/raws"))
        );
        assert_eq!(cfg.explorer.pinned_folders, vec![PathBuf::from("/tmp/fav")]);
        assert!(cfg.viewport.show_vectorscope);
        assert!(cfg.viewport.clipping_highlights);
        assert_eq!(cfg.filters.rating_filter, RatingFilter::MinStars(3));

        // Verify serialization remains flat at the top level.
        let value = serde_json::to_value(&cfg)?;
        let obj = value.as_object();
        assert!(obj.is_some_and(|m| m.contains_key("filmstrip_visible")
            && m.contains_key("show_vectorscope")
            && !m.contains_key("workspace")));

        // Verify empty JSON object falls back cleanly to defaults.
        let empty: AppLayoutConfig = serde_json::from_str("{}")?;
        assert_eq!(empty, AppLayoutConfig::default());
        Ok(())
    }
}
