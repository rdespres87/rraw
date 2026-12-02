#![forbid(unsafe_code)]

//! Pure-Rust decoder for Sigma and Polaroid `.X3F` (Foveon X3 3-layer) RAW files.
//!
//! Supports all four Foveon X3F raw encodings:
//! - Format `5`: 10-bit packed DPCM (`Polaroid x530`)
//! - Format `6`: 10-bit Huffman DPCM (`Sigma SD9`, `SD10`, `SD14`)
//! - Format `30`: TRUE-II 3-plane Huffman (`Sigma DP1`, `DP1s`, `SD15`, `SD1/DP1/DP2/DP3 Merrill`)
//! - Formats `35`, `37`, `39`: Quattro 1:1:4 TRUE-II 3-plane Huffman (`DP0/dp2/sd Quattro`, `sd Quattro H`)

use std::collections::HashMap;
use std::path::Path;

use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, CoreError, NoiseProfile, NoiseProfileSource,
    PhotoMetadata, PickStatus, SignedCfaBuffer,
};

use crate::special_sensors::XYZ_TO_SRGB_D65;
use crate::{DecodeError, DecodedRaw};

mod color;
mod huffman;
mod true2;

use color::{calibrate_foveon_to_linear_srgb, extract_camf_raw_to_srgb};
use huffman::{read_u16_le, read_u32_le, BitReader, HuffTree};
#[cfg(test)]
use true2::{decode_true2_plane, parse_true2_header};
use true2::{decode_x3f_quattro, decode_x3f_true2};

#[derive(Debug, Clone)]
pub(super) struct DirEntry {
    pub(super) offset: usize,
    pub(super) length: usize,
    pub(super) tag: [u8; 4],
}

/// Attempts to decode a Sigma or Polaroid `.X3F` (Foveon X3) RAW file into a `LinearRgbBuffer`.
pub fn try_decode_x3f(path: &Path) -> Result<DecodedRaw, DecodeError> {
    let data = std::fs::read(path)
        .map_err(|e| DecodeError::Io(format!("failed to read {}: {e}", path.display())))?;
    try_decode_x3f_bytes(&data)
}

