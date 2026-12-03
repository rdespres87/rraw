#![deny(unsafe_code)]

//! Hardware Apple Neural Engine (ANE) 5-class granular person segmentation bridge.

use crate::engine::CoreMlEngine;
use rraw_ai::{PersonMaskSet, PersonSegmenter};
use rraw_core::AiError;

/// CoreML / ANE 5-class person segmentation engine (`Face`, `Skin`, `Eyes`, `Hair`, `Clothing`).
#[derive(Debug, Clone, Default)]
pub struct AnePersonSegmenter {
    engine: CoreMlEngine,
}

impl AnePersonSegmenter {
    /// Creates a new ANE person segmenter with default hardware tuning.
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

impl PersonSegmenter for AnePersonSegmenter {
    fn segment_person_rgb(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
    ) -> Result<PersonMaskSet, AiError> {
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

        self.engine.run_person_segmentation(rgb, width, height)
    }
}
