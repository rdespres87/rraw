use rraw_core::{
    AiError, BayerOrigin, CfaPattern, ChannelSaturation, HeadroomSample, PhotoId,
    SemanticMaskCategory, SignedCfaBuffer, SmartLightingMode, SmartLightingParams, SpotPatch,
    Stage0Epoch, Stage0Token, TileGeometry, WhiteBalanceMultipliers,
};

#[test]
fn signed_cfa_buffer_defaults() {
    let buf = SignedCfaBuffer::default();
    assert_eq!(buf.width(), 1);
    assert_eq!(buf.height(), 1);
    assert_eq!(buf.pattern(), CfaPattern::Bayer(BayerOrigin::Rggb));
    assert_eq!(buf.samples().len(), 1);
    assert_eq!(buf.samples_arc().len(), 1);
    assert_eq!(buf.allocation_size_bytes(), std::mem::size_of::<f32>());
}

#[test]
fn white_balance_multipliers_and_channel_saturation() -> Result<(), String> {
    let d = WhiteBalanceMultipliers::default();
    assert!((d.r() - 1.0).abs() < f32::EPSILON);
    assert!((d.g() - 1.0).abs() < f32::EPSILON);
    assert!((d.b() - 1.0).abs() < f32::EPSILON);

    let u = WhiteBalanceMultipliers::UNITY;
    assert!((u.r() - 1.0).abs() < f32::EPSILON);

    let wb =
        WhiteBalanceMultipliers::new(2.0, 1.0, 1.5).map_err(|e| format!("wb new failed: {e}"))?;
    assert!((wb.r() - 2.0).abs() < f32::EPSILON);
    assert!((wb.g() - 1.0).abs() < f32::EPSILON);
    assert!((wb.b() - 1.5).abs() < f32::EPSILON);

    assert!(WhiteBalanceMultipliers::new(0.0, 1.0, 1.0).is_err());
    assert!(WhiteBalanceMultipliers::new(f32::NAN, 1.0, 1.0).is_err());

    let sat = ChannelSaturation::from_wb(wb).map_err(|e| format!("from_wb failed: {e}"))?;
    assert!((sat.r() - 2.0).abs() < f32::EPSILON);
    assert!((sat.g() - 1.0).abs() < f32::EPSILON);
    assert!((sat.b() - 1.5).abs() < f32::EPSILON);
    assert!((sat.min_channel() - 1.0).abs() < f32::EPSILON);
    assert!((sat.max_channel() - 2.0).abs() < f32::EPSILON);
    Ok(())
}

#[test]
fn headroom_sample_and_tile_geometry() -> Result<(), String> {
    let nan = HeadroomSample::new(f32::NAN, 0.5);
    assert!((nan.active_headroom() - 1.0).abs() < f32::EPSILON);
    assert!((nan.potential_headroom() - 1.0).abs() < f32::EPSILON);

    let normal = HeadroomSample::new(2.5, 4.0);
    assert!((normal.active_headroom() - 2.5).abs() < f32::EPSILON);
    assert!((normal.potential_headroom() - 4.0).abs() < f32::EPSILON);

    let d = TileGeometry::default();
    assert_eq!(d.stride(), 456);

    let tg = TileGeometry::new(504, 48).map_err(|e| format!("tile new failed: {e}"))?;
    assert_eq!(tg.stride(), 456);
    assert!(TileGeometry::preserves_phase(&CfaPattern::Bayer(
        BayerOrigin::Rggb
    )));
    assert!(TileGeometry::new(0, 0).is_err());
    assert!(TileGeometry::new(500, 48).is_err());
    Ok(())
}