/// Attempts to decode an in-memory `.X3F` (Foveon X3) byte slice into a `LinearRgbBuffer`.
pub fn try_decode_x3f_bytes(data: &[u8]) -> Result<DecodedRaw, DecodeError> {
    if data.len() < 40 || &data[0..4] != b"FOVb" {
        return Err(DecodeError::UnsupportedFormat("not an X3F file".into()));
    }

    let dir_off = read_u32_le(data, data.len() - 4)? as usize;
    if dir_off + 12 > data.len() || &data[dir_off..dir_off + 4] != b"SECd" {
        return Err(DecodeError::MalformedMetadata(
            "X3F missing SECd directory".into(),
        ));
    }
    let num_entries = read_u32_le(data, dir_off + 8)? as usize;
    let mut entries = Vec::with_capacity(num_entries.min(64));
    for i in 0..num_entries {
        let base = dir_off + 12 + i * 12;
        if base + 12 > data.len() {
            break;
        }
        let offset = read_u32_le(data, base)? as usize;
        let length = read_u32_le(data, base + 4)? as usize;
        let tag = [
            data[base + 8],
            data[base + 9],
            data[base + 10],
            data[base + 11],
        ];
        entries.push(DirEntry {
            offset,
            length,
            tag,
        });
    }

    // Parse PROP metadata (Make, Model, WB, ISO, Aperture)
    let props = entries
        .iter()
        .find(|e| &e.tag == b"PROP")
        .map(|e| parse_prop_section(data, e))
        .unwrap_or_default();

    let make = props
        .get("CAMMANUF")
        .cloned()
        .unwrap_or_else(|| "SIGMA".to_owned());
    let model = props
        .get("CAMMODEL")
        .cloned()
        .unwrap_or_else(|| "Foveon X3F".to_owned());
    let wb_desc = props
        .get("WB_DESC")
        .cloned()
        .unwrap_or_else(|| "Sunlight".to_owned());
    let iso = props.get("ISO").and_then(|s| s.trim().parse::<u32>().ok());
    let aperture = props
        .get("APERTURE")
        .and_then(|s| s.trim().parse::<f32>().ok());

    // Locate primary RAW image section (IMA2 or IMAG with type == 1 or type == 3)
    let raw_entry = entries
        .iter()
        .find(|e| {
            (&e.tag == b"IMA2" || &e.tag == b"IMAG")
                && e.offset + 28 <= data.len()
                && matches!(read_u32_le(data, e.offset + 8), Ok(1 | 3))
        })
        .ok_or_else(|| {
            DecodeError::UnsupportedFormat("X3F contains no RAW image section".into())
        })?;

    let raw_end = raw_entry
        .offset
        .checked_add(raw_entry.length)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| DecodeError::MalformedMetadata("X3F RAW section out of bounds".into()))?;
    let sec = &data[raw_entry.offset..raw_end];

    let format = read_u32_le(sec, 12)?;
    let width = read_u32_le(sec, 16)? as usize;
    let height = read_u32_le(sec, 20)? as usize;
    let row_stride = read_u32_le(sec, 24)? as usize;

    let (out_w, out_h, raw_rgb_u16, is_quattro) = match format {
        5 => {
            let pixels = decode_x3f_uncompressed_10bit(sec, width, height, row_stride)?;
            (width, height, pixels, false)
        }
        6 => {
            let pixels = decode_x3f_huffman_10bit(sec, width, height)?;
            (width, height, pixels, false)
        }
        30 => {
            let pixels = decode_x3f_true2(sec, width, height, false)?;
            (width, height, pixels, false)
        }
        35 | 37 | 39 => {
            let (qw, qh, pixels) = decode_x3f_quattro(sec, width, height)?;
            (qw, qh, pixels, true)
        }
        other => {
            return Err(DecodeError::UnsupportedFormat(format!(
                "unsupported X3F RAW format={other}"
            )));
        }
    };

    // Parse CAMF for color calibration matrix (best-effort; falls back cleanly to Gray-World)
    let camf_matrix = entries
        .iter()
        .find(|e| &e.tag == b"CAMF")
        .and_then(|e| extract_camf_raw_to_srgb(data, e, &wb_desc));

    let linear_rgb = calibrate_foveon_to_linear_srgb(
        &raw_rgb_u16,
        out_w,
        out_h,
        camf_matrix.as_ref(),
        is_quattro,
    )?;

    let metadata = PhotoMetadata {
        camera_make: make,
        camera_model: model,
        lens_model: None,
        focal_length_mm: None,
        aperture_f_number: aperture,
        iso,
        width: out_w,
        height: out_h,
        black_levels: [0.0; 4],
        white_levels: [1.0; 4],
        cfa_pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
        noise_profile: NoiseProfile::new(
            [0.001; 3],
            [0.0001; 3],
            NoiseProfileSource::WaveletMadFallback,
        )?,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: 0,
        pick: PickStatus::Unflagged,
        label: ColorLabel::None,
        keywords: Vec::new(),
    };

    let exif_tags = vec![
        ("Camera Make".to_owned(), metadata.camera_make.clone()),
        ("Camera Model".to_owned(), metadata.camera_model.clone()),
        (
            "Dimensions".to_owned(),
            format!(
                "{out_w} x {out_h} ({:.1} MP)",
                (out_w * out_h) as f32 / 1_000_000.0
            ),
        ),
        (
            "Sensor Format".to_owned(),
            format!("Foveon X3F (format {format}, Linear sRGB)"),
        ),
        ("Orientation".to_owned(), "Normal".to_owned()),
    ];

    Ok(DecodedRaw {
        metadata,
        cfa_signed: SignedCfaBuffer::default(),
        linear_rgb: Some(linear_rgb),
        wb_coeffs: [1.0; 4],
        color_matrix: Some(XYZ_TO_SRGB_D65),
        exif_tags,
        orientation: 1,
    })
}

/// Parses the X3F `PROP` UTF-16LE key-value property section.
fn parse_prop_section(data: &[u8], entry: &DirEntry) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(end) = entry.offset.checked_add(entry.length) else {
        return map;
    };
    let Some(sec) = data.get(entry.offset..end) else {
        return map;
    };
    if sec.len() < 24 || &sec[0..4] != b"SECp" {
        return map;
    }
    let Ok(count) = read_u32_le(sec, 8) else {
        return map;
    };
    let count = (count as usize).min(256);
    let table_start = 24usize;
    let chars_start = table_start + count * 8;
    if chars_start >= sec.len() {
        return map;
    }
    let char_bytes = &sec[chars_start..];
    let read_utf16 = |word_off: usize| -> String {
        let mut units = Vec::new();
        let mut byte_off = word_off.saturating_mul(2);
        while byte_off + 2 <= char_bytes.len() {
            let u = u16::from_le_bytes([char_bytes[byte_off], char_bytes[byte_off + 1]]);
            if u == 0 {
                break;
            }
            units.push(u);
            byte_off += 2;
        }
        String::from_utf16_lossy(&units)
    };
    for i in 0..count {
        let p = table_start + i * 8;
        if let (Ok(k_off), Ok(v_off)) = (read_u32_le(sec, p), read_u32_le(sec, p + 4)) {
            let k = read_utf16(k_off as usize);
            let v = read_utf16(v_off as usize);
            if !k.is_empty() {
                map.insert(k, v);
            }
        }
    }
    map
}

