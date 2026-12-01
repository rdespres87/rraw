#![forbid(unsafe_code)]

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, NoiseProfile, NoiseProfileSource, PhotoMetadata,
    PickStatus,
};
use rraw_decode::normalize_cfa_signed;

fn build_metadata(width: usize, height: usize) -> Option<PhotoMetadata> {
    let noise_profile = NoiseProfile::new(
        [0.0001; 3],
        [0.00001; 3],
        NoiseProfileSource::WaveletMadFallback,
    )
    .ok()?;
    Some(PhotoMetadata {
        camera_make: "Bench".to_string(),
        camera_model: "Synthetic".to_string(),
        lens_model: None,
        focal_length_mm: None,
        aperture_f_number: None,
        iso: Some(100),
        width,
        height,
        black_levels: [512.0; 4],
        white_levels: [16383.0; 4],
        cfa_pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
        noise_profile,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: 0,
        pick: PickStatus::Unflagged,
        label: ColorLabel::None,
        keywords: Vec::new(),
    })
}

fn bench_normalize_cfa(c: &mut Criterion) {
    let width = 256;
    let height = 256;
    let Some(metadata) = build_metadata(width, height) else {
        return;
    };
    let raw_samples: Vec<u16> = (0..(width * height))
        .map(|i| 500 + ((i % 15000) as u16))
        .collect();

    c.bench_function("rraw_decode_normalize_cfa_signed_256x256", |b| {
        b.iter(|| {
            normalize_cfa_signed(black_box(&raw_samples), width, height, black_box(&metadata))
        })
    });
}

criterion_group!(benches, bench_normalize_cfa);
criterion_main!(benches);
