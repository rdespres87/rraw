#![forbid(unsafe_code)]

//! Pure-Rust fallback decoder for headerless ("naked") RAW files identified by exact file size
//! (and optional magic prefix) when standard container parsers cannot identify the file.
//!
//! Covers legacy compact cameras (Pentax Optio S4, Minolta DiMAGE Z2, Kodak C330 / C603 / C643),
//! CHDK 12-bit Canon PowerShot dumps, and action-camera raw sensor dumps (GitUp, SJCAM, Paralenz,
//! Xiro, ImBack).

use std::path::Path;

use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, CoreError, NoiseProfile, NoiseProfileSource,
    PhotoMetadata, PickStatus, SignedCfaBuffer,
};

use crate::noise_profile::estimate_noise_profile_wavelet_mad;
use crate::special_sensors::{self, XYZ_TO_SRGB_D65};
use crate::{DecodeError, DecodedRaw, LinearRgbBuffer};

mod specs;

pub use specs::NakedPacking;
use specs::{NakedSpec, NAKED_SPECS};

/// Attempts to decode a headerless ("naked") RAW file by matching its exact byte length
/// (and optional magic header) against the curated sensor table.
pub fn try_decode_naked(path: &Path) -> Result<DecodedRaw, DecodeError> {
    let file_len = std::fs::metadata(path)
        .map_err(|e| DecodeError::Io(format!("failed to stat {}: {e}", path.display())))?
        .len();
    let file_size = usize::try_from(file_len).map_err(|_| {
        DecodeError::UnsupportedFormat("file size exceeds addressable range".into())
    })?;

    let candidates: Vec<&NakedSpec> = NAKED_SPECS
        .iter()
        .filter(|s| s.file_size == file_size)
        .collect();
    if candidates.is_empty() {
        return Err(DecodeError::UnsupportedFormat(format!(
            "no headerless RAW profile matches file size {file_size}"
        )));
    }

    let bytes = std::fs::read(path)
        .map_err(|e| DecodeError::Io(format!("failed to read {}: {e}", path.display())))?;
    if bytes.len() != file_size {
        return Err(DecodeError::Io(format!(
            "file size changed while reading {}",
            path.display()
        )));
    }

    let spec = candidates
        .into_iter()
        .find(|s| s.magic_prefix.is_empty() || bytes.starts_with(s.magic_prefix))
        .ok_or_else(|| {
            DecodeError::UnsupportedFormat(format!(
                "headerless RAW magic mismatch for size {file_size}"
            ))
        })?;

    decode_naked_slice(&bytes, spec)
}

fn decode_naked_slice(data: &[u8], spec: &NakedSpec) -> Result<DecodedRaw, DecodeError> {
    let required_bytes = spec
        .height
        .checked_mul(spec.row_stride_bytes)
        .and_then(|n| n.checked_add(spec.data_offset))
        .ok_or(CoreError::InvalidDimensions {
            width: spec.width,
            height: spec.height,
        })?;
    if data.len() < required_bytes {
        return Err(DecodeError::MalformedMetadata(format!(
            "headerless RAW truncated: need {required_bytes} bytes, got {}",
            data.len()
        )));
    }

    match spec.packing {
        NakedPacking::Yuyv422 => decode_yuyv422(data, spec),
        _ => decode_bayer_naked(data, spec),
    }
}

