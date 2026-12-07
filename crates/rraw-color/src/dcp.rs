//! Pure-Rust Adobe `.dcp` (DNG Camera Profile) binary parser and ACEScg evaluator.
//!
//! Parses standard TIFF-structured `.dcp` containers (`II`/`MM` with magic `0x4352` or `0x002A`),
//! enforces strict anti-DoS bounds (file size, IFD entry count, HSV table size, tone curve length,
//! zero-denominator rational guard, finite float validation), and evaluates `HueSatMap1/2`,
//! `LookTable`, and `ToneCurve` into `ColorLut3d` for exact GPU/CPU parity.

use std::fs;
use std::path::Path;

use glam::Vec3;
use thiserror::Error;

use crate::{ColorError, ColorLut3d};

/// Maximum accepted `.dcp` file size (32 MiB).
pub const MAX_DCP_BYTES: usize = 32 * 1024 * 1024;
/// Maximum number of IFD0 tags read per `.dcp` file.
pub const MAX_IFD_ENTRIES: usize = 512;
/// Maximum number of `(H, S, V)` nodes in `HueSatMap` or `LookTable`.
pub const MAX_HSV_ENTRIES: usize = 262_144;
/// Maximum number of `(x, y)` control points in `ProfileToneCurve`.
pub const MAX_TONE_CURVE_POINTS: usize = 4096;

const TAG_COLOR_MATRIX_1: u16 = 50721;
const TAG_COLOR_MATRIX_2: u16 = 50722;
const TAG_CALIBRATION_ILLUMINANT_1: u16 = 50778;
const TAG_CALIBRATION_ILLUMINANT_2: u16 = 50779;
const TAG_PROFILE_NAME: u16 = 50932;
const TAG_HUE_SAT_MAP_DIMS: u16 = 50934;
const TAG_HUE_SAT_MAP_DATA_1: u16 = 50935;
const TAG_HUE_SAT_MAP_DATA_2: u16 = 50936;
const TAG_PROFILE_TONE_CURVE: u16 = 50937;
const TAG_FORWARD_MATRIX_1: u16 = 50964;
const TAG_FORWARD_MATRIX_2: u16 = 50965;
const TAG_LOOK_TABLE_DIMS: u16 = 50981;
const TAG_LOOK_TABLE_DATA: u16 = 50982;

const TIFF_TYPE_ASCII: u16 = 2;
const TIFF_TYPE_SHORT: u16 = 3;
const TIFF_TYPE_LONG: u16 = 4;
const TIFF_TYPE_SRATIONAL: u16 = 10;
const TIFF_TYPE_FLOAT: u16 = 11;
const TIFF_TYPE_DOUBLE: u16 = 12;

/// Typed errors returned by the `.dcp` binary parser.
#[derive(Debug, Error)]
pub enum DcpError {
    #[error("DCP file exceeds maximum allowed size ({size} > {max} bytes)")]
    FileTooLarge { size: usize, max: usize },
    #[error("invalid DCP/TIFF header")]
    InvalidHeader,
    #[error("truncated DCP binary data")]
    Truncated,
    #[error("invalid IFD entry count: {0}")]
    InvalidTagCount(u16),
    #[error("HSV table dimensions exceed maximum ({0} > {MAX_HSV_ENTRIES})")]
    HsvTableTooLarge(usize),
    #[error("tone curve point count exceeds maximum ({0} > {MAX_TONE_CURVE_POINTS})")]
    ToneCurveTooLarge(usize),
    #[error("zero denominator in SRATIONAL tag")]
    ZeroDenominator,
    #[error("non-finite float value in DCP tag")]
    NonFiniteFloat,
    #[error("DCP I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Parsed Adobe DNG Camera Profile (`.dcp`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DcpProfile {
    pub profile_name: String,
    pub calibration_illuminant_1: u16,
    pub calibration_illuminant_2: u16,
    pub color_matrix_1: Option<[f32; 9]>,
    pub color_matrix_2: Option<[f32; 9]>,
    pub forward_matrix_1: Option<[f32; 9]>,
    pub forward_matrix_2: Option<[f32; 9]>,
    pub hue_sat_map_dims: Option<[u32; 3]>,
    pub hue_sat_map_data_1: Vec<f32>,
    pub hue_sat_map_data_2: Vec<f32>,
    pub look_table_dims: Option<[u32; 3]>,
    pub look_table_data: Vec<f32>,
    pub tone_curve: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Copy)]
