#![deny(unsafe_code)]

//! Hardware Apple Neural Engine (ANE) SAM interactive click/lasso segmentation bridge.

use crate::engine::CoreMlEngine;
use rraw_ai::{SamMaskResult, SamSegmenter};
use rraw_core::{AiError, SamPointPrompt, Stage0Token};

/// CoreML / ANE SAM object segmentation engine (`MLComputeUnits::All`).
#[derive(Debug, Clone, Default)]
pub struct AneSamSegmenter {
    engine: CoreMlEngine,
}

impl AneSamSegmenter {
    /// Creates a new ANE SAM segmenter with default `MLComputeUnits::All` tuning.
    #[must_use]
    pub fn new() -> Self {
        Self {
            engine: CoreMlEngine::new(),
        }
    }

    /// Attaches an explicitly configured CoreML execution engine.
    #[must_use]
    pub const fn with_engine(engine: CoreMlEngine) -> Self {
        Self { engine }
    }

    /// Returns a reference to the underlying CoreML engine.
    #[must_use]
    pub fn engine(&self) -> &CoreMlEngine {
        &self.engine
    }
}

impl SamSegmenter for AneSamSegmenter {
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
        let total = width.saturating_mul(height);
        if rgb.len() != total {
            return Err(AiError::InvalidInput(format!(
                "RGB buffer length mismatch: expected {total}, got {}",
                rgb.len()
            )));
        }

        self.engine
            .run_sam_segmentation(rgb, width, height, prompts, lasso_points, token)
    }
}
