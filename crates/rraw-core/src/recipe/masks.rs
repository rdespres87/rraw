use serde::{Deserialize, Serialize};

/// Range specification for ACEScg parametric color qualifiers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParametricRange {
    pub min_val: f32,
    pub max_val: f32,
    pub feather: f32,
}

/// Strategy for combining a nested parametric qualifier weight with a mask layer's base weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParametricCombineMode {
    /// Multiply the base weight by the qualifier weight (intersection).
    #[default]
    And,
    /// Multiply the base weight by the complement of the qualifier weight (set difference).
    Subtract,
}

/// Optional nested L/C/h parametric qualifier attached to a local or semantic mask layer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParametricQualifier {
    /// Master switch; when `false` the qualifier is inert.
    #[serde(default)]
    pub enabled: bool,
    /// Optional luminance range (Y in ACEScg).
    #[serde(default)]
    pub luminance: Option<ParametricRange>,
    /// Optional relative-chroma range in `[0.0, 1.0]`.
    #[serde(default)]
    pub chroma: Option<ParametricRange>,
    /// Optional hue range in degrees `[0.0, 360.0)`.
    #[serde(default)]
    pub hue_deg: Option<ParametricRange>,
    /// How the qualifier weight is combined with the base weight.
    #[serde(default)]
    pub combine_mode: ParametricCombineMode,
}

