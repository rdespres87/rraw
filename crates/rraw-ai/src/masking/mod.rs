#![forbid(unsafe_code)]

//! Granular AI person segmentation, polygon lasso rasterization, and SAM bridge.

pub mod lasso;
pub mod person;
pub mod sam_bridge;

pub use lasso::{
    distance_to_polygon_edge, point_in_polygon, rasterize_lasso_polygon, sample_lasso_polygon,
};
pub use person::{CoreMlPersonSegmenter, PersonMaskSet, PersonSegmenter};
pub use sam_bridge::{
    process_sam_request, CoreMlSamSegmenter, SamAsyncRequest, SamMaskResult, SamSegmenter,
};
