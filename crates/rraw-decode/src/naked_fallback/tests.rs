use super::*;

#[test]
fn test_unpack_u8_and_u16le() -> Result<(), Box<dyn std::error::Error>> {
    let mut out_u8 = Vec::new();
    unpack_bayer_row(&[10, 20, 30, 255], 4, NakedPacking::U8, &mut out_u8)?;
    assert_eq!(out_u8, vec![10, 20, 30, 255]);

    let mut out_u16 = Vec::new();
    let bytes = [0x34, 0x12, 0xFF, 0x3F];
    unpack_bayer_row(&bytes, 2, NakedPacking::U16Le, &mut out_u16)?;
    assert_eq!(out_u16, vec![0x1234, 0x3FFF]);
    Ok(())
}

#[test]
fn test_unpack_u10le() -> Result<(), Box<dyn std::error::Error>> {
    let p0 = 0x123u64;
    let p1 = 0x2ABu64;
    let p2 = 0x3FFu64;
    let p3 = 0x055u64;
    let packed = p0 | (p1 << 10) | (p2 << 20) | (p3 << 30);
    let bytes = packed.to_le_bytes();
    let mut out = Vec::new();
    unpack_bayer_row(&bytes[..5], 4, NakedPacking::U10Le, &mut out)?;
    assert_eq!(out, vec![0x123, 0x2AB, 0x3FF, 0x055]);
    Ok(())
}

#[test]
fn test_unpack_u12be_u12le_and_u12chdk() -> Result<(), Box<dyn std::error::Error>> {
    // U12Be: 0xABC, 0xDEF -> [0xAB, 0xCD, 0xEF]
    let mut out_be = Vec::new();
    unpack_bayer_row(&[0xAB, 0xCD, 0xEF], 2, NakedPacking::U12Be, &mut out_be)?;
    assert_eq!(out_be, vec![0xABC, 0xDEF]);

    // U12Be32Swap: 12 bytes = three byte-swapped 32-bit words -> 8 pixels
    let raw_12 = [
        0x01, 0xEF, 0xCD, 0xAB, // swapped -> AB CD EF 01 -> 0xABC, 0xDEF, ...
        0x67, 0x45, 0x23, 0x00, // swapped -> 00 23 45 67
        0xDE, 0xBC, 0x9A, 0x89, // swapped -> 89 9A BC DE
    ];
    let mut out_sw = Vec::new();
    unpack_bayer_row(&raw_12, 8, NakedPacking::U12Be32Swap, &mut out_sw)?;
    assert_eq!(out_sw[0], 0xABC);
    assert_eq!(out_sw[1], 0xDEF);
    assert_eq!(out_sw.len(), 8);

    // U12Le: p0=0x123, p1=0x456 -> b0=0x23, b1=(0x6<<4)|0x1=0x61, b2=0x45
    let mut out_le = Vec::new();
    unpack_bayer_row(&[0x23, 0x61, 0x45], 2, NakedPacking::U12Le, &mut out_le)?;
    assert_eq!(out_le, vec![0x123, 0x456]);

    // U12Chdk: 6 bytes [b0, b1, b2, b3, b4, b5]
    let mut out_chdk = Vec::new();
    unpack_bayer_row(
        &[0xA1, 0xBC, 0xDE, 0x23, 0x45, 0xF6],
        4,
        NakedPacking::U12Chdk,
        &mut out_chdk,
    )?;
    assert_eq!(out_chdk, vec![0xBCA, 0x123, 0xDEF, 0x645]);
    Ok(())
}

#[test]
fn test_decode_yuyv422_neutral_gray() -> Result<(), Box<dyn std::error::Error>> {
    // Y=128, Cb=128, Cr=128 -> neutral mid-gray in sRGB -> ~0.216 linear
    let row = [128u8, 128, 255, 128];
    let buf = decode_yuyv422_pixels(&row, 2, 1, 4, 0)?;
    assert_eq!(buf.width(), 2);
    assert_eq!(buf.height(), 1);
    let p0 = buf.samples()[0];
    let p1 = buf.samples()[1];
    assert!((p0[0] - p0[1]).abs() < 1e-4);
    assert!((p0[1] - p0[2]).abs() < 1e-4);
    assert!((p1[0] - 1.0).abs() < 1e-4);
    Ok(())
}

#[test]
fn test_estimate_gray_world_wb_balances_green_cast() {
    // 8x8 RGGB with R=0.25, G=0.50, B=0.20 -> expected wb_r=2.0, wb_g=1.0, wb_b=2.5
    let mut samples = vec![0.0_f32; 64];
    for y in 0..8 {
        for x in 0..8 {
            samples[y * 8 + x] = match (y & 1, x & 1) {
                (0, 0) => 0.25,
                (1, 1) => 0.20,
                _ => 0.50,
            };
        }
    }
    let wb = estimate_gray_world_wb(&samples, 8, 8, BayerOrigin::Rggb);
    assert!((wb[0] - 2.0).abs() < 1e-3);
    assert!((wb[1] - 1.0).abs() < 1e-3);
    assert!((wb[2] - 2.5).abs() < 1e-3);
}

#[test]
fn test_decode_naked_slice_bayer_and_yuyv_specs() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(s) = NAKED_SPECS
        .iter()
        .find(|s| s.packing != NakedPacking::Yuyv422)
    {
        let mut buf = vec![0x55_u8; s.file_size];
        if !s.magic_prefix.is_empty() {
            buf[..s.magic_prefix.len()].copy_from_slice(s.magic_prefix);
        }
        let raw = decode_naked_slice(&buf, s)?;
        assert_eq!(raw.metadata.width, s.width);
        assert_eq!(raw.metadata.height, s.height);
    }
    if let Some(s) = NAKED_SPECS
        .iter()
        .find(|s| s.packing == NakedPacking::Yuyv422)
    {
        let mut buf = vec![0x55_u8; s.file_size];
        if !s.magic_prefix.is_empty() {
            buf[..s.magic_prefix.len()].copy_from_slice(s.magic_prefix);
        }
        let raw = decode_naked_slice(&buf, s)?;
        assert!(raw.linear_rgb.is_some());
    }
    let s = NAKED_SPECS.first().ok_or("no specs")?;
    assert!(decode_naked_slice(&[0u8; 4], s).is_err());
    Ok(())
}

#[test]
fn test_try_decode_naked_unmatched_size() -> Result<(), Box<dyn std::error::Error>> {
    struct TempFile(std::path::PathBuf);
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let tf =
        TempFile(std::env::temp_dir().join(format!("rraw_unmatched_{}.bin", std::process::id())));
    std::fs::write(&tf.0, [0u8; 17])?;
    assert!(try_decode_naked(&tf.0).is_err());
    Ok(())
}
