#![forbid(unsafe_code)]

//! Contextual AI inpainting module with `504x504` patch extraction and `cos^2` feathering.

pub mod contextual;

pub use contextual::{ContextualInpainter, CoreMlContextualInpainter, INPAINT_PATCH_SIZE};