/// Unpacks a single Bayer scanline from `row_bytes` into `out` (appending at most `width` samples).
pub fn unpack_bayer_row(
    row_bytes: &[u8],
    width: usize,
    packing: NakedPacking,
    out: &mut Vec<u16>,
) -> Result<(), DecodeError> {
    let start_len = out.len();
    match packing {
        NakedPacking::U8 => {
            if row_bytes.len() < width {
                return Err(DecodeError::MalformedMetadata(
                    "U8 row shorter than image width".into(),
                ));
            }
            out.extend(row_bytes.iter().take(width).map(|&b| u16::from(b)));
        }
        NakedPacking::U10Le => {
            let (chunks, _) = row_bytes.as_chunks::<5>();
            for &[b0, b1, b2, b3, b4] in chunks {
                let v = u64::from(b0)
                    | (u64::from(b1) << 8)
                    | (u64::from(b2) << 16)
                    | (u64::from(b3) << 24)
                    | (u64::from(b4) << 32);
                for shift in [0u32, 10, 20, 30] {
                    if out.len() - start_len < width {
                        out.push(((v >> shift) & 0x03FF) as u16);
                    }
                }
                if out.len() - start_len >= width {
                    break;
                }
            }
        }
        NakedPacking::U12Be => {
            let (chunks, _) = row_bytes.as_chunks::<3>();
            for &[b0, b1, b2] in chunks {
                let p0 = (u16::from(b0) << 4) | (u16::from(b1) >> 4);
                let p1 = ((u16::from(b1) & 0x0F) << 8) | u16::from(b2);
                if out.len() - start_len < width {
                    out.push(p0);
                }
                if out.len() - start_len < width {
                    out.push(p1);
                }
                if out.len() - start_len >= width {
                    break;
                }
            }
        }
        NakedPacking::U12Be32Swap => {
            let (chunks, _) = row_bytes.as_chunks::<12>();
            for &[b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11] in chunks {
                let s = [b3, b2, b1, b0, b7, b6, b5, b4, b11, b10, b9, b8];
                let (triples, _) = s.as_chunks::<3>();
                for &[t0, t1, t2] in triples {
                    let p0 = (u16::from(t0) << 4) | (u16::from(t1) >> 4);
                    let p1 = ((u16::from(t1) & 0x0F) << 8) | u16::from(t2);
                    if out.len() - start_len < width {
                        out.push(p0);
                    }
                    if out.len() - start_len < width {
                        out.push(p1);
                    }
                }
                if out.len() - start_len >= width {
                    break;
                }
            }
        }
        NakedPacking::U12Le => {
            let (chunks, _) = row_bytes.as_chunks::<3>();
            for &[b0, b1, b2] in chunks {
                let p0 = u16::from(b0) | ((u16::from(b1) & 0x0F) << 8);
                let p1 = (u16::from(b1) >> 4) | (u16::from(b2) << 4);
                if out.len() - start_len < width {
                    out.push(p0);
                }
                if out.len() - start_len < width {
                    out.push(p1);
                }
                if out.len() - start_len >= width {
                    break;
                }
            }
        }
        NakedPacking::U12Chdk => {
            let (chunks, _) = row_bytes.as_chunks::<6>();
            for &[b0, b1, b2, b3, b4, b5] in chunks {
                let p0 = (u16::from(b1) << 4) | (u16::from(b0) >> 4);
                let p1 = ((u16::from(b0) & 0x0F) << 8) | u16::from(b3);
                let p2 = (u16::from(b2) << 4) | (u16::from(b5) >> 4);
                let p3 = ((u16::from(b5) & 0x0F) << 8) | u16::from(b4);
                for p in [p0, p1, p2, p3] {
                    if out.len() - start_len < width {
                        out.push(p);
                    }
                }
                if out.len() - start_len >= width {
                    break;
                }
            }
        }
        NakedPacking::U16Le => {
            let (chunks, _) = row_bytes.as_chunks::<2>();
            for &pair in chunks.iter().take(width) {
                out.push(u16::from_le_bytes(pair));
            }
        }
        NakedPacking::Yuyv422 => {
            return Err(DecodeError::UnsupportedFormat(
                "YUYV 4:2:2 is not a Bayer packing format".into(),
            ));
        }
    }

    if out.len() - start_len != width {
        return Err(DecodeError::MalformedMetadata(format!(
            "unpacked row length mismatch: expected {width}, got {}",
            out.len() - start_len
        )));
    }
    Ok(())
}

