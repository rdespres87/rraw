#![forbid(unsafe_code)]

use crate::state::CropAspectRatio;
use serde::{Deserialize, Serialize};

pub const fn default_one_f32() -> f32 {
    1.0
}

pub const fn default_true_bool() -> bool {
    true
}

/// Geometric transformation parameters (crop, rotation, keystone, perspective).
#[derive(Debug, Clone, PartialEq)]
pub struct GeometryGradingParams {
    pub crop_enabled: bool,
    pub crop_aspect: CropAspectRatio,
    pub crop_aspect_inverted: bool,
    pub crop_left: f32,
    pub crop_top: f32,
    pub crop_right: f32,
    pub crop_bottom: f32,
    pub straighten_enabled: bool,
    pub rotation_degrees: f32,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub geometry_enabled: bool,
    pub keystone_vertical: f32,
    pub keystone_horizontal: f32,
    pub auto_crop_geometry: bool,
}

impl Default for GeometryGradingParams {
    fn default() -> Self {
        Self {
            crop_enabled: false,
            crop_aspect: CropAspectRatio::Original,
            crop_aspect_inverted: false,
            crop_left: 0.0,
            crop_top: 0.0,
            crop_right: 1.0,
            crop_bottom: 1.0,
            straighten_enabled: true,
            rotation_degrees: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
            geometry_enabled: true,
            keystone_vertical: 0.0,
            keystone_horizontal: 0.0,
            auto_crop_geometry: true,
        }
    }
}

impl GeometryGradingParams {
    /// Untouched raw baseline (no crop, no rotation, no keystone).
    #[must_use]
    pub const fn untouched_raw() -> Self {
        Self {
            crop_enabled: false,
            crop_aspect: CropAspectRatio::Original,
            crop_aspect_inverted: false,
            crop_left: 0.0,
            crop_top: 0.0,
            crop_right: 1.0,
            crop_bottom: 1.0,
            straighten_enabled: true,
            rotation_degrees: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
            geometry_enabled: false,
            keystone_vertical: 0.0,
            keystone_horizontal: 0.0,
            auto_crop_geometry: false,
        }
    }
    /// Effective crop aspect ratio (`width / height`), inverted when `crop_aspect_inverted` is set.
    #[must_use]
    pub fn effective_crop_aspect(&self, orig_w: f32, orig_h: f32) -> Option<f32> {
        let r = self.crop_aspect.ratio(orig_w, orig_h)?;
        if self.crop_aspect_inverted && r > 0.0 {
            Some(1.0 / r)
        } else {
            Some(r)
        }
    }

    /// Centers and fits the crop rectangle to the active `effective_crop_aspect`.
    pub fn apply_crop_aspect_fit(&mut self, orig_w: f32, orig_h: f32) {
        if orig_w <= f32::EPSILON || orig_h <= f32::EPSILON {
            return;
        }
        if let Some(target_r) = self.effective_crop_aspect(orig_w, orig_h) {
            let sensor_aspect = orig_w / orig_h;
            let norm_aspect = (target_r / sensor_aspect).max(0.05);
            let (crop_w, crop_h) = if norm_aspect <= 1.0 {
                (norm_aspect, 1.0)
            } else {
                (1.0, (1.0 / norm_aspect).max(0.05))
            };
            let left = (0.5 - crop_w * 0.5).clamp(0.0, (1.0 - crop_w).max(0.0));
            let right = (left + crop_w).min(1.0);
            let top = (0.5 - crop_h * 0.5).clamp(0.0, (1.0 - crop_h).max(0.0));
            let bottom = (top + crop_h).min(1.0);
            self.crop_left = left;
            self.crop_right = right;
            self.crop_top = top;
            self.crop_bottom = bottom;
        }
    }

