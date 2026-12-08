#![deny(unsafe_code)]

//! Isolated macOS CoreML and Apple Neural Engine (ANE) hardware bridge.
//!
//! This crate provides safe, zero-overhead Rust bindings to Apple CoreML and the
//! Apple Neural Engine (ANE) for 504x504 CFA RAW tile denoising, semantic segmentation,
//! and contextual inpainting.
//!
//! Like `rraw-macos-edr`, this crate uses `#![deny(unsafe_code)]` with targeted,
//! strictly audited `#[allow(unsafe_code)]` and `// SAFETY:` proofs confined to
//! `hardware.rs` (`sysctlbyname`) and `macos_ffi.rs` (`objc2` CoreML invocation).

pub mod clip;
pub mod clip_tokenizer;
pub mod denoiser;
pub mod descriptor;
pub mod engine;
pub mod hardware;
pub mod inpaint;
mod macos_ffi;
mod mask_inference;
pub mod person_head;
pub mod registry;
pub mod sam_model;
pub mod segmentation;

pub use clip::{
    compute_phash_64, compute_sharpness_score, cosine_similarity, decode_embedding_le,
    encode_embedding_le, hamming_distance, AneMobileClipEmbedder, DEFAULT_BLUR_THRESHOLD,
    DEFAULT_DUPLICATE_HAMMING_MAX, MOBILE_CLIP_EMBED_DIM, MOBILE_CLIP_INPUT_SIZE,
};
pub use denoiser::AneRawDenoiser;
pub use descriptor::{CoreMlError, CoreMlModelDescriptor};
pub use engine::{plan_rgb_tiles, AneConcurrencyLimiter, AnePermit, CoreMlEngine};
pub use hardware::{CoreMlComputeUnits, CoreMlHardwareCapabilities};
pub use inpaint::AneContextualInpainter;
pub use person_head::AnePersonSegmenter;
pub use registry::{
    default_user_models_dir, install_models_from_dir, sha256_hex, CoreMlModelKind,
    CoreMlModelRegistry, ModelLoadStatus,
};
pub use sam_model::AneSamSegmenter;
pub use segmentation::AneSemanticSegmenter;