fn decode_bayer_naked(data: &[u8], spec: &NakedSpec) -> Result<DecodedRaw, DecodeError> {
    let pixel_count = spec
        .width
        .checked_mul(spec.height)
        .ok_or(CoreError::InvalidDimensions {
            width: spec.width,
            height: spec.height,
        })?;
    let mut raw_u16 = Vec::with_capacity(pixel_count);

    for row_idx in 0..spec.height {
        let row_start = match spec.field2_offset {
            Some(f2_off) => {
                let field_row = row_idx / 2;
                let base = if row_idx.is_multiple_of(2) {
                    spec.data_offset
                } else {
                    f2_off
                };
                base + field_row * spec.row_stride_bytes
            }
            None => spec.data_offset + row_idx * spec.row_stride_bytes,
        };
        let row_end = row_start + spec.row_stride_bytes;
        let row_slice = data.get(row_start..row_end).ok_or_else(|| {
            DecodeError::MalformedMetadata("headerless RAW row slice out of bounds".into())
        })?;
        unpack_bayer_row(row_slice, spec.width, spec.packing, &mut raw_u16)?;
    }

    let range = (spec.white_level - spec.black_level).max(1.0);
    let inv_range = 1.0 / range;
    let mut normalized: Vec<f32> = raw_u16
        .into_iter()
        .map(|v| (f32::from(v) - spec.black_level) * inv_range)
        .collect();

    let fixes =
        special_sensors::detect_isolated_bayer_hot_pixels(&normalized, spec.width, spec.height);
    for (idx, healed) in fixes {
        if let Some(slot) = normalized.get_mut(idx) {
            *slot = healed;
        }
    }

    let wb_coeffs = estimate_gray_world_wb(&normalized, spec.width, spec.height, spec.bayer);
    let cfa_pattern = CfaPattern::Bayer(spec.bayer);
    let cfa_signed = SignedCfaBuffer::new(spec.width, spec.height, cfa_pattern, normalized)?;

    let noise_profile =
        estimate_noise_profile_wavelet_mad(&cfa_signed).unwrap_or(NoiseProfile::new(
            [0.001; 3],
            [0.0001; 3],
            NoiseProfileSource::WaveletMadFallback,
        )?);

    let metadata = PhotoMetadata {
        camera_make: spec.make.to_owned(),
        camera_model: spec.model.to_owned(),
        lens_model: None,
        focal_length_mm: None,
        aperture_f_number: None,
        iso: None,
        width: spec.width,
        height: spec.height,
        black_levels: [spec.black_level; 4],
        white_levels: [spec.white_level; 4],
        cfa_pattern,
        noise_profile,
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
                "{} x {} ({:.1} MP)",
                spec.width,
                spec.height,
                (spec.width * spec.height) as f32 / 1_000_000.0
            ),
        ),
        (
            "Sensor Format".to_owned(),
            format!("Headerless Bayer ({:?})", spec.packing),
        ),
        (
            "As-Shot WB Multipliers".to_owned(),
            format!(
                "R={:.3}, G={:.3}, B={:.3}",
                wb_coeffs[0], wb_coeffs[1], wb_coeffs[2]
            ),
        ),
        ("Orientation".to_owned(), "Normal".to_owned()),
    ];

    Ok(DecodedRaw {
        metadata,
        cfa_signed,
        linear_rgb: None,
        wb_coeffs,
        color_matrix: Some(XYZ_TO_SRGB_D65),
        exif_tags,
        orientation: 1,
    })
}

fn srgb_to_linear(c: f32) -> f32 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.04045 {
        clamped / 12.92
    } else {
        ((clamped + 0.055) / 1.055).powf(2.4)
    }
}

/// Decodes a 4:2:2 YUYV (`Y0, Cb, Y1, Cr`) buffer into a linear sRGB `LinearRgbBuffer`.
pub fn decode_yuyv422_pixels(
    data: &[u8],
    width: usize,
    height: usize,
    row_stride_bytes: usize,
    data_offset: usize,
) -> Result<LinearRgbBuffer, DecodeError> {
    let pixel_count = width
        .checked_mul(height)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    let mut rgb = Vec::with_capacity(pixel_count);

    for row_idx in 0..height {
        let row_start = data_offset + row_idx * row_stride_bytes;
        let row_end = row_start + row_stride_bytes;
        let row_slice = data
            .get(row_start..row_end)
            .ok_or_else(|| DecodeError::MalformedMetadata("YUYV row slice out of bounds".into()))?;
        let (chunks, _) = row_slice.as_chunks::<4>();
        let mut produced = 0usize;
        for &[y0, cb, y1, cr] in chunks {
            let cb_f = f32::from(cb) - 128.0;
            let cr_f = f32::from(cr) - 128.0;
            for y_byte in [y0, y1] {
                if produced < width {
                    let y_f = f32::from(y_byte);
                    let r = (y_f + 1.402 * cr_f) / 255.0;
                    let g = (y_f - 0.344_136 * cb_f - 0.714_136 * cr_f) / 255.0;
                    let b = (y_f + 1.772 * cb_f) / 255.0;
                    rgb.push([srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)]);
                    produced += 1;
                }
            }
            if produced >= width {
                break;
            }
        }
        if produced != width {
            return Err(DecodeError::MalformedMetadata(format!(
                "YUYV row produced {produced} pixels, expected {width}"
            )));
        }
    }

    LinearRgbBuffer::new(width, height, rgb)
}

