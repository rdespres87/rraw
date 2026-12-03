//! GPU compute pipelines for linear `ACEScg` HDR bracketing merge and panorama stitching.

use std::sync::mpsc;

use bytemuck::{Pod, Zeroable};
use rraw_color::{
    estimate_subpixel_shift, invert_homography_3x3, luma_acescg, HdrBracketFrame, HdrMergeConfig,
    HdrMergeResult, PanoStitchConfig, PanoTile,
};
use wgpu::util::DeviceExt;

use crate::context::GpuContext;
use crate::error::GpuError;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrMergeUniforms {
    width: u32,
    height: u32,
    frame_count: u32,
    ref_idx: u32,
    ghost_threshold: f32,
    min_ev: f32,
    max_ev: f32,
    _pad: f32,
    ev_offsets: [[f32; 4]; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PanoTileUniforms {
    canvas_width: u32,
    canvas_height: u32,
    tile_width: u32,
    tile_height: u32,
    feather_px: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    inv_h_row0: [f32; 4],
    inv_h_row1: [f32; 4],
    inv_h_row2: [f32; 4],
}

fn create_merge_pipeline(
    ctx: &GpuContext,
    label: &str,
    wgsl: &str,
) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
    let device = ctx.device();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    (pipeline, bind_group_layout)
}

fn rgb_to_rgba_vec(rgb: &[f32]) -> Vec<[f32; 4]> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .map(|px| [px[0], px[1], px[2], 1.0])
        .collect()
}

fn readback_rgba_f32(
    ctx: &GpuContext,
    src_buf: &wgpu::Buffer,
    pixel_count: usize,
) -> Result<Vec<[f32; 4]>, GpuError> {
    let byte_size = (pixel_count * std::mem::size_of::<[f32; 4]>()) as u64;
    let staging = ctx.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("merge_readback_staging"),
        size: byte_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = ctx
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("merge_readback_encoder"),
        });
    encoder.copy_buffer_to_buffer(src_buf, 0, &staging, 0, byte_size);
    ctx.queue().submit(Some(encoder.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = ctx.device().poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    rx.recv()
        .map_err(|e| GpuError::BufferMapFailed(e.to_string()))?
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|e| GpuError::BufferMapFailed(format!("{e:?}")))?;
    let out: Vec<[f32; 4]> = bytemuck::cast_slice(&mapped).to_vec();
    drop(mapped);
    staging.unmap();
    Ok(out)
}

fn compute_norm_luma(rgb: &[f32], ev: f32) -> Vec<f32> {
    let scale = 2.0_f32.powf(-ev);
    rgb.as_chunks::<3>()
        .0
        .iter()
        .map(|px| luma_acescg([px[0], px[1], px[2]]) * scale)
        .collect()
}

/// GPU compute pipeline for linear `ACEScg` HDR bracketing merge.
pub struct HdrMergePipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl HdrMergePipeline {
    /// Compiles and initializes the HDR merge compute pipeline.
    pub fn new(ctx: &GpuContext) -> Result<Self, GpuError> {
        let (pipeline, bind_group_layout) =
            create_merge_pipeline(ctx, "hdr_merge", include_str!("shaders/hdr_merge.wgsl"));
        Ok(Self {
            pipeline,
            bind_group_layout,
        })
    }

    /// Merges up to 8 exposure-bracketed `ACEScg` frames on the GPU.
    pub fn merge_frames(
        &self,
        ctx: &GpuContext,
        frames: &[HdrBracketFrame<'_>],
        config: &HdrMergeConfig,
    ) -> Result<HdrMergeResult, GpuError> {
        if frames.is_empty() || frames.len() > 8 {
            return Err(GpuError::InvalidDimensions {
                width: 0,
                height: 0,
            });
        }
        let w = frames[0].width;
        let h = frames[0].height;
        if w == 0 || h == 0 {
            return Err(GpuError::InvalidDimensions {
                width: w as u32,
                height: h as u32,
            });
        }
        let expected = w * h * 3;
        for f in frames {
            if f.width != w || f.height != h {
                return Err(GpuError::InvalidDimensions {
                    width: f.width as u32,
                    height: f.height as u32,
                });
            }
            if f.acescg_rgb.len() != expected {
                return Err(GpuError::BufferLengthMismatch {
                    expected,
                    actual: f.acescg_rgb.len(),
                });
            }
        }

        let ref_idx = frames
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.ev_offset.abs().total_cmp(&b.1.ev_offset.abs()))
            .map_or(0, |(i, _)| i);
        let min_ev = frames
            .iter()
            .map(|f| f.ev_offset)
            .min_by(f32::total_cmp)
            .unwrap_or(0.0);
        let max_ev = frames
            .iter()
            .map(|f| f.ev_offset)
            .max_by(f32::total_cmp)
            .unwrap_or(0.0);

        let ref_luma = compute_norm_luma(frames[ref_idx].acescg_rgb, frames[ref_idx].ev_offset);
        let mut aligned_offsets = Vec::with_capacity(frames.len());
        let mut ev_offsets = [[0.0_f32; 4]; 8];
        let mut packed_frames = Vec::with_capacity(w * h * frames.len());

        for (i, f) in frames.iter().enumerate() {
            let shift = if i == ref_idx {
                [0.0, 0.0]
            } else {
                let norm = compute_norm_luma(f.acescg_rgb, f.ev_offset);
                estimate_subpixel_shift(&ref_luma, &norm, w, h, config.align_radius)
            };
            aligned_offsets.push(shift);
            ev_offsets[i] = [f.ev_offset, shift[0], shift[1], 0.0];
            packed_frames.extend(rgb_to_rgba_vec(f.acescg_rgb));
        }

        let uniforms = HdrMergeUniforms {
            width: w as u32,
            height: h as u32,
            frame_count: frames.len() as u32,
            ref_idx: ref_idx as u32,
            ghost_threshold: config.ghost_threshold,
            min_ev,
            max_ev,
            _pad: 0.0,
            ev_offsets,
        };

        let device = ctx.device();
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hdr_merge_uniforms"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let input_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hdr_merge_input"),
            contents: bytemuck::cast_slice(&packed_frames),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let pixel_count = w * h;
        let out_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hdr_merge_output"),
            size: (pixel_count * std::mem::size_of::<[f32; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hdr_merge_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: input_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: out_buf.as_entire_binding(),
                },
            ],
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("hdr_merge_encoder"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hdr_merge_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups((w as u32).div_ceil(16), (h as u32).div_ceil(16), 1);
        }
        ctx.queue().submit(Some(encoder.finish()));

