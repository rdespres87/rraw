#![forbid(unsafe_code)]

//! Fused Stages 5 → 6 → 7 GPU compute execution sharing device-resident ping-pong buffers
//! with a single `CommandEncoder` submission and a single final readback.

use std::sync::mpsc;

use crate::context::GpuContext;
use crate::error::GpuError;
use crate::spot::{SpotParams, SpotPipeline};
use crate::stage5::{Stage5Params, Stage5Pipeline};
use crate::stage6::{
    ExtraMaskPass, SemanticMaskPass, Stage6IoBuffers, Stage6Params, Stage6Pipeline,
};
use crate::stage6_workspace::{Stage6DispatchArgs, Stage6MaskPasses, Stage6Workspace};
use crate::stage7::{Stage7IoBuffers, Stage7Params, Stage7Pipeline};

/// Request describing a fused (optional Spots →) Stages 5 → 6 → 7 preview execution on GPU.
#[derive(Clone, Copy)]
pub struct FusedPreviewRequest<'a> {
    pub linear_rgb: &'a [f32],
    pub stage_spots: Option<(&'a SpotPipeline, &'a SpotParams)>,
    pub stage5: Option<&'a Stage5Params>,
    pub stage6: Option<(&'a Stage6Params, Option<SemanticMaskPass<'a>>)>,
    pub stage7: Stage7Params,
}

/// Output of a fused Stages 5 → 6 → 7 GPU execution.
#[derive(Debug, Clone)]
pub struct FusedPreviewOutput {
    pub drt_rgb: Vec<f32>,
    pub histogram_lum: Vec<u32>,
    pub has_clipping: bool,
    pub vectorscope: Vec<u32>,
}

/// Validates fused preview buffer lengths and stage dimension consistency.
fn validate_fused_request(req: &FusedPreviewRequest<'_>) -> Result<usize, GpuError> {
    let count = (req.stage7.width as usize)
        .checked_mul(req.stage7.height as usize)
        .and_then(|px| px.checked_mul(3))
        .ok_or(GpuError::BufferLengthMismatch {
            expected: usize::MAX,
            actual: req.linear_rgb.len(),
        })?;
    if req.linear_rgb.len() != count {
        return Err(GpuError::BufferLengthMismatch {
            expected: count,
            actual: req.linear_rgb.len(),
        });
    }
    if let Some(s5) = req.stage5 {
        if s5.width != req.stage7.width || s5.height != req.stage7.height {
            return Err(GpuError::BufferLengthMismatch {
                expected: count,
                actual: (s5.width as usize)
                    .saturating_mul(s5.height as usize)
                    .saturating_mul(3),
            });
        }
    }
    if let Some((s6, _)) = req.stage6 {
        if s6.width != req.stage7.width || s6.height != req.stage7.height {
            return Err(GpuError::BufferLengthMismatch {
                expected: count,
                actual: (s6.width as usize)
                    .saturating_mul(s6.height as usize)
                    .saturating_mul(3),
            });
        }
    }
    Ok(count)
}

/// Maps all three staging buffers in one device poll and copies out the final results.
fn map_and_readback_fused(
    ctx: &GpuContext,
    staging_output: &wgpu::Buffer,
    staging_hist: &wgpu::Buffer,
    staging_clip: &wgpu::Buffer,
    staging_vectorscope: &wgpu::Buffer,
) -> Result<FusedPreviewOutput, GpuError> {
    let out_slice = staging_output.slice(..);
    let hist_slice = staging_hist.slice(..);
    let clip_slice = staging_clip.slice(..);
    let vs_slice = staging_vectorscope.slice(..);

    let (tx_out, rx_out) = mpsc::channel();
    let (tx_hist, rx_hist) = mpsc::channel();
    let (tx_clip, rx_clip) = mpsc::channel();
    let (tx_vs, rx_vs) = mpsc::channel();

    out_slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx_out.send(res);
    });
    hist_slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx_hist.send(res);
    });
    clip_slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx_clip.send(res);
    });
    vs_slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx_vs.send(res);
    });

    let _ = ctx.device().poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });

    rx_out
        .recv()
        .map_err(|e| GpuError::BufferMapFailed(e.to_string()))?
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    rx_hist
        .recv()
        .map_err(|e| GpuError::BufferMapFailed(e.to_string()))?
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    rx_clip
        .recv()
        .map_err(|e| GpuError::BufferMapFailed(e.to_string()))?
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    rx_vs
        .recv()
        .map_err(|e| GpuError::BufferMapFailed(e.to_string()))?
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;

    let out_mapped = out_slice
        .get_mapped_range()
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    let hist_mapped = hist_slice
        .get_mapped_range()
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    let clip_mapped = clip_slice
        .get_mapped_range()
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    let vs_mapped = vs_slice
        .get_mapped_range()
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;

    let drt_rgb: Vec<f32> = bytemuck::cast_slice(&out_mapped).to_vec();
    let histogram_lum: Vec<u32> = bytemuck::cast_slice(&hist_mapped).to_vec();
    let clip_vals: &[u32] = bytemuck::cast_slice(&clip_mapped);
    let has_clipping = clip_vals.first().is_some_and(|&v| v > 0);
    let vectorscope: Vec<u32> = bytemuck::cast_slice(&vs_mapped).to_vec();

    drop(out_mapped);
    drop(hist_mapped);
    drop(clip_mapped);
    drop(vs_mapped);

    staging_output.unmap();
    staging_hist.unmap();
    staging_clip.unmap();
    staging_vectorscope.unmap();

    Ok(FusedPreviewOutput {
        drt_rgb,
        histogram_lum,
        has_clipping,
        vectorscope,
    })
}

