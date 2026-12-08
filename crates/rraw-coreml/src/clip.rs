#![deny(unsafe_code)]

//! Local MobileCLIP semantic embeddings, 64-bit perceptual hashing (`pHash`),
//! and Laplacian sharpness scoring with ANE concurrency bounding and deterministic CPU fallback.

use std::sync::Arc;

use crate::clip_tokenizer::{WordPieceTokenizer, CLIP_MAX_SEQ_LEN};
use crate::descriptor::CoreMlError;
use crate::engine::{global_ane_limiter, CoreMlEngine};
use crate::macos_ffi;
use crate::registry::{default_user_models_dir, CoreMlModelKind};

/// Output dimensionality for MobileCLIP embeddings.
pub const MOBILE_CLIP_EMBED_DIM: usize = 512;

/// Expected square spatial resolution for MobileCLIP image input.
pub const MOBILE_CLIP_INPUT_SIZE: usize = 256;

/// Default normalized sharpness threshold below which an image is considered blurry.
pub const DEFAULT_BLUR_THRESHOLD: f32 = 0.015;

/// Default maximum Hamming distance for near-duplicate pHash matching.
pub const DEFAULT_DUPLICATE_HAMMING_MAX: u32 = 6;

/// Local MobileCLIP embedder with ANE acceleration and deterministic CPU fallback.
#[derive(Debug, Clone)]
pub struct AneMobileClipEmbedder {
    engine: CoreMlEngine,
    tokenizer: Option<Arc<WordPieceTokenizer>>,
}

impl AneMobileClipEmbedder {
    /// Creates a new embedder with default engine settings.
    #[must_use]
    pub fn new() -> Self {
        Self::with_engine(CoreMlEngine::new())
    }

    /// Creates an embedder wrapping an explicit CoreML engine.
    #[must_use]
    pub fn with_engine(engine: CoreMlEngine) -> Self {
        let vocab_path = engine
            .model_path(CoreMlModelKind::MobileClipText)
            .and_then(|p| p.parent().map(|dir| dir.join("mobile_clip_vocab.txt")))
            .or_else(|| default_user_models_dir().map(|dir| dir.join("mobile_clip_vocab.txt")));
        let tokenizer = vocab_path
            .as_deref()
            .filter(|p| p.is_file())
            .and_then(|p| WordPieceTokenizer::from_vocab_file(p).ok())
            .map(Arc::new);
        Self { engine, tokenizer }
    }

    /// Returns `true` when both image and multilingual text `.mlmodelc` bundles + vocab are loaded.
    #[must_use]
    pub fn is_ane_clip_active(&self) -> bool {
        self.engine
            .model_path(CoreMlModelKind::MobileClip)
            .is_some()
            && self
                .engine
                .model_path(CoreMlModelKind::MobileClipText)
                .is_some()
            && self.tokenizer.is_some()
    }

    /// Embeds an RGB image into an L2-normalized `MOBILE_CLIP_EMBED_DIM` vector.
    pub fn embed_rgb_u8(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
    ) -> Result<Vec<f32>, CoreMlError> {
        validate_rgb_buffer(rgb, width, height)?;

        if let Some(path) = self.engine.model_path(CoreMlModelKind::MobileClip) {
            if let Some(_permit) = global_ane_limiter().try_acquire() {
                let nchw = resize_to_nchw_f32(rgb, width, height, MOBILE_CLIP_INPUT_SIZE);
                let req = macos_ffi::TensorPredictRequest {
                    path,
                    units: self.engine.compute_units(),
                    input_name: "image",
                    output_name: "embedding",
                    input_shape: &[1, 3, MOBILE_CLIP_INPUT_SIZE, MOBILE_CLIP_INPUT_SIZE],
                    output_shape: &[1, MOBILE_CLIP_EMBED_DIM],
                    input_data: &nchw,
                };
                if let Ok(out) = macos_ffi::predict_f32_tensor_shaped(&req) {
                    if out.len() == MOBILE_CLIP_EMBED_DIM && out.iter().all(|v| v.is_finite()) {
                        return Ok(l2_normalize(&out));
                    }
                }
            }
        }

        Ok(fallback_rgb_embedding(rgb, width, height))
    }

