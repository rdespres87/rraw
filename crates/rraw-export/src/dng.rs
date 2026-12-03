//! Standalone 32-bit IEEE float linear `ACEScg` DNG writer (EDR & ISO 21496-1 ready).

use std::fs;
use std::path::Path;

use crate::ExportError;

/// Merged EXIF and HDR display metadata embedded into a linear `ACEScg` DNG.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearDngMetadata {
    pub camera_make: String,
    pub camera_model: String,
    pub lens_model: Option<String>,
    pub focal_length_mm: Option<f32>,
    pub aperture_f_number: Option<f32>,
    pub iso: Option<u32>,
    pub exposure_time_s: Option<f32>,
    pub edr_headroom: f32,
    pub gain_map_ready: bool,
}

impl Default for LinearDngMetadata {
    fn default() -> Self {
        Self {
            camera_make: "Rraw".to_owned(),
            camera_model: "Rraw Linear Merge".to_owned(),
            lens_model: None,
            focal_length_mm: None,
            aperture_f_number: None,
            iso: None,
            exposure_time_s: None,
            edr_headroom: 8.0,
            gain_map_ready: true,
        }
    }
}

struct TiffTag {
    id: u16,
    field_type: u16,
    count: u32,
    data: Vec<u8>,
}

impl TiffTag {
    fn short1(id: u16, v: u16) -> Self {
        Self {
            id,
            field_type: 3,
            count: 1,
            data: v.to_le_bytes().to_vec(),
        }
    }

    fn short_slice(id: u16, vals: &[u16]) -> Self {
        let mut data = Vec::with_capacity(vals.len() * 2);
        for &v in vals {
            data.extend_from_slice(&v.to_le_bytes());
        }
        Self {
            id,
            field_type: 3,
            count: vals.len() as u32,
            data,
        }
    }

    fn long1(id: u16, v: u32) -> Self {
        Self {
            id,
            field_type: 4,
            count: 1,
            data: v.to_le_bytes().to_vec(),
        }
    }

    fn long_slice(id: u16, vals: &[u32]) -> Self {
        let mut data = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            data.extend_from_slice(&v.to_le_bytes());
        }
        Self {
            id,
            field_type: 4,
            count: vals.len() as u32,
            data,
        }
    }

    fn ascii(id: u16, s: &str) -> Self {
        let mut data = s.as_bytes().to_vec();
        data.push(0);
        Self {
            id,
            field_type: 2,
            count: data.len() as u32,
            data,
        }
    }

    fn bytes(id: u16, data: Vec<u8>) -> Self {
        Self {
            id,
            field_type: 1,
            count: data.len() as u32,
            data,
        }
    }

    fn rationals(id: u16, pairs: &[(u32, u32)]) -> Self {
        let mut data = Vec::with_capacity(pairs.len() * 8);
        for &(n, d) in pairs {
            data.extend_from_slice(&n.to_le_bytes());
            data.extend_from_slice(&d.to_le_bytes());
        }
        Self {
            id,
            field_type: 5,
            count: pairs.len() as u32,
            data,
        }
    }

    fn srationals(id: u16, pairs: &[(i32, i32)]) -> Self {
        let mut data = Vec::with_capacity(pairs.len() * 8);
        for &(n, d) in pairs {
            data.extend_from_slice(&n.to_le_bytes());
            data.extend_from_slice(&d.to_le_bytes());
        }
        Self {
            id,
            field_type: 10,
            count: pairs.len() as u32,
            data,
        }
    }
}

fn serialize_ifd(mut tags: Vec<TiffTag>, base_offset: u32) -> Vec<u8> {
    tags.sort_by_key(|t| t.id);
    let ifd_size = 2 + tags.len() * 12 + 4;
    let mut out = Vec::with_capacity(ifd_size + 256);
    out.extend_from_slice(&(tags.len() as u16).to_le_bytes());

    let mut overflow = Vec::new();
    for tag in &tags {
        out.extend_from_slice(&tag.id.to_le_bytes());
        out.extend_from_slice(&tag.field_type.to_le_bytes());
        out.extend_from_slice(&tag.count.to_le_bytes());
        if tag.data.len() <= 4 {
            let mut inline = [0_u8; 4];
            inline[..tag.data.len()].copy_from_slice(&tag.data);
            out.extend_from_slice(&inline);
        } else {
            let offset = base_offset + ifd_size as u32 + overflow.len() as u32;
            out.extend_from_slice(&offset.to_le_bytes());
            overflow.extend_from_slice(&tag.data);
            if overflow.len() % 2 != 0 {
                overflow.push(0);
            }
        }
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&overflow);
    out
}

fn f32_to_urational(v: f32) -> (u32, u32) {
    let scaled = (v.max(0.0) * 10_000.0).round() as u32;
    (scaled, 10_000)
}