#[test]
fn ai_error_display_and_recipe_helpers() -> Result<(), String> {
    let e1 = AiError::Cancelled(Stage0Token {
        photo_id: PhotoId(1),
        epoch: Stage0Epoch(2),
    });
    assert!(format!("{e1}").contains("1"));
    let e2 = AiError::InvalidDimensions {
        width: 0,
        height: 10,
    };
    assert!(format!("{e2}").contains("10"));
    let e3 = AiError::InvalidInput("bad".into());
    assert!(format!("{e3}").contains("bad"));
    let e4 = AiError::Backend("err".into());
    assert!(format!("{e4}").contains("err"));

    let sp = SpotPatch::new("s1", [0.2, 0.3], [0.4, 0.5], 0.05);
    assert_eq!(sp.id, "s1");

    let params = SmartLightingParams {
        mode: SmartLightingMode::Medium,
        intensity: 0.5,
        ..Default::default()
    };
    assert!(params.is_active());

    assert_eq!(SemanticMaskCategory::ALL.len(), 4);
    for (idx, cat) in SemanticMaskCategory::ALL.iter().enumerate() {
        assert_eq!(cat.channel_index(), idx);
        let parsed = SemanticMaskCategory::from_id_str(cat.id_str())
            .ok_or_else(|| format!("missing id_str {}", cat.id_str()))?;
        assert_eq!(parsed, *cat);
    }
    assert_eq!(
        SemanticMaskCategory::from_id_str("Sky"),
        Some(SemanticMaskCategory::Sky)
    );
    assert!(SemanticMaskCategory::from_id_str("unknown").is_none());
    Ok(())
}

#[test]
fn signed_cfa_buffer_from_arc_and_errors() -> Result<(), String> {
    use rraw_core::{CoreError, Recipe, RecipeId, StageHash};
    let arc: std::sync::Arc<[f32]> = std::sync::Arc::from([1.0_f32; 4]);
    let ok_buf = SignedCfaBuffer::from_arc(2, 2, CfaPattern::Bayer(BayerOrigin::Rggb), arc)
        .map_err(|e| format!("{e}"))?;
    assert_eq!(ok_buf.width(), 2);

    assert!(SignedCfaBuffer::from_arc(
        0,
        2,
        CfaPattern::Bayer(BayerOrigin::Rggb),
        std::sync::Arc::from([1.0_f32; 4]),
    )
    .is_err());
    assert!(SignedCfaBuffer::from_arc(
        2,
        2,
        CfaPattern::Bayer(BayerOrigin::Rggb),
        std::sync::Arc::from([1.0_f32; 3]),
    )
    .is_err());

    for e in [
        CoreError::InvalidDimensions {
            width: 0,
            height: 0,
        },
        CoreError::BufferLengthMismatch {
            expected: 4,
            actual: 3,
        },
        CoreError::InvalidPhysicalValue {
            field: "x",
            value: 0.0,
        },
        CoreError::SerializationError("x".into()),
        CoreError::DeserializationError("x".into()),
        CoreError::UnsupportedSchemaVersion {
            expected: 1,
            actual: 99,
        },
        CoreError::InvalidStageHashHex("zz".into()),
    ] {
        assert!(!format!("{e}").is_empty());
    }

    assert_eq!(format!("{}", RecipeId::default()), "default");
    assert_eq!(format!("{}", StageHash::ZERO).len(), 64);
    assert!(StageHash::from_hex(&"zz".repeat(32)).is_err());

    let mut r = Recipe::default();
    r.stage1_sensor.cfa_denoise_mode = rraw_core::CfaDenoiseMode::NeuralCoreMl;
    r.stage2_demosaic.demosaic_algorithm = rraw_core::DemosaicAlgorithm::Markesteijn;
    r.stage2_demosaic.highlight_reconstruction = rraw_core::HighlightReconstructionMode::Blend;
    r.stage7_display.tone_mapper = rraw_core::ToneMapperKind::OpenDrt;
    r.stage7_display.output_color_space = rraw_core::OutputColorSpace::Rec2020;
    let json = r.to_canonical_json().map_err(|e| format!("{e}"))?;
    let r2 = Recipe::from_canonical_json(&json).map_err(|e| format!("{e}"))?;
    assert_eq!(
        r2.stage7_display.tone_mapper,
        rraw_core::ToneMapperKind::OpenDrt
    );
    Ok(())
}