        let rgba = readback_rgba_f32(ctx, &out_buf, pixel_count)?;
        let mut acescg_rgb = Vec::with_capacity(pixel_count * 3);
        for px in rgba {
            acescg_rgb.extend_from_slice(&[px[0], px[1], px[2]]);
        }

        Ok(HdrMergeResult {
            width: w,
            height: h,
            acescg_rgb,
            aligned_offsets,
            ghost_ratio: 0.0,
        })
    }
}

/// GPU compute pipeline for linear `ACEScg` panorama homography stitching.
pub struct PanoStitchPipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl PanoStitchPipeline {
    /// Compiles and initializes the panorama stitch compute pipeline.
    pub fn new(ctx: &GpuContext) -> Result<Self, GpuError> {
        let (pipeline, bind_group_layout) =
            create_merge_pipeline(ctx, "pano_stitch", include_str!("shaders/pano_stitch.wgsl"));
        Ok(Self {
            pipeline,
            bind_group_layout,
        })
    }

    /// Stitches multiple `ACEScg` tiles onto a panorama canvas on the GPU.
    pub fn stitch_tiles(
        &self,
        ctx: &GpuContext,
        tiles: &[PanoTile<'_>],
        config: &PanoStitchConfig,
    ) -> Result<Vec<f32>, GpuError> {
        let cw = config.canvas_width;
        let ch = config.canvas_height;
        if tiles.is_empty() || cw == 0 || ch == 0 {
            return Err(GpuError::InvalidDimensions {
                width: cw as u32,
                height: ch as u32,
            });
        }
        let pixel_count = cw * ch;
        let device = ctx.device();
        let zero_rgba = vec![[0.0_f32; 4]; pixel_count];
        let accum_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("pano_accum"),
            contents: bytemuck::cast_slice(&zero_rgba),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });

        for tile in tiles {
            if tile.width == 0 || tile.height == 0 {
                return Err(GpuError::InvalidDimensions {
                    width: tile.width as u32,
                    height: tile.height as u32,
                });
            }
            let expected = tile.width * tile.height * 3;
            if tile.acescg_rgb.len() != expected {
                return Err(GpuError::BufferLengthMismatch {
                    expected,
                    actual: tile.acescg_rgb.len(),
                });
            }

            let inv = invert_homography_3x3(&tile.homography_to_canvas);
            let uniforms = PanoTileUniforms {
                canvas_width: cw as u32,
                canvas_height: ch as u32,
                tile_width: tile.width as u32,
                tile_height: tile.height as u32,
                feather_px: config.feather_px,
                _pad0: 0.0,
                _pad1: 0.0,
                _pad2: 0.0,
                inv_h_row0: [inv[0], inv[1], inv[2], 0.0],
                inv_h_row1: [inv[3], inv[4], inv[5], 0.0],
                inv_h_row2: [inv[6], inv[7], inv[8], 0.0],
            };
            let tile_rgba = rgb_to_rgba_vec(tile.acescg_rgb);
            let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("pano_uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let tile_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("pano_tile"),
                contents: bytemuck::cast_slice(&tile_rgba),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pano_bg"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: tile_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: accum_buf.as_entire_binding(),
                    },
                ],
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pano_encoder"),
            });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pano_pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.dispatch_workgroups((cw as u32).div_ceil(16), (ch as u32).div_ceil(16), 1);
            }
            ctx.queue().submit(Some(encoder.finish()));
        }

        let rgba = readback_rgba_f32(ctx, &accum_buf, pixel_count)?;
        let mut out = Vec::with_capacity(pixel_count * 3);
        for px in rgba {
            let w = px[3];
            if w > 1e-6 {
                out.extend_from_slice(&[px[0] / w, px[1] / w, px[2] / w]);
            } else {
                out.extend_from_slice(&[0.0, 0.0, 0.0]);
            }
        }
        Ok(out)
    }
}
