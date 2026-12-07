#![forbid(unsafe_code)]

//! Precomputed per-frame lasso / SAM mask grids and inverse-geometry person mask warping.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use rraw_ai::{PersonMaskSet, SamSegmenter};
use rraw_core::{PersonRegion, PhotoId, Stage0Epoch, Stage0Token};
use rraw_coreml::AneSamSegmenter;

use crate::preview::types::BaseRgbPreview;
use crate::state::LassoMaskLayer;

/// Precomputed $O(1)$ bilinear `[0.0, 1.0]` probability grid for one `LassoMaskLayer`
/// (covering both SAM prompt segmentation and feathered polygon contours).
#[derive(Debug, Clone)]
pub struct PrecomputedLassoGrid {
    pub width: usize,
    pub height: usize,
    pub weights: Arc<Vec<f32>>,
}

const LASSO_CACHE_MAX_ENTRIES: usize = 32;

#[derive(Hash, PartialEq, Eq)]
struct BaseImageSig {
    samples_ptr: usize,
    width: usize,
    height: usize,
    wb_bits: [u32; 3],
    mat_bits: [u32; 9],
}

#[derive(PartialEq, Eq)]
struct LassoCacheKey {
    hash: u64,
    points_bits: Vec<[u32; 2]>,
    prompts_bits: Vec<(u32, u32, bool)>,
    feather_bits: u32,
    invert: bool,
    base_sig: Option<BaseImageSig>,
}

impl LassoCacheKey {
    fn for_layer(base: Option<&BaseRgbPreview>, layer: &LassoMaskLayer) -> Self {
        let mut hasher = DefaultHasher::new();
        0x4c_41_53_53_u32.hash(&mut hasher);
        let points_bits: Vec<[u32; 2]> = layer
            .points
            .iter()
            .map(|p| [p[0].to_bits(), p[1].to_bits()])
            .collect();
        let prompts_bits: Vec<(u32, u32, bool)> = layer
            .prompts
            .iter()
            .map(|pr| (pr.x.to_bits(), pr.y.to_bits(), pr.positive))
            .collect();
        let feather_bits = layer.feather.to_bits();
        points_bits.hash(&mut hasher);
        prompts_bits.hash(&mut hasher);
        feather_bits.hash(&mut hasher);
        layer.invert.hash(&mut hasher);
        let base_sig = if !prompts_bits.is_empty() {
            base.map(|b| {
                let sig = BaseImageSig {
                    samples_ptr: b.samples_rgb.as_ptr() as usize,
                    width: b.width,
                    height: b.height,
                    wb_bits: [
                        b.as_shot_wb[0].to_bits(),
                        b.as_shot_wb[1].to_bits(),
                        b.as_shot_wb[2].to_bits(),
                    ],
                    mat_bits: b.cam_to_srgb.map(f32::to_bits),
                };
                sig.hash(&mut hasher);
                sig
            })
        } else {
            None
        };
        Self {
            hash: hasher.finish(),
            points_bits,
            prompts_bits,
            feather_bits,
            invert: layer.invert,
            base_sig,
        }
    }

    fn for_polygon(points: &[[f32; 2]], feather: f32, invert: bool) -> Self {
        let mut hasher = DefaultHasher::new();
        0x50_4f_4c_59_u32.hash(&mut hasher);
        let points_bits: Vec<[u32; 2]> = points
            .iter()
            .map(|p| [p[0].to_bits(), p[1].to_bits()])
            .collect();
        let feather_bits = feather.to_bits();
        points_bits.hash(&mut hasher);
        feather_bits.hash(&mut hasher);
        invert.hash(&mut hasher);
        Self {
            hash: hasher.finish(),
            points_bits,
            prompts_bits: Vec::new(),
            feather_bits,
            invert,
            base_sig: None,
        }
    }
}

struct CachedLassoEntry {
    key: LassoCacheKey,
    width: usize,
    height: usize,
    weights: Arc<Vec<f32>>,
}

static LASSO_GRID_CACHE: OnceLock<Mutex<Vec<CachedLassoEntry>>> = OnceLock::new();

fn lasso_grid_cache() -> &'static Mutex<Vec<CachedLassoEntry>> {
    LASSO_GRID_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