/// Persistent GPU ping-pong and readback buffers cached across interactive drags.
#[derive(Default)]
pub struct FusedWorkspace {
    inner: Option<FusedBuffers>,
    buffers_gen: u64,
    stage6_ws: Stage6Workspace,
}

struct FusedBuffers {
    pixel_bytes: u64,
    buf_a: wgpu::Buffer,
    buf_b: wgpu::Buffer,
    hist_buffer: wgpu::Buffer,
    clip_buffer: wgpu::Buffer,
    vs_buffer: wgpu::Buffer,
    staging_output: wgpu::Buffer,
    staging_hist: wgpu::Buffer,
    staging_clip: wgpu::Buffer,
    staging_vs: wgpu::Buffer,
}

fn create_fused_buf(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

impl FusedWorkspace {
    /// Creates a new empty workspace.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_buffers(&mut self, ctx: &GpuContext, pixel_bytes: u64) {
        if self
            .inner
            .as_ref()
            .is_some_and(|b| b.pixel_bytes != pixel_bytes)
        {
            self.inner = None;
        }
        if self.inner.is_none() {
            self.buffers_gen = self.buffers_gen.wrapping_add(1).max(1);
            let d = ctx.device();
            let s = wgpu::BufferUsages::STORAGE;
            let cd = wgpu::BufferUsages::COPY_DST;
            let cs = wgpu::BufferUsages::COPY_SRC;
            let mr = wgpu::BufferUsages::MAP_READ;
            let hist_bytes = (256 * std::mem::size_of::<u32>()) as u64;
            let clip_bytes = std::mem::size_of::<u32>() as u64;
            let vs_bytes = (4096 * std::mem::size_of::<u32>()) as u64;
            self.inner = Some(FusedBuffers {
                pixel_bytes,
                buf_a: create_fused_buf(d, "fused_rgb_buf_a", pixel_bytes, s | cd | cs),
                buf_b: create_fused_buf(d, "fused_rgb_buf_b", pixel_bytes, s | cs),
                hist_buffer: create_fused_buf(d, "fused_hist_buffer", hist_bytes, s | cd | cs),
                clip_buffer: create_fused_buf(d, "fused_clip_buffer", clip_bytes, s | cd | cs),
                vs_buffer: create_fused_buf(d, "fused_vectorscope_buffer", vs_bytes, s | cd | cs),
                staging_output: create_fused_buf(d, "fused_staging_output", pixel_bytes, mr | cd),
                staging_hist: create_fused_buf(d, "fused_staging_hist", hist_bytes, mr | cd),
                staging_clip: create_fused_buf(d, "fused_staging_clip", clip_bytes, mr | cd),
                staging_vs: create_fused_buf(d, "fused_staging_vectorscope", vs_bytes, mr | cd),
            });
        }
    }
}

/// Executes optional Stage 5 (curves / 3D CLUT), optional Stage 6 (local & AI semantic masks),
/// and Stage 7 (AgX DRT & scopes) in one GPU command submission using a reusable `FusedWorkspace`.
pub fn execute_stages5_to_7_fused_with_workspace(
    workspace: &mut FusedWorkspace,
    ctx: &GpuContext,
    stage5: &Stage5Pipeline,
    stage6: &Stage6Pipeline,
    stage7: &Stage7Pipeline,
    req: &FusedPreviewRequest<'_>,
) -> Result<FusedPreviewOutput, GpuError> {
    execute_stages5_to_7_fused_with_masks(workspace, ctx, stage5, stage6, stage7, req, None)
}

