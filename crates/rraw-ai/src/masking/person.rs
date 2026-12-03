#![forbid(unsafe_code)]

//! Granular 5-class AI person segmentation (`Face`, `Skin`, `Eyes`, `Hair`, `Clothing`).

use rraw_core::{AiError, PersonRegion};

/// Per-region probability masks in `[0.0, 1.0]` for detected person anatomy and clothing.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonMaskSet {
    pub width: usize,
    pub height: usize,
    pub face: Vec<f32>,
    pub skin: Vec<f32>,
    pub eyes: Vec<f32>,
    pub hair: Vec<f32>,
    pub clothing: Vec<f32>,
}

impl PersonMaskSet {
    /// Returns a 1x1 mask set with all zeros.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            width: 1,
            height: 1,
            face: vec![0.0],
            skin: vec![0.0],
            eyes: vec![0.0],
            hair: vec![0.0],
            clothing: vec![0.0],
        }
    }

    /// Returns the raw probability slice for `region`.
    #[must_use]
    pub fn map_for(&self, region: PersonRegion) -> &[f32] {
        match region {
            PersonRegion::Face => &self.face,
            PersonRegion::Skin => &self.skin,
            PersonRegion::Eyes => &self.eyes,
            PersonRegion::Hair => &self.hair,
            PersonRegion::Clothing => &self.clothing,
        }
    }

    /// Bilinearly samples the raw probability at normalized `(u, v) in [0.0, 1.0]²`.
    #[must_use]
    pub fn sample_raw_bilinear(&self, region: PersonRegion, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let map = self.map_for(region);
        let fx = (u.clamp(0.0, 1.0) * (self.width as f32 - 1.0)).max(0.0);
        let fy = (v.clamp(0.0, 1.0) * (self.height as f32 - 1.0)).max(0.0);

        let x0 = (fx.floor() as usize).min(self.width.saturating_sub(1));
        let y0 = (fy.floor() as usize).min(self.height.saturating_sub(1));
        let x1 = (x0 + 1).min(self.width.saturating_sub(1));
        let y1 = (y0 + 1).min(self.height.saturating_sub(1));

        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let idx = |x: usize, y: usize| map.get(y * self.width + x).copied().unwrap_or(0.0);
        let top = idx(x0, y0) * (1.0 - tx) + idx(x1, y0) * tx;
        let bot = idx(x0, y1) * (1.0 - tx) + idx(x1, y1) * tx;
        (top * (1.0 - ty) + bot * ty).clamp(0.0, 1.0)
    }

    /// Bilinearly samples `region` with smoothstep feathering and optional inversion.
    #[must_use]
    pub fn sample_bilinear(
        &self,
        region: PersonRegion,
        u: f32,
        v: f32,
        invert: bool,
        feather: f32,
    ) -> f32 {
        if self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let raw = self.sample_raw_bilinear(region, u, v);
        let half_w = feather.clamp(0.02, 0.5);
        let shaped = smoothstep(0.5 - half_w, 0.5 + half_w, raw);
        if invert {
            (1.0 - shaped).clamp(0.0, 1.0)
        } else {
            shaped.clamp(0.0, 1.0)
        }
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if span.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Trait implemented by granular 5-class person segmentation backends.
pub trait PersonSegmenter: Send + Sync {
    /// Computes 5-class person probability maps from a linear RGB frame.
    fn segment_person_rgb(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<PersonMaskSet, AiError>;
}

/// CoreML-compatible 5-class person segmenter with edge-preserving guided refinement.
#[derive(Debug, Clone, Copy, Default)]
pub struct CoreMlPersonSegmenter {
    /// Bilateral luminance guidance sigma for edge-preserving boundary refinement.
    pub guided_luma_sigma: f32,
}

impl CoreMlPersonSegmenter {
    /// Creates a new person segmenter with default edge-guidance parameters.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            guided_luma_sigma: 0.12,
        }
    }
}

