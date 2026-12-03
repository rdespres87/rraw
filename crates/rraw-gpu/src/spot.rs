//! Pre-Stage-5 GPU spot healing and cloning compute pipeline.

use bytemuck::{Pod, Zeroable};
use rraw_core::{SpotMode, SpotPatch};
use wgpu::util::DeviceExt;

use crate::context::GpuContext;
use crate::error::GpuError;

/// GPU uniform block for the spot-heal compute pass.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpotUniforms {
    width: u32,
    height: u32,
    spot_count: u32,
    _pad: u32,
}

/// Per-spot patch data uploaded to the GPU.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuSpotPatch {
    target_u: f32,
    target_v: f32,
    source_u: f32,
    source_v: f32,
    radius: f32,
    feather: f32,
    mode: u32,
    _pad: u32,
}

/// CPU-side parameters for a pre-Stage-5 spot-heal pass.
#[derive(Debug, Clone)]
pub struct SpotParams {
    pub width: u32,
    pub height: u32,
    pub spots: Vec<SpotPatch>,
}

/// WGPU compute pipeline for non-destructive spot healing and cloning.
pub struct SpotPipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl SpotPipeline {
    /// Creates the spot-heal compute pipeline.
    pub fn new(ctx: &GpuContext) -> Result<Self, GpuError> {
        let device = ctx.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spot_heal_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/spot_heal.wgsl").into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spot_heal_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("spot_heal_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("spot_heal_pipeline"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        Ok(Self {
            pipeline,
            bind_group_layout,
        })
    }

    /// Encodes a spot-heal dispatch into the given command encoder.
    pub fn encode_into(
        &self,
        ctx: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Buffer,
        output: &wgpu::Buffer,
        params: &SpotParams,
    ) -> Result<(), GpuError> {
        let mut spots: Vec<GpuSpotPatch> = params
            .spots
            .iter()
            .filter(|s| s.enabled)
            .take(64)
            .map(|s| GpuSpotPatch {
                target_u: s.target_uv[0],
                target_v: s.target_uv[1],
                source_u: s.source_uv[0],
                source_v: s.source_uv[1],
                radius: s.radius,
                feather: s.feather,
                mode: match s.mode {
                    SpotMode::Heal => 0,
                    SpotMode::Clone => 1,
                    SpotMode::AiInpaint => 2,
                },
                _pad: 0,
            })
            .collect();

        let spot_count = u32::try_from(spots.len()).unwrap_or(64);
        if spots.is_empty() {
            spots.push(GpuSpotPatch::zeroed());
        }

        let uniforms = SpotUniforms {
            width: params.width,
            height: params.height,
            spot_count,
            _pad: 0,
        };

        let uniform_buf = ctx
            .device()
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("spot_uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });

        let spots_buf = ctx
            .device()
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("spot_patches"),
                contents: bytemuck::cast_slice(&spots),
                usage: wgpu::BufferUsages::STORAGE,
            });

        let bind_group = ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spot_heal_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: spots_buf.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("spot_heal_pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(params.width.div_ceil(16), params.height.div_ceil(16), 1);
        Ok(())
    }
}