    /// Embeds a text query into an L2-normalized `MOBILE_CLIP_EMBED_DIM` vector.
    #[must_use]
    pub fn embed_text(&self, query: &str) -> Vec<f32> {
        if let (Some(path), Some(tokenizer)) = (
            self.engine.model_path(CoreMlModelKind::MobileClipText),
            self.tokenizer.as_ref(),
        ) {
            if let Some(_permit) = global_ane_limiter().try_acquire() {
                let encoded = tokenizer.encode_padded(query, CLIP_MAX_SEQ_LEN);
                let req = macos_ffi::TensorPredictRequest {
                    path,
                    units: self.engine.compute_units(),
                    input_name: "tokens_and_mask",
                    output_name: "embedding",
                    input_shape: &[1, CLIP_MAX_SEQ_LEN * 2],
                    output_shape: &[1, MOBILE_CLIP_EMBED_DIM],
                    input_data: &encoded,
                };
                if let Ok(out) = macos_ffi::predict_f32_tensor_shaped(&req) {
                    if out.len() == MOBILE_CLIP_EMBED_DIM && out.iter().all(|v| v.is_finite()) {
                        return l2_normalize(&out);
                    }
                }
            }
        }

        let mut v = vec![0.0_f32; MOBILE_CLIP_EMBED_DIM];
        let q = query.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| q.contains(w));

        if has(&[
            "warm", "sunset", "coucher", "soleil", "orange", "red", "rouge", "golden", "doré",
        ]) {
            v[0] += 1.0;
        }
        if has(&[
            "sky", "ciel", "blue", "bleu", "water", "eau", "ocean", "sea", "mer", "lake", "lac",
        ]) {
            v[1] += 1.0;
        }
        if has(&[
            "forest", "forêt", "green", "vert", "nature", "tree", "arbre", "leaf", "garden",
        ]) {
            v[2] += 1.0;
        }
        if has(&["dark", "night", "nuit", "sombre", "black", "shadow", "dusk"]) {
            v[3] += 1.0;
        }
        if has(&[
            "bright", "day", "jour", "sun", "light", "lumière", "morning",
        ]) {
            v[4] += 1.0;
        }
        if has(&[
            "mono",
            "monochrome",
            "bw",
            "noir et blanc",
            "black and white",
            "grayscale",
        ]) {
            v[5] += 1.0;
        }
        if has(&["contrast", "sharp", "net", "crisp", "portrait"]) {
            v[6] += 1.0;
        }

        let bytes = q.as_bytes();
        if bytes.len() >= 3 {
            for tri in bytes.windows(3) {
                let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
                for &b in tri {
                    hash ^= u64::from(b);
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
                let dim = 64 + (hash % (MOBILE_CLIP_EMBED_DIM as u64 - 64)) as usize;
                v[dim] += 0.15;
            }
        } else {
            for &b in bytes {
                let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
                let dim = 64 + (hash % (MOBILE_CLIP_EMBED_DIM as u64 - 64)) as usize;
                v[dim] += 0.15;
            }
        }

        l2_normalize(&v)
    }
}

impl Default for AneMobileClipEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

/// Computes cosine similarity between two equal-length vectors.
#[must_use]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na <= 1e-8 || nb <= 1e-8 {
        return 0.0;
    }
    (dot / (na * nb)).clamp(-1.0, 1.0)
}

