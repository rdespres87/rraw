#![forbid(unsafe_code)]

//! Pure, allocation-free viewport helpers: clipping overlays, before/after split geometry
//! and the shooting-parameter summary shown in the canvas HUD.

use egui::{Color32, Pos2, Rect};

use crate::grading::GeometryGradingParams;

/// Overlay tint applied to fully crushed shadows.
pub const SHADOW_CLIP_TINT: Color32 = Color32::from_rgb(40, 110, 255);
/// Overlay tint applied to blown highlights.
pub const HIGHLIGHT_CLIP_TINT: Color32 = Color32::from_rgb(255, 40, 40);

/// Luma threshold under which a pixel is considered shadow-clipped (crushed black).
pub const SHADOW_CLIP_THRESHOLD: u8 = 1;
/// Luma threshold above which a pixel is considered highlight-clipped (blown white).
pub const HIGHLIGHT_CLIP_THRESHOLD: u8 = 250;
/// Per-channel threshold indicating color channel saturation.
pub const CHANNEL_CLIP_THRESHOLD: u8 = 253;

/// Which clipping warnings are painted on top of the rendered preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClippingOverlay {
    pub shadows: bool,
    pub highlights: bool,
}

impl ClippingOverlay {
    /// Returns `true` when at least one warning layer is enabled.
    #[must_use]
    pub const fn is_active(self) -> bool {
        self.shadows || self.highlights
    }
}

/// Integer Rec.709-weighted luma, identical to the histogram binning in `preview.rs`.
#[must_use]
pub fn display_luma(c: Color32) -> u8 {
    let l = (u32::from(c.r()) * 54 + u32::from(c.g()) * 183 + u32::from(c.b()) * 19) >> 8;
    // `l` is at most (255 * 256) >> 8 == 255, so the conversion never saturates.
    u8::try_from(l).unwrap_or(u8::MAX)
}

/// Checks whether a pixel is clipped in the dark tones.
#[must_use]
pub fn is_shadow_clipped(c: Color32) -> bool {
    display_luma(c) <= SHADOW_CLIP_THRESHOLD
}

/// Checks whether a pixel is clipped in the bright tones (overall luma >= 250 or any saturated channel >= 253).
#[must_use]
pub fn is_highlight_clipped(c: Color32) -> bool {
    display_luma(c) >= HIGHLIGHT_CLIP_THRESHOLD
        || c.r() >= CHANNEL_CLIP_THRESHOLD
        || c.g() >= CHANNEL_CLIP_THRESHOLD
        || c.b() >= CHANNEL_CLIP_THRESHOLD
}

/// Tints clipped pixels in place. Uses the exact same thresholds as the histogram counters,
/// so the number of tinted pixels always matches the clipping badges.
pub fn apply_clipping_overlay(pixels: &mut [Color32], overlay: ClippingOverlay) {
    if !overlay.is_active() {
        return;
    }
    pixels.iter_mut().for_each(|px| {
        if overlay.highlights && is_highlight_clipped(*px) {
            *px = HIGHLIGHT_CLIP_TINT;
        } else if overlay.shadows && is_shadow_clipped(*px) {
            *px = SHADOW_CLIP_TINT;
        }
    });
}

/// Screen and texture rectangles for one half of a split comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitHalf {
    pub screen: Rect,
    pub uv: Rect,
}