#[inline]
fn lasso_smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Resolves a cached grid or computes outside the mutex lock so SAM/rasterization
/// never blocks other threads holding `LASSO_GRID_CACHE`.
fn lookup_or_compute_lasso_grid(
    key: LassoCacheKey,
    compute: impl FnOnce() -> (usize, usize, Vec<f32>),
) -> (usize, usize, Arc<Vec<f32>>) {
    {
        let mut cache = lasso_grid_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = cache.iter().position(|e| e.key == key) {
            let entry = cache.remove(pos);
            let res = (entry.width, entry.height, Arc::clone(&entry.weights));
            cache.push(entry);
            return res;
        }
    }

    let (width, height, weights_vec) = compute();
    let weights = Arc::new(weights_vec);
    let mut cache = lasso_grid_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !cache.iter().any(|e| e.key == key) {
        if cache.len() >= LASSO_CACHE_MAX_ENTRIES {
            cache.remove(0);
        }
        cache.push(CachedLassoEntry {
            key,
            width,
            height,
            weights: Arc::clone(&weights),
        });
    }
    (width, height, weights)
}

fn build_calibrated_srgb_for_sam(
    base: &BaseRgbPreview,
    max_dim: usize,
) -> (Vec<[f32; 3]>, usize, usize) {
    let src_w = base.width;
    let src_h = base.height;
    if src_w == 0 || src_h == 0 || base.samples_rgb.len() < src_w.saturating_mul(src_h) {
        return (vec![[0.0; 3]], 1, 1);
    }
    let step = (src_w.max(src_h) / max_dim.max(1)).max(1);
    let sam_w = (src_w / step).max(1);
    let sam_h = (src_h / step).max(1);
    let mut cal_rgb = Vec::with_capacity(sam_w.saturating_mul(sam_h));
    let m = &base.cam_to_srgb;
    let wb = &base.as_shot_wb;
    for sy in 0..sam_h {
        let py = (sy * step).min(src_h - 1);
        for sx in 0..sam_w {
            let px = (sx * step).min(src_w - 1);
            let [mr, mg, mb] = base.samples_rgb[py * src_w + px];
            let rw = mr * wb[0];
            let gw = mg * wb[1];
            let bw = mb * wb[2];
            let sr = (m[0] * rw + m[1] * gw + m[2] * bw)
                .clamp(0.0, 1.0)
                .powf(1.0 / 2.2);
            let sg = (m[3] * rw + m[4] * gw + m[5] * bw)
                .clamp(0.0, 1.0)
                .powf(1.0 / 2.2);
            let sb = (m[6] * rw + m[7] * gw + m[8] * bw)
                .clamp(0.0, 1.0)
                .powf(1.0 / 2.2);
            cal_rgb.push([sr, sg, sb]);
        }
    }
    (cal_rgb, sam_w, sam_h)
}

impl PrecomputedLassoGrid {
    /// Precomputes and caches the normalized `[0.0, 1.0]` weight grid for a `LassoMaskLayer`.
    #[must_use]
    pub fn from_layer(
        base: Option<&BaseRgbPreview>,
        layer: &LassoMaskLayer,
        force_for_overlay: bool,
    ) -> Option<Self> {
        if !force_for_overlay && layer.is_neutral() {
            return None;
        }
        if !layer.has_geometry() {
            return layer.invert.then(|| Self {
                width: 1,
                height: 1,
                weights: Arc::new(vec![1.0]),
            });
        }

        let key = LassoCacheKey::for_layer(base, layer);

        let (width, height, weights) = lookup_or_compute_lasso_grid(key, || {
            if !layer.prompts.is_empty() || layer.points.len() >= 3 {
                if let Some(b) = base {
                    let (cal_rgb, sam_w, sam_h) = build_calibrated_srgb_for_sam(b, 512);
                    let segmenter = AneSamSegmenter::new();
                    if let Ok(sam_res) = segmenter.segment_prompts(
                        &cal_rgb,
                        sam_w,
                        sam_h,
                        &layer.prompts,
                        &layer.points,
                        Stage0Token {
                            photo_id: PhotoId(0),
                            epoch: Stage0Epoch(0),
                        },
                    ) {
                        let half_w = (layer.feather.clamp(0.02, 0.5) * 0.4).clamp(0.01, 0.30);
                        let weights: Vec<f32> = sam_res
                            .probabilities
                            .into_iter()
                            .map(|p| {
                                let shaped = lasso_smoothstep(0.35 - half_w, 0.35 + half_w, p);
                                if layer.invert {
                                    (1.0 - shaped).clamp(0.0, 1.0)
                                } else {
                                    shaped.clamp(0.0, 1.0)
                                }
                            })
                            .collect();
                        return (sam_res.width, sam_res.height, weights);
                    }
                }
            }
            const GRID_N: usize = 128;
            let weights = if layer.points.len() >= 3 {
                rraw_ai::rasterize_lasso_polygon(
                    &layer.points,
                    GRID_N,
                    GRID_N,
                    layer.feather,
                    layer.invert,
                )
            } else {
                return (1, 1, vec![if layer.invert { 1.0 } else { 0.0 }]);
            };
            (GRID_N, GRID_N, weights)
        });

        Some(Self {
            width,
            height,
            weights,
        })
    }