/// Encodes a float embedding into little-endian bytes for SQLite BLOB storage.
#[must_use]
pub fn encode_embedding_le(embedding: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(embedding.len() * 4);
    for &v in embedding {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Decodes little-endian bytes into a `MOBILE_CLIP_EMBED_DIM` float embedding.
#[must_use]
pub fn decode_embedding_le(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() != MOBILE_CLIP_EMBED_DIM * 4 {
        return None;
    }
    let mut out = Vec::with_capacity(MOBILE_CLIP_EMBED_DIM);
    for &arr in bytes.as_chunks::<4>().0 {
        let val = f32::from_le_bytes(arr);
        if !val.is_finite() {
            return None;
        }
        out.push(val);
    }
    Some(out)
}

/// Computes a 64-bit perceptual hash (`pHash`) from an RGB image using 32x32 luma 2D DCT.
pub fn compute_phash_64(rgb: &[u8], width: usize, height: usize) -> Result<u64, CoreMlError> {
    validate_rgb_buffer(rgb, width, height)?;

    let mut luma = [0.0_f32; 32 * 32];
    for y in 0..32 {
        let sy = (y * height / 32).min(height - 1);
        for x in 0..32 {
            let sx = (x * width / 32).min(width - 1);
            let idx = (sy * width + sx) * 3;
            luma[y * 32 + x] = 0.2126 * f32::from(rgb[idx])
                + 0.7152 * f32::from(rgb[idx + 1])
                + 0.0722 * f32::from(rgb[idx + 2]);
        }
    }

    let mut dct = [0.0_f32; 64];
    for u in 0..8 {
        for v in 0..8 {
            let mut sum = 0.0_f32;
            for y in 0..32 {
                let cy = ((u as f32) * (2.0 * y as f32 + 1.0) * std::f32::consts::PI / 64.0).cos();
                for x in 0..32 {
                    let cx =
                        ((v as f32) * (2.0 * x as f32 + 1.0) * std::f32::consts::PI / 64.0).cos();
                    sum += luma[y * 32 + x] * cx * cy;
                }
            }
            dct[u * 8 + v] = sum;
        }
    }

    let mut ac_values = dct;
    ac_values[0] = 0.0;
    let mut sorted = ac_values;
    sorted.sort_by(f32::total_cmp);
    let median = (sorted[31] + sorted[32]) * 0.5;

    let mut hash = 0_u64;
    for (i, &coeff) in ac_values.iter().enumerate() {
        if i > 0 && coeff > median {
            hash |= 1_u64 << i;
        }
    }
    Ok(hash)
}

/// Computes the Hamming distance between two 64-bit perceptual hashes.
#[must_use]
pub const fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Computes a normalized `[0.0, 1.0)` Laplacian variance sharpness score on Rec.709 luma.
pub fn compute_sharpness_score(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> Result<f32, CoreMlError> {
    validate_rgb_buffer(rgb, width, height)?;
    if width < 3 || height < 3 {
        return Ok(0.0);
    }

    let mut luma = vec![0.0_f32; width * height];
    for (dst, px) in luma.iter_mut().zip(rgb.as_chunks::<3>().0) {
        *dst = (0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]))
            / 255.0;
    }

    let interior_count = ((width - 2) * (height - 2)) as f32;
    let mut sum = 0.0_f32;
    let mut sum_sq = 0.0_f32;
    for y in 1..(height - 1) {
        for x in 1..(width - 1) {
            let idx = y * width + x;
            let lap = 4.0 * luma[idx]
                - luma[idx - 1]
                - luma[idx + 1]
                - luma[idx - width]
                - luma[idx + width];
            sum += lap;
            sum_sq += lap * lap;
        }
    }

    let mean = sum / interior_count;
    let variance = (sum_sq / interior_count - mean * mean).max(0.0);
    Ok(variance / (variance + 0.01))
}

fn validate_rgb_buffer(rgb: &[u8], width: usize, height: usize) -> Result<(), CoreMlError> {
    let expected = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| CoreMlError::InvalidInput("RGB buffer dimensions overflow".to_string()))?;
    if width == 0 || height == 0 || rgb.len() != expected {
        return Err(CoreMlError::InvalidInput(format!(
            "RGB buffer mismatch: expected {width}x{height}x3={expected}, got {}",
            rgb.len()
        )));
    }
    Ok(())
}

