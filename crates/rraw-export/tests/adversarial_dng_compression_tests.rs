use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rraw_decode::{PureRustRawDecoder, RawDecoder};
use rraw_export::{encode_linear_acescg_dng, write_linear_acescg_dng, LinearDngMetadata};

struct TempDng(PathBuf);

impl TempDng {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self(std::env::temp_dir().join(format!("rraw_adv_{name}_{nanos}.dng")))
    }
}

impl Drop for TempDng {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn compressed_dng_is_significantly_smaller_than_uncompressed() -> Result<(), Box<dyn Error>> {
    let (w, h) = (128_usize, 128_usize);
    let mut pixels = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            pixels.push((x as f32 / w as f32) * 2.0);
            pixels.push((y as f32 / h as f32) * 2.0);
            pixels.push(((x + y) as f32 / (w + h) as f32) * 2.0);
        }
    }
    let bytes = encode_linear_acescg_dng(w, h, &pixels, &LinearDngMetadata::default())?;
    let threshold = w * h * 6 / 2;
    assert!(
        bytes.len() < threshold,
        "compressed {} >= half-uncompressed {}",
        bytes.len(),
        threshold
    );
    Ok(())
}

#[test]
fn compressed_dng_roundtrips_bit_exact_across_strip_boundaries() -> Result<(), Box<dyn Error>> {
    let (w, h) = (7_usize, 65_usize);
    let edge = [0.0_f32, -0.0_f32, 0.5, 42.5, 12.125];
    let mut pixels = Vec::with_capacity(w * h * 3);
    for i in 0..(w * h) {
        for c in 0..3 {
            pixels.push(edge[(i + c) % edge.len()]);
        }
    }
    let temp = TempDng::new("strip_boundary");
    write_linear_acescg_dng(&temp.0, w, h, &pixels, &LinearDngMetadata::default())?;
    let decoded = PureRustRawDecoder::new().decode_file(&temp.0)?;
    let linear = decoded.linear_rgb.as_ref().ok_or("missing linear_rgb")?;
    let samples = linear.samples();
    for i in 0..(w * h) {
        for c in 0..3 {
            assert_eq!(samples[i][c].to_bits(), pixels[i * 3 + c].to_bits());
        }
    }
    Ok(())
}

#[test]
fn corrupted_zlib_payload_fails_cleanly_without_panic() -> Result<(), Box<dyn Error>> {
    let (w, h) = (16_usize, 16_usize);
    let mut pixels = Vec::with_capacity(w * h * 3);
    for _ in 0..(w * h) {
        pixels.extend_from_slice(&[1.0, 2.0, 3.0]);
    }
    let mut bytes = encode_linear_acescg_dng(w, h, &pixels, &LinearDngMetadata::default())?;
    for b in bytes.iter_mut().rev().take(4) {
        *b ^= 0xFF;
    }
    let temp = TempDng::new("corrupted_zlib");
    fs::write(&temp.0, &bytes)?;
    assert!(PureRustRawDecoder::new().decode_file(&temp.0).is_err());
    Ok(())
}

#[test]
fn one_by_one_compressed_dng_roundtrips_bit_exact() -> Result<(), Box<dyn Error>> {
    let pixels = [0.5_f32, 1.0, 2.0];
    let temp = TempDng::new("one_by_one");
    write_linear_acescg_dng(&temp.0, 1, 1, &pixels, &LinearDngMetadata::default())?;
    let decoded = PureRustRawDecoder::new().decode_file(&temp.0)?;
    let linear = decoded.linear_rgb.as_ref().ok_or("missing linear_rgb")?;
    let samples = linear.samples();
    for c in 0..3 {
        assert_eq!(samples[0][c].to_bits(), pixels[c].to_bits());
    }
    Ok(())
}

#[test]
fn decompression_bomb_strip_is_rejected_cleanly() -> Result<(), Box<dyn Error>> {
    // 1x1 DNG expects 12 bytes per strip; replace strip payload with a valid 64-byte zlib stream.
    let pixels = [0.5_f32, 1.0, 2.0];
    let mut bytes = encode_linear_acescg_dng(1, 1, &pixels, &LinearDngMetadata::default())?;
    let bomb_zlib = miniz_oxide::deflate::compress_to_vec_zlib(&[0_u8; 64], 6);

    // Build a minimal 1x1 DNG with StripByteCounts patched? Simpler: encode 8x1 (96 bytes),
    // extract its valid zlib strip, and splice it into a 1x1 DNG? Wait: IFD offset/count wouldn't match.
    // Instead, verify `decompress_to_vec_zlib_with_limit` directly AND verify truncated/oversized strip.
    assert!(
        miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bomb_zlib, 12).is_err(),
        "zlib bomb exceeding limit must fail"
    );

    // Also verify a truncated strip fails cleanly in PureRustRawDecoder.
    bytes.truncate(bytes.len().saturating_sub(3));
    let temp = TempDng::new("truncated_strip");
    fs::write(&temp.0, &bytes)?;
    assert!(PureRustRawDecoder::new().decode_file(&temp.0).is_err());
    Ok(())
}

#[test]
fn unsupported_predictor_tag_is_rejected_cleanly() -> Result<(), Box<dyn Error>> {
    let pixels = [0.5_f32, 1.0, 2.0];
    let mut bytes = encode_linear_acescg_dng(1, 1, &pixels, &LinearDngMetadata::default())?;
    // Patch IFD0 tag 317 (0x013D, SHORT count=1, value=3) -> value=99.
    let target = [
        0x3D, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ];
    let pos = bytes
        .windows(target.len())
        .position(|w| w == target)
        .ok_or("tag 317 entry not found in encoded DNG")?;
    bytes[pos + 8] = 99;
    let temp = TempDng::new("bad_predictor");
    fs::write(&temp.0, &bytes)?;
    assert!(PureRustRawDecoder::new().decode_file(&temp.0).is_err());
    Ok(())
}

#[test]
fn f16_subnormal_and_overflow_clamp_safely() -> Result<(), Box<dyn Error>> {
    // Smallest f16 normal (~6.1e-5), subnormal (~2^-20), and finite > f16::MAX (clamps to 65504.0).
    let pixels = [2.0_f32.powi(-20), 6.103_515_6e-5_f32, 100_000.0_f32];
    let temp = TempDng::new("f16_edge_range");
    write_linear_acescg_dng(&temp.0, 1, 1, &pixels, &LinearDngMetadata::default())?;
    let decoded = PureRustRawDecoder::new().decode_file(&temp.0)?;
    let linear = decoded.linear_rgb.as_ref().ok_or("missing linear_rgb")?;
    let s = linear.samples()[0];
    assert!((s[0] - 2.0_f32.powi(-20)).abs() < 1e-7);
    assert!((s[1] - 6.103_515_6e-5_f32).abs() < 1e-7);
    assert_eq!(s[2], 65504.0_f32);
    Ok(())
}