    /// Bilinearly samples precomputed weights at normalized `(u, v)` in `[0.0, 1.0]²`.
    #[inline]
    #[must_use]
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.weights.is_empty() {
            return 0.0;
        }
        if self.width == 1 && self.height == 1 {
            return self.weights[0].clamp(0.0, 1.0);
        }
        let w = self.width;
        let h = self.height;
        let fx = (u.clamp(0.0, 1.0) * (w as f32 - 1.0)).max(0.0);
        let fy = (v.clamp(0.0, 1.0) * (h as f32 - 1.0)).max(0.0);
        let x0 = (fx.floor() as usize).min(w - 1);
        let y0 = (fy.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let p00 = self.weights[y0 * w + x0];
        let p10 = self.weights[y0 * w + x1];
        let p01 = self.weights[y1 * w + x0];
        let p11 = self.weights[y1 * w + x1];
        let top = p00 + (p10 - p00) * tx;
        let bot = p01 + (p11 - p01) * tx;
        (top + (bot - top) * ty).clamp(0.0, 1.0)
    }
}

/// $O(1)$ bilinearly sampled `128×128` grid for a closed lasso polygon, cached across all vertices.
#[must_use]
pub fn sample_lasso_cached(points: &[[f32; 2]], u: f32, v: f32, feather: f32, invert: bool) -> f32 {
    if points.len() < 3 {
        return if invert { 1.0 } else { 0.0 };
    }
    const GRID_N: usize = 128;
    let key = LassoCacheKey::for_polygon(points, feather, invert);

    let (w, h, weights) = lookup_or_compute_lasso_grid(key, || {
        (
            GRID_N,
            GRID_N,
            rraw_ai::rasterize_lasso_polygon(points, GRID_N, GRID_N, feather, invert),
        )
    });
    PrecomputedLassoGrid {
        width: w,
        height: h,
        weights,
    }
    .sample(u, v)
}

/// Warps a 5-class `PersonMaskSet` from unwarped source space into post-geometry output space.
///
/// Returns `Cow::Borrowed(pm)` with zero allocation when `geom.is_identity_geom_base` is true.
#[must_use]
pub fn warp_person_masks<'a>(
    pm: &'a PersonMaskSet,
    geom: &super::pipeline::FrameGeometry,
) -> Cow<'a, PersonMaskSet> {
    if geom.is_identity_geom_base || pm.width == 0 || pm.height == 0 {
        return Cow::Borrowed(pm);
    }
    let w = pm.width;
    let h = pm.height;
    let len = w.saturating_mul(h);
    let mut face = vec![0.0_f32; len];
    let mut skin = vec![0.0_f32; len];
    let mut eyes = vec![0.0_f32; len];
    let mut hair = vec![0.0_f32; len];
    let mut clothing = vec![0.0_f32; len];
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;
    for sy in 0..h {
        let v_out = (sy as f32 + 0.5) * inv_h;
        for sx in 0..w {
            let u_out = (sx as f32 + 0.5) * inv_w;
            let (src_u, src_v) = geom.map_output_uv_to_source_uv(u_out, v_out);
            let idx = sy * w + sx;
            face[idx] = pm.sample_raw_bilinear(PersonRegion::Face, src_u, src_v);
            skin[idx] = pm.sample_raw_bilinear(PersonRegion::Skin, src_u, src_v);
            eyes[idx] = pm.sample_raw_bilinear(PersonRegion::Eyes, src_u, src_v);
            hair[idx] = pm.sample_raw_bilinear(PersonRegion::Hair, src_u, src_v);
            clothing[idx] = pm.sample_raw_bilinear(PersonRegion::Clothing, src_u, src_v);
        }
    }
    Cow::Owned(PersonMaskSet {
        width: w,
        height: h,
        face,
        skin,
        eyes,
        hair,
        clothing,
    })
}
