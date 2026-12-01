use super::*;

#[test]
fn tile_geometry_preserves_bayer_and_xtrans_cfa_phase() {
    let bayer = CfaPattern::Bayer(BayerOrigin::Rggb);
    let xtrans = CfaPattern::fujifilm_xtrans();
    assert!(TileGeometry::preserves_phase(&bayer));
    assert!(TileGeometry::preserves_phase(&xtrans));
    assert_eq!(TileGeometry::TILE_SIZE % 6, 0);
    assert_eq!(TileGeometry::TILE_OVERLAP % 6, 0);
}

#[test]
fn signed_cfa_buffer_preserves_negative_read_noise_samples() -> Result<(), CoreError> {
    let samples = vec![-0.015, 0.0, 0.25, -0.002];
    let pattern = CfaPattern::Bayer(BayerOrigin::Rggb);
    let buffer = SignedCfaBuffer::new(2, 2, pattern, samples.clone())?;
    assert_eq!(buffer.width(), 2);
    assert_eq!(buffer.height(), 2);
    assert_eq!(buffer.pattern(), pattern);
    assert_eq!(buffer.samples(), samples.as_slice());
    assert!(buffer.samples()[0] < 0.0);
    assert!(buffer.samples()[3] < 0.0);
    Ok(())
}

#[test]
fn channel_saturation_tracks_white_balance_above_one() -> Result<(), CoreError> {
    let wb = WhiteBalanceMultipliers::new(2.1, 1.0, 1.6)?;
    let sat = ChannelSaturation::from_wb(wb)?;
    assert!((sat.r() - 2.1).abs() < f32::EPSILON);
    assert!((sat.g() - 1.0).abs() < f32::EPSILON);
    assert!((sat.b() - 1.6).abs() < f32::EPSILON);
    assert!((sat.min_channel() - 1.0).abs() < f32::EPSILON);
    assert!((sat.max_channel() - 2.1).abs() < f32::EPSILON);
    Ok(())
}

#[test]
fn noise_profile_variance_clamps_negative_signal_but_keeps_read_variance() -> Result<(), CoreError>
{
    let noise = NoiseProfile::new(
        [0.01, 0.02, 0.03],
        [0.0004, 0.0005, 0.0006],
        NoiseProfileSource::DngTag0xc761,
    )?;
    assert_eq!(noise.shot_gain_alpha(), [0.01, 0.02, 0.03]);
    assert_eq!(noise.read_variance_sigma2(), [0.0004, 0.0005, 0.0006]);
    assert_eq!(noise.source(), NoiseProfileSource::DngTag0xc761);
    let var_neg = noise.variance_at(CfaColor::Red, -0.05);
    assert!((var_neg - 0.0004).abs() < 1e-7);
    let var_pos = noise.variance_at(CfaColor::Green, 0.5);
    assert!((var_pos - 0.0105).abs() < 1e-7);
    let var_nan = noise.variance_at(CfaColor::Blue, f32::NAN);
    assert!((var_nan - 0.0006).abs() < 1e-7);
    Ok(())
}

#[test]
fn headroom_sample_enforces_sdr_floor_inverted_bounds_and_fixed_surface_format() {
    let sdr = HeadroomSample::new(0.4, 0.8);
    assert!((sdr.active_headroom() - 1.0).abs() < f32::EPSILON);
    assert!((sdr.potential_headroom() - 1.0).abs() < f32::EPSILON);

    let nan_sample = HeadroomSample::new(f32::NAN, f32::INFINITY);
    assert!((nan_sample.active_headroom() - 1.0).abs() < f32::EPSILON);
    assert!((nan_sample.potential_headroom() - 1.0).abs() < f32::EPSILON);

    let inf_active = HeadroomSample::new(f32::INFINITY, 16.0);
    assert!((inf_active.active_headroom() - 1.0).abs() < f32::EPSILON);
    assert!((inf_active.potential_headroom() - 16.0).abs() < f32::EPSILON);

    let inverted = HeadroomSample::new(8.0, 4.0);
    assert!((inverted.active_headroom() - 8.0).abs() < f32::EPSILON);
    assert!((inverted.potential_headroom() - 8.0).abs() < f32::EPSILON);

    assert_eq!(SurfaceSpec::EDR_SURFACE_FORMAT, SurfaceFormat::Rgba16Float);
}

#[test]
fn stage0_epoch_increments_monotonically_and_saturates_at_u64_max() {
    let e0 = Stage0Epoch(0);
    let e1 = e0.next();
    assert_eq!(e1, Stage0Epoch(1));
    assert!(e1 > e0);

    let max_epoch = Stage0Epoch(u64::MAX);
    assert_eq!(max_epoch.next(), Stage0Epoch(u64::MAX));
}

