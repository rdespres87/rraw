#![forbid(unsafe_code)]

//! Reusable Stage 6 GPU workspace, bind-group cache, and precomputed/cached `LassoAi` rasterization.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use rraw_core::MaskKind;

use crate::context::GpuContext;
use crate::error::GpuError;
use crate::stage6::{
    ExtraMaskPass, GpuMaskData, SemanticMaskPass, Stage6IoBuffers, Stage6Params, Stage6Pipeline,
    Stage6UniformsGpu,
};

const STAGE6_LASSO_CACHE_CAP: usize = 16;

/// Precomputed single-channel `[0.0, 1.0]` probability weights for one `MaskKind::LassoAi` layer
/// (covering both SAM prompt inference and feathered polygon masks).
#[derive(Debug, Clone, Copy)]
pub struct PrecomputedLassoPlane<'a> {
    pub weights: &'a [f32],
    pub width: u32,
    pub height: u32,
}

/// Optional AI person (`ExtraMaskPass`) and precomputed `LassoAi` planes passed into Stage 6.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stage6MaskPasses<'a> {
    pub extra: Option<ExtraMaskPass<'a>>,
    pub precomputed_lasso: &'a [Option<PrecomputedLassoPlane<'a>>],
}

/// Bundled Stage 6 workspace dispatch arguments.
#[derive(Clone, Copy)]
pub struct Stage6DispatchArgs<'a> {
    pub io_tag: Option<u64>,
    pub params: &'a Stage6Params,
    pub semantic_pass: Option<SemanticMaskPass<'a>>,
    pub masks: Stage6MaskPasses<'a>,
}

pub(crate) struct CachedLassoPlane {
    key: u64,
    points_bits: Vec<[u32; 2]>,
    width: u32,
    height: u32,
    feather_bits: u32,
    invert: bool,
    weights: Vec<f32>,
}

struct CachedStage6BindGroup {
    bind_group: wgpu::BindGroup,
    io_tag: u64,
    masks_cap: usize,
    sem_cap: usize,
    extra_cap: usize,
}

/// Single-dispatch-per-submit reusable workspace eliminating per-frame Stage 6 GPU buffer
/// allocations, bind group creation, and redundant polygon rasterization.
#[derive(Default)]
pub struct Stage6Workspace {
    uniform_buffer: Option<wgpu::Buffer>,
    masks_buffer: Option<(usize, wgpu::Buffer)>,
    semantic_buffer: Option<(usize, wgpu::Buffer)>,
    extra_buffer: Option<(usize, wgpu::Buffer)>,
    bind_group: Option<CachedStage6BindGroup>,
    gpu_masks_scratch: Vec<GpuMaskData>,
    extra_planes_scratch: Vec<f32>,
    lasso_cache: Vec<CachedLassoPlane>,
}

impl Stage6Workspace {
    /// Creates an empty Stage 6 reusable workspace.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_storage_buffer(
        slot: &mut Option<(usize, wgpu::Buffer)>,
        device: &wgpu::Device,
        label: &str,
        needed_bytes: usize,
    ) -> (usize, bool) {
        let min_bytes = needed_bytes.max(16);
        let needs_alloc = slot.as_ref().is_none_or(|(cap, _)| *cap < min_bytes);
        if needs_alloc {
            let cap = min_bytes.next_power_of_two().max(256);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: cap as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            *slot = Some((cap, buf));
            (cap, true)
        } else {
            let cap = slot.as_ref().map_or(min_bytes, |(c, _)| *c);
            (cap, false)
        }
    }
}

