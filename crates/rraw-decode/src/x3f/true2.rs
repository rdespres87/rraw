#![forbid(unsafe_code)]

use rraw_core::CoreError;

use super::huffman::{read_u16_le, read_u32_le, BitReader, HuffTree};
use crate::DecodeError;

/// Decodes a single TRUE-II Huffman-coded plane using the 2x2 parity predictor.
pub(super) fn decode_true2_plane(
    plane_bytes: &[u8],
    cols: usize,
    rows: usize,
    seed: u16,
    tree: &HuffTree,
) -> Result<Vec<u16>, DecodeError> {
    let total = cols.checked_mul(rows).ok_or(CoreError::InvalidDimensions {
        width: cols,
        height: rows,
    })?;
    let mut out = vec![0u16; total];
    let mut reader = BitReader::new(plane_bytes);
    let seed_i32 = i32::from(seed);
    let mut row_start_acc = [[seed_i32; 2]; 2];

    for row in 0..rows {
        let odd_row = row & 1;
        let mut acc = [0i32; 2];
        let row_base = row * cols;
        for col in 0..cols {
            let odd_col = col & 1;
            let bits = tree.decode(&mut reader)? as u32;
            if bits > 24 {
                return Err(DecodeError::MalformedMetadata(format!(
                    "X3F TRUE-II diff bit length {bits} exceeds 24"
                )));
            }
            let diff = if bits == 0 {
                0
            } else {
                let raw = reader.read_bits(bits)? as i32;
                let half = 1i32 << (bits - 1);
                if raw < half {
                    raw - ((1i32 << bits) - 1)
                } else {
                    raw
                }
            };
            let prev = if col < 2 {
                row_start_acc[odd_row][odd_col]
            } else {
                acc[odd_col]
            };
            let val = prev.wrapping_add(diff);
            acc[odd_col] = val;
            if col < 2 {
                row_start_acc[odd_row][odd_col] = val;
            }
            out[row_base + col] = val.clamp(0, i32::from(u16::MAX)) as u16;
        }
    }
    Ok(out)
}

/// Parses the TRUE-II header starting at `off` inside `sec` and returns
/// `(seeds, tree, plane_sizes, data_start)`.
pub(super) fn parse_true2_header(
    sec: &[u8],
    mut off: usize,
    has_quattro_extra_u32: bool,
) -> Result<([u16; 3], HuffTree, [usize; 3], usize), DecodeError> {
    let seeds = [
        read_u16_le(sec, off)?,
        read_u16_le(sec, off + 2)?,
        read_u16_le(sec, off + 4)?,
    ];
    off += 8; // 3 seeds + 2-byte unknown

    let mut tree = HuffTree::new();
    let mut idx = 0i32;
    loop {
        if off + 2 > sec.len() {
            return Err(DecodeError::MalformedMetadata(
                "X3F TRUE-II Huffman table truncated".into(),
            ));
        }
        let code_size = sec[off];
        let code_byte = sec[off + 1];
        off += 2;
        if code_size == 0 {
            break;
        }
        if code_size <= 8 {
            let code = u32::from(code_byte >> (8 - code_size));
            tree.insert(u32::from(code_size), code, idx)?;
        }
        idx += 1;
        if idx > 64 {
            return Err(DecodeError::MalformedMetadata(
                "X3F TRUE-II Huffman table too large".into(),
            ));
        }
    }

    if has_quattro_extra_u32 {
        off += 4;
    }

    let plane_sizes = [
        read_u32_le(sec, off)? as usize,
        read_u32_le(sec, off + 4)? as usize,
        read_u32_le(sec, off + 8)? as usize,
    ];
    off += 12;

    Ok((seeds, tree, plane_sizes, off))
}