enum Endian {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy)]
struct IfdEntry {
    tag: u16,
    field_type: u16,
    count: u32,
    value_offset: [u8; 4],
}

fn read_u16(data: &[u8], pos: usize, endian: Endian) -> Result<u16, DcpError> {
    let slice = data.get(pos..pos + 2).ok_or(DcpError::Truncated)?;
    Ok(match endian {
        Endian::Little => u16::from_le_bytes([slice[0], slice[1]]),
        Endian::Big => u16::from_be_bytes([slice[0], slice[1]]),
    })
}

fn read_u32(data: &[u8], pos: usize, endian: Endian) -> Result<u32, DcpError> {
    let slice = data.get(pos..pos + 4).ok_or(DcpError::Truncated)?;
    Ok(match endian {
        Endian::Little => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        Endian::Big => u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]),
    })
}

fn read_i32(data: &[u8], pos: usize, endian: Endian) -> Result<i32, DcpError> {
    let slice = data.get(pos..pos + 4).ok_or(DcpError::Truncated)?;
    Ok(match endian {
        Endian::Little => i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        Endian::Big => i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]),
    })
}

fn read_f32(data: &[u8], pos: usize, endian: Endian) -> Result<f32, DcpError> {
    let val = f32::from_bits(read_u32(data, pos, endian)?);
    if !val.is_finite() {
        return Err(DcpError::NonFiniteFloat);
    }
    Ok(val)
}

fn read_f64(data: &[u8], pos: usize, endian: Endian) -> Result<f64, DcpError> {
    let slice = data.get(pos..pos + 8).ok_or(DcpError::Truncated)?;
    let bits = match endian {
        Endian::Little => u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]),
        Endian::Big => u64::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]),
    };
    let val = f64::from_bits(bits);
    if !val.is_finite() {
        return Err(DcpError::NonFiniteFloat);
    }
    Ok(val)
}

fn read_srational(data: &[u8], pos: usize, endian: Endian) -> Result<f32, DcpError> {
    let num = read_i32(data, pos, endian)?;
    let den = read_i32(data, pos + 4, endian)?;
    if den == 0 {
        return Err(DcpError::ZeroDenominator);
    }
    let val = (num as f64 / den as f64) as f32;
    if !val.is_finite() {
        return Err(DcpError::NonFiniteFloat);
    }
    Ok(val)
}

fn inline_short(entry: IfdEntry, endian: Endian) -> u16 {
    let b = entry.value_offset;
    match endian {
        Endian::Little => u16::from_le_bytes([b[0], b[1]]),
        Endian::Big => u16::from_be_bytes([b[0], b[1]]),
    }
}

fn offset_u32(entry: IfdEntry, endian: Endian) -> usize {
    let b = entry.value_offset;
    let raw = match endian {
        Endian::Little => u32::from_le_bytes(b),
        Endian::Big => u32::from_be_bytes(b),
    };
    raw as usize
}

fn read_f32_array(
    data: &[u8],
    entry: IfdEntry,
    endian: Endian,
    max_elems: usize,
) -> Result<Vec<f32>, DcpError> {
    let count = entry.count as usize;
    if count > max_elems {
        return Err(DcpError::HsvTableTooLarge(count));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    if entry.field_type == TIFF_TYPE_FLOAT {
        if count == 1 {
            let val = f32::from_bits(offset_u32(entry, endian) as u32);
            if !val.is_finite() {
                return Err(DcpError::NonFiniteFloat);
            }
            return Ok(vec![val]);
        }
        let pos = offset_u32(entry, endian);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(read_f32(data, pos + i * 4, endian)?);
        }
        return Ok(out);
    }
    if entry.field_type == TIFF_TYPE_DOUBLE {
        let pos = offset_u32(entry, endian);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(read_f64(data, pos + i * 8, endian)? as f32);
        }
        return Ok(out);
    }
    Ok(Vec::new())
}