    /// Swaps horizontal and vertical crop orientation in pixel space and toggles `crop_aspect_inverted`.
    pub fn invert_crop_orientation(&mut self, orig_w: f32, orig_h: f32) {
        if orig_w <= f32::EPSILON || orig_h <= f32::EPSILON {
            return;
        }
        let cx = (self.crop_left + self.crop_right) * 0.5;
        let cy = (self.crop_top + self.crop_bottom) * 0.5;
        let cur_pw = (self.crop_right - self.crop_left).max(0.05) * orig_w;
        let cur_ph = (self.crop_bottom - self.crop_top).max(0.05) * orig_h;
        let (mut norm_w, mut norm_h) = (cur_ph / orig_w, cur_pw / orig_h);
        if norm_w > 1.0 || norm_h > 1.0 {
            let scale = 1.0 / norm_w.max(norm_h);
            norm_w *= scale;
            norm_h *= scale;
        }
        norm_w = norm_w.clamp(0.05, 1.0);
        norm_h = norm_h.clamp(0.05, 1.0);
        if self.crop_aspect != CropAspectRatio::Free {
            self.crop_aspect_inverted = !self.crop_aspect_inverted;
        }
        let left = (cx - norm_w * 0.5).clamp(0.0, (1.0 - norm_w).max(0.0));
        let right = (left + norm_w).min(1.0);
        let top = (cy - norm_h * 0.5).clamp(0.0, (1.0 - norm_h).max(0.0));
        let bottom = (top + norm_h).min(1.0);
        self.crop_left = left;
        self.crop_right = right;
        self.crop_top = top;
        self.crop_bottom = bottom;
    }
}

/// Serialized geometry recipe for sidecars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometryRecipeParams {
    #[serde(default)]
    pub crop_enabled: bool,
    pub crop_aspect: Option<String>,
    #[serde(default)]
    pub crop_aspect_inverted: bool,
    #[serde(default)]
    pub crop_left: f32,
    #[serde(default)]
    pub crop_top: f32,
    #[serde(default = "default_one_f32")]
    pub crop_right: f32,
    #[serde(default = "default_one_f32")]
    pub crop_bottom: f32,
    #[serde(default = "default_true_bool")]
    pub straighten_enabled: bool,
    #[serde(default)]
    pub rotation_degrees: f32,
    #[serde(default)]
    pub flip_horizontal: bool,
    #[serde(default)]
    pub flip_vertical: bool,
    #[serde(default = "default_true_bool")]
    pub geometry_enabled: bool,
    #[serde(default)]
    pub keystone_vertical: f32,
    #[serde(default)]
    pub keystone_horizontal: f32,
}

impl From<&GeometryGradingParams> for GeometryRecipeParams {
    fn from(g: &GeometryGradingParams) -> Self {
        Self {
            crop_enabled: g.crop_enabled,
            crop_aspect: Some(format!("{:?}", g.crop_aspect)),
            crop_aspect_inverted: g.crop_aspect_inverted,
            crop_left: g.crop_left,
            crop_top: g.crop_top,
            crop_right: g.crop_right,
            crop_bottom: g.crop_bottom,
            straighten_enabled: g.straighten_enabled,
            rotation_degrees: g.rotation_degrees,
            flip_horizontal: g.flip_horizontal,
            flip_vertical: g.flip_vertical,
            geometry_enabled: g.geometry_enabled,
            keystone_vertical: g.keystone_vertical,
            keystone_horizontal: g.keystone_horizontal,
        }
    }
}

