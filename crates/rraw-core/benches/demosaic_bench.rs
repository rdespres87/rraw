#![forbid(unsafe_code)]

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use rraw_core::{demosaic_cfa, BayerOrigin, CfaPattern, DemosaicMethod, SignedCfaBuffer};

fn build_synthetic_cfa(width: usize, height: usize) -> Option<SignedCfaBuffer> {
    let len = width.checked_mul(height)?;
    let samples: Vec<f32> = (0..len)
        .map(|i| ((i % 257) as f32) * (1.0 / 256.0) - 0.01)
        .collect();
    SignedCfaBuffer::new(width, height, CfaPattern::Bayer(BayerOrigin::Rggb), samples).ok()
}

fn bench_demosaic(c: &mut Criterion) {
    let Some(cfa) = build_synthetic_cfa(256, 256) else {
        return;
    };
    let mut group = c.benchmark_group("rraw_core_demosaic_256x256");
    group.bench_function("bilinear", |b| {
        b.iter(|| demosaic_cfa(black_box(&cfa), DemosaicMethod::Bilinear))
    });
    group.bench_function("edge_aware_adaptive", |b| {
        b.iter(|| demosaic_cfa(black_box(&cfa), DemosaicMethod::EdgeAwareAdaptive))
    });
    group.finish();
}

criterion_group!(benches, bench_demosaic);
criterion_main!(benches);