/// Executes fused Stages 5 → 6 → 7 with optional `ExtraMaskPass` (`PersonAi` / `LassoAi` planes).
pub fn execute_stages5_to_7_fused_with_masks(
    workspace: &mut FusedWorkspace,
    ctx: &GpuContext,
    stage5: &Stage5Pipeline,
    stage6: &Stage6Pipeline,
    stage7: &Stage7Pipeline,
    req: &FusedPreviewRequest<'_>,
    stage6_extra: Option<ExtraMaskPass<'_>>,
) -> Result<FusedPreviewOutput, GpuError> {
    execute_stages5_to_7_fused_with_lasso(
        workspace,
        ctx,
        stage5,
        stage6,
        stage7,
        req,
        Stage6MaskPasses {
            extra: stage6_extra,
            precomputed_lasso: &[],
        },
    )
}

/// Executes fused Stages 5 → 6 → 7 with optional `ExtraMaskPass` and precomputed `LassoAi` planes,
/// reusing Stage 6 buffers and bind groups across frames via `FusedWorkspace`.
pub fn execute_stages5_to_7_fused_with_lasso(
    workspace: &mut FusedWorkspace,
    ctx: &GpuContext,
    stage5: &Stage5Pipeline,
    stage6: &Stage6Pipeline,
    stage7: &Stage7Pipeline,
    req: &FusedPreviewRequest<'_>,
    stage6_masks: Stage6MaskPasses<'_>,
) -> Result<FusedPreviewOutput, GpuError> {
    let count = validate_fused_request(req)?;
    if count == 0 {
        return Ok(FusedPreviewOutput {
            drt_rgb: Vec::new(),
            histogram_lum: vec![0_u32; 256],
            has_clipping: false,
            vectorscope: vec![0_u32; 4096],
        });
    }

    let pixel_bytes = count
        .checked_mul(std::mem::size_of::<f32>())
        .and_then(|b| u64::try_from(b).ok())
        .ok_or(GpuError::BufferLengthMismatch {
            expected: usize::MAX,
            actual: count,
        })?;
    let hist_bytes = (256 * std::mem::size_of::<u32>()) as u64;
    let clip_bytes = std::mem::size_of::<u32>() as u64;
    let vs_bytes = (4096 * std::mem::size_of::<u32>()) as u64;

    workspace.ensure_buffers(ctx, pixel_bytes);
    let (Some(bufs), bufs_gen, stage6_ws) = (
        workspace.inner.as_ref(),
        workspace.buffers_gen,
        &mut workspace.stage6_ws,
    ) else {
        return Err(GpuError::BufferLengthMismatch {
            expected: 1,
            actual: 0,
        });
    };

    let hist_zeros = [0_u32; 256];
    let clip_zeros = [0_u32; 1];
    let vs_zeros = [0_u32; 4096];
    ctx.queue()
        .write_buffer(&bufs.buf_a, 0, bytemuck::cast_slice(req.linear_rgb));
    ctx.queue()
        .write_buffer(&bufs.hist_buffer, 0, bytemuck::cast_slice(&hist_zeros));
    ctx.queue()
        .write_buffer(&bufs.clip_buffer, 0, bytemuck::cast_slice(&clip_zeros));
    ctx.queue()
        .write_buffer(&bufs.vs_buffer, 0, bytemuck::cast_slice(&vs_zeros));

    let mut encoder = ctx
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fused_stages5_to_7_encoder"),
        });

    let mut active_is_b = false;

    if let Some((spot_pipe, spot_params)) = req.stage_spots {
        spot_pipe.encode_into(ctx, &mut encoder, &bufs.buf_a, &bufs.buf_b, spot_params)?;
        active_is_b = true;
    }

    if let Some(s5) = req.stage5 {
        let (in_buf, out_buf) = if active_is_b {
            (&bufs.buf_b, &bufs.buf_a)
        } else {
            (&bufs.buf_a, &bufs.buf_b)
        };
        stage5.encode_into(ctx, &mut encoder, in_buf, out_buf, s5);
        active_is_b = !active_is_b;
    }

    if let Some((s6, sem)) = req.stage6 {
        let (in_buf, out_buf) = if active_is_b {
            (&bufs.buf_b, &bufs.buf_a)
        } else {
            (&bufs.buf_a, &bufs.buf_b)
        };
        let io_tag = (bufs_gen << 1) | u64::from(active_is_b);
        stage6.encode_with_workspace(
            stage6_ws,
            ctx,
            &mut encoder,
            Stage6IoBuffers {
                input: in_buf,
                output: out_buf,
            },
            &Stage6DispatchArgs {
                io_tag: Some(io_tag),
                params: s6,
                semantic_pass: sem,
                masks: stage6_masks,
            },
        )?;
        active_is_b = !active_is_b;
    }

    let (stage7_in, stage7_out) = if active_is_b {
        (&bufs.buf_b, &bufs.buf_a)
    } else {
        (&bufs.buf_a, &bufs.buf_b)
    };
    stage7.encode_into(
        ctx,
        &mut encoder,
        Stage7IoBuffers {
            input: stage7_in,
            output: stage7_out,
            histogram: &bufs.hist_buffer,
            clipping: &bufs.clip_buffer,
            vectorscope: &bufs.vs_buffer,
        },
        &req.stage7,
    );

    encoder.copy_buffer_to_buffer(stage7_out, 0, &bufs.staging_output, 0, pixel_bytes);
    encoder.copy_buffer_to_buffer(&bufs.hist_buffer, 0, &bufs.staging_hist, 0, hist_bytes);
    encoder.copy_buffer_to_buffer(&bufs.clip_buffer, 0, &bufs.staging_clip, 0, clip_bytes);
    encoder.copy_buffer_to_buffer(&bufs.vs_buffer, 0, &bufs.staging_vs, 0, vs_bytes);

    ctx.queue().submit(Some(encoder.finish()));

    map_and_readback_fused(
        ctx,
        &bufs.staging_output,
        &bufs.staging_hist,
        &bufs.staging_clip,
        &bufs.staging_vs,
    )
}