impl Stage6Pipeline {
    /// Encodes Stage 6 compute dispatch using a reusable `Stage6Workspace` and optional
    /// precomputed `LassoAi` probability planes (for zero per-frame GPU buffer/bindgroup churn).
    ///
    /// Pass `dispatch.io_tag = Some(stable_id)` when `buffers.input`/`output` correspond to a
    /// known persistent buffer pair so the `BindGroup` itself is cached across frames.
    pub fn encode_with_workspace(
        &self,
        workspace: &mut Stage6Workspace,
        ctx: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        buffers: Stage6IoBuffers<'_>,
        dispatch: &Stage6DispatchArgs<'_>,
    ) -> Result<(), GpuError> {
        let (sem_slice, uniforms) = prepare_stage6_inputs(
            dispatch.params,
            dispatch.semantic_pass,
            dispatch.masks,
            Some(&mut workspace.lasso_cache),
            &mut workspace.gpu_masks_scratch,
            &mut workspace.extra_planes_scratch,
        )?;

        let device = ctx.device();
        let queue = ctx.queue();
        let mut rebuilt_any = false;
        if workspace.uniform_buffer.is_none() {
            workspace.uniform_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stage6_ws_uniform_buffer"),
                size: std::mem::size_of::<Stage6UniformsGpu>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            rebuilt_any = true;
        }

        let masks_bytes = workspace.gpu_masks_scratch.len() * std::mem::size_of::<GpuMaskData>();
        let (masks_cap, masks_new) = Stage6Workspace::ensure_storage_buffer(
            &mut workspace.masks_buffer,
            device,
            "stage6_ws_masks_buffer",
            masks_bytes,
        );
        let sem_bytes = std::mem::size_of_val(sem_slice);
        let (sem_cap, sem_new) = Stage6Workspace::ensure_storage_buffer(
            &mut workspace.semantic_buffer,
            device,
            "stage6_ws_semantic_buffer",
            sem_bytes,
        );
        let extra_bytes = std::mem::size_of_val(workspace.extra_planes_scratch.as_slice());
        let (extra_cap, extra_new) = Stage6Workspace::ensure_storage_buffer(
            &mut workspace.extra_buffer,
            device,
            "stage6_ws_extra_buffer",
            extra_bytes,
        );
        rebuilt_any |= masks_new || sem_new || extra_new;

        let (Some(uniform_buf), Some((_, masks_buf)), Some((_, sem_buf)), Some((_, extra_buf))) = (
            workspace.uniform_buffer.as_ref(),
            workspace.masks_buffer.as_ref(),
            workspace.semantic_buffer.as_ref(),
            workspace.extra_buffer.as_ref(),
        ) else {
            return Err(GpuError::BufferLengthMismatch {
                expected: 1,
                actual: 0,
            });
        };

        queue.write_buffer(uniform_buf, 0, bytemuck::bytes_of(&uniforms));
        queue.write_buffer(
            masks_buf,
            0,
            bytemuck::cast_slice(&workspace.gpu_masks_scratch),
        );
        queue.write_buffer(sem_buf, 0, bytemuck::cast_slice(sem_slice));
        queue.write_buffer(
            extra_buf,
            0,
            bytemuck::cast_slice(&workspace.extra_planes_scratch),
        );

        let can_reuse_bg = !rebuilt_any
            && dispatch.io_tag.is_some_and(|tag| {
                workspace.bind_group.as_ref().is_some_and(|cached| {
                    cached.io_tag == tag
                        && cached.masks_cap == masks_cap
                        && cached.sem_cap == sem_cap
                        && cached.extra_cap == extra_cap
                })
            });

        let workgroups_x = dispatch.params.width.div_ceil(16);
        let workgroups_y = dispatch.params.height.div_ceil(16);
        if !can_reuse_bg {
            let bind_group =
                self.create_bind_group(ctx, uniform_buf, masks_buf, buffers, sem_buf, extra_buf);
            if let Some(tag) = dispatch.io_tag {
                workspace.bind_group = Some(CachedStage6BindGroup {
                    bind_group,
                    io_tag: tag,
                    masks_cap,
                    sem_cap,
                    extra_cap,
                });
            } else {
                workspace.bind_group = None;
                let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("stage6_compute_pass"),
                    timestamp_writes: None,
                });
                compute_pass.set_pipeline(&self.pipeline);
                compute_pass.set_bind_group(0, &bind_group, &[]);
                compute_pass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
                return Ok(());
            }
        }

        let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("stage6_compute_pass"),
            timestamp_writes: None,
        });
        compute_pass.set_pipeline(&self.pipeline);
        if let Some(cached) = workspace.bind_group.as_ref() {
            compute_pass.set_bind_group(0, &cached.bind_group, &[]);
        }
        compute_pass.dispatch_workgroups(workgroups_x, workgroups_y, 1);

        Ok(())
    }
}