/// Format 30 (`DP1`, `DP1s`, `SD15`, `SD1/DP1/DP2/DP3 Merrill`): 3 equal-resolution TRUE-II planes.
pub(super) fn decode_x3f_true2(
    sec: &[u8],
    width: usize,
    height: usize,
    has_quattro_extra_u32: bool,
) -> Result<Vec<[u16; 3]>, DecodeError> {
    let (seeds, tree, plane_sizes, data_start) =
        parse_true2_header(sec, 28, has_quattro_extra_u32)?;
    let pixel_count = width
        .checked_mul(height)
        .ok_or(CoreError::InvalidDimensions { width, height })?;

    let mut p_off = data_start;
    let mut planes = Vec::with_capacity(3);
    for ch in 0..3 {
        let p_end = p_off.checked_add(plane_sizes[ch]).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F TRUE-II plane offset overflow".into())
        })?;
        let slice = sec.get(p_off..p_end.min(sec.len())).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F TRUE-II plane out of bounds".into())
        })?;
        planes.push(decode_true2_plane(slice, width, height, seeds[ch], &tree)?);
        let aligned = (plane_sizes[ch] + 15) & !15;
        p_off = p_off.saturating_add(aligned);
    }

    let mut out = vec![[0u16; 3]; pixel_count];
    for i in 0..pixel_count {
        out[i] = [planes[0][i], planes[1][i], planes[2][i]];
    }
    Ok(out)
}

/// Formats 35, 37, 39 (`DP0/dp2/sd Quattro`, `sd Quattro H`): 3 TRUE-II planes where
/// planes 0 & 1 may be half-resolution (`W/2 × H/2`) and plane 2 is full-resolution top layer.
pub(super) fn decode_x3f_quattro(
    sec: &[u8],
    width: usize,
    height: usize,
) -> Result<(usize, usize, Vec<[u16; 3]>), DecodeError> {
    let mut dims = [(0usize, 0usize); 3];
    for (i, d) in dims.iter_mut().enumerate() {
        let cols = read_u16_le(sec, 28 + i * 4)? as usize;
        let rows = read_u16_le(sec, 28 + i * 4 + 2)? as usize;
        *d = (cols, rows);
    }

    let (seeds, tree, plane_sizes, data_start) = parse_true2_header(sec, 28 + 12, true)?;

    let mut p_off = data_start;
    let mut planes = Vec::with_capacity(3);
    for ch in 0..3 {
        let (pw, ph) = dims[ch];
        let p_end = p_off.checked_add(plane_sizes[ch]).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F Quattro plane offset overflow".into())
        })?;
        let slice = sec.get(p_off..p_end.min(sec.len())).ok_or_else(|| {
            DecodeError::MalformedMetadata("X3F Quattro plane out of bounds".into())
        })?;
        planes.push(decode_true2_plane(slice, pw, ph, seeds[ch], &tree)?);
        let aligned = (plane_sizes[ch] + 15) & !15;
        p_off = p_off.saturating_add(aligned);
    }

    let out_w = width.min(dims[2].0);
    let out_h = height.min(dims[2].1);
    let pixel_count = out_w
        .checked_mul(out_h)
        .ok_or(CoreError::InvalidDimensions {
            width: out_w,
            height: out_h,
        })?;

    let (w0, h0) = dims[0];
    let (w1, h1) = dims[1];
    let (w2, _h2) = dims[2];

    // Bilinearly upsample half-resolution bottom (R) and middle (G) planes to match full-res top (B) plane.
    let sample_bilinear = |plane: &[u16], pw: usize, ph: usize, y: usize, x: usize| -> u16 {
        if pw == 0 || ph == 0 {
            return 0;
        }
        if pw >= out_w && ph >= out_h {
            return plane[y * pw + x];
        }
        let fx = (x as f32) * (pw as f32) / (out_w as f32);
        let fy = (y as f32) * (ph as f32) / (out_h as f32);
        let x0 = (fx.floor() as usize).min(pw - 1);
        let y0 = (fy.floor() as usize).min(ph - 1);
        let x1 = (x0 + 1).min(pw - 1);
        let y1 = (y0 + 1).min(ph - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let v00 = f32::from(plane[y0 * pw + x0]);
        let v10 = f32::from(plane[y0 * pw + x1]);
        let v01 = f32::from(plane[y1 * pw + x0]);
        let v11 = f32::from(plane[y1 * pw + x1]);
        let top = v00 * (1.0 - tx) + v10 * tx;
        let bot = v01 * (1.0 - tx) + v11 * tx;
        (top * (1.0 - ty) + bot * ty).clamp(0.0, 65535.0) as u16
    };

    let mut out = vec![[0u16; 3]; pixel_count];
    for y in 0..out_h {
        let row_out = y * out_w;
        let row_p2 = y * w2;
        for x in 0..out_w {
            let r = sample_bilinear(&planes[0], w0, h0, y, x);
            let g = sample_bilinear(&planes[1], w1, h1, y, x);
            let b = planes[2][row_p2 + x];
            out[row_out + x] = [r, g, b];
        }
    }

    Ok((out_w, out_h, out))
}