fn build_exif_sub_ifd(metadata: &LinearDngMetadata, base_offset: u32) -> Vec<u8> {
    let mut tags = Vec::new();
    if let Some(exp) = metadata.exposure_time_s {
        let den = 1_000_000_u32;
        let num = (exp.max(1e-6) * den as f32).round() as u32;
        tags.push(TiffTag::rationals(33434, &[(num, den)]));
    }
    if let Some(fnum) = metadata.aperture_f_number {
        tags.push(TiffTag::rationals(33437, &[f32_to_urational(fnum)]));
    }
    if let Some(iso) = metadata.iso {
        tags.push(TiffTag::short1(34855, iso.min(u32::from(u16::MAX)) as u16));
    }
    if let Some(fl) = metadata.focal_length_mm {
        tags.push(TiffTag::rationals(37386, &[f32_to_urational(fl)]));
    }
    if let Some(ref lens) = metadata.lens_model {
        tags.push(TiffTag::ascii(42036, lens));
    }
    if tags.is_empty() {
        return Vec::new();
    }
    serialize_ifd(tags, base_offset)
}

const ROWS_PER_STRIP: usize = 64;

fn f32_to_f16_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    if exp == 255 {
        return if mant != 0 {
            sign | 0x7E00
        } else {
            sign | 0x7C00
        };
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7BFF;
    }

    if unbiased >= -14 {
        let mut h_exp = (unbiased + 15) as u16;
        let mut h_mant = (mant >> 13) as u16;
        let rem = mant & 0x1FFF;
        if rem > 0x1000 || (rem == 0x1000 && (h_mant & 1) != 0) {
            h_mant += 1;
            if h_mant == 0x0400 {
                h_mant = 0;
                h_exp += 1;
                if h_exp >= 31 {
                    return sign | 0x7BFF;
                }
            }
        }
        return sign | (h_exp << 10) | h_mant;
    }

    if unbiased >= -25 {
        let shift = (-14 - unbiased) as u32;
        let full_mant = 0x0080_0000_u32 | mant;
        let total_shift = 13 + shift;
        let mut h_mant = (full_mant >> total_shift) as u16;
        let half = 1_u32 << (total_shift - 1);
        let rem = full_mant & ((1_u32 << total_shift) - 1);
        if rem > half || (rem == half && (h_mant & 1) != 0) {
            h_mant += 1;
        }
        return sign | h_mant;
    }

    sign
}

fn compress_f16_strips_predictor3(width: usize, height: usize, acescg_rgb: &[f32]) -> Vec<Vec<u8>> {
    let row_samples = width * 3;
    let row_bytes = row_samples * 2;
    let mut strip_buf = Vec::with_capacity(ROWS_PER_STRIP.min(height) * row_bytes);
    let mut strips = Vec::with_capacity(height.div_ceil(ROWS_PER_STRIP));
    for strip_samples in acescg_rgb.chunks(ROWS_PER_STRIP * row_samples) {
        strip_buf.clear();
        for row in strip_samples.chunks_exact(row_samples) {
            let row_start = strip_buf.len();
            strip_buf.resize(row_start + row_bytes, 0);
            let row_dst = &mut strip_buf[row_start..row_start + row_bytes];
            for (i, &sample) in row.iter().enumerate() {
                let be = f32_to_f16_bits(sample).to_be_bytes();
                row_dst[i] = be[0];
                row_dst[row_samples + i] = be[1];
            }
            for k in (3..row_bytes).rev() {
                row_dst[k] = row_dst[k].wrapping_sub(row_dst[k - 3]);
            }
        }
        strips.push(miniz_oxide::deflate::compress_to_vec_zlib(&strip_buf, 6));
    }
    strips
}