fn l2_normalize(v: &[f32]) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm <= 1e-8 || !norm.is_finite() {
        return v.to_vec();
    }
    v.iter().map(|x| x / norm).collect()
}

fn resize_to_nchw_f32(rgb: &[u8], w: usize, h: usize, dst: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; 3 * dst * dst];
    for c in 0..3 {
        for y in 0..dst {
            let sy = (y * h / dst).min(h - 1);
            for x in 0..dst {
                let sx = (x * w / dst).min(w - 1);
                out[c * dst * dst + y * dst + x] = f32::from(rgb[(sy * w + sx) * 3 + c]) / 255.0;
            }
        }
    }
    out
}

fn fallback_rgb_embedding(rgb: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut e = vec![0.0_f32; MOBILE_CLIP_EMBED_DIM];
    let n = (w * h) as f32;
    let mut r = 0.0_f32;
    let mut g = 0.0_f32;
    let mut b = 0.0_f32;
    let mut lum = 0.0_f32;
    for px in rgb.as_chunks::<3>().0 {
        let rv = f32::from(px[0]);
        let gv = f32::from(px[1]);
        let bv = f32::from(px[2]);
        r += rv;
        g += gv;
        b += bv;
        lum += 0.2126 * rv + 0.7152 * gv + 0.0722 * bv;
    }
    r /= n;
    g /= n;
    b /= n;
    lum /= n;

    let total = r + g + b + 1e-6;
    e[0] = (r - b).max(0.0) / 255.0;
    e[1] = (b - r).max(0.0) / 255.0;
    e[2] = (g - r.min(b)).max(0.0) / 255.0;
    e[3] = 1.0 - (lum / 255.0);
    e[4] = lum / 255.0;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let sat = (max_c - min_c) / (max_c + 1e-6);
    e[5] = 1.0 - sat;
    e[6] = compute_sharpness_score(rgb, w, h).unwrap_or(0.0);
    e[7] = r / total;
    e[8] = g / total;
    e[9] = b / total;

    let mut q_rgb = [[0.0_f32; 4]; 4];
    for y in 0..h {
        let qy = (y * 2 / h).min(1);
        for x in 0..w {
            let qx = (x * 2 / w).min(1);
            let q = qy * 2 + qx;
            let idx = (y * w + x) * 3;
            q_rgb[q][0] += f32::from(rgb[idx]) / 255.0;
            q_rgb[q][1] += f32::from(rgb[idx + 1]) / 255.0;
            q_rgb[q][2] += f32::from(rgb[idx + 2]) / 255.0;
            q_rgb[q][3] += 1.0;
        }
    }
    for (q, acc) in q_rgb.iter().enumerate() {
        if acc[3] > 0.0 {
            e[10 + q * 3] = acc[0] / acc[3];
            e[11 + q * 3] = acc[1] / acc[3];
            e[12 + q * 3] = acc[2] / acc[3];
        }
    }

    l2_normalize(&e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_similarity_identity_and_orthogonal() {
        let a = vec![1.0_f32, 0.0, 0.0];
        let b = vec![0.0_f32, 1.0, 0.0];
        assert!((cosine_similarity(&a, &a) - 1.0).abs() < 1e-6);
        assert!(cosine_similarity(&a, &b).abs() < 1e-6);
        assert_eq!(cosine_similarity(&a, &[1.0]), 0.0);
    }

    #[test]
    fn embedding_le_roundtrip_and_invalid_len() -> Result<(), Box<dyn std::error::Error>> {
        let mut src = vec![0.0_f32; MOBILE_CLIP_EMBED_DIM];
        src[0] = 0.5;
        src[42] = -0.25;
        let bytes = encode_embedding_le(&src);
        let decoded = decode_embedding_le(&bytes).ok_or("decode failed")?;
        assert_eq!(decoded, src);
        assert!(decode_embedding_le(&[0_u8; 16]).is_none());
        Ok(())
    }

    #[test]
    fn phash_identical_and_distinct_images() -> Result<(), Box<dyn std::error::Error>> {
        let mut img_a = vec![0_u8; 32 * 32 * 3];
        let mut img_b = vec![0_u8; 32 * 32 * 3];
        for y in 0..32 {
            for x in 0..32 {
                let idx = (y * 32 + x) * 3;
                let va = if x < 16 { 240 } else { 20 };
                img_a[idx] = va;
                img_a[idx + 1] = va;
                img_a[idx + 2] = va;

                let vb = if y < 16 { 240 } else { 20 };
                img_b[idx] = vb;
                img_b[idx + 1] = vb;
                img_b[idx + 2] = vb;
            }
        }
        let ha = compute_phash_64(&img_a, 32, 32)?;
        let ha2 = compute_phash_64(&img_a, 32, 32)?;
        let hb = compute_phash_64(&img_b, 32, 32)?;
        assert_eq!(hamming_distance(ha, ha2), 0);
        assert!(hamming_distance(ha, hb) > DEFAULT_DUPLICATE_HAMMING_MAX);
        Ok(())
    }

    #[test]
    fn sharpness_distinguishes_flat_from_edge_image() -> Result<(), Box<dyn std::error::Error>> {
        let flat = vec![128_u8; 32 * 32 * 3];
        let mut sharp = vec![0_u8; 32 * 32 * 3];
        for y in 0..32 {
            for x in 0..32 {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                let idx = (y * 32 + x) * 3;
                sharp[idx] = v;
                sharp[idx + 1] = v;
                sharp[idx + 2] = v;
            }
        }
        let s_flat = compute_sharpness_score(&flat, 32, 32)?;
        let s_sharp = compute_sharpness_score(&sharp, 32, 32)?;
        assert!(s_flat < DEFAULT_BLUR_THRESHOLD);
        assert!(s_sharp > 0.5);
        Ok(())
    }

    #[test]
    fn semantic_text_ranks_sunset_above_blue_sky() -> Result<(), Box<dyn std::error::Error>> {
        let empty_reg = crate::registry::CoreMlModelRegistry::discover_from_dirs(&[]);
        let embedder = AneMobileClipEmbedder::with_engine(CoreMlEngine::with_registry(empty_reg));
        assert!(!embedder.is_ane_clip_active());
        let sunset_img = [245_u8, 120, 30].repeat(16 * 16);
        let sky_img = [30_u8, 110, 240].repeat(16 * 16);
        let emb_sunset = embedder.embed_rgb_u8(&sunset_img, 16, 16)?;
        let emb_sky = embedder.embed_rgb_u8(&sky_img, 16, 16)?;
        let q = embedder.embed_text("sunset coucher de soleil");
        assert!(cosine_similarity(&q, &emb_sunset) > cosine_similarity(&q, &emb_sky));
        Ok(())
    }

    #[test]
    fn ane_or_fallback_produces_normalized_512d_vectors() -> Result<(), Box<dyn std::error::Error>>
    {
        let embedder = AneMobileClipEmbedder::new();
        let img = [180_u8, 120, 60].repeat(32 * 32);
        let img_emb = embedder.embed_rgb_u8(&img, 32, 32)?;
        let txt_emb = embedder.embed_text("coucher de soleil sur la mer");
        assert_eq!(img_emb.len(), MOBILE_CLIP_EMBED_DIM);
        assert_eq!(txt_emb.len(), MOBILE_CLIP_EMBED_DIM);
        let img_norm: f32 = img_emb.iter().map(|x| x * x).sum::<f32>().sqrt();
        let txt_norm: f32 = txt_emb.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((img_norm - 1.0).abs() < 1e-3);
        assert!((txt_norm - 1.0).abs() < 1e-3);
        Ok(())
    }
}