/// Format 5 (`Polaroid x530`): 1024-entry `i16` mapping LUT + packed 3×10-bit DPCM per row.
fn decode_x3f_uncompressed_10bit(
    sec: &[u8],
    width: usize,
    height: usize,
    row_stride: usize,
) -> Result<Vec<[u16; 3]>, DecodeError> {
    let pixel_count = width
        .checked_mul(height)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    let mut mapping = [0i16; 1024];
    for (i, slot) in mapping.iter_mut().enumerate() {
        *slot = read_u16_le(sec, 28 + i * 2)? as i16;
    }

    let data_start = 28usize + 2048usize;
    let row_bytes_len = width
        .checked_mul(4)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    let stride = if row_stride > 0 {
        row_stride
    } else {
        row_bytes_len
    };
    if stride < row_bytes_len {
        return Err(DecodeError::MalformedMetadata(
            "X3F format 5 row stride smaller than row width".into(),
        ));
    }
    let required_bytes = height
        .checked_mul(stride)
        .and_then(|n| n.checked_add(data_start))
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    if sec.len() < required_bytes {
        return Err(DecodeError::MalformedMetadata(
            "X3F format 5 section truncated".into(),
        ));
    }
    let mut out = vec![[0u16; 3]; pixel_count];

    for y in 0..height {
        let row_off = data_start + y * stride;
        let row_bytes = sec.get(row_off..row_off + row_bytes_len).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F format 5 row out of bounds".into())
        })?;
        let mut c = [0i16; 3];
        let (words, _) = row_bytes.as_chunks::<4>();
        for (x, &w_bytes) in words.iter().take(width).enumerate() {
            let val = u32::from_le_bytes(w_bytes);
            for (ch, acc) in c.iter_mut().enumerate() {
                let idx = ((val >> (ch * 10)) & 0x03FF) as usize;
                *acc = acc.wrapping_add(mapping[idx]);
            }
            // Format 5 packs 10-bit layers in BGR order (bits 0..10 = B, 10..20 = G, 20..30 = R).
            out[y * width + x] = [c[2].max(0) as u16, c[1].max(0) as u16, c[0].max(0) as u16];
        }
    }
    Ok(out)
}

/// Format 6 (`Sigma SD9`, `SD10`, `SD14`): 1024-entry mapping LUT + 1024-entry Huffman table + per-row bitstreams.
fn decode_x3f_huffman_10bit(
    sec: &[u8],
    width: usize,
    height: usize,
) -> Result<Vec<[u16; 3]>, DecodeError> {
    let pixel_count = width
        .checked_mul(height)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    let mut mapping = [0i16; 1024];
    for (i, slot) in mapping.iter_mut().enumerate() {
        *slot = read_u16_le(sec, 28 + i * 2)? as i16;
    }

    let table_start = 28 + 2048;
    let mut tree = HuffTree::new();
    for (i, &mapped) in mapping.iter().enumerate() {
        let elem = read_u32_le(sec, table_start + i * 4)?;
        if elem != 0 {
            let len = (elem >> 27) & 0x1F;
            let code = elem & 0x07FF_FFFF;
            tree.insert(len, code, i32::from(mapped))?;
        }
    }

    let data_start = table_start + 4096;
    let row_offsets_bytes = height
        .checked_mul(4)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    if data_start + row_offsets_bytes > sec.len() {
        return Err(DecodeError::MalformedMetadata(
            "X3F format 6 section truncated".into(),
        ));
    }
    let row_offsets_start = sec.len() - row_offsets_bytes;
    let bitstream = &sec[data_start..row_offsets_start];

    let mut out = vec![[0u16; 3]; pixel_count];
    for y in 0..height {
        let row_off = read_u32_le(sec, row_offsets_start + y * 4)? as usize;
        let row_slice = bitstream.get(row_off..).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F format 6 row offset out of bounds".into())
        })?;
        let mut reader = BitReader::new(row_slice);
        let mut c = [0i32; 3];
        for x in 0..width {
            for acc in &mut c {
                let diff = tree.decode(&mut reader)?;
                *acc = (*acc + diff).clamp(i32::from(i16::MIN), i32::from(i16::MAX));
            }
            // Format 5 packs 10-bit layers in BGR order (bits 0..10 = B, 10..20 = G, 20..30 = R).
            out[y * width + x] = [c[2].max(0) as u16, c[1].max(0) as u16, c[0].max(0) as u16];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