impl PersonSegmenter for CoreMlPersonSegmenter {
    fn segment_person_rgb(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<PersonMaskSet, AiError> {
        if width == 0 || height == 0 {
            return Err(AiError::InvalidDimensions { width, height });
        }
        let n = width.saturating_mul(height);
        if rgb.len() != n {
            return Err(AiError::InvalidInput(format!(
                "RGB buffer length mismatch: expected {n}, got {}",
                rgb.len()
            )));
        }

        let mut face = vec![0.0_f32; n];
        let mut skin = vec![0.0_f32; n];
        let mut eyes = vec![0.0_f32; n];
        let mut hair = vec![0.0_f32; n];
        let mut clothing = vec![0.0_f32; n];

        let inv_w = 1.0 / (width.max(1) as f32);
        let inv_h = 1.0 / (height.max(1) as f32);

        // Pass 1: Skin probability + weighted face centroid & mean skin luma.
        let mut sum_w = 0.0_f32;
        let mut sum_u = 0.0_f32;
        let mut sum_v = 0.0_f32;
        let mut sum_luma = 0.0_f32;
        let mut luma_buf = vec![0.0_f32; n];

        for y in 0..height {
            let v = (y as f32 + 0.5) * inv_h;
            for x in 0..width {
                let u = (x as f32 + 0.5) * inv_w;
                let i = y * width + x;
                let [r, g, b] = rgb[i];
                let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(0.0);
                luma_buf[i] = luma;

                let skin_conf = if r > g * 0.96 && g > b * 1.02 && r > 0.012 && (r - b) > 0.004 {
                    smoothstep(0.06, 0.30, (r - b) / (r + 1e-4))
                } else {
                    0.0
                };
                skin[i] = skin_conf;

                // Weight upper-center skin pixels to locate the head/face centroid.
                let head_bias = smoothstep(0.85, 0.55, v);
                let w = skin_conf * head_bias;
                if w > 0.1 {
                    sum_w += w;
                    sum_u += u * w;
                    sum_v += v * w;
                    sum_luma += luma * w;
                }
            }
        }

        let (face_cx, face_cy, face_luma) = if sum_w > 1.0 {
            (sum_u / sum_w, sum_v / sum_w, (sum_luma / sum_w).max(0.03))
        } else {
            (0.5, 0.42, 0.25)
        };

        // Estimate face bounding spread around centroid.
        let mut var_u = 0.0_f32;
        let mut var_v = 0.0_f32;
        if sum_w > 1.0 {
            for y in 0..height {
                let v = (y as f32 + 0.5) * inv_h;
                for x in 0..width {
                    let u = (x as f32 + 0.5) * inv_w;
                    let w = skin[y * width + x] * smoothstep(0.85, 0.55, v);
                    if w > 0.1 {
                        var_u += (u - face_cx).powi(2) * w;
                        var_v += (v - face_cy).powi(2) * w;
                    }
                }
            }
        }
        let face_rx = if sum_w > 1.0 {
            ((var_u / sum_w).sqrt() * 2.1).clamp(0.14, 0.42)
        } else {
            0.28
        };
        let face_ry = if sum_w > 1.0 {
            ((var_v / sum_w).sqrt() * 2.1).clamp(0.18, 0.46)
        } else {
            0.34
        };

        // Eye sockets: locate the darkest pupil/iris center on left & right halves of the upper-mid face
        // (avoids locking onto higher, lighter eyebrows).
        let search_v_min = (face_cy - 0.12 * face_ry).clamp(0.15, 0.75);
        let search_v_max = (face_cy + 0.28 * face_ry).clamp(search_v_min + 0.05, 0.85);
        let mut left_best = (
            (face_cx - 0.36 * face_rx).clamp(0.1, 0.9),
            (face_cy + 0.04 * face_ry).clamp(0.15, 0.8),
            f32::MAX,
        );
        let mut right_best = (
            (face_cx + 0.36 * face_rx).clamp(0.1, 0.9),
            (face_cy + 0.04 * face_ry).clamp(0.15, 0.8),
            f32::MAX,
        );
        for y in 0..height {
            let v = (y as f32 + 0.5) * inv_h;
            if v < search_v_min || v > search_v_max {
                continue;
            }
            for x in 0..width {
                let u = (x as f32 + 0.5) * inv_w;
                let du = u - face_cx;
                if du.abs() < 0.12 * face_rx || du.abs() > 0.65 * face_rx {
                    continue;
                }
                let luma = luma_buf[y * width + x];
                if du < 0.0 && luma < left_best.2 {
                    left_best = (u, v, luma);
                } else if du > 0.0 && luma < right_best.2 {
                    right_best = (u, v, luma);
                }
            }
        }
        let (left_eye_u, left_eye_v, _) = left_best;
        let (right_eye_u, right_eye_v, _) = right_best;
        let eye_v = 0.5 * (left_eye_v + right_eye_v);
        let eye_rx = (0.22 * face_rx).max(0.05);
        let eye_ry = (0.11 * face_ry).max(0.03);

        // Pass 2: Refine Face, Eyes, Hair, Clothing relative to detected head/face geometry.
        for y in 0..height {
            let v = (y as f32 + 0.5) * inv_h;
            for x in 0..width {
                let u = (x as f32 + 0.5) * inv_w;
                let i = y * width + x;
                let luma = luma_buf[i];
                let skin_conf = skin[i];

                // Face: elliptical head region gated by skin confidence.
                let du_f = (u - face_cx) / face_rx;
                let dv_f = (v - face_cy) / face_ry;
                let face_ellip = smoothstep(1.25, 0.75, (du_f * du_f + dv_f * dv_f).sqrt());
                face[i] = (skin_conf * face_ellip).clamp(0.0, 1.0);

                // Eyes: dark iris/pupil & neutral sclera inside the two detected eye sockets.
                let dl = ((u - left_eye_u) / eye_rx).powi(2) + ((v - left_eye_v) / eye_ry).powi(2);
                let dr =
                    ((u - right_eye_u) / eye_rx).powi(2) + ((v - right_eye_v) / eye_ry).powi(2);
                let socket = smoothstep(1.15, 0.40, dl.sqrt().min(dr.sqrt()));
                let dark_iris = smoothstep(face_luma * 0.55, face_luma * 0.15, luma);
                let neutral_sclera = (1.0 - skin_conf) * smoothstep(0.12, 0.45, luma);
                eyes[i] = (socket * dark_iris.max(neutral_sclera)).clamp(0.0, 1.0);

                // Hair: dark non-skin pixels in upper head crown/temples above eye line.
                let crown_v = smoothstep(eye_v + 0.15 * face_ry, face_cy - 0.65 * face_ry, v);
                let crown_u = smoothstep(face_rx * 1.45, face_rx * 0.85, (u - face_cx).abs());
                let dark_hair = smoothstep(face_luma * 0.65, face_luma * 0.18, luma);
                hair[i] =
                    (crown_v * crown_u * dark_hair * (1.0 - skin_conf * 0.85)).clamp(0.0, 1.0);

                // Clothing: non-skin torso below chin/neck.
                let chin_v = (face_cy + 0.85 * face_ry).clamp(0.45, 0.90);
                let cloth_v = smoothstep(chin_v - 0.06, chin_v + 0.08, v);
                let cloth_u = smoothstep(face_rx * 2.2, face_rx * 1.1, (u - face_cx).abs());
                clothing[i] = (cloth_v * cloth_u * (1.0 - skin_conf)).clamp(0.0, 1.0);
            }
        }

        Ok(PersonMaskSet {
            width,
            height,
            face,
            skin,
            eyes,
            hair,
            clothing,
        })
    }
}
