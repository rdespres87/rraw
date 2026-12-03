use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rraw_decode::{PureRustRawDecoder, RawDecoder};
use rraw_export::{write_linear_acescg_dng, LinearDngMetadata};

struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("rraw_lot9_{name}_{nanos}.dng"));
        Self(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn linear_acescg_dng_roundtrips_through_rraw_decode_preserving_hdr_values(
) -> Result<(), Box<dyn std::error::Error>> {
    let w = 8;
    let h = 6;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for i in 0..(w * h) {
        let val = if i % 2 == 0 { 0.18_f32 } else { 3.5_f32 };
        rgb.extend_from_slice(&[val, val * 0.9, val * 0.8]);
    }

    let meta = LinearDngMetadata {
        camera_make: "Leica".to_owned(),
        camera_model: "M11 HDR Merge".to_owned(),
        lens_model: Some("Summilux-M 35mm f/1.4".to_owned()),
        focal_length_mm: Some(35.0),
        aperture_f_number: Some(2.8),
        iso: Some(64),
        exposure_time_s: Some(0.01),
        edr_headroom: 8.0,
        gain_map_ready: true,
    };

    let temp = TempFile::new("hdr_roundtrip");
    write_linear_acescg_dng(&temp.0, w, h, &rgb, &meta)?;

    let decoded = PureRustRawDecoder::new().decode_file(&temp.0)?;
    assert_eq!(decoded.metadata.width, w);
    assert_eq!(decoded.metadata.height, h);
    assert_eq!(decoded.metadata.camera_make, "Leica");
    assert_eq!(decoded.metadata.camera_model, "M11 HDR Merge");
    assert_eq!(
        decoded.metadata.lens_model.as_deref(),
        Some("Summilux-M 35mm f/1.4")
    );
    assert_eq!(decoded.metadata.iso, Some(64));
    let cm = decoded
        .color_matrix
        .ok_or("expected ColorMatrix1 from linear ACEScg DNG")?;
    assert!(
        (cm[0] - 1.617_5).abs() < 0.01,
        "expected ACEScg ColorMatrix1[0] ~ 1.6175, got {}",
        cm[0]
    );

    let linear = decoded
        .linear_rgb
        .ok_or("expected decoded linear_rgb buffer from 32-bit float DNG")?;
    assert_eq!(linear.width(), w);
    assert_eq!(linear.height(), h);
    assert!((linear.samples()[0][0] - 0.18).abs() < 1e-3);
    assert!((linear.samples()[1][0] - 3.5).abs() < 1e-3);

    Ok(())
}