pub(crate) fn prepare_stage6_inputs<'a>(
    params: &Stage6Params,
    semantic_pass: Option<SemanticMaskPass<'a>>,
    mask_passes: Stage6MaskPasses<'_>,
    mut lasso_cache: Option<&mut Vec<CachedLassoPlane>>,
    gpu_masks: &mut Vec<GpuMaskData>,
    extra_planes: &mut Vec<f32>,
) -> Result<(&'a [f32], Stage6UniformsGpu), GpuError> {
    let (sem_slice, sem_width, sem_height) = if let Some(pass) = semantic_pass {
        pass.validate()?;
        (pass.rgba_probabilities, pass.width, pass.height)
    } else {
        (&[0.0_f32; 4][..], 1, 1)
    };

    extra_planes.clear();
    let (mut extra_width, mut extra_height, mut extra_plane_count) =
        if let Some(pass) = mask_passes.extra {
            pass.validate()?;
            extra_planes.extend_from_slice(pass.planes);
            (pass.width, pass.height, pass.plane_count)
        } else if let Some(first_plane) = mask_passes.precomputed_lasso.iter().flatten().next() {
            (first_plane.width.max(1), first_plane.height.max(1), 0_u32)
        } else {
            (
                params.width.clamp(1, 256),
                params.height.clamp(1, 256),
                0_u32,
            )
        };

    gpu_masks.clear();
    let mut lasso_ord = 0_usize;
    for mask in &params.masks.masks {
        if !mask.enabled {
            continue;
        }
        let mut gm = GpuMaskData {
            exposure_offset_ev: mask.exposure_offset_ev,
            opacity: mask.opacity.clamp(0.0, 1.0),
            temperature_shift: mask.temperature_shift,
            ..Default::default()
        };
        let invert_flag = if mask.invert { 1.0 } else { 0.0 };
        match &mask.kind {
            MaskKind::LinearGradient { start, end } => {
                gm.mask_type = 1;
                gm.param_vec0 = [start[0], start[1], end[0], end[1]];
                gm.param_vec1 = [0.0, invert_flag, mask.feather, 0.0];
            }
            MaskKind::RadialGradient {
                center,
                radius,
                rotation_deg,
            } => {
                gm.mask_type = 2;
                gm.param_vec0 = [center[0], center[1], radius[0], radius[1]];
                gm.param_vec1 = [rotation_deg.to_radians(), invert_flag, mask.feather, 0.0];
            }
            MaskKind::ParametricColor {
                luminance,
                chroma,
                hue_deg,
            } => {
                gm.mask_type = 3;
                if let Some(l) = luminance {
                    gm.param_vec0 = [l.min_val, l.max_val, l.feather, 1.0];
                }
                if let Some(c) = chroma {
                    gm.param_vec1 = [c.min_val, c.max_val, c.feather, 1.0];
                }
                if let Some(h) = hue_deg {
                    gm.param_vec2 = [h.min_val, h.max_val, h.feather, 1.0];
                }
            }
            MaskKind::SemanticAi {
                category,
                invert,
                feather,
            } => {
                gm.mask_type = 4;
                gm.param_vec0 = [
                    category.channel_index() as f32,
                    if *invert { 1.0 } else { 0.0 },
                    feather.clamp(0.02, 0.5),
                    0.0,
                ];
            }
            MaskKind::PersonAi {
                region,
                invert,
                feather,
            } => {
                gm.mask_type = 5;
                gm.param_vec0 = [
                    region.channel_index() as f32,
                    if *invert { 1.0 } else { 0.0 },
                    feather.clamp(0.02, 0.5),
                    1.0,
                ];
            }
            MaskKind::LassoAi {
                points,
                invert,
                feather,
                ..
            } => {
                let plane_idx = extra_plane_count;
                if let Some(Some(plane)) = mask_passes.precomputed_lasso.get(lasso_ord) {
                    append_resampled_plane_into(
                        plane.weights,
                        plane.width,
                        plane.height,
                        extra_width,
                        extra_height,
                        extra_planes,
                    );
                } else {
                    append_cached_or_rasterized_lasso(
                        points,
                        extra_width,
                        extra_height,
                        *feather,
                        *invert,
                        lasso_cache.as_deref_mut(),
                        extra_planes,
                    );
                }
                lasso_ord = lasso_ord.saturating_add(1);
                extra_plane_count = extra_plane_count.saturating_add(1);
                gm.mask_type = 5;
                gm.param_vec0 = [plane_idx as f32, 0.0, feather.clamp(0.02, 0.5), 0.0];
            }
        }
        apply_parametric_fields(mask, &mut gm);
        gpu_masks.push(gm);
    }

    let mask_count = gpu_masks.len() as u32;
    if gpu_masks.is_empty() {
        gpu_masks.push(GpuMaskData::default());
    }
    if extra_planes.is_empty() {
        extra_planes.push(0.0);
        extra_width = 1;
        extra_height = 1;
    }

    Ok((
        sem_slice,
        Stage6UniformsGpu {
            width: params.width,
            height: params.height,
            mask_count,
            sem_width,
            sem_height,
            extra_width,
            extra_height,
            extra_plane_count,
        },
    ))
}