/// Executes optional Stage 5 (curves / 3D CLUT), optional Stage 6 (local & AI semantic masks),
/// and Stage 7 (AgX DRT & scopes) in one GPU command submission with zero intermediate readbacks.
pub fn execute_stages5_to_7_fused(
    ctx: &GpuContext,
    stage5: &Stage5Pipeline,
    stage6: &Stage6Pipeline,
    stage7: &Stage7Pipeline,
    req: &FusedPreviewRequest<'_>,
) -> Result<FusedPreviewOutput, GpuError> {
    let mut workspace = FusedWorkspace::new();
    execute_stages5_to_7_fused_with_workspace(&mut workspace, ctx, stage5, stage6, stage7, req)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rraw_color::ColorLut3d;
    use rraw_core::{GeometricMask, MaskKind, Stage6MasksParams};

    use super::*;

    #[test]
    fn fused_stages5_to_7_matches_sequential_execution_and_shares_arc_clut(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Ok(ctx) = GpuContext::new_headless() else {
            return Ok(());
        };
        let stage5 = Stage5Pipeline::new(&ctx)?;
        let stage6 = Stage6Pipeline::new(&ctx)?;
        let stage7 = Stage7Pipeline::new(&ctx)?;

        let width = 8_u32;
        let height = 8_u32;
        let mut linear = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                linear.push(x as f32 / (width - 1) as f32 * 1.4);
                linear.push(y as f32 / (height - 1) as f32 * 0.9);
                linear.push(0.35);
            }
        }

        let clut = Arc::new(ColorLut3d::identity(9)?);
        let s5_params =
            Stage5Params::new(width, height, 0, 0, 0.0).with_clut_3d_arc(Arc::clone(&clut), 0.75);
        assert_eq!(Arc::strong_count(&clut), 2);

        let mut masks = Stage6MasksParams::default();
        masks.masks.push(GeometricMask {
            id: "fused_mask".to_string(),
            kind: MaskKind::LinearGradient {
                start: [0.0, 0.0],
                end: [1.0, 1.0],
            },
            exposure_offset_ev: 0.35,
            opacity: 0.8,
            invert: false,
            feather: 0.4,
            temperature_shift: 10.0,
            enabled: true,
            parametric: Default::default(),
            blend_op: Default::default(),
        });
        let s6_params = Stage6Params {
            width,
            height,
            masks,
        };
        let s7_params = Stage7Params {
            width,
            height,
            headroom: 4.0,
        };

        let seq_s5 = stage5.execute(&ctx, &linear, &s5_params)?;
        let seq_s6 = stage6.execute_with_semantics(&ctx, &seq_s5, &s6_params, None)?;
        let (seq_s7, seq_hist, seq_clip) = stage7.execute(&ctx, &seq_s6, &s7_params)?;

        let req = FusedPreviewRequest {
            linear_rgb: &linear,
            stage_spots: None,
            stage5: Some(&s5_params),
            stage6: Some((&s6_params, None)),
            stage7: s7_params,
        };
        let fused = execute_stages5_to_7_fused(&ctx, &stage5, &stage6, &stage7, &req)?;

        assert_eq!(fused.drt_rgb.len(), seq_s7.len());
        for (a, b) in fused.drt_rgb.iter().zip(seq_s7.iter()) {
            assert!((a - b).abs() < 1e-6, "fused mismatch: {a} vs {b}");
        }
        assert_eq!(fused.histogram_lum, seq_hist);
        assert_eq!(fused.has_clipping, seq_clip);
        assert_eq!(fused.vectorscope.len(), 4096);
        assert_eq!(fused.vectorscope.iter().sum::<u32>(), width * height);
        Ok(())
    }
}