/// Splits an image drawn in `screen` (sampling `uv`) at the normalized horizontal
/// position `split` (clamped to `[0, 1]`). Returns `(before, after)`: the left half shows
/// the original, the right half the graded result. UVs are interpolated linearly so both
/// halves stay pixel-aligned with the full image.
#[must_use]
pub fn split_comparison(screen: Rect, uv: Rect, split: f32) -> (SplitHalf, SplitHalf) {
    let t = if split.is_finite() {
        split.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let x_screen = egui::lerp(screen.min.x..=screen.max.x, t);
    let x_uv = egui::lerp(uv.min.x..=uv.max.x, t);

    let before = SplitHalf {
        screen: Rect::from_min_max(screen.min, egui::pos2(x_screen, screen.max.y)),
        uv: Rect::from_min_max(uv.min, egui::pos2(x_uv, uv.max.y)),
    };
    let after = SplitHalf {
        screen: Rect::from_min_max(egui::pos2(x_screen, screen.min.y), screen.max),
        uv: Rect::from_min_max(egui::pos2(x_uv, uv.min.y), uv.max),
    };
    (before, after)
}

/// Clips the `after` half of a split comparison to `crop_uv` (normalized `[0, 1]` within `full_screen`),
/// returning the visible screen rectangle and its corresponding texture UV rectangle, or `None` if
/// the cropped region lies completely outside `after.screen`.
#[must_use]
pub fn cropped_split_after(
    after: SplitHalf,
    full_screen: Rect,
    crop_uv: Rect,
) -> Option<SplitHalf> {
    if !(full_screen.width() > f32::EPSILON && full_screen.height() > f32::EPSILON)
        || !crop_uv.min.x.is_finite()
        || !crop_uv.min.y.is_finite()
        || !crop_uv.max.x.is_finite()
        || !crop_uv.max.y.is_finite()
    {
        return None;
    }

    let min_u = crop_uv.min.x.clamp(0.0, 1.0);
    let min_v = crop_uv.min.y.clamp(0.0, 1.0);
    let max_u = crop_uv.max.x.clamp(0.0, 1.0);
    let max_v = crop_uv.max.y.clamp(0.0, 1.0);
    if min_u >= max_u || min_v >= max_v {
        return None;
    }

    let crop_screen = Rect::from_min_max(
        egui::pos2(
            egui::lerp(full_screen.min.x..=full_screen.max.x, min_u),
            egui::lerp(full_screen.min.y..=full_screen.max.y, min_v),
        ),
        egui::pos2(
            egui::lerp(full_screen.min.x..=full_screen.max.x, max_u),
            egui::lerp(full_screen.min.y..=full_screen.max.y, max_v),
        ),
    );

    let visible = after.screen.intersect(crop_screen);
    if visible.width() < 1.0 || visible.height() < 1.0 {
        return None;
    }

    let full_size = full_screen.size();
    let uv = Rect::from_min_max(
        egui::pos2(
            ((visible.min.x - full_screen.min.x) / full_size.x).clamp(0.0, 1.0),
            ((visible.min.y - full_screen.min.y) / full_size.y).clamp(0.0, 1.0),
        ),
        egui::pos2(
            ((visible.max.x - full_screen.min.x) / full_size.x).clamp(0.0, 1.0),
            ((visible.max.y - full_screen.min.y) / full_size.y).clamp(0.0, 1.0),
        ),
    );

    Some(SplitHalf {
        screen: visible,
        uv,
    })
}

/// Converts a pointer x coordinate into a normalized split position inside `screen`.
#[must_use]
pub fn split_from_pointer(screen: Rect, pointer_x: f32) -> f32 {
    let w = screen.width();
    if w <= f32::EPSILON || !pointer_x.is_finite() {
        return 0.5;
    }
    ((pointer_x - screen.min.x) / w).clamp(0.0, 1.0)
}

/// Builds the compact `24 mm · f/2.8 · 1/500 s · ISO 100` HUD line, skipping empty fields.
#[must_use]
pub fn shooting_summary(focal: &str, aperture: &str, shutter: &str, iso: u32) -> String {
    let iso_str = (iso > 0).then(|| format!("ISO {iso}"));
    [focal, aperture, shutter]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .chain(iso_str)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Maps a viewport pointer position inside `preview_rect` to normalized full-frame `[u, v]` image coordinates.
#[must_use]
pub fn viewport_pos_to_image_uv(
    pos: Pos2,
    preview_rect: Rect,
    geometry: &GeometryGradingParams,
    is_cropped_view: bool,
) -> [f32; 2] {
    if preview_rect.width() <= 1.0 || preview_rect.height() <= 1.0 {
        return [0.0, 0.0];
    }
    let frac_x = ((pos.x - preview_rect.min.x) / preview_rect.width()).clamp(0.0, 1.0);
    let frac_y = ((pos.y - preview_rect.min.y) / preview_rect.height()).clamp(0.0, 1.0);
    if is_cropped_view {
        let u = (geometry.crop_left + frac_x * (geometry.crop_right - geometry.crop_left))
            .clamp(0.0, 1.0);
        let v = (geometry.crop_top + frac_y * (geometry.crop_bottom - geometry.crop_top))
            .clamp(0.0, 1.0);
        [u, v]
    } else {
        [frac_x, frac_y]
    }
}

/// Maps normalized full-frame `[u, v]` image coordinates to a viewport position inside `preview_rect`.
#[must_use]
pub fn image_uv_to_viewport_pos(
    uv: [f32; 2],
    preview_rect: Rect,
    geometry: &GeometryGradingParams,
    is_cropped_view: bool,
) -> Pos2 {
    let (frac_x, frac_y) = if is_cropped_view {
        let cw = (geometry.crop_right - geometry.crop_left).max(1e-5);
        let ch = (geometry.crop_bottom - geometry.crop_top).max(1e-5);
        (
            (uv[0] - geometry.crop_left) / cw,
            (uv[1] - geometry.crop_top) / ch,
        )
    } else {
        (uv[0], uv[1])
    };
    Pos2::new(
        preview_rect.min.x + frac_x * preview_rect.width(),
        preview_rect.min.y + frac_y * preview_rect.height(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    #[test]
    fn luma_extremes_match_histogram_bins() {
        assert_eq!(display_luma(Color32::BLACK), 0);
        assert_eq!(display_luma(Color32::WHITE), 255);
        assert_eq!(display_luma(Color32::from_rgb(128, 128, 128)), 128);
    }

    #[test]
    fn inactive_overlay_leaves_pixels_untouched() {
        let mut px = [Color32::BLACK, Color32::WHITE, Color32::from_gray(100)];
        let before = px;
        apply_clipping_overlay(&mut px, ClippingOverlay::default());
        assert_eq!(px, before);
    }

    #[test]
    fn overlay_tints_only_requested_clipping_layers() {
        let mid = Color32::from_gray(100);
        let mut px = [Color32::BLACK, Color32::WHITE, mid];
        apply_clipping_overlay(
            &mut px,
            ClippingOverlay {
                shadows: true,
                highlights: false,
            },
        );
        assert_eq!(px, [SHADOW_CLIP_TINT, Color32::WHITE, mid]);

        let mut px = [Color32::BLACK, Color32::WHITE, mid];
        apply_clipping_overlay(
            &mut px,
            ClippingOverlay {
                shadows: true,
                highlights: true,
            },
        );
        assert_eq!(px, [SHADOW_CLIP_TINT, HIGHLIGHT_CLIP_TINT, mid]);
    }

    #[test]
    fn near_clipped_pixels_are_not_tinted() {
        let mut px = [Color32::from_gray(10), Color32::from_gray(240)];
        let before = px;
        apply_clipping_overlay(
            &mut px,
            ClippingOverlay {
                shadows: true,
                highlights: true,
            },
        );
        assert_eq!(px, before);
    }

    #[test]
    fn split_halves_tile_screen_and_uv_exactly() {
        let screen = rect(100.0, 50.0, 500.0, 350.0);
        let uv = rect(0.2, 0.1, 0.8, 0.9);
        let (b, a) = split_comparison(screen, uv, 0.25);
        assert_eq!(b.screen, rect(100.0, 50.0, 200.0, 350.0));
        assert_eq!(a.screen, rect(200.0, 50.0, 500.0, 350.0));
        assert!((b.uv.max.x - 0.35).abs() < 1e-6);
        assert!((a.uv.min.x - 0.35).abs() < 1e-6);
        assert_eq!(b.uv.min, uv.min);
        assert_eq!(a.uv.max, uv.max);
    }

    #[test]
    fn split_position_is_clamped_and_nan_safe() {
        let screen = rect(0.0, 0.0, 100.0, 100.0);
        let uv = rect(0.0, 0.0, 1.0, 1.0);
        let (b, _) = split_comparison(screen, uv, 2.0);
        assert_eq!(b.screen, screen);
        let (b, a) = split_comparison(screen, uv, -1.0);
        assert_eq!(b.screen.width(), 0.0);
        assert_eq!(a.screen, screen);
        let (b, _) = split_comparison(screen, uv, f32::NAN);
        assert_eq!(b.screen.max.x, 50.0);
    }

    #[test]
    fn pointer_maps_to_normalized_split() {
        let screen = rect(100.0, 0.0, 300.0, 10.0);
        assert_eq!(split_from_pointer(screen, 200.0), 0.5);
        assert_eq!(split_from_pointer(screen, 0.0), 0.0);
        assert_eq!(split_from_pointer(screen, 999.0), 1.0);
        assert_eq!(split_from_pointer(rect(5.0, 0.0, 5.0, 1.0), 5.0), 0.5);
    }

    #[test]
    fn shooting_summary_skips_missing_fields() {
        assert_eq!(
            shooting_summary("24 mm", "f/2.8", "1/500 s", 100),
            "24 mm · f/2.8 · 1/500 s · ISO 100"
        );
        assert_eq!(shooting_summary("", "f/4", "  ", 0), "f/4");
        assert_eq!(shooting_summary("", "", "", 0), "");
    }

    #[test]
    fn cropped_after_clips_screen_and_maps_uv_linearly() -> Result<(), &'static str> {
        let full_screen = rect(0.0, 0.0, 100.0, 100.0);
        let crop_uv = rect(0.2, 0.1, 0.8, 0.9);
        let (_, after) = split_comparison(full_screen, rect(0.0, 0.0, 1.0, 1.0), 0.5);
        let c = cropped_split_after(after, full_screen, crop_uv).ok_or("expected Some")?;
        assert!((c.screen.min.x - 50.0).abs() < 1e-5);
        assert!((c.screen.min.y - 10.0).abs() < 1e-5);
        assert!((c.screen.max.x - 80.0).abs() < 1e-5);
        assert!((c.screen.max.y - 90.0).abs() < 1e-5);
        assert!((c.uv.min.x - 0.5).abs() < 1e-5);
        assert!((c.uv.min.y - 0.1).abs() < 1e-5);
        assert!((c.uv.max.x - 0.8).abs() < 1e-5);
        assert!((c.uv.max.y - 0.9).abs() < 1e-5);
        Ok(())
    }

    #[test]
    fn cropped_after_includes_full_crop_when_split_is_left_of_crop() -> Result<(), &'static str> {
        let full_screen = rect(0.0, 0.0, 100.0, 100.0);
        let crop_uv = rect(0.2, 0.1, 0.8, 0.9);
        let (_, after) = split_comparison(full_screen, rect(0.0, 0.0, 1.0, 1.0), 0.1);
        let c = cropped_split_after(after, full_screen, crop_uv).ok_or("expected Some")?;
        assert!((c.screen.min.x - 20.0).abs() < 1e-5);
        assert!((c.screen.min.y - 10.0).abs() < 1e-5);
        assert!((c.screen.max.x - 80.0).abs() < 1e-5);
        assert!((c.screen.max.y - 90.0).abs() < 1e-5);
        assert!((c.uv.min.x - 0.2).abs() < 1e-5);
        assert!((c.uv.min.y - 0.1).abs() < 1e-5);
        assert!((c.uv.max.x - 0.8).abs() < 1e-5);
        assert!((c.uv.max.y - 0.9).abs() < 1e-5);
        Ok(())
    }

    #[test]
    fn cropped_after_returns_none_when_split_is_past_crop_right() {
        let full_screen = rect(0.0, 0.0, 100.0, 100.0);
        let crop_uv = rect(0.2, 0.1, 0.8, 0.9);
        let (_, after) = split_comparison(full_screen, rect(0.0, 0.0, 1.0, 1.0), 0.9);
        let result = cropped_split_after(after, full_screen, crop_uv);
        assert!(result.is_none());
    }

    #[test]
    fn cropped_viewport_uv_roundtrip_maps_into_crop_window() {
        let geometry = GeometryGradingParams {
            crop_left: 0.2,
            crop_right: 0.8,
            crop_top: 0.1,
            crop_bottom: 0.9,
            ..Default::default()
        };
        let preview_rect = rect(10.0, 20.0, 100.0, 80.0);
        let pos = Pos2::new(55.0, 50.0);
        let uv = viewport_pos_to_image_uv(pos, preview_rect, &geometry, true);
        assert!((uv[0] - 0.5).abs() < 1e-6);
        assert!((uv[1] - 0.5).abs() < 1e-6);
        let pos2 = image_uv_to_viewport_pos(uv, preview_rect, &geometry, true);
        assert!((pos2.x - pos.x).abs() < 1e-3);
        assert!((pos2.y - pos.y).abs() < 1e-3);
    }

    #[test]
    fn uncropped_viewport_uv_maps_directly() {
        let geometry = GeometryGradingParams::default();
        let preview_rect = rect(0.0, 0.0, 100.0, 50.0);
        let pos = Pos2::new(25.0, 12.5);
        let uv = viewport_pos_to_image_uv(pos, preview_rect, &geometry, false);
        assert!((uv[0] - 0.25).abs() < 1e-6);
        assert!((uv[1] - 0.25).abs() < 1e-6);
        let pos2 = image_uv_to_viewport_pos(uv, preview_rect, &geometry, false);
        assert!((pos2.x - pos.x).abs() < 1e-3);
        assert!((pos2.y - pos.y).abs() < 1e-3);
    }
}
