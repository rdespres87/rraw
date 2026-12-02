#![forbid(unsafe_code)]

use crate::DecodeError;

/// Binary Huffman trie node used by both TRUE-I (format 6) and TRUE-II (formats 30/35/37/39).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct HuffNode {
    child: [u16; 2],
    is_leaf: bool,
    value: i32,
}

pub(super) struct HuffTree {
    nodes: Vec<HuffNode>,
}

impl HuffTree {
    pub(super) fn new() -> Self {
        Self {
            nodes: vec![HuffNode::default()],
        }
    }

    pub(super) fn insert(
        &mut self,
        bit_len: u32,
        code: u32,
        value: i32,
    ) -> Result<(), DecodeError> {
        if bit_len == 0 || bit_len > 27 {
            return Ok(());
        }
        let mut cur = 0usize;
        for shift in (0..bit_len).rev() {
            let bit = ((code >> shift) & 1) as usize;
            let next = self.nodes[cur].child[bit];
            if next == 0 {
                let new_idx = u16::try_from(self.nodes.len()).map_err(|_| {
                    DecodeError::MalformedMetadata("X3F Huffman tree node overflow".into())
                })?;
                self.nodes.push(HuffNode::default());
                self.nodes[cur].child[bit] = new_idx;
                cur = usize::from(new_idx);
            } else {
                cur = usize::from(next);
            }
        }
        self.nodes[cur].is_leaf = true;
        self.nodes[cur].value = value;
        Ok(())
    }

    #[inline]
    pub(super) fn decode(&self, reader: &mut BitReader<'_>) -> Result<i32, DecodeError> {
        let mut cur = 0usize;
        for _ in 0..32 {
            if self.nodes[cur].is_leaf {
                return Ok(self.nodes[cur].value);
            }
            let bit = reader.read_bit()?;
            let next = self.nodes[cur].child[bit];
            if next == 0 {
                return Err(DecodeError::MalformedMetadata(
                    "invalid X3F Huffman codeword".into(),
                ));
            }
            cur = usize::from(next);
        }
        if self.nodes[cur].is_leaf {
            Ok(self.nodes[cur].value)
        } else {
            Err(DecodeError::MalformedMetadata(
                "X3F Huffman codeword exceeded maximum depth".into(),
            ))
        }
    }
}

/// MSB-first bitstream reader for X3F Huffman streams.
pub(super) struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u8,
}

impl<'a> BitReader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bits <= 56 && self.pos < self.data.len() {
            self.buf = (self.buf << 8) | u64::from(self.data[self.pos]);
            self.pos += 1;
            self.bits += 8;
        }
    }

    #[inline]
    pub(super) fn read_bit(&mut self) -> Result<usize, DecodeError> {
        if self.bits == 0 {
            self.refill();
            if self.bits == 0 {
                return Err(DecodeError::MalformedMetadata(
                    "unexpected EOF in X3F Huffman stream".into(),
                ));
            }
        }
        self.bits -= 1;
        Ok(((self.buf >> self.bits) & 1) as usize)
    }

    #[inline]
    pub(super) fn read_bits(&mut self, n: u32) -> Result<u32, DecodeError> {
        if n == 0 {
            return Ok(0);
        }
        if n > 32 {
            return Err(DecodeError::MalformedMetadata(format!(
                "X3F bit read width {n} exceeds 32 bits"
            )));
        }
        if u32::from(self.bits) < n {
            self.refill();
            if u32::from(self.bits) < n {
                return Err(DecodeError::MalformedMetadata(
                    "unexpected EOF reading X3F diff bits".into(),
                ));
            }
        }
        self.bits -= n as u8;
        let mask = if n == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << n) - 1
        };
        Ok(((self.buf >> self.bits) & mask) as u32)
    }
}

#[inline]
pub(super) fn read_u16_le(data: &[u8], off: usize) -> Result<u16, DecodeError> {
    let end = off.checked_add(2).ok_or_else(|| {
        DecodeError::MalformedMetadata(format!("X3F u16 offset overflow at {off}"))
    })?;
    let slice = data.get(off..end).ok_or_else(|| {
        DecodeError::MalformedMetadata(format!("X3F u16 read out of bounds at {off}"))
    })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
pub(super) fn read_u32_le(data: &[u8], off: usize) -> Result<u32, DecodeError> {
    let end = off.checked_add(4).ok_or_else(|| {
        DecodeError::MalformedMetadata(format!("X3F u32 offset overflow at {off}"))
    })?;
    let slice = data.get(off..end).ok_or_else(|| {
        DecodeError::MalformedMetadata(format!("X3F u32 read out of bounds at {off}"))
    })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}
