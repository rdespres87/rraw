use rraw_decode::{PureRustRawDecoder, RawDecoder};
use std::fs;
use std::path::Path;

#[test]
fn x3f_rejects_short_bad_magic_and_missing_secd() -> Result<(), String> {
    if rraw_decode::x3f::try_decode_x3f_bytes(b"FOVb").is_ok() {
        return Err("expected Err for short bad magic".into());
    }
    if rraw_decode::x3f::try_decode_x3f_bytes(&[0u8; 64]).is_ok() {
        return Err("expected Err for 64 zero bytes".into());
    }

    let mut buf = vec![0u8; 64];
    buf[0..4].copy_from_slice(b"FOVb");
    buf[60..64].copy_from_slice(&40u32.to_le_bytes());
    if rraw_decode::x3f::try_decode_x3f_bytes(&buf).is_ok() {
        return Err("expected Err for missing SECd".into());
    }

    if rraw_decode::x3f::try_decode_x3f(Path::new("/nonexistent/path/test.x3f")).is_ok() {
        return Err("expected Err for nonexistent path".into());
    }
    Ok(())
}

#[test]
fn dng_fallback_rejects_truncated_and_invalid_ifds() -> Result<(), String> {
    let mut data = Vec::new();
    data.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
    data.extend_from_slice(&[0x01, 0x00]);
    let path1 = std::env::temp_dir().join(format!("rraw_test_trunc_{}.dng", std::process::id()));
    fs::write(&path1, &data).map_err(|e| e.to_string())?;
    let r1 = PureRustRawDecoder.decode_file(&path1);
    let _ = fs::remove_file(&path1);
    if r1.is_ok() {
        return Err("expected Err for truncated IFD".into());
    }

    let mut data2 = Vec::new();
    data2.extend_from_slice(b"MM\x00\x2a\x00\x00\x00\x08");
    data2.extend_from_slice(&[0x00, 0x00]);
    let path2 = std::env::temp_dir().join(format!("rraw_test_empty_{}.dng", std::process::id()));
    fs::write(&path2, &data2).map_err(|e| e.to_string())?;
    let r2 = PureRustRawDecoder.decode_file(&path2);
    let _ = fs::remove_file(&path2);
    if r2.is_ok() {
        return Err("expected Err for 0 IFD entries".into());
    }
    Ok(())
}