fn apply_parametric_fields(mask: &rraw_core::GeometricMask, gm: &mut GpuMaskData) {
    if mask.parametric.is_active() {
        if let Some(l) = &mask.parametric.luminance {
            gm.param_luma = [l.min_val, l.max_val, l.feather, 1.0];
        }
        if let Some(c) = &mask.parametric.chroma {
            gm.param_chroma = [c.min_val, c.max_val, c.feather, 1.0];
        }
        if let Some(h) = &mask.parametric.hue_deg {
            gm.param_hue = [h.min_val, h.max_val, h.feather, 1.0];
        }
        let mode_flag = match mask.parametric.combine_mode {
            rraw_core::ParametricCombineMode::And => 0.0,
            rraw_core::ParametricCombineMode::Subtract => 1.0,
        };
        let invert_flag = if mask.invert { 1.0 } else { 0.0 };
        gm.param_mode = [mode_flag, 1.0, mask.blend_op.as_gpu_f32(), invert_flag];
    } else {
        let invert_flag = if mask.invert { 1.0 } else { 0.0 };
        gm.param_mode[2] = mask.blend_op.as_gpu_f32();
        gm.param_mode[3] = invert_flag;
    }
}

fn hash_lasso_plane(
    points: &[[f32; 2]],
    width: u32,
    height: u32,
    feather: f32,
    invert: bool,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    points.len().hash(&mut hasher);
    for p in points {
        p[0].to_bits().hash(&mut hasher);
        p[1].to_bits().hash(&mut hasher);
    }
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    feather.to_bits().hash(&mut hasher);
    invert.hash(&mut hasher);
    hasher.finish()
}

fn append_cached_or_rasterized_lasso(
    points: &[[f32; 2]],
    width: u32,
    height: u32,
    feather: f32,
    invert: bool,
    lasso_cache: Option<&mut Vec<CachedLassoPlane>>,
    out: &mut Vec<f32>,
) {
    let Some(cache) = lasso_cache else {
        rasterize_lasso_into(
            points,
            width as usize,
            height as usize,
            feather,
            invert,
            out,
        );
        return;
    };
    let key = hash_lasso_plane(points, width, height, feather, invert);
    let feather_bits = feather.to_bits();
    let matches_entry = |e: &CachedLassoPlane| -> bool {
        e.key == key
            && e.width == width
            && e.height == height
            && e.feather_bits == feather_bits
            && e.invert == invert
            && e.points_bits.len() == points.len()
            && e.points_bits
                .iter()
                .zip(points.iter())
                .all(|(a, b)| a[0] == b[0].to_bits() && a[1] == b[1].to_bits())
    };
    if let Some(pos) = cache.iter().position(matches_entry) {
        out.extend_from_slice(&cache[pos].weights);
        if pos + 1 < cache.len() {
            let entry = cache.remove(pos);
            cache.push(entry);
        }
        return;
    }
    let start = out.len();
    rasterize_lasso_into(
        points,
        width as usize,
        height as usize,
        feather,
        invert,
        out,
    );
    if cache.len() >= STAGE6_LASSO_CACHE_CAP {
        cache.remove(0);
    }
    cache.push(CachedLassoPlane {
        key,
        points_bits: points
            .iter()
            .map(|p| [p[0].to_bits(), p[1].to_bits()])
            .collect(),
        width,
        height,
        feather_bits,
        invert,
        weights: out[start..].to_vec(),
    });
}

