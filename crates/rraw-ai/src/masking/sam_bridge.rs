#![forbid(unsafe_code)]

//! SAM interactive click/lasso segmentation bridge with `Stage0Epoch` cancellation.

use std::sync::mpsc;

use rraw_core::{AiError, SamPointPrompt, Stage0Token};

use crate::is_token_current;
use crate::masking::lasso::sample_lasso_polygon;

/// Result of an interactive SAM segmentation pass.
#[derive(Debug, Clone, PartialEq)]
pub struct SamMaskResult {
    pub width: usize,
    pub height: usize,
    pub probabilities: Vec<f32>,
    pub token: Stage0Token,
}

/// Asynchronous request payload for channel-based SAM segmentation.
#[derive(Debug, Clone)]
pub struct SamAsyncRequest {
    pub rgb: Vec<[f32; 3]>,
    pub width: usize,
    pub height: usize,
    pub prompts: Vec<SamPointPrompt>,
    pub lasso_points: Vec<[f32; 2]>,
    pub token: Stage0Token,
}

/// Trait implemented by interactive SAM object segmentation backends.
pub trait SamSegmenter: Send + Sync {
    /// Computes `[0.0, 1.0]` object probabilities from point prompts and/or a lasso polygon.
    fn segment_prompts(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        prompts: &[SamPointPrompt],
        lasso_points: &[[f32; 2]],
        token: Stage0Token,
    ) -> Result<SamMaskResult, AiError>;
}

/// CoreML-compatible SAM segmenter using joint color-spatial affinity and lasso priors.
#[derive(Debug, Clone, Copy, Default)]
pub struct CoreMlSamSegmenter {
    pub color_sigma: f32,
    pub spatial_sigma: f32,
}

impl CoreMlSamSegmenter {
    /// Creates a new SAM segmenter with default studio affinity sigmas.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            color_sigma: 0.18,
            spatial_sigma: 0.35,
        }
    }
}

impl SamSegmenter for CoreMlSamSegmenter {
    fn segment_prompts(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        prompts: &[SamPointPrompt],
        lasso_points: &[[f32; 2]],
        token: Stage0Token,
    ) -> Result<SamMaskResult, AiError> {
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

        let prompt_colors: Vec<[f32; 3]> = prompts
            .iter()
            .map(|p| {
                let px = ((p.x.clamp(0.0, 1.0) * (width.saturating_sub(1) as f32)).round()
                    as usize)
                    .min(width - 1);
                let py = ((p.y.clamp(0.0, 1.0) * (height.saturating_sub(1) as f32)).round()
                    as usize)
                    .min(height - 1);
                rgb[py * width + px]
            })
            .collect();

        let color_var = (self.color_sigma.max(1e-3)).powi(2);
        let spatial_var = (self.spatial_sigma.max(1e-3)).powi(2);
        let inv_w = 1.0 / (width as f32);
        let inv_h = 1.0 / (height as f32);
        let mut probs = vec![0.0_f32; n];

        for (idx, px) in rgb.iter().enumerate() {
            let u = ((idx % width) as f32 + 0.5) * inv_w;
            let v = ((idx / width) as f32 + 0.5) * inv_h;
            let mut score = if prompts.is_empty() && lasso_points.len() >= 3 {
                sample_lasso_polygon(lasso_points, u, v, 0.25, false)
            } else {
                0.0
            };

            for (p, p_rgb) in prompts.iter().zip(&prompt_colors) {
                let du = u - p.x.clamp(0.0, 1.0);
                let dv = v - p.y.clamp(0.0, 1.0);
                let spatial_aff = (-(du * du + dv * dv) / spatial_var).exp();
                let dc = (px[0] - p_rgb[0]).powi(2)
                    + (px[1] - p_rgb[1]).powi(2)
                    + (px[2] - p_rgb[2]).powi(2);
                let color_aff = (-dc / color_var).exp();
                let affinity = spatial_aff * color_aff;
                score += if p.positive { affinity } else { -affinity };
            }

            if !prompts.is_empty() && lasso_points.len() >= 3 {
                let lasso = sample_lasso_polygon(lasso_points, u, v, 0.25, false);
                score *= 0.25 + 0.75 * lasso;
            }

            probs[idx] = score.clamp(0.0, 1.0);
        }

        Ok(SamMaskResult {
            width,
            height,
            probabilities: probs,
            token,
        })
    }
}

/// Executes a SAM request and forwards the result only if `(PhotoId, Stage0Epoch)` is still current.
pub fn process_sam_request<S, F>(
    segmenter: &S,
    req: SamAsyncRequest,
    active_token: F,
    tx: &mpsc::Sender<SamMaskResult>,
) -> bool
where
    S: SamSegmenter,
    F: Fn() -> Stage0Token,
{
    if !is_token_current(active_token(), req.token) {
        return false;
    }

    let Ok(result) = segmenter.segment_prompts(
        &req.rgb,
        req.width,
        req.height,
        &req.prompts,
        &req.lasso_points,
        req.token,
    ) else {
        return false;
    };

    if !is_token_current(active_token(), req.token) {
        return false;
    }

    tx.send(result).is_ok()
}