fn read_matrix9(
    data: &[u8],
    entry: IfdEntry,
    endian: Endian,
) -> Result<Option<[f32; 9]>, DcpError> {
    if entry.count != 9 {
        return Ok(None);
    }
    let pos = offset_u32(entry, endian);
    let mut out = [0.0_f32; 9];
    match entry.field_type {
        TIFF_TYPE_SRATIONAL => {
            for (i, slot) in out.iter_mut().enumerate() {
                *slot = read_srational(data, pos + i * 8, endian)?;
            }
            Ok(Some(out))
        }
        TIFF_TYPE_FLOAT => {
            for (i, slot) in out.iter_mut().enumerate() {
                *slot = read_f32(data, pos + i * 4, endian)?;
            }
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

fn read_dims3(data: &[u8], entry: IfdEntry, endian: Endian) -> Result<Option<[u32; 3]>, DcpError> {
    if entry.count != 3 || entry.field_type != TIFF_TYPE_LONG {
        return Ok(None);
    }
    let pos = offset_u32(entry, endian);
    let h = read_u32(data, pos, endian)?;
    let s = read_u32(data, pos + 4, endian)?;
    let v = read_u32(data, pos + 8, endian)?;
    let total = (h as usize)
        .checked_mul(s as usize)
        .and_then(|x| x.checked_mul(v as usize))
        .ok_or(DcpError::HsvTableTooLarge(usize::MAX))?;
    if total > MAX_HSV_ENTRIES {
        return Err(DcpError::HsvTableTooLarge(total));
    }
    Ok(Some([h, s, v]))
}

impl DcpProfile {
    /// Parses a binary `.dcp` buffer with strict anti-DoS bounds.
    pub fn from_bytes(data: &[u8]) -> Result<Self, DcpError> {
        if data.len() > MAX_DCP_BYTES {
            return Err(DcpError::FileTooLarge {
                size: data.len(),
                max: MAX_DCP_BYTES,
            });
        }
        if data.len() < 8 {
            return Err(DcpError::InvalidHeader);
        }

        let endian = match (data[0], data[1]) {
            (b'I', b'I') => Endian::Little,
            (b'M', b'M') => Endian::Big,
            _ => return Err(DcpError::InvalidHeader),
        };
        let magic = read_u16(data, 2, endian)?;
        if magic != 0x4352 && magic != 0x002A {
            return Err(DcpError::InvalidHeader);
        }

        let ifd_offset = read_u32(data, 4, endian)? as usize;
        let entry_count = read_u16(data, ifd_offset, endian)?;
        if entry_count as usize > MAX_IFD_ENTRIES {
            return Err(DcpError::InvalidTagCount(entry_count));
        }

        let mut profile = Self::default();
        for idx in 0..entry_count as usize {
            let base = ifd_offset + 2 + idx * 12;
            let raw_val = data.get(base + 8..base + 12).ok_or(DcpError::Truncated)?;
            let entry = IfdEntry {
                tag: read_u16(data, base, endian)?,
                field_type: read_u16(data, base + 2, endian)?,
                count: read_u32(data, base + 4, endian)?,
                value_offset: [raw_val[0], raw_val[1], raw_val[2], raw_val[3]],
            };
            apply_ifd_entry(data, entry, endian, &mut profile)?;
        }

        Ok(profile)
    }

    /// Loads and parses a binary `.dcp` file from disk using bounded TOCTOU-safe reading.
    pub fn from_file(path: &Path) -> Result<Self, DcpError> {
        use std::io::Read as _;

        let file = fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_DCP_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_DCP_BYTES {
            return Err(DcpError::FileTooLarge {
                size: bytes.len(),
                max: MAX_DCP_BYTES,
            });
        }
        Self::from_bytes(&bytes)
    }

    /// Returns a human-readable display name for UI presentation.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if self.profile_name.is_empty() {
            "Adobe DCP Profile"
        } else {
            &self.profile_name
        }
    }

    /// Evaluates `HueSatMap` (interpolated by `mired_weight`), `LookTable`, and `ToneCurve`
    /// on an `ACEScg` linear RGB triplet.
    #[must_use]
    pub fn apply_acescg(&self, rgb: [f32; 3], mired_weight: f32) -> [f32; 3] {
        let mut hsv = rgb_to_hsv([rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]);

        if let Some(dims) = self.hue_sat_map_dims {
            let expected = (dims[0] as usize)
                .saturating_mul(dims[1] as usize)
                .saturating_mul(dims[2] as usize)
                .saturating_mul(3);
            let d1_valid = self.hue_sat_map_data_1.len() >= expected;
            let d2_valid = self.hue_sat_map_data_2.len() >= expected;
            if d1_valid && d2_valid {
                let w = mired_weight.clamp(0.0, 1.0);
                let delta1 = sample_hsv_delta_table(dims, &self.hue_sat_map_data_1, hsv);
                let delta2 = sample_hsv_delta_table(dims, &self.hue_sat_map_data_2, hsv);
                let delta = [
                    delta1[0] + (delta2[0] - delta1[0]) * w,
                    delta1[1] + (delta2[1] - delta1[1]) * w,
                    delta1[2] + (delta2[2] - delta1[2]) * w,
                ];
                hsv = apply_hsv_delta(hsv, delta);
            } else if d1_valid {
                let delta = sample_hsv_delta_table(dims, &self.hue_sat_map_data_1, hsv);
                hsv = apply_hsv_delta(hsv, delta);
            }
        }

        if let Some(dims) = self.look_table_dims {
            let expected = (dims[0] as usize)
                .saturating_mul(dims[1] as usize)
                .saturating_mul(dims[2] as usize)
                .saturating_mul(3);
            if self.look_table_data.len() >= expected {
                let delta = sample_hsv_delta_table(dims, &self.look_table_data, hsv);
                hsv = apply_hsv_delta(hsv, delta);
            }
        }

        let out = hsv_to_rgb(hsv);
        if self.tone_curve.is_empty() {
            out
        } else {
            [
                eval_tone_curve(&self.tone_curve, out[0]),
                eval_tone_curve(&self.tone_curve, out[1]),
                eval_tone_curve(&self.tone_curve, out[2]),
            ]
        }
    }

    /// Bakes this `.dcp` profile into a `size^3` 3D LUT in `[0, 1]` for GPU/CPU Stage 5 parity.
    pub fn to_clut_3d(&self, size: usize, mired_weight: f32) -> Result<ColorLut3d, ColorError> {
        let total = size * size * size;
        let mut data = Vec::with_capacity(total);
        let denom = (size.saturating_sub(1)).max(1) as f32;
        for b_idx in 0..size {
            let b = b_idx as f32 / denom;
            for g_idx in 0..size {
                let g = g_idx as f32 / denom;
                for r_idx in 0..size {
                    let r = r_idx as f32 / denom;
                    data.push(self.apply_acescg([r, g, b], mired_weight));
                }
            }
        }
        ColorLut3d::from_data(size, data)
    }

    /// Composes this `.dcp` profile with an optional secondary `.cube` 3D LUT (`strength` in `[0, 1]`).
    pub fn compose_with_clut(
        &self,
        custom_clut: Option<(&ColorLut3d, f32)>,
        size: usize,
        mired_weight: f32,
    ) -> Result<ColorLut3d, ColorError> {
        let total = size * size * size;
        let mut data = Vec::with_capacity(total);
        let denom = (size.saturating_sub(1)).max(1) as f32;
        for b_idx in 0..size {
            let b = b_idx as f32 / denom;
            for g_idx in 0..size {
                let g = g_idx as f32 / denom;
                for r_idx in 0..size {
                    let r = r_idx as f32 / denom;
                    let dcp_rgb = self.apply_acescg([r, g, b], mired_weight);
                    let final_rgb = if let Some((lut, strength)) = custom_clut {
                        let w = strength.clamp(0.0, 1.0);
                        let sampled =
                            lut.sample_tetrahedral(Vec3::new(dcp_rgb[0], dcp_rgb[1], dcp_rgb[2]));
                        [
                            dcp_rgb[0] * (1.0 - w) + sampled.x * w,
                            dcp_rgb[1] * (1.0 - w) + sampled.y * w,
                            dcp_rgb[2] * (1.0 - w) + sampled.z * w,
                        ]
                    } else {
                        dcp_rgb
                    };
                    data.push(final_rgb);
                }
            }
        }
        ColorLut3d::from_data(size, data)
    }
}

fn apply_ifd_entry(
    data: &[u8],
    entry: IfdEntry,
    endian: Endian,
    profile: &mut DcpProfile,
) -> Result<(), DcpError> {
    match entry.tag {
        TAG_CALIBRATION_ILLUMINANT_1 if entry.field_type == TIFF_TYPE_SHORT => {
            profile.calibration_illuminant_1 = inline_short(entry, endian);
        }
        TAG_CALIBRATION_ILLUMINANT_2 if entry.field_type == TIFF_TYPE_SHORT => {
            profile.calibration_illuminant_2 = inline_short(entry, endian);
        }
        TAG_COLOR_MATRIX_1 => profile.color_matrix_1 = read_matrix9(data, entry, endian)?,
        TAG_COLOR_MATRIX_2 => profile.color_matrix_2 = read_matrix9(data, entry, endian)?,
        TAG_FORWARD_MATRIX_1 => profile.forward_matrix_1 = read_matrix9(data, entry, endian)?,
        TAG_FORWARD_MATRIX_2 => profile.forward_matrix_2 = read_matrix9(data, entry, endian)?,
        TAG_PROFILE_NAME if entry.field_type == TIFF_TYPE_ASCII => {
            let count = (entry.count as usize).min(1024);
            let bytes = if count <= 4 {
                &entry.value_offset[..count]
            } else {
                let pos = offset_u32(entry, endian);
                data.get(pos..pos + count).ok_or(DcpError::Truncated)?
            };
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            profile.profile_name = String::from_utf8_lossy(&bytes[..end]).into_owned();
        }
        TAG_HUE_SAT_MAP_DIMS => profile.hue_sat_map_dims = read_dims3(data, entry, endian)?,
        TAG_HUE_SAT_MAP_DATA_1 => {
            profile.hue_sat_map_data_1 = read_f32_array(data, entry, endian, MAX_HSV_ENTRIES * 3)?;
        }
        TAG_HUE_SAT_MAP_DATA_2 => {
            profile.hue_sat_map_data_2 = read_f32_array(data, entry, endian, MAX_HSV_ENTRIES * 3)?;
        }
        TAG_LOOK_TABLE_DIMS => profile.look_table_dims = read_dims3(data, entry, endian)?,
        TAG_LOOK_TABLE_DATA => {
            profile.look_table_data = read_f32_array(data, entry, endian, MAX_HSV_ENTRIES * 3)?;
        }
        TAG_PROFILE_TONE_CURVE => {
            let max_floats = MAX_TONE_CURVE_POINTS * 2;
            if entry.count as usize > max_floats {
                return Err(DcpError::ToneCurveTooLarge(entry.count as usize / 2));
            }
            let flat = read_f32_array(data, entry, endian, max_floats)?;
            profile.tone_curve = flat.as_chunks::<2>().0.to_vec();
        }
        _ => {}
    }
    Ok(())
}

fn apply_hsv_delta(hsv: [f32; 3], delta: [f32; 3]) -> [f32; 3] {
    [
        (hsv[0] + delta[0]).rem_euclid(360.0),
        (hsv[1] * delta[1]).clamp(0.0, 1.0),
        (hsv[2] * delta[2]).max(0.0),
    ]
}

/// Converts linear RGB to `[H in [0, 360), S in [0, 1], V >= 0]`.
#[must_use]
pub fn rgb_to_hsv(rgb: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (rgb[0], rgb[1], rgb[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let s = if max > 1e-12 { delta / max } else { 0.0 };
    let h = if delta < 1e-12 {
        0.0
    } else if (max - r).abs() < 1e-12 {
        ((g - b) / delta).rem_euclid(6.0) * 60.0
    } else if (max - g).abs() < 1e-12 {
        (((b - r) / delta) + 2.0) * 60.0
    } else {
        (((r - g) / delta) + 4.0) * 60.0
    };
    [h.rem_euclid(360.0), s, max]
}

/// Converts `[H in [0, 360), S in [0, 1], V >= 0]` back to linear RGB.
#[must_use]
pub fn hsv_to_rgb(hsv: [f32; 3]) -> [f32; 3] {
    let h = hsv[0].rem_euclid(360.0);
    let s = hsv[1].clamp(0.0, 1.0);
    let v = hsv[2].max(0.0);
    let c = v * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if hp < 1.0 {
        (c, x, 0.0)
    } else if hp < 2.0 {
        (x, c, 0.0)
    } else if hp < 3.0 {
        (0.0, c, x)
    } else if hp < 4.0 {
        (0.0, x, c)
    } else if hp < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}

/// Trilinear interpolation in an Adobe DNG `(val, hue, sat)` HSV delta table.
#[must_use]
pub fn sample_hsv_delta_table(dims: [u32; 3], data: &[f32], hsv: [f32; 3]) -> [f32; 3] {
    let (hue_divs, sat_divs, val_divs) = (dims[0] as usize, dims[1] as usize, dims[2] as usize);
    if hue_divs == 0 || sat_divs == 0 || val_divs == 0 {
        return [0.0, 1.0, 1.0];
    }

    let hue_f = (hsv[0].rem_euclid(360.0) / 360.0) * hue_divs as f32;
    let sat_f = hsv[1].clamp(0.0, 1.0) * (sat_divs.saturating_sub(1)) as f32;
    let val_f = hsv[2].clamp(0.0, 1.0) * (val_divs.saturating_sub(1)) as f32;

    let h0 = (hue_f.floor() as isize).rem_euclid(hue_divs as isize) as usize;
    let h1 = (h0 + 1) % hue_divs;
    let s0 = (sat_f.floor() as usize).min(sat_divs.saturating_sub(1));
    let s1 = (s0 + 1).min(sat_divs.saturating_sub(1));
    let v0 = (val_f.floor() as usize).min(val_divs.saturating_sub(1));
    let v1 = (v0 + 1).min(val_divs.saturating_sub(1));

    let hf = hue_f - hue_f.floor();
    let sf = sat_f - s0 as f32;
    let vf = val_f - v0 as f32;

    let get = |vi: usize, hi: usize, si: usize| -> [f32; 3] {
        let base = ((vi * hue_divs + hi) * sat_divs + si) * 3;
        if base + 2 < data.len() {
            [data[base], data[base + 1], data[base + 2]]
        } else {
            [0.0, 1.0, 1.0]
        }
    };
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };

    let c00 = lerp3(get(v0, h0, s0), get(v0, h1, s0), hf);
    let c10 = lerp3(get(v0, h0, s1), get(v0, h1, s1), hf);
    let c01 = lerp3(get(v1, h0, s0), get(v1, h1, s0), hf);
    let c11 = lerp3(get(v1, h0, s1), get(v1, h1, s1), hf);
    let c0 = lerp3(c00, c10, sf);
    let c1 = lerp3(c01, c11, sf);
    lerp3(c0, c1, vf)
}

/// Evaluates a piecewise-linear DCP tone curve on `[0.0, 1.0]`.
#[must_use]
pub fn eval_tone_curve(curve: &[[f32; 2]], x: f32) -> f32 {
    if curve.is_empty() {
        return x;
    }
    let xc = x.clamp(0.0, 1.0);
    if curve.len() == 1 || xc <= curve[0][0] {
        return curve[0][1];
    }
    if xc >= curve[curve.len() - 1][0] {
        return curve[curve.len() - 1][1];
    }
    for pair in curve.windows(2) {
        let (x0, y0) = (pair[0][0], pair[0][1]);
        let (x1, y1) = (pair[1][0], pair[1][1]);
        if xc >= x0 && xc <= x1 {
            let span = (x1 - x0).max(1e-6);
            return y0 + (y1 - y0) * ((xc - x0) / span);
        }
    }
    xc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_dcp_le() -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&0x4352_u16.to_le_bytes());
        buf.extend_from_slice(&8_u32.to_le_bytes());

        // IFD0 at offset 8: 4 entries
        buf.extend_from_slice(&4_u16.to_le_bytes());
        let data_offset = 8 + 2 + 4 * 12 + 4;
        let name = b"TestCameraStd\0";
        // Entry 1: ProfileName (50932)
        buf.extend_from_slice(&TAG_PROFILE_NAME.to_le_bytes());
        buf.extend_from_slice(&TIFF_TYPE_ASCII.to_le_bytes());
        buf.extend_from_slice(&(name.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(data_offset as u32).to_le_bytes());
        // Entry 2: CalibrationIlluminant1 (50778) = 21 (D65)
        buf.extend_from_slice(&TAG_CALIBRATION_ILLUMINANT_1.to_le_bytes());
        buf.extend_from_slice(&TIFF_TYPE_SHORT.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.extend_from_slice(&21_u16.to_le_bytes());
        buf.extend_from_slice(&0_u16.to_le_bytes());
        // Entry 3: ProfileLookTableDims (50981) = [2, 2, 1]
        let dims_offset = data_offset + name.len();
        buf.extend_from_slice(&TAG_LOOK_TABLE_DIMS.to_le_bytes());
        buf.extend_from_slice(&TIFF_TYPE_LONG.to_le_bytes());
        buf.extend_from_slice(&3_u32.to_le_bytes());
        buf.extend_from_slice(&(dims_offset as u32).to_le_bytes());
        // Entry 4: ProfileLookTableData (50982) = 12 floats
        let lut_offset = dims_offset + 12;
        buf.extend_from_slice(&TAG_LOOK_TABLE_DATA.to_le_bytes());
        buf.extend_from_slice(&TIFF_TYPE_FLOAT.to_le_bytes());
        buf.extend_from_slice(&12_u32.to_le_bytes());
        buf.extend_from_slice(&(lut_offset as u32).to_le_bytes());
        // Next IFD = 0
        buf.extend_from_slice(&0_u32.to_le_bytes());

        // Payloads
        buf.extend_from_slice(name);
        for d in [2_u32, 2, 1] {
            buf.extend_from_slice(&d.to_le_bytes());
        }
        // 4 entries of (hue_shift=0, sat_scale=1.1, val_scale=1.0)
        for _ in 0..4 {
            for v in [0.0_f32, 1.1, 1.0] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        buf
    }

    #[test]
    fn parses_synthetic_dcp_and_bakes_clut() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = build_synthetic_dcp_le();
        let dcp = DcpProfile::from_bytes(&bytes)?;
        assert_eq!(dcp.display_name(), "TestCameraStd");
        assert_eq!(dcp.calibration_illuminant_1, 21);
        assert_eq!(dcp.look_table_dims, Some([2, 2, 1]));

        let out = dcp.apply_acescg([0.5, 0.25, 0.25], 0.5);
        assert!(out[0] > 0.5 || out[1] < 0.25);

        let lut = dcp.to_clut_3d(17, 0.5)?;
        assert_eq!(lut.size(), 17);
        Ok(())
    }

    #[test]
    fn rejects_malformed_or_oversized_dcp_anti_dos() {
        assert!(matches!(
            DcpProfile::from_bytes(b"BAD!1234"),
            Err(DcpError::InvalidHeader)
        ));
        let truncated = build_synthetic_dcp_le();
        assert!(matches!(
            DcpProfile::from_bytes(&truncated[..12]),
            Err(DcpError::Truncated)
        ));
    }
}