fn append_resampled_plane_into(
    src: &[f32],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    dst: &mut Vec<f32>,
) {
    let (dw, dh, sw, sh) = (
        dst_w as usize,
        dst_h as usize,
        src_w as usize,
        src_h as usize,
    );
    if dw == 0 || dh == 0 {
        return;
    }
    let expected = sw.saturating_mul(sh);
    if sw == 0 || sh == 0 || src.len() < expected {
        dst.resize(dst.len() + dw.saturating_mul(dh), 0.0);
        return;
    }
    if sw == dw && sh == dh {
        dst.extend_from_slice(&src[..expected]);
        return;
    }
    dst.reserve(dw.saturating_mul(dh));
    let inv_dw = 1.0 / (dw as f32);
    let inv_dh = 1.0 / (dh as f32);
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * inv_dh * (sh as f32) - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * inv_dw * (sw as f32) - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let v00 = src[y0 * sw + x0];
            let v10 = src[y0 * sw + x1];
            let v01 = src[y1 * sw + x0];
            let v11 = src[y1 * sw + x1];
            let top = v00 + (v10 - v00) * tx;
            let bot = v01 + (v11 - v01) * tx;
            dst.push((top + (bot - top) * ty).clamp(0.0, 1.0));
        }
    }
}

fn rasterize_lasso_into(
    points: &[[f32; 2]],
    width: usize,
    height: usize,
    feather: f32,
    invert: bool,
    out: &mut Vec<f32>,
) {
    if width == 0 || height == 0 {
        return;
    }
    let outside_val = if invert { 1.0 } else { 0.0 };
    let base = out.len();
    out.resize(base + width.saturating_mul(height), outside_val);
    if points.len() < 3 {
        return;
    }

    let (inv_w, inv_h) = (1.0 / (width as f32), 1.0 / (height as f32));
    let f = feather.clamp(0.005, 0.5) * 0.15;
    let f_sq = f * f;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );
    for p in points {
        if !p[0].is_finite() || !p[1].is_finite() {
            return;
        }
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return;
    }
    let x_start = (((min_x - f) * width as f32) - 0.5).floor().max(0.0) as usize;
    let x_end =
        ((((max_x + f) * width as f32) - 0.5).ceil() + 1.0).clamp(0.0, width as f32) as usize;
    let y_start = (((min_y - f) * height as f32) - 0.5).floor().max(0.0) as usize;
    let y_end =
        ((((max_y + f) * height as f32) - 0.5).ceil() + 1.0).clamp(0.0, height as f32) as usize;

    for y in y_start..y_end.min(height) {
        let v = (y as f32 + 0.5) * inv_h;
        for x in x_start..x_end.min(width) {
            let u = (x as f32 + 0.5) * inv_w;
            out[base + y * width + x] = rasterize_lasso_pixel(points, u, v, f, f_sq, invert);
        }
    }
}

#[inline]
fn rasterize_lasso_pixel(
    points: &[[f32; 2]],
    u: f32,
    v: f32,
    f: f32,
    f_sq: f32,
    invert: bool,
) -> f32 {
    let n = points.len();
    let mut inside = false;
    let mut min_d_sq = f32::INFINITY;
    for i in 0..n {
        let j = (i + 1) % n;
        let (ax, ay) = (points[i][0], points[i][1]);
        let (bx, by) = (points[j][0], points[j][1]);
        if (ay > v) != (by > v) {
            let t = (v - ay) / (by - ay);
            if u < ax + t * (bx - ax) {
                inside = !inside;
            }
        }
        let dx = bx - ax;
        let dy = by - ay;
        let len_sq = dx * dx + dy * dy;
        let proj = if len_sq > 0.0 {
            ((u - ax) * dx + (v - ay) * dy) / len_sq
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let ddx = u - (ax + proj * dx);
        let ddy = v - (ay + proj * dy);
        let d_sq = ddx * ddx + ddy * ddy;
        if d_sq < min_d_sq {
            min_d_sq = d_sq;
        }
    }
    let s = if min_d_sq >= f_sq {
        if inside {
            1.0
        } else {
            0.0
        }
    } else {
        let d = min_d_sq.sqrt();
        let signed = if inside { d } else { -d };
        let t = ((signed + f) / (2.0 * f).max(1e-6)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    if invert {
        (1.0 - s).clamp(0.0, 1.0)
    } else {
        s.clamp(0.0, 1.0)
    }
}
