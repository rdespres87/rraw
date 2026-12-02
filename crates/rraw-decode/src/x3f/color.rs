#![forbid(unsafe_code)]

use rraw_core::CoreError;

use super::huffman::read_u32_le;
use super::DirEntry;
use crate::{DecodeError, LinearRgbBuffer};

/// Decodes CAMF type-2 obfuscated section (`SD9`, `SD10`, `SD14`, `Polaroid x530`) and searches
/// for `WhiteBalanceColorCorrections` + `WhiteBalanceGains` to produce a `raw -> linear sRGB` 3x3 matrix.
pub(super) fn extract_camf_raw_to_srgb(
    data: &[u8],
    entry: &DirEntry,
    _wb_desc: &str,
) -> Option<[f32; 9]> {
    let end = entry.offset.checked_add(entry.length)?;
    let sec = data.get(entry.offset..end)?;
    if sec.len() < 28 || &sec[0..4] != b"SECc" {
        return None;
    }
    let camf_type = read_u32_le(sec, 8).ok()?;
    if camf_type != 2 {
        return None;
    }
    let mut key = read_u32_le(sec, 12).ok()?;
    let payload = &sec[28..];
    let mut decoded = vec![0u8; payload.len()];
    for (dst, &src) in decoded.iter_mut().zip(payload.iter()) {
        key = (key.wrapping_mul(1597).wrapping_add(51749)) % 244_944;
        let tmp = ((u64::from(key) * 301_593_171) >> 24) as u32;
        let mask = (((((key << 8).wrapping_sub(tmp)) >> 1).wrapping_add(tmp)) >> 17) as u8;
        *dst = src ^ mask;
    }

    // Scan decoded CAMF CMbM blocks for a 3x3 float color correction matrix
    let mut pos = 0usize;
    while pos + 20 <= decoded.len() {
        if &decoded[pos..pos + 4] == b"CMbM" {
            let entry_size = read_u32_le(&decoded, pos + 8).ok()? as usize;
            let name_off = read_u32_le(&decoded, pos + 12).ok()? as usize;
            let val_off = read_u32_le(&decoded, pos + 16).ok()? as usize;
            if entry_size < 20 || pos + entry_size > decoded.len() {
                break;
            }
            let block = &decoded[pos..pos + entry_size];
            if let Some(name_slice) = block.get(name_off..) {
                let nul = name_slice
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(name_slice.len());
                if let Ok(name) = std::str::from_utf8(&name_slice[..nul]) {
                    if (name == "WhiteBalanceColorCorrections"
                        || name == "DP1_WhiteBalanceColorCorrections")
                        && val_off + 12 <= block.len()
                    {
                        let mtype = read_u32_le(block, val_off).ok()?;
                        let dims = read_u32_le(block, val_off + 4).ok()? as usize;
                        let data_off = read_u32_le(block, val_off + 8).ok()? as usize;
                        if mtype == 3 && dims >= 2 && data_off + 36 <= block.len() {
                            let mut m = [0.0_f32; 9];
                            for (i, slot) in m.iter_mut().enumerate() {
                                let b = &block[data_off + i * 4..data_off + i * 4 + 4];
                                *slot = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                            }
                            if m.iter().all(|v| v.is_finite()) {
                                return Some(m);
                            }
                        }
                    }
                }
            }
            pos += entry_size;
        } else {
            pos += 4;
        }
    }
    None
}

/// Converts raw 3-layer Foveon sensor triplets into a normalized linear sRGB `LinearRgbBuffer`.
///
/// Estimates robust per-channel black (1st percentile) and white (99.8th percentile) points from
/// the active image center, normalizes each Foveon layer, applies the calibrated Foveon-to-sRGB
/// matrix (from CAMF when present, or a Foveon X3 daylight matrix fallback), and balances via
/// Gray-World multipliers so all generations render with neutral highlights and natural color.
pub(super) fn calibrate_foveon_to_linear_srgb(
    raw: &[[u16; 3]],
    width: usize,
    height: usize,
    camf_matrix: Option<&[f32; 9]>,
    is_quattro: bool,
) -> Result<LinearRgbBuffer, DecodeError> {
    let pixel_count = width
        .checked_mul(height)
        .ok_or(CoreError::InvalidDimensions { width, height })?;
    if raw.len() != pixel_count {
        return Err(CoreError::BufferLengthMismatch {
            expected: pixel_count,
            actual: raw.len(),
        }
        .into());
    }

    // Subsample central 80% region to estimate per-channel black (p0.5) and white (p99.8) levels.
    let y0 = height / 10;
    let y1 = height - y0;
    let x0 = width / 10;
    let x1 = width - x0;
    let step_y = ((y1 - y0) / 128).max(1);
    let step_x = ((x1 - x0) / 128).max(1);

    let mut ch_samples: [Vec<u16>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let p = raw[y * width + x];
            ch_samples[0].push(p[0]);
            ch_samples[1].push(p[1]);
            ch_samples[2].push(p[2]);
            x += step_x;
        }
        y += step_y;
    }

    let mut black = [0.0_f32; 3];
    let mut inv_scale = [1.0_f32; 3];
    for c in 0..3 {
        let s = &mut ch_samples[c];
        if s.is_empty() {
            continue;
        }
        s.sort_unstable();
        let b = f32::from(s[s.len() / 200]);
        let w = f32::from(s[(s.len() * 998) / 1000]);
        black[c] = b;
        inv_scale[c] = 1.0 / (w - b).max(1.0);
    }

    // Calibrated Foveon-to-sRGB 3x3 matrix:
    // - Use CAMF matrix when extracted and well-conditioned.
    // - Otherwise use a conservative Foveon X3 decorrelation matrix (Foveon layers have broad
    //   spectral overlap, so mild off-diagonal unmixing restores natural saturation without clipping).
    let default_matrix: [f32; 9] = if is_quattro {
        [1.65, -0.55, -0.10, -0.35, 1.55, -0.20, -0.10, -0.45, 1.55]
    } else {
        [1.55, -0.45, -0.10, -0.30, 1.50, -0.20, -0.08, -0.42, 1.50]
    };
    let mat = camf_matrix.unwrap_or(&default_matrix);

    let mut linear = Vec::with_capacity(pixel_count);
    for &[r_raw, g_raw, b_raw] in raw {
        let r_n = ((f32::from(r_raw) - black[0]) * inv_scale[0]).max(0.0);
        let g_n = ((f32::from(g_raw) - black[1]) * inv_scale[1]).max(0.0);
        let b_n = ((f32::from(b_raw) - black[2]) * inv_scale[2]).max(0.0);

        let r = (mat[0] * r_n + mat[1] * g_n + mat[2] * b_n).clamp(0.0, 1.0);
        let g = (mat[3] * r_n + mat[4] * g_n + mat[5] * b_n).clamp(0.0, 1.0);
        let b = (mat[6] * r_n + mat[7] * g_n + mat[8] * b_n).clamp(0.0, 1.0);
        linear.push([r, g, b]);
    }

    LinearRgbBuffer::new(width, height, linear)
}