impl ParametricQualifier {
    /// Returns `true` when the qualifier is enabled and at least one range is set.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.luminance.is_some() || self.chroma.is_some() || self.hue_deg.is_some())
    }

    /// Evaluates the qualifier for a single ACEScg linear-light pixel.
    ///
    /// Returns a weight in `[0.0, 1.0]` where `1.0` means fully inside all
    /// active ranges and `0.0` means fully outside.
    #[must_use]
    pub fn evaluate_acescg(&self, r: f32, g: f32, b: f32) -> f32 {
        if !self.is_active() {
            return 1.0;
        }

        let mut p = 1.0_f32;

        // Luminance (ACEScg AP1)
        let y_aces = 0.2722287 * r + 0.6740818 * g + 0.0536895 * b;
        if let Some(l) = &self.luminance {
            let f = l.feather.max(1e-6);
            let w_low = ((y_aces - (l.min_val - f)) / f).clamp(0.0, 1.0);
            let w_high = (((l.max_val + f) - y_aces) / f).clamp(0.0, 1.0);
            p *= w_low * w_high;
        }

        // Chroma & Hue
        let rc = r.max(0.0);
        let gc = g.max(0.0);
        let bc = b.max(0.0);
        let max_c = rc.max(gc).max(bc);
        let min_c = rc.min(gc).min(bc);
        let delta = max_c - min_c;

        if let Some(c) = &self.chroma {
            let chroma = if max_c > 1e-6 {
                (delta / max_c).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let f = c.feather.max(1e-6);
            let w_low = ((chroma - (c.min_val - f)) / f).clamp(0.0, 1.0);
            let w_high = (((c.max_val + f) - chroma) / f).clamp(0.0, 1.0);
            p *= w_low * w_high;
        }

        if let Some(h_range) = &self.hue_deg {
            if delta <= 1e-6 {
                p = 0.0;
            } else if (h_range.max_val - h_range.min_val).abs() < 360.0 - 1e-3 {
                let raw = if (max_c - rc).abs() < 1e-7 {
                    (gc - bc) / delta
                } else if (max_c - gc).abs() < 1e-7 {
                    (bc - rc) / delta + 2.0
                } else {
                    (rc - gc) / delta + 4.0
                };
                let h_deg = (raw * 60.0).rem_euclid(360.0);

                let min_h = h_range.min_val.rem_euclid(360.0);
                let max_h = h_range.max_val.rem_euclid(360.0);
                let span = if max_h >= min_h {
                    max_h - min_h
                } else {
                    360.0 - min_h + max_h
                };
                let half_span = span * 0.5;
                let center = (min_h + half_span).rem_euclid(360.0);

                let mut diff = (h_deg - center).abs();
                if diff > 180.0 {
                    diff = 360.0 - diff;
                }

                let dist_outside = (diff - half_span).max(0.0);
                let w_h = 1.0 - (dist_outside / h_range.feather.max(1e-4)).clamp(0.0, 1.0);
                p *= w_h;
            }
        }

        p.clamp(0.0, 1.0)
    }

    /// Combines the qualifier weight with a base weight according to `combine_mode`.
    #[must_use]
    pub fn combine_weight(&self, base_weight: f32, r: f32, g: f32, b: f32) -> f32 {
        if !self.is_active() {
            return base_weight;
        }
        let pq = self.evaluate_acescg(r, g, b);
        match self.combine_mode {
            ParametricCombineMode::And => (base_weight * pq).clamp(0.0, 1.0),
            ParametricCombineMode::Subtract => (base_weight * (1.0 - pq)).clamp(0.0, 1.0),
        }
    }

    /// Computes ACEScg AP1 `(luminance, chroma, hue_deg)` from linear RGB.
    ///
    /// Non-finite inputs are sanitized to `0.0`. Returns `None` for `hue_deg`
    /// when the input is achromatic (`delta <= 1e-6`).
    #[must_use]
    pub fn sample_acescg_lch(r: f32, g: f32, b: f32) -> (f32, f32, Option<f32>) {
        let r = if r.is_finite() { r } else { 0.0 };
        let g = if g.is_finite() { g } else { 0.0 };
        let b = if b.is_finite() { b } else { 0.0 };
        let l = (0.2722287 * r + 0.6740818 * g + 0.0536895 * b).max(0.0);
        let rc = r.max(0.0);
        let gc = g.max(0.0);
        let bc = b.max(0.0);
        let max_c = rc.max(gc).max(bc);
        let min_c = rc.min(gc).min(bc);
        let delta = max_c - min_c;

        let chroma = if max_c > 1e-6 {
            (delta / max_c).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let hue = if delta > 1e-6 {
            let h = if (max_c - rc).abs() < 1e-7 {
                60.0 * ((gc - bc) / delta)
            } else if (max_c - gc).abs() < 1e-7 {
                60.0 * ((bc - rc) / delta) + 120.0
            } else {
                60.0 * ((rc - gc) / delta) + 240.0
            };
            Some(h.rem_euclid(360.0))
        } else {
            None
        };

        (l, chroma, hue)
    }

    /// Populates qualifier ranges from an ACEScg linear-RGB sample with default feather widths.
    pub fn populate_from_acescg(&mut self, r: f32, g: f32, b: f32) {
        let (l, c, h) = Self::sample_acescg_lch(r, g, b);

        self.enabled = true;
        self.luminance = Some(ParametricRange {
            min_val: (l - 0.15).max(0.0),
            max_val: (l + 0.15).min(2.0),
            feather: 0.10,
        });
        self.chroma = Some(ParametricRange {
            min_val: (c - 0.20).max(0.0),
            max_val: (c + 0.20).min(1.0),
            feather: 0.10,
        });
        self.hue_deg = h.map(|deg| ParametricRange {
            min_val: (deg - 20.0).rem_euclid(360.0),
            max_val: (deg + 20.0).rem_euclid(360.0),
            feather: 15.0,
        });
    }
}

/// Semantic category for AI-driven segmentation masks (CoreML / Neural Engine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticMaskCategory {
    /// Primary salient foreground subject (person, animal, vehicle, object).
    #[default]
    Subject,
    /// Sky and atmospheric region.
    Sky,
    /// Non-subject background environment ($1.0 - \alpha_{\text{subject}}$).
    Background,
    /// Portrait skin and facial region for selective skin-tone grading.
    Portrait,
}

impl SemanticMaskCategory {
    /// Ordered list of all 4 supported AI semantic segmentation categories.
    pub const ALL: [Self; 4] = [Self::Subject, Self::Sky, Self::Background, Self::Portrait];

    /// Packed 4-channel RGBA buffer channel index (`0 = R/Subject`, `1 = G/Sky`, `2 = B/Background`, `3 = A/Portrait`).
    #[must_use]
    pub const fn channel_index(self) -> usize {
        match self {
            Self::Subject => 0,
            Self::Sky => 1,
            Self::Background => 2,
            Self::Portrait => 3,
        }
    }

    /// Canonical short identifier string.
    #[must_use]
    pub const fn id_str(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Sky => "sky",
            Self::Background => "background",
            Self::Portrait => "portrait",
        }
    }

    /// Parses a semantic category from its identifier string.
    #[must_use]
    pub fn from_id_str(s: &str) -> Option<Self> {
        match s {
            "subject" | "Subject" => Some(Self::Subject),
            "sky" | "Sky" => Some(Self::Sky),
            "background" | "Background" => Some(Self::Background),
            "portrait" | "Portrait" => Some(Self::Portrait),
            _ => None,
        }
    }
}