#[test]
fn cfa_patterns_expose_exact_periods_and_colors() {
    let bayer_cases = [
        (
            BayerOrigin::Rggb,
            [
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        ),
        (
            BayerOrigin::Bggr,
            [
                CfaColor::Blue,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Red,
            ],
        ),
        (
            BayerOrigin::Grbg,
            [
                CfaColor::Green,
                CfaColor::Red,
                CfaColor::Blue,
                CfaColor::Green,
            ],
        ),
        (
            BayerOrigin::Gbrg,
            [
                CfaColor::Green,
                CfaColor::Blue,
                CfaColor::Red,
                CfaColor::Green,
            ],
        ),
    ];

    for (origin, expected) in bayer_cases {
        let pattern = CfaPattern::Bayer(origin);
        assert_eq!(pattern.period_x(), 2);
        assert_eq!(pattern.period_y(), 2);
        assert_eq!(pattern.color_at(0, 0), expected[0]);
        assert_eq!(pattern.color_at(1, 0), expected[1]);
        assert_eq!(pattern.color_at(0, 1), expected[2]);
        assert_eq!(pattern.color_at(1, 1), expected[3]);
    }

    let xtrans = CfaPattern::fujifilm_xtrans();
    assert_eq!(xtrans.period_x(), 6);
    assert_eq!(xtrans.period_y(), 6);
    assert_eq!(xtrans.color_at(0, 0), xtrans.color_at(6, 6));
    assert_eq!(xtrans.color_at(4, 0), CfaColor::Red);
    assert_eq!(xtrans.color_at(1, 0), CfaColor::Blue);
}

#[test]
fn invalid_physical_inputs_and_overflows_return_typed_errors() {
    assert!(NoiseProfile::new(
        [-0.1, 0.0, 0.0],
        [0.0; 3],
        NoiseProfileSource::WaveletMadFallback
    )
    .is_err());
    assert!(NoiseProfile::new(
        [0.0; 3],
        [f32::NAN, 0.0, 0.0],
        NoiseProfileSource::WaveletMadFallback
    )
    .is_err());

    for bad in [0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(WhiteBalanceMultipliers::new(bad, 1.0, 1.0).is_err());
        assert!(WhiteBalanceMultipliers::new(1.0, bad, 1.0).is_err());
        assert!(WhiteBalanceMultipliers::new(1.0, 1.0, bad).is_err());
    }

    assert_eq!(
        SignedCfaBuffer::new(0, 10, CfaPattern::Bayer(BayerOrigin::Rggb), Vec::new()),
        Err(CoreError::InvalidDimensions {
            width: 0,
            height: 10
        })
    );
    assert_eq!(
        SignedCfaBuffer::new(10, 0, CfaPattern::Bayer(BayerOrigin::Rggb), Vec::new()),
        Err(CoreError::InvalidDimensions {
            width: 10,
            height: 0
        })
    );
    assert_eq!(
        SignedCfaBuffer::new(
            usize::MAX,
            2,
            CfaPattern::Bayer(BayerOrigin::Rggb),
            Vec::new()
        ),
        Err(CoreError::InvalidDimensions {
            width: usize::MAX,
            height: 2
        })
    );
    assert_eq!(
        SignedCfaBuffer::new(2, 2, CfaPattern::Bayer(BayerOrigin::Rggb), vec![0.0; 3]),
        Err(CoreError::BufferLengthMismatch {
            expected: 4,
            actual: 3
        })
    );
    assert!(TileGeometry::new(502, 48).is_err());
    assert!(TileGeometry::new(504, 504).is_err());
    assert_eq!(TileGeometry::COREML.stride(), 456);
}

#[test]
fn tile_denoiser_request_supports_epoch_cancellation() -> Result<(), CoreError> {
    struct CancellationCheckDenoiser;

    impl TileDenoiser for CancellationCheckDenoiser {
        fn denoise_cfa(
            &self,
            request: &TileDenoiseRequest<'_>,
            is_cancelled: &(dyn Fn() -> bool + Sync),
        ) -> Result<Vec<f32>, AiError> {
            if is_cancelled() {
                return Err(AiError::Cancelled(request.token));
            }
            Ok(request.cfa_signed.to_vec())
        }
    }

    let buf = SignedCfaBuffer::new(
        2,
        2,
        CfaPattern::Bayer(BayerOrigin::Rggb),
        vec![-0.01, 0.2, 0.3, 0.4],
    )?;
    let noise = NoiseProfile::new(
        [0.01; 3],
        [0.0001; 3],
        NoiseProfileSource::WaveletMadFallback,
    )?;
    let token = Stage0Token {
        photo_id: PhotoId(7),
        epoch: Stage0Epoch(3),
    };
    let req = buf.as_denoise_request(&noise, token);
    let denoiser = CancellationCheckDenoiser;

    assert_eq!(
        denoiser.denoise_cfa(&req, &|| false),
        Ok(buf.samples().to_vec())
    );
    assert_eq!(
        denoiser.denoise_cfa(&req, &|| true),
        Err(AiError::Cancelled(token))
    );
    Ok(())
}