/// Encodes linear `ACEScg` RGB (`[f32; 3]` per pixel) into a Deflate-compressed 16-bit half-float DNG byte buffer.
pub fn encode_linear_acescg_dng(
    width: usize,
    height: usize,
    acescg_rgb: &[f32],
    metadata: &LinearDngMetadata,
) -> Result<Vec<u8>, ExportError> {
    if width == 0 || height == 0 {
        return Err(ExportError::BufferLengthMismatch {
            expected: 3,
            actual: 0,
        });
    }
    let expected = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(3))
        .ok_or(ExportError::BufferLengthMismatch {
            expected: usize::MAX,
            actual: acescg_rgb.len(),
        })?;
    if acescg_rgb.len() != expected {
        return Err(ExportError::BufferLengthMismatch {
            expected,
            actual: acescg_rgb.len(),
        });
    }

    let compressed_strips = compress_f16_strips_predictor3(width, height, acescg_rgb);
    let mut strip_byte_counts = Vec::with_capacity(compressed_strips.len());
    let mut total_compressed_len: usize = 0;
    for strip in &compressed_strips {
        let len_u32 =
            u32::try_from(strip.len()).map_err(|_| ExportError::BufferLengthMismatch {
                expected: u32::MAX as usize,
                actual: strip.len(),
            })?;
        strip_byte_counts.push(len_u32);
        total_compressed_len = total_compressed_len.checked_add(strip.len()).ok_or(
            ExportError::BufferLengthMismatch {
                expected: usize::MAX,
                actual: total_compressed_len,
            },
        )?;
    }
    let rows_per_strip = ROWS_PER_STRIP.min(height) as u32;
    let xyz_d65_to_acescg: [f32; 9] = [
        1.617_513, -0.537_287, -0.070_226, -0.320_496, 1.577_787, 0.025_709, -0.227_920, 0.022_162,
        0.905_758,
    ];
    let cm_pairs: Vec<(i32, i32)> = xyz_d65_to_acescg
        .iter()
        .map(|&v| ((v * 10_000.0).round() as i32, 10_000))
        .collect();

    let make_str = if metadata.camera_make.is_empty() {
        "Rraw"
    } else {
        metadata.camera_make.as_str()
    };
    let model_str = if metadata.camera_model.is_empty() {
        "Rraw Linear Merge"
    } else {
        metadata.camera_model.as_str()
    };

    let build_ifd0_tags = |strip_offsets: &[u32], exif_offset: Option<u32>| -> Vec<TiffTag> {
        let mut tags = vec![
            TiffTag::long1(256, width as u32),
            TiffTag::long1(257, height as u32),
            TiffTag::short_slice(258, &[16, 16, 16]),
            TiffTag::short1(259, 8),
            TiffTag::short1(262, 34892),
            TiffTag::ascii(271, make_str),
            TiffTag::ascii(272, model_str),
            TiffTag::long_slice(273, strip_offsets),
            TiffTag::short1(277, 3),
            TiffTag::long1(278, rows_per_strip),
            TiffTag::long_slice(279, &strip_byte_counts),
            TiffTag::short1(284, 1),
            TiffTag::short1(317, 3),
            TiffTag::short_slice(339, &[3, 3, 3]),
            TiffTag::bytes(50706, vec![1, 4, 0, 0]),
            TiffTag::bytes(50707, vec![1, 4, 0, 0]),
            TiffTag::ascii(50708, model_str),
            TiffTag::rationals(50714, &[(0, 1), (0, 1), (0, 1)]),
            TiffTag::rationals(50717, &[(1, 1), (1, 1), (1, 1)]),
            TiffTag::srationals(50721, &cm_pairs),
            TiffTag::rationals(50728, &[(1, 1), (1, 1), (1, 1)]),
            TiffTag::short1(50778, 21),
        ];
        if metadata.gain_map_ready {
            let xmp = format!(
                "<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:hdrgm=\"http://ns.adobe.com/hdr-gainmap/1.0/\"><hdrgm:Version>1.0</hdrgm:Version><hdrgm:HDRCapacityMax>{:.3}</hdrgm:HDRCapacityMax></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>",
                metadata.edr_headroom.max(1.0)
            );
            tags.push(TiffTag::bytes(700, xmp.into_bytes()));
        }
        if let Some(off) = exif_offset {
            tags.push(TiffTag::long1(34665, off));
        }
        tags
    };

    let has_exif = metadata.exposure_time_s.is_some()
        || metadata.aperture_f_number.is_some()
        || metadata.iso.is_some()
        || metadata.focal_length_mm.is_some()
        || metadata.lens_model.is_some();

    let placeholder_offsets = vec![0_u32; compressed_strips.len()];
    let probe_ifd0 = serialize_ifd(
        build_ifd0_tags(&placeholder_offsets, has_exif.then_some(0)),
        8,
    );
    let exif_offset = has_exif.then_some(8_u32 + probe_ifd0.len() as u32);
    let exif_bytes = exif_offset
        .map(|off| build_exif_sub_ifd(metadata, off))
        .unwrap_or_default();
    let pixel_offset = 8_u32 + probe_ifd0.len() as u32 + exif_bytes.len() as u32;
    let mut strip_offsets = Vec::with_capacity(compressed_strips.len());
    let mut cursor = pixel_offset;
    for &byte_count in &strip_byte_counts {
        strip_offsets.push(cursor);
        cursor = cursor
            .checked_add(byte_count)
            .ok_or(ExportError::BufferLengthMismatch {
                expected: u32::MAX as usize,
                actual: total_compressed_len,
            })?;
    }
    let ifd0_bytes = serialize_ifd(build_ifd0_tags(&strip_offsets, exif_offset), 8);

    let mut out = Vec::with_capacity(pixel_offset as usize + total_compressed_len);
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42_u16.to_le_bytes());
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(&ifd0_bytes);
    out.extend_from_slice(&exif_bytes);
    for strip in &compressed_strips {
        out.extend_from_slice(strip);
    }
    Ok(out)
}

/// Writes linear `ACEScg` RGB data to a standalone 32-bit float DNG file on disk.
pub fn write_linear_acescg_dng(
    path: &Path,
    width: usize,
    height: usize,
    acescg_rgb: &[f32],
    metadata: &LinearDngMetadata,
) -> Result<(), ExportError> {
    let bytes = encode_linear_acescg_dng(width, height, acescg_rgb, metadata)?;
    fs::write(path, bytes)?;
    Ok(())
}
