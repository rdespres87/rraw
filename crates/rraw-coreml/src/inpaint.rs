#![deny(unsafe_code)]

//! Hardware Apple Neural Engine (ANE) contextual AI inpainting bridge.

use crate::engine::CoreMlEngine;
use rraw_ai::ContextualInpainter;
use rraw_core::{AiError, SpotPatch, Stage0Token};

/// CoreML / ANE contextual patch inpainter (`MLComputeUnits::All`, `504x504` ROI).
#[derive(Debug, Clone, Default)]
pub struct AneContextualInpainter {
    engine: CoreMlEngine,
}

impl AneContextualInpainter {
    /// Creates a new ANE contextual inpainter.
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

impl ContextualInpainter for AneContextualInpainter {
    fn inpaint_patch(
        &self,
        rgb: &[[f32; 3]],
        width: usize,
        height: usize,
        spot: &SpotPatch,
        token: Stage0Token,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<[f32; 3]>, AiError> {
        self.engine
            .run_contextual_inpaint(rgb, width, height, spot, token, is_cancelled)
    }
}