const fn default_half_f32() -> f32 {
    0.5
}

const fn default_true() -> bool {
    true
}

/// Semantic regions of a person that can be targeted by AI masking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonRegion {
    /// The face region.
    #[default]
    Face,
    /// Exposed skin areas.
    Skin,
    /// The eyes region.
    Eyes,
    /// Hair region.
    Hair,
    /// Clothing region.
    Clothing,
}

impl PersonRegion {
    /// All person regions in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Face,
        Self::Skin,
        Self::Eyes,
        Self::Hair,
        Self::Clothing,
    ];

    /// Returns the channel index (`0..=4`) for this region.
    #[must_use]
    pub const fn channel_index(self) -> usize {
        match self {
            Self::Face => 0,
            Self::Skin => 1,
            Self::Eyes => 2,
            Self::Hair => 3,
            Self::Clothing => 4,
        }
    }

    /// Returns the `snake_case` identifier string for this region.
    #[must_use]
    pub const fn id_str(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Skin => "skin",
            Self::Eyes => "eyes",
            Self::Hair => "hair",
            Self::Clothing => "clothing",
        }
    }

    /// Parses a region from a string, accepting both `snake_case` and `PascalCase`.
    #[must_use]
    pub fn from_id_str(s: &str) -> Option<Self> {
        match s {
            "face" | "Face" => Some(Self::Face),
            "skin" | "Skin" => Some(Self::Skin),
            "eyes" | "Eyes" => Some(Self::Eyes),
            "hair" | "Hair" => Some(Self::Hair),
            "clothing" | "Clothing" => Some(Self::Clothing),
            _ => None,
        }
    }
}

/// Normalized `[0.0, 1.0]²` point prompt for interactive SAM object selection.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SamPointPrompt {
    /// Normalized horizontal coordinate in `[0.0, 1.0]`.
    pub x: f32,
    /// Normalized vertical coordinate in `[0.0, 1.0]`.
    pub y: f32,
    /// `true` for foreground inclusion, `false` for background exclusion.
    #[serde(default = "default_true")]
    pub positive: bool,
}

/// Geometric mask specification defined in `[0.0, 1.0]²` post-warp coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MaskKind {
    /// Linear directional gradient in normalized `[0, 1]²` coordinates.
    LinearGradient {
        /// Starting point `[x, y]` in `[0, 1]²`.
        start: [f32; 2],
        /// Ending point `[x, y]` in `[0, 1]²`.
        end: [f32; 2],
    },
    /// Radial elliptical gradient in normalized `[0, 1]²` coordinates.
    RadialGradient {
        /// Center position `[x, y]` in `[0, 1]²`.
        center: [f32; 2],
        /// Semi-axes radii `[rx, ry]`.
        radius: [f32; 2],
        /// Rotation angle in degrees.
        rotation_deg: f32,
    },
    /// ACEScg parametric color qualifier (Luminance, Chroma, Hue).
    ParametricColor {
        /// Luminance range in ACEScg space ($Y \in [0, \infty)$).
        luminance: Option<ParametricRange>,
        /// Chroma range in ACEScg space ($C \in [0, \infty)$).
        chroma: Option<ParametricRange>,
        /// Hue angle range in degrees ($H \in [0, 360)$).
        hue_deg: Option<ParametricRange>,
    },
    /// CoreML AI semantic segmentation mask (Subject, Sky, Background, Portrait).
    SemanticAi {
        /// Semantic class to isolate.
        category: SemanticMaskCategory,
        /// Whether to invert the semantic probability map ($1.0 - p$).
        #[serde(default)]
        invert: bool,
        /// Edge feathering / soft threshold transition width in `[0.0, 1.0]`.
        #[serde(default = "default_half_f32")]
        feather: f32,
    },
    /// Granular AI person-part segmentation mask (`Face`, `Skin`, `Eyes`, `Hair`, `Clothing`).
    PersonAi {
        /// Anatomical or clothing region to isolate.
        region: PersonRegion,
        /// Whether to invert the region probability map ($1.0 - p$).
        #[serde(default)]
        invert: bool,
        /// Edge feathering / soft threshold transition width in `[0.02, 0.5]`.
        #[serde(default = "default_half_f32")]
        feather: f32,
    },
    /// Interactive SAM / lasso object segmentation mask in `[0.0, 1.0]²` coordinates.
    LassoAi {
        /// Closed polygon vertices as `[x, y]` in normalized `[0.0, 1.0]²` coordinates.
        #[serde(default)]
        points: Vec<[f32; 2]>,
        /// Point prompts for SAM interactive refinement.
        #[serde(default)]
        prompts: Vec<SamPointPrompt>,
        /// Whether to invert the resulting mask ($1.0 - w$).
        #[serde(default)]
        invert: bool,
        /// Edge feathering width in `[0.02, 0.5]`.
        #[serde(default = "default_half_f32")]
        feather: f32,
    },
}

