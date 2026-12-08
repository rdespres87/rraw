#![deny(unsafe_code)]

//! Pure-Rust WordPiece tokenizer for multilingual DistilBERT CLIP text encoding (`#![deny(unsafe_code)]`).

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::descriptor::CoreMlError;

/// Fixed sequence length expected by `mobile_clip_text.mlmodelc`.
pub const CLIP_MAX_SEQ_LEN: usize = 64;

const MAX_VOCAB_BYTES: u64 = 8 * 1024 * 1024;
const MAX_WORD_CHARS: usize = 100;

/// Pure-Rust WordPiece tokenizer compatible with `bert-base-multilingual-cased`.
#[derive(Debug, Clone)]
pub struct WordPieceTokenizer {
    vocab: HashMap<String, u32>,
    cls_id: u32,
    sep_id: u32,
    unk_id: u32,
}

impl WordPieceTokenizer {
    /// Loads a WordPiece `vocab.txt` file with bounded memory allocation.
    pub fn from_vocab_file(path: &Path) -> Result<Self, CoreMlError> {
        let file = File::open(path).map_err(|e| {
            CoreMlError::InvalidInput(format!("failed to open vocab {}: {e}", path.display()))
        })?;
        let mut buf = Vec::new();
        file.take(MAX_VOCAB_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| {
                CoreMlError::InvalidInput(format!("failed to read vocab {}: {e}", path.display()))
            })?;
        if buf.len() as u64 > MAX_VOCAB_BYTES {
            return Err(CoreMlError::InvalidInput(format!(
                "vocab file exceeds {} MiB limit",
                MAX_VOCAB_BYTES / (1024 * 1024)
            )));
        }
        let content = String::from_utf8(buf).map_err(|_| {
            CoreMlError::InvalidInput(format!("vocab file {} is not valid UTF-8", path.display()))
        })?;
        Ok(Self::from_vocab_str(&content))
    }

    /// Builds a tokenizer from in-memory `vocab.txt` contents (one token per line).
    #[must_use]
    pub fn from_vocab_str(content: &str) -> Self {
        let mut vocab = HashMap::new();
        for (idx, line) in content.lines().enumerate() {
            let token = line.trim_end_matches('\r');
            if !token.is_empty() {
                vocab.entry(token.to_owned()).or_insert(idx as u32);
            }
        }
        let cls_id = vocab.get("[CLS]").copied().unwrap_or(101);
        let sep_id = vocab.get("[SEP]").copied().unwrap_or(102);
        let unk_id = vocab.get("[UNK]").copied().unwrap_or(100);
        Self {
            vocab,
            cls_id,
            sep_id,
            unk_id,
        }
    }

    /// Encodes `text` into `[input_ids(max_len), attention_mask(max_len)]` as `f32` for CoreML.
    #[must_use]
    pub fn encode_padded(&self, text: &str, max_len: usize) -> Vec<f32> {
        let mut out = vec![0.0_f32; max_len * 2];
        if max_len < 2 {
            return out;
        }

        let mut ids = Vec::with_capacity(max_len);
        ids.push(self.cls_id);
        for word in split_basic_tokens(text) {
            if ids.len() + 1 >= max_len {
                break;
            }
            for sub_id in self.wordpiece_encode(&word) {
                if ids.len() + 1 >= max_len {
                    break;
                }
                ids.push(sub_id);
            }
        }
        ids.push(self.sep_id);

        for (i, &id) in ids.iter().enumerate() {
            out[i] = id as f32;
            out[max_len + i] = 1.0;
        }
        out
    }

    fn wordpiece_encode(&self, word: &str) -> Vec<u32> {
        let char_count = word.chars().count();
        if char_count == 0 || char_count > MAX_WORD_CHARS {
            return vec![self.unk_id];
        }
        let bytes = word.as_bytes();
        let mut start = 0_usize;
        let mut sub_ids = Vec::new();
        let mut buf = String::new();

        while start < bytes.len() {
            let mut end = bytes.len();
            let mut matched = None;
            while start < end {
                let slice = &word[start..end];
                buf.clear();
                if start > 0 {
                    buf.push_str("##");
                }
                buf.push_str(slice);
                if let Some(&id) = self.vocab.get(&buf) {
                    matched = Some(id);
                    break;
                }
                // Step back by one UTF-8 scalar value.
                end -= 1;
                while end > start && !word.is_char_boundary(end) {
                    end -= 1;
                }
            }
            match matched {
                Some(id) => {
                    sub_ids.push(id);
                    start = end;
                }
                None => return vec![self.unk_id],
            }
        }
        sub_ids
    }
}

fn split_basic_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else if is_basic_punctuation(ch) {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            tokens.push(ch.to_string());
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn is_basic_punctuation(ch: char) -> bool {
    let cp = ch as u32;
    (33..=47).contains(&cp)
        || (58..=64).contains(&cp)
        || (91..=96).contains(&cp)
        || (123..=126).contains(&cp)
        || ch == '’'
        || ch == '«'
        || ch == '»'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_vocab() -> WordPieceTokenizer {
        let vocab = "[PAD]\n[UNK]\n[CLS]\n[SEP]\ncoucher\nde\nsoleil\nsur\nla\nmer\n##s\n'\n";
        WordPieceTokenizer::from_vocab_str(vocab)
    }

    #[test]
    fn encodes_french_phrase_with_cls_sep_and_mask() {
        let tok = sample_vocab();
        let encoded = tok.encode_padded("coucher de soleil sur la mers", 12);
        assert_eq!(encoded.len(), 24);
        // [CLS]=2, coucher=4, de=5, soleil=6, sur=7, la=8, mer=9, ##s=10, [SEP]=3
        assert_eq!(encoded[0], 2.0);
        assert_eq!(encoded[1], 4.0);
        assert_eq!(encoded[7], 10.0);
        assert_eq!(encoded[8], 3.0);
        assert_eq!(encoded[9], 0.0);
        assert_eq!(encoded[12], 1.0);
        assert_eq!(encoded[20], 1.0);
        assert_eq!(encoded[21], 0.0);
    }

    #[test]
    fn maps_unknown_and_truncates_cleanly() {
        let tok = sample_vocab();
        let encoded = tok.encode_padded("inconnue coucher de soleil", 4);
        // max_len=4 -> [CLS]=2, [UNK]=1, coucher=4, [SEP]=3
        assert_eq!(encoded[0], 2.0);
        assert_eq!(encoded[1], 1.0);
        assert_eq!(encoded[2], 4.0);
        assert_eq!(encoded[3], 3.0);
    }
}
