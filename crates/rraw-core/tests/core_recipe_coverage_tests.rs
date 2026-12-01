use rraw_core::{
    BayerOrigin, CfaColor, CfaPattern, NoiseProfile, NoiseProfileSource, ParametricCombineMode,
    ParametricQualifier, ParametricRange,
};

#[test]
fn cfa_pattern_bayer_and_xtrans_variants() -> Result<(), String> {
    let patterns = [
        (BayerOrigin::Rggb, CfaColor::Red),
        (BayerOrigin::Bggr, CfaColor::Blue),
        (BayerOrigin::Grbg, CfaColor::Green),
        (BayerOrigin::Gbrg, CfaColor::Green),
    ];
    for (origin, expected_origin_color) in patterns {
        let p = CfaPattern::Bayer(origin);
        if p.period_x() != 2 || p.period_y() != 2 {
            return Err(format!("bayer period mismatch for {origin:?}"));
        }
        if p.color_at(0, 0) != expected_origin_color {
            return Err(format!("bayer origin color mismatch for {origin:?}"));
        }
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let c = p.color_at(x, y);
            assert!(c.channel_index() < 3);
        }
    }

    let xtrans = CfaPattern::fujifilm_xtrans();
    assert_eq!(xtrans.period_x(), 6);
    assert_eq!(xtrans.period_y(), 6);
    for x in 0..6 {
        for y in 0..6 {
            assert!(xtrans.color_at(x, y).channel_index() < 3);
        }
    }
    Ok(())
}

#[test]
fn noise_profile_default_and_new() -> Result<(), String> {
    let _d = NoiseProfile::default();
    let np = NoiseProfile::new(
        [0.01, 0.02, 0.03],
        [0.001, 0.002, 0.003],
        NoiseProfileSource::DngTag0xc761,
    )
    .map_err(|e| format!("noise new err: {e}"))?;
    assert_eq!(np.source(), NoiseProfileSource::DngTag0xc761);
    assert_eq!(np.shot_gain_alpha(), [0.01, 0.02, 0.03]);
    assert_eq!(np.read_variance_sigma2(), [0.001, 0.002, 0.003]);
    assert!(np.variance_at(CfaColor::Red, 0.5).is_finite());
    assert!(np.variance_at(CfaColor::Green, f32::NAN).is_finite());

    assert!(NoiseProfile::new(
        [-0.1, 0.0, 0.0],
        [0.0; 3],
        NoiseProfileSource::WaveletMadFallback,
    )
    .is_err());
    assert!(NoiseProfile::new(
        [0.0; 3],
        [f32::NAN, 0.0, 0.0],
        NoiseProfileSource::CameraTable,
    )
    .is_err());
    Ok(())
}

#[test]
fn parametric_qualifier_evaluation_and_lch() {
    let disabled = ParametricQualifier::default();
    assert!(!disabled.is_active());
    assert!((disabled.evaluate_acescg(0.5, 0.2, 0.1) - 1.0).abs() < 1e-6);
    assert!((disabled.combine_weight(0.7, 0.5, 0.2, 0.1) - 0.7).abs() < 1e-6);

    for mode in [ParametricCombineMode::And, ParametricCombineMode::Subtract] {
        let q = ParametricQualifier {
            enabled: true,
            luminance: Some(ParametricRange {
                min_val: 0.1,
                max_val: 0.9,
                feather: 0.1,
            }),
            chroma: Some(ParametricRange {
                min_val: 0.0,
                max_val: 1.0,
                feather: 0.1,
            }),
            hue_deg: Some(ParametricRange {
                min_val: 340.0,
                max_val: 20.0,
                feather: 10.0,
            }),
            combine_mode: mode,
        };
        assert!(q.is_active());
        for (r, g, b) in [
            (0.8, 0.1, 0.1),
            (0.1, 0.8, 0.1),
            (0.1, 0.1, 0.8),
            (0.5, 0.5, 0.5),
            (0.0, 0.0, 0.0),
        ] {
            let w = q.evaluate_acescg(r, g, b);
            assert!(w.is_finite() && (0.0..=1.0).contains(&w));
            let cw = q.combine_weight(w, r, g, b);
            assert!(cw.is_finite() && (0.0..=1.0).contains(&cw));
        }
    }

    for (r, g, b) in [
        (1.0, 0.0, 0.0),
        (0.0, 1.0, 0.0),
        (0.0, 0.0, 1.0),
        (0.2, 0.2, 0.2),
    ] {
        let (l, c, h) = ParametricQualifier::sample_acescg_lch(r, g, b);
        assert!(l.is_finite() && c.is_finite());
        if let Some(deg) = h {
            assert!(deg.is_finite());
        }
    }
}