/// Boolean composition operator for ordered Stage 6 mask layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskBlendOp {
    /// Additive union: accumulates this mask's adjustments and clamps coverage to `[0.0, 1.0]`.
    #[default]
    Add,
    /// Subtractive cutout: attenuates previously accumulated mask coverage by `clamp(accum - w, 0.0, 1.0)`.
    Subtract,
    /// Multiplicative intersection: gates previously accumulated mask coverage by `clamp(accum * w, 0.0, 1.0)`.
    Intersect,
}

impl MaskBlendOp {
    /// Returns the GPU uniform encoding (`0.0 = Add`, `1.0 = Subtract`, `2.0 = Intersect`).
    #[must_use]
    pub const fn as_gpu_f32(self) -> f32 {
        match self {
            Self::Add => 0.0,
            Self::Subtract => 1.0,
            Self::Intersect => 2.0,
        }
    }

    /// Composes one mask's effective weight `w` (`[0.0, 1.0]`) and 4-channel adjustments
    /// `[ev, contrast, saturation, temp]` into `(accum_w, totals)`.
    #[inline]
    pub fn compose_adjustments(
        self,
        accum_w: &mut f32,
        totals: &mut [f32; 4],
        w: f32,
        adjustments: [f32; 4],
    ) {
        let w = if w.is_finite() {
            w.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::Add => {
                *accum_w = (*accum_w + w).clamp(0.0, 1.0);
                for (t, a) in totals.iter_mut().zip(adjustments) {
                    *t += w * a;
                }
            }
            Self::Subtract => {
                let new_w = (*accum_w - w).clamp(0.0, 1.0);
                if *accum_w > 1e-6 {
                    let scale = new_w / *accum_w;
                    for t in totals.iter_mut() {
                        *t *= scale;
                    }
                }
                *accum_w = new_w;
            }
            Self::Intersect => {
                let new_w = (*accum_w * w).clamp(0.0, 1.0);
                if *accum_w > 1e-6 {
                    let scale = new_w / *accum_w;
                    for t in totals.iter_mut() {
                        *t *= scale;
                    }
                }
                for (t, a) in totals.iter_mut().zip(adjustments) {
                    *t += new_w * a;
                }
                *accum_w = new_w;
            }
        }
    }
}

/// Local adjustment mask record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometricMask {
    /// Unique identifier for this mask.
    pub id: String,
    /// Geometric shape in `[0, 1]²` post-warp frame.
    pub kind: MaskKind,
    /// Exposure adjustment applied inside this mask in EV.
    pub exposure_offset_ev: f32,
    /// Local color temperature shift applied inside this mask (`[-100.0, 100.0]`).
    #[serde(default)]
    pub temperature_shift: f32,
    /// Whether to invert the geometric mask weight (`1.0 - w`).
    #[serde(default)]
    pub invert: bool,
    /// Smoothstep feather in `[0.05, 1.0]`. When `0.0` (legacy default), uses linear falloff.
    #[serde(default)]
    pub feather: f32,
    /// Mask opacity in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Whether this mask is currently active.
    pub enabled: bool,
    /// Optional nested L/C/h parametric qualifier gating this mask's weight.
    #[serde(default)]
    pub parametric: ParametricQualifier,
    /// Boolean composition operator (`Add`, `Subtract`, `Intersect`) against prior masks.
    #[serde(default)]
    pub blend_op: MaskBlendOp,
}

/// Stage 6 parameter set: Post-warp geometric and ACEScg parametric masks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stage6MasksParams {
    /// Ordered list of local adjustment masks.
    pub masks: Vec<GeometricMask>,
}
