#![forbid(unsafe_code)]

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use glam::Vec3;
use rraw_color::{apply_agx_edr, apply_gamut_guard_ap1, apply_opendrt};

fn bench_color_operators(c: &mut Criterion) {
    let pixels: Vec<Vec3> = (0..4096)
        .map(|i| {
            let t = (i as f32) * (1.0 / 1024.0);
            Vec3::new(t * 1.2, t * 0.9, t * 0.6)
        })
        .collect();

    let mut group = c.benchmark_group("rraw_color_4k_pixels");
    group.bench_function("agx_edr", |b| {
        b.iter(|| {
            let mut acc = 0.0_f32;
            for &px in black_box(&pixels) {
                acc +=
                    apply_agx_edr(px.x, 4.0) + apply_agx_edr(px.y, 4.0) + apply_agx_edr(px.z, 4.0);
            }
            acc
        })
    });
    group.bench_function("opendrt", |b| {
        b.iter(|| {
            let mut acc = 0.0_f32;
            for &px in black_box(&pixels) {
                acc +=
                    apply_opendrt(px.x, 4.0) + apply_opendrt(px.y, 4.0) + apply_opendrt(px.z, 4.0);
            }
            acc
        })
    });
    group.bench_function("gamut_guard_ap1", |b| {
        b.iter(|| {
            let mut acc = Vec3::ZERO;
            for &px in black_box(&pixels) {
                acc += apply_gamut_guard_ap1(px);
            }
            acc
        })
    });
    group.finish();
}

criterion_group!(benches, bench_color_operators);
criterion_main!(benches);
