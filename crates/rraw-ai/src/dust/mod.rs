#![forbid(unsafe_code)]

//! Multi-image sensor dust correlation detector and `SpotPatch` conversion.

pub mod detector;

pub use detector::{detect_sensor_dust_series, DetectedDustSpot, DustDetectorConfig, DustFrame};

use rraw_core::{SpotMode, SpotPatch};

/// Converts detected sensor dust spots into non-destructive `AiInpaint` `SpotPatch` entries.
#[must_use]
pub fn dust_spots_to_patches(spots: &[DetectedDustSpot]) -> Vec<SpotPatch> {
    spots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let offset_x = if s.x + s.radius * 3.0 <= 0.96 {
                s.x + s.radius * 3.0
            } else {
                (s.x - s.radius * 3.0).max(0.04)
            };
            let mut patch = SpotPatch::new(
                format!("dust_{}", i + 1),
                [s.x, s.y],
                [offset_x, s.y],
                s.radius,
            );
            patch.mode = SpotMode::AiInpaint;
            patch.feather = 0.5;
            patch
        })
        .collect()
}