fn decode_yuyv422(data: &[u8], spec: &NakedSpec) -> Result<DecodedRaw, DecodeError> {
    let linear_rgb = decode_yuyv422_pixels(
        data,
        spec.width,
        spec.height,
        spec.row_stride_bytes,
        spec.data_offset,
    )?;

    let metadata = PhotoMetadata {
        camera_make: spec.make.to_owned(),
        camera_model: spec.model.to_owned(),
        lens_model: None,
        focal_length_mm: None,
        aperture_f_number: None,
        iso: None,
        width: spec.width,
        height: spec.height,
        black_levels: [0.0; 4],
        white_levels: [255.0; 4],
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
                "{} x {} ({:.1} MP)",
                spec.width,
                spec.height,
                (spec.width * spec.height) as f32 / 1_000_000.0
            ),
        ),
        (
            "Sensor Format".to_owned(),
            "Headerless 4:2:2 YUYV (Linear sRGB)".to_owned(),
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

/// Computes Gray-World white balance multipliers `[R, G, B, G]` from normalized Bayer samples.
fn estimate_gray_world_wb(
    samples: &[f32],
    width: usize,
    height: usize,
    origin: BayerOrigin,
) -> [f32; 4] {
    let mut sum_r = 0.0_f64;
    let mut sum_g = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut cnt_r = 0u64;
    let mut cnt_g = 0u64;
    let mut cnt_b = 0u64;

    // Map (row & 1, col & 1) -> 0=R, 1=G, 2=B
    let color_lut: [[usize; 2]; 2] = match origin {
        BayerOrigin::Rggb => [[0, 1], [1, 2]],
        BayerOrigin::Bggr => [[2, 1], [1, 0]],
        BayerOrigin::Grbg => [[1, 0], [2, 1]],
        BayerOrigin::Gbrg => [[1, 2], [0, 1]],
    };

    // Subsample every 4th 2x2 quad for fast, deterministic WB estimation.
    let mut y = 0usize;
    while y + 1 < height {
        let mut x = 0usize;
        while x + 1 < width {
            for (dy, row_lut) in color_lut.iter().enumerate() {
                let row_off = (y + dy) * width;
                for (dx, &chan) in row_lut.iter().enumerate() {
                    if let Some(&v) = samples.get(row_off + x + dx) {
                        if v > 0.005 && v < 0.95 {
                            match chan {
                                0 => {
                                    sum_r += f64::from(v);
                                    cnt_r += 1;
                                }
                                1 => {
                                    sum_g += f64::from(v);
                                    cnt_g += 1;
                                }
                                _ => {
                                    sum_b += f64::from(v);
                                    cnt_b += 1;
                                }
                            }
                        }
                    }
                }
            }
            x += 8;
        }
        y += 8;
    }

    if cnt_r == 0 || cnt_g == 0 || cnt_b == 0 {
        return [1.0; 4];
    }
    let avg_r = sum_r / cnt_r as f64;
    let avg_g = sum_g / cnt_g as f64;
    let avg_b = sum_b / cnt_b as f64;
    if avg_r <= 1e-6 || avg_g <= 1e-6 || avg_b <= 1e-6 {
        return [1.0; 4];
    }

    let wb_r = (avg_g / avg_r).clamp(0.5, 4.0) as f32;
    let wb_b = (avg_g / avg_b).clamp(0.5, 4.0) as f32;
    [wb_r, 1.0, wb_b, 1.0]
}

#[cfg(test)]
mod tests;