#[test]
fn dng_fallback_decodes_8bit_le_and_16bit_be_rgb_tiff() -> Result<(), String> {
    fn push_u16(buf: &mut Vec<u8>, v: u16, be: bool) {
        buf.extend_from_slice(&if be { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    fn push_u32(buf: &mut Vec<u8>, v: u32, be: bool) {
        buf.extend_from_slice(&if be { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    fn build_tiff(be: bool, bps: u16, width: u32, height: u32) -> Vec<u8> {
        let pixel_bytes = width * height * 3 * u32::from(bps / 8);
        let ifd_offset = 8_u32;
        let num_tags = 8_u16;
        let pixel_offset = ifd_offset + 2 + u32::from(num_tags) * 12 + 4;
        let mut buf = Vec::with_capacity((pixel_offset + pixel_bytes) as usize);
        buf.extend_from_slice(if be { b"MM\x00\x2a" } else { b"II\x2a\x00" });
        push_u32(&mut buf, ifd_offset, be);
        push_u16(&mut buf, num_tags, be);
        let tags: [(u16, u16, u32, u32); 8] = [
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 1, u32::from(bps)),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, pixel_offset),
            (277, 3, 1, 3),
            (279, 4, 1, pixel_bytes),
        ];
        for (tag, typ, count, val) in tags {
            push_u16(&mut buf, tag, be);
            push_u16(&mut buf, typ, be);
            push_u32(&mut buf, count, be);
            if typ == 3 {
                push_u16(&mut buf, val as u16, be);
                push_u16(&mut buf, 0, be);
            } else {
                push_u32(&mut buf, val, be);
            }
        }
        push_u32(&mut buf, 0, be);
        buf.resize((pixel_offset + pixel_bytes) as usize, 128);
        buf
    }

    for (be, bps, name) in [(false, 8_u16, "le8"), (true, 16_u16, "be16")] {
        let data = build_tiff(be, bps, 4, 4);
        let path = std::env::temp_dir().join(format!("rraw_{name}_{}.tif", std::process::id()));
        fs::write(&path, &data).map_err(|e| e.to_string())?;
        let res = PureRustRawDecoder.decode_file(&path);
        let _ = fs::remove_file(&path);
        let decoded = res.map_err(|e| format!("{name}: {e}"))?;
        if decoded.linear_rgb.is_none()
            || decoded.metadata.width != 4
            || decoded.metadata.height != 4
        {
            return Err(format!("{name}: unexpected decoded RGB TIFF"));
        }
    }
    Ok(())
}

#[test]
fn dng_fallback_decodes_uncompressed_cfa_le_be_and_errors() -> Result<(), String> {
    fn push_u16(buf: &mut Vec<u8>, v: u16, be: bool) {
        buf.extend_from_slice(&if be { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    fn push_u32(buf: &mut Vec<u8>, v: u32, be: bool) {
        buf.extend_from_slice(&if be { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    fn build_cfa_dng(be: bool, bps: u16, width: u32, height: u32, strip_bytes: u32) -> Vec<u8> {
        let ifd_offset = 8_u32;
        let num_tags = 10_u16;
        let pixel_offset = ifd_offset + 2 + u32::from(num_tags) * 12 + 4;
        let mut buf = Vec::with_capacity((pixel_offset + strip_bytes) as usize);
        buf.extend_from_slice(if be { b"MM\x00\x2a" } else { b"II\x2a\x00" });
        push_u32(&mut buf, ifd_offset, be);
        push_u16(&mut buf, num_tags, be);
        let tags: [(u16, u16, u32, [u8; 4]); 10] = [
            (
                256,
                4,
                1,
                if be {
                    width.to_be_bytes()
                } else {
                    width.to_le_bytes()
                },
            ),
            (
                257,
                4,
                1,
                if be {
                    height.to_be_bytes()
                } else {
                    height.to_le_bytes()
                },
            ),
            (258, 3, 1, {
                let b = if be {
                    bps.to_be_bytes()
                } else {
                    bps.to_le_bytes()
                };
                [b[0], b[1], 0, 0]
            }),
            (259, 3, 1, {
                let b = if be {
                    1_u16.to_be_bytes()
                } else {
                    1_u16.to_le_bytes()
                };
                [b[0], b[1], 0, 0]
            }),
            (262, 3, 1, {
                let b = if be {
                    32803_u16.to_be_bytes()
                } else {
                    32803_u16.to_le_bytes()
                };
                [b[0], b[1], 0, 0]
            }),
            (
                273,
                4,
                1,
                if be {
                    pixel_offset.to_be_bytes()
                } else {
                    pixel_offset.to_le_bytes()
                },
            ),
            (277, 3, 1, {
                let b = if be {
                    1_u16.to_be_bytes()
                } else {
                    1_u16.to_le_bytes()
                };
                [b[0], b[1], 0, 0]
            }),
            (
                279,
                4,
                1,
                if be {
                    strip_bytes.to_be_bytes()
                } else {
                    strip_bytes.to_le_bytes()
                },
            ),
            (33422, 1, 4, [0, 1, 1, 2]),
            (
                50717,
                4,
                1,
                if be {
                    4095_u32.to_be_bytes()
                } else {
                    4095_u32.to_le_bytes()
                },
            ),
        ];
        for (tag, typ, count, raw_val) in tags {
            push_u16(&mut buf, tag, be);
            push_u16(&mut buf, typ, be);
            push_u32(&mut buf, count, be);
            buf.extend_from_slice(&raw_val);
        }
        push_u32(&mut buf, 0, be);
        buf.resize((pixel_offset + strip_bytes) as usize, 0x04);
        buf
    }

    for (be, name) in [(false, "cfa_le"), (true, "cfa_be")] {
        let data = build_cfa_dng(be, 16, 16, 16, 512);
        let decoded =
            rraw_decode::dng_fallback::try_decode_fallback_bytes(Path::new("test.dng"), &data)
                .map_err(|e| format!("{name}: {e}"))?;
        if decoded.metadata.width != 16 || decoded.metadata.height != 16 {
            return Err(format!("{name}: unexpected dims"));
        }
    }

    let bad_bps = build_cfa_dng(false, 8, 4, 4, 16);
    if rraw_decode::dng_fallback::try_decode_fallback_bytes(Path::new("bad.dng"), &bad_bps).is_ok()
    {
        return Err("expected Err for 8-bit uncompressed CFA DNG".into());
    }

    // Firmware-quirk effective_width (24x16 inside declared 32x16)
    let quirk = build_cfa_dng(false, 16, 32, 16, 24 * 16 * 2);
    let q_dec =
        rraw_decode::dng_fallback::try_decode_fallback_bytes(Path::new("quirk.dng"), &quirk)
            .map_err(|e| format!("quirk: {e}"))?;
    if q_dec.metadata.width != 24 {
        return Err(format!(
            "expected inferred width 24, got {}",
            q_dec.metadata.width
        ));
    }
    Ok(())
}

#[test]
fn jpeg12_and_x3f_container_error_paths() -> Result<(), String> {
    use rraw_decode::jpeg12::decode_jpeg_gray;
    if decode_jpeg_gray(b"NOPE").is_ok() {
        return Err("expected Err for non-JPEG".into());
    }
    if decode_jpeg_gray(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]).is_ok() {
        return Err("expected Err for truncated JPEG segment".into());
    }
    if decode_jpeg_gray(&[0xFF, 0xD8, 0xFF, 0xDD, 0x00, 0x04, 0x00, 0x01, 0xFF, 0xD9]).is_ok() {
        return Err("expected Err for missing SOS".into());
    }
    if decode_jpeg_gray(&[0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x04, 0x01, 0x00]).is_ok() {
        return Err("expected Err for truncated SOS".into());
    }
    if decode_jpeg_gray(&[0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 0x03, 0, 0, 0, 0, 0]).is_ok() {
        return Err("expected Err for 3-comp SOS".into());
    }

    // X3F with SECd but no RAW section, and with unsupported format=99
    let mut x3f = vec![0u8; 40];
    x3f[0..4].copy_from_slice(b"FOVb");
    let dir_off = 40_u32;
    x3f.extend_from_slice(b"SECd");
    x3f.extend_from_slice(&0_u32.to_le_bytes());
    x3f.extend_from_slice(&0_u32.to_le_bytes());
    x3f.extend_from_slice(&dir_off.to_le_bytes());
    if rraw_decode::x3f::try_decode_x3f_bytes(&x3f).is_ok() {
        return Err("expected Err for X3F without RAW section".into());
    }

    let mut x3f_fmt = vec![0u8; 40];
    x3f_fmt[0..4].copy_from_slice(b"FOVb");
    let sec_off = 40_u32;
    x3f_fmt.extend_from_slice(b"IMA2");
    x3f_fmt.extend_from_slice(&0_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&3_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&99_u32.to_le_bytes()); // unsupported format 99
    x3f_fmt.extend_from_slice(&4_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&4_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&0_u32.to_le_bytes());
    let dir2_off = x3f_fmt.len() as u32;
    x3f_fmt.extend_from_slice(b"SECd");
    x3f_fmt.extend_from_slice(&0_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&1_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(&sec_off.to_le_bytes());
    x3f_fmt.extend_from_slice(&28_u32.to_le_bytes());
    x3f_fmt.extend_from_slice(b"IMA2");
    x3f_fmt.extend_from_slice(&dir2_off.to_le_bytes());
    if rraw_decode::x3f::try_decode_x3f_bytes(&x3f_fmt).is_ok() {
        return Err("expected Err for X3F format 99".into());
    }

    // LinearRgbBuffer errors & samples_arc + PureRustRawDecoder::new
    use rraw_decode::LinearRgbBuffer;
    assert!(LinearRgbBuffer::new(0, 4, vec![]).is_err());
    assert!(LinearRgbBuffer::new(usize::MAX, 2, vec![]).is_err());
    assert!(LinearRgbBuffer::new(2, 2, vec![[0.0; 3]; 3]).is_err());
    let lrgb = LinearRgbBuffer::new(2, 2, vec![[0.5; 3]; 4]).map_err(|e| format!("{e}"))?;
    assert_eq!(lrgb.samples_arc().len(), 4);
    let _dec = PureRustRawDecoder::new();

    // Embedded PNG magic error path & unsupported DNG compression=99
    assert!(rraw_decode::dng_fallback::try_decode_fallback_bytes(
        Path::new("bad.dng"),
        b"\x89PNG\r\n\x1a\nBAD",
    )
    .is_err());

    // Naked fallback: size mismatch, magic mismatch, and Kodak C330 YUYV422 (2_247_168 bytes)
    let bad_naked = std::env::temp_dir().join(format!("rraw_bad_naked_{}.raw", std::process::id()));
    fs::write(&bad_naked, [0u8; 64]).map_err(|e| e.to_string())?;
    assert!(rraw_decode::naked_fallback::try_decode_naked(&bad_naked).is_err());
    let _ = fs::remove_file(&bad_naked);

    let yuyv_path = std::env::temp_dir().join(format!("rraw_c330_{}.raw", std::process::id()));
    fs::write(&yuyv_path, vec![128u8; 2_247_168]).map_err(|e| e.to_string())?;
    let yuyv_res = rraw_decode::naked_fallback::try_decode_naked(&yuyv_path);
    let _ = fs::remove_file(&yuyv_path);
    let yuyv = yuyv_res.map_err(|e| format!("yuyv422: {e}"))?;
    assert!(yuyv.is_linear_rgb());

    // VC-5 tags & truncated chunk error
    use rraw_core::BayerOrigin;
    use rraw_decode::vc5::decode_vc5_bayer;
    assert!(decode_vc5_bayer(b"NOPE", 4, 4, BayerOrigin::Rggb, 12).is_err());
    let mut vc5 = Vec::from(*b"VC-5");
    for (tag, val) in [
        (0x000c_u16, 4_u16),
        (0x0014, 4),
        (0x0015, 4),
        (0x003e, 0),
        (0x0030, 0),
        (0x0035, 2),
        (0x006d, 0x4000),
        (0xbffc, 0),
        (0x2000, 100), // extends past EOF
    ] {
        vc5.extend_from_slice(&tag.to_be_bytes());
        vc5.extend_from_slice(&val.to_be_bytes());
    }
    assert!(decode_vc5_bayer(&vc5, 4, 4, BayerOrigin::Rggb, 12).is_err());

    // VC-5 invalid channel count, invalid dimensions, and LL3 too short
    let mut vc5_bad_ch = Vec::from(*b"VC-5");
    vc5_bad_ch.extend_from_slice(&0x000c_u16.to_be_bytes());
    vc5_bad_ch.extend_from_slice(&3_u16.to_be_bytes());
    assert!(decode_vc5_bayer(&vc5_bad_ch, 16, 16, BayerOrigin::Rggb, 12).is_err());
    assert!(decode_vc5_bayer(b"VC-5\x00\x0c\x00\x04", 4, 4, BayerOrigin::Rggb, 12).is_err());
    assert!(decode_vc5_bayer(b"VC-5\x00\x0c\x00\x04", 16, 16, BayerOrigin::Rggb, 12).is_err());

    // Unpack all NakedPacking variants (odd width=5 exercises partial chunk + break)
    use rraw_decode::naked_fallback::{unpack_bayer_row, NakedPacking};
    let row = [0xAA_u8; 24];
    for packing in [
        NakedPacking::U8,
        NakedPacking::U10Le,
        NakedPacking::U12Be,
        NakedPacking::U12Be32Swap,
        NakedPacking::U12Le,
        NakedPacking::U12Chdk,
        NakedPacking::U16Le,
    ] {
        let mut out = Vec::new();
        unpack_bayer_row(&row, 5, packing, &mut out).map_err(|e| format!("{packing:?}: {e}"))?;
        assert_eq!(out.len(), 5);
    }
    let mut out_err = Vec::new();
    assert!(unpack_bayer_row(&[0u8; 2], 5, NakedPacking::U8, &mut out_err).is_err());
    assert!(unpack_bayer_row(&[0u8; 2], 5, NakedPacking::U16Le, &mut out_err).is_err());
    assert!(unpack_bayer_row(&row, 5, NakedPacking::Yuyv422, &mut out_err).is_err());
    Ok(())
}

#[test]
fn embedded_png_jpeg12_and_compression_errors() -> Result<(), String> {
    use std::io::Cursor;

    // 1. Valid 4x4 PNG passed through dng_fallback (covers decode_embedded_raster)
    let rgb_img = image::RgbImage::from_pixel(4, 4, image::Rgb([128, 64, 32]));
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgb8(rgb_img)
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|e| format!("png encode: {e}"))?;
    let dec_png =
        rraw_decode::dng_fallback::try_decode_fallback_bytes(Path::new("emb.dng"), &png_bytes)
            .map_err(|e| format!("emb png: {e}"))?;
    assert!(dec_png.is_linear_rgb());

    // 2. Valid 16x16 Grayscale JPEG passed through jpeg12::decode_jpeg_gray
    let gray_img = image::GrayImage::from_fn(16, 16, |x, y| image::Luma([((x + y) * 8) as u8]));
    let mut jpg_bytes = Vec::new();
    image::DynamicImage::ImageLuma8(gray_img)
        .write_to(&mut Cursor::new(&mut jpg_bytes), image::ImageFormat::Jpeg)
        .map_err(|e| format!("jpg encode: {e}"))?;
    let dec_jpg =
        rraw_decode::jpeg12::decode_jpeg_gray(&jpg_bytes).map_err(|e| format!("jpeg12: {e}"))?;
    assert_eq!(dec_jpg.width, 16);
    assert_eq!(dec_jpg.height, 16);

    // 3. Canon Pro70 CIFF nonexistent path, non-CIFF, and valid synthetic Pro70 CIFF
    assert!(
        rraw_decode::special_sensors::try_decode_canon_pro70_ciff(Path::new("/nonexistent/p.crw"))
            .is_err()
    );
    let mut ciff = vec![0x20_u8; 26 + 1_986_560 + 64];
    ciff[0..2].copy_from_slice(b"II");
    ciff[6..14].copy_from_slice(b"HEAPCCDR");
    let tail_off = 26 + 1_986_560;
    ciff[tail_off..tail_off + b"PowerShot Pro70".len()].copy_from_slice(b"PowerShot Pro70");
    let ciff_path = std::env::temp_dir().join(format!("rraw_pro70_{}.crw", std::process::id()));
    fs::write(&ciff_path, &ciff).map_err(|e| e.to_string())?;
    let ciff_res = rraw_decode::special_sensors::try_decode_canon_pro70_ciff(&ciff_path);
    let _ = fs::remove_file(&ciff_path);
    let ciff_dec = ciff_res.map_err(|e| format!("pro70: {e}"))?;
    assert!(ciff_dec.is_linear_rgb());

    // 4. Naked Bayer U8 (Kodak C603/C643: 6_163_328 bytes) -> covers decode_bayer_naked
    let c603_path = std::env::temp_dir().join(format!("rraw_c603_{}.raw", std::process::id()));
    fs::write(&c603_path, vec![64u8; 6_163_328]).map_err(|e| e.to_string())?;
    let c603_res = rraw_decode::naked_fallback::try_decode_naked(&c603_path);
    let _ = fs::remove_file(&c603_path);
    assert!(c603_res.is_ok());

    // 5. DNG fallback JPEG strip (Compression=7) using jpg_bytes
    let ifd_off = 8_u32;
    let num_tags = 10_u16;
    let pix_off = ifd_off + 2 + u32::from(num_tags) * 12 + 4;
    let mut dng = Vec::with_capacity(pix_off as usize + jpg_bytes.len());
    dng.extend_from_slice(b"II\x2a\x00");
    dng.extend_from_slice(&ifd_off.to_le_bytes());
    dng.extend_from_slice(&num_tags.to_le_bytes());
    let tags: [(u16, u16, u32, [u8; 4]); 10] = [
        (256, 4, 1, 16_u32.to_le_bytes()),
        (257, 4, 1, 16_u32.to_le_bytes()),
        (258, 3, 1, [16, 0, 0, 0]),
        (259, 3, 1, [7, 0, 0, 0]),
        (262, 3, 1, [0x23, 0x80, 0, 0]), // 32803 CFA
        (273, 4, 1, pix_off.to_le_bytes()),
        (277, 3, 1, [1, 0, 0, 0]),
        (279, 4, 1, (jpg_bytes.len() as u32).to_le_bytes()),
        (33422, 1, 4, [0, 1, 1, 2]),
        (50717, 4, 1, 4095_u32.to_le_bytes()),
    ];
    for (tag, typ, count, val) in tags {
        dng.extend_from_slice(&tag.to_le_bytes());
        dng.extend_from_slice(&typ.to_le_bytes());
        dng.extend_from_slice(&count.to_le_bytes());
        dng.extend_from_slice(&val);
    }
    dng.extend_from_slice(&0_u32.to_le_bytes());
    dng.extend_from_slice(&jpg_bytes);
    let dec_dng_jpg =
        rraw_decode::dng_fallback::try_decode_fallback_bytes(Path::new("jpg.dng"), &dng)
            .map_err(|e| format!("dng jpg strip: {e}"))?;
    assert_eq!(dec_dng_jpg.metadata.width, 16);
    Ok(())
}