impl GeometryRecipeParams {
    pub fn apply_to(&self, target: &mut GeometryGradingParams) {
        target.crop_enabled = self.crop_enabled;
        target.crop_aspect = match self.crop_aspect.as_deref() {
            Some("Square1x1") | Some("Ratio1x1") => CropAspectRatio::Square1x1,
            Some("Ratio3x2") => CropAspectRatio::Ratio3x2,
            Some("Ratio4x3") => CropAspectRatio::Ratio4x3,
            Some("Ratio16x9") => CropAspectRatio::Ratio16x9,
            Some("Ratio5x4") => CropAspectRatio::Ratio5x4,
            Some("Ratio9x16") => CropAspectRatio::Ratio9x16,
            Some("Free") => CropAspectRatio::Free,
            _ => CropAspectRatio::Original,
        };
        target.crop_aspect_inverted = self.crop_aspect_inverted;
        target.crop_left = self.crop_left;
        target.crop_top = self.crop_top;
        target.crop_right = if self.crop_right <= 0.01 {
            1.0
        } else {
            self.crop_right
        };
        target.crop_bottom = if self.crop_bottom <= 0.01 {
            1.0
        } else {
            self.crop_bottom
        };
        target.straighten_enabled = self.straighten_enabled;
        target.rotation_degrees = self.rotation_degrees;
        target.flip_horizontal = self.flip_horizontal;
        target.flip_vertical = self.flip_vertical;
        target.geometry_enabled = self.geometry_enabled;
        target.keystone_vertical = self.keystone_vertical;
        target.keystone_horizontal = self.keystone_horizontal;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crop_default_is_original() {
        assert_eq!(CropAspectRatio::default(), CropAspectRatio::Original);
        assert_eq!(
            GeometryGradingParams::default().crop_aspect,
            CropAspectRatio::Original
        );
        assert!(!GeometryGradingParams::default().crop_aspect_inverted);
        assert_eq!(
            GeometryGradingParams::untouched_raw().crop_aspect,
            CropAspectRatio::Original
        );
    }

    #[test]
    fn test_effective_crop_aspect_inverts_ratio() {
        let p = GeometryGradingParams {
            crop_aspect: CropAspectRatio::Ratio3x2,
            crop_aspect_inverted: true,
            ..Default::default()
        };
        let eff = p.effective_crop_aspect(3000.0, 2000.0);
        assert!(eff.is_some());
        assert!((eff.unwrap_or(0.0) - 2.0 / 3.0).abs() < 1e-5);

        let p2 = GeometryGradingParams {
            crop_aspect: CropAspectRatio::Original,
            crop_aspect_inverted: true,
            ..Default::default()
        };
        let eff2 = p2.effective_crop_aspect(3000.0, 2000.0);
        assert!(eff2.is_some());
        assert!((eff2.unwrap_or(0.0) - 2.0 / 3.0).abs() < 1e-5);

        let p3 = GeometryGradingParams {
            crop_aspect: CropAspectRatio::Free,
            crop_aspect_inverted: true,
            ..Default::default()
        };
        assert!(p3.effective_crop_aspect(3000.0, 2000.0).is_none());
    }

    #[test]
    fn test_invert_crop_orientation_swaps_landscape_and_portrait() {
        let mut p = GeometryGradingParams::default();
        p.invert_crop_orientation(3000.0, 2000.0);
        assert!(p.crop_aspect_inverted);
        assert!(
            (0.0..=1.0).contains(&p.crop_left)
                && (0.0..=1.0).contains(&p.crop_right)
                && (0.0..=1.0).contains(&p.crop_top)
                && (0.0..=1.0).contains(&p.crop_bottom)
        );
        let aspect =
            (p.crop_right - p.crop_left) * 3000.0 / ((p.crop_bottom - p.crop_top) * 2000.0);
        assert!((aspect - 2.0 / 3.0).abs() < 1e-5);

        p.invert_crop_orientation(3000.0, 2000.0);
        assert!(!p.crop_aspect_inverted);
        let aspect2 =
            (p.crop_right - p.crop_left) * 3000.0 / ((p.crop_bottom - p.crop_top) * 2000.0);
        assert!((aspect2 - 3.0 / 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_invert_crop_orientation_free_swaps_pixel_box() {
        let mut p = GeometryGradingParams {
            crop_aspect: CropAspectRatio::Free,
            crop_left: 0.2,
            crop_right: 0.8,
            crop_top: 0.25,
            crop_bottom: 0.75,
            ..Default::default()
        };
        p.invert_crop_orientation(2000.0, 1000.0);
        assert_eq!(p.crop_aspect, CropAspectRatio::Free);
        let w = (p.crop_right - p.crop_left) * 2000.0;
        let h = (p.crop_bottom - p.crop_top) * 1000.0;
        assert!((w / h - 500.0 / 1200.0).abs() < 1e-4);
    }

    #[test]
    fn test_recipe_roundtrip_preserves_crop_aspect_inverted() {
        let p = GeometryGradingParams {
            crop_aspect_inverted: true,
            ..Default::default()
        };
        let recipe = GeometryRecipeParams::from(&p);
        let mut p2 = GeometryGradingParams::default();
        recipe.apply_to(&mut p2);
        assert!(p2.crop_aspect_inverted);
    }
}
