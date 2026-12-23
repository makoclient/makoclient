//! Draws the clouds of 1.8.9 with the card.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mako_assets::Image;

use crate::classic_clouds::{Mesh, Vertex, mesh, place};
use crate::classic_sky::fog_params;
use crate::clouds::ALPHA;
use crate::daylight::Environment;
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::queue_gate::GatedQueue;
use crate::sky::body_texture;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniform {
    view_proj: [[f32; 4]; 4],
    color: [f32; 4],
    fog: [f32; 4],
    /// Then how far the picture is moved along x.
    offset: [f32; 4],
    /// The fog, then how far the picture is moved along z.
    range: [f32; 4],
}

pub(crate) struct Painter {
    mesh: Mesh,
    vertices: wgpu::Buffer,
    group: wgpu::BindGroup,
    depth: wgpu::RenderPipeline,
    fancy: wgpu::RenderPipeline,
    fast: wgpu::RenderPipeline,
    parts: [Range<u32>; 3],
    is_fancy: bool,
}

impl Painter {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: wgpu::BindingResource<'_>,
        formats: [wgpu::TextureFormat; 2],
        image: &Image,
    ) -> Self {
        let mesh = mesh();
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("1.8.9 clouds"),
            size: std::mem::size_of_val(mesh.vertices.as_slice()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&mesh.vertices));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("1.8.9 clouds"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            ..Default::default()
        });
        let view = body_texture(device, queue, "1.8.9 clouds", image);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("1.8.9 clouds"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("1.8.9 clouds"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms,
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let make = |color, writes_depth| pipeline(device, &layout, formats, color, writes_depth);
        Self {
            mesh,
            vertices,
            group,
            depth: make(false, true),
            fancy: make(true, false),
            fast: make(true, true),
            parts: [0..0, 0..0, 0..0],
            is_fancy: true,
        }
    }

    pub const UNIFORM_SIZE: u64 = std::mem::size_of::<Uniform>() as u64;

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        eye: Vec3,
        env: &Environment,
        ticks: f64,
        fancy: bool,
    ) {
        let drop = Vec3::from(env.sky_drop);
        let place = place(eye + drop, ticks, fancy);
        self.is_fancy = fancy;
        self.parts = self.mesh.parts(place.offset.y, fancy);
        let offset = place.offset + drop;
        let [start, end, density, _] = fog_params(env.shape, env);
        let uniform = Uniform {
            view_proj: (*view_proj * Mat4::from_translation(eye - uniforms.origin()))
                .to_cols_array_2d(),
            color: [env.clouds[0], env.clouds[1], env.clouds[2], ALPHA],
            fog: [env.fog[0], env.fog[1], env.fog[2], 0.0],
            offset: [offset.x, offset.y, offset.z, place.uv[0]],
            range: [start, end, density, place.uv[1]],
        };
        uniforms.set(Slot::Clouds, bytemuck::bytes_of(&uniform));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        let steps: &[_] = if self.is_fancy {
            &[&self.depth, &self.fancy]
        } else {
            &[&self.fast]
        };
        for pipeline in steps {
            pass.set_pipeline(pipeline);
            for part in &self.parts {
                if !part.is_empty() {
                    pass.draw(part.clone(), 0..1);
                }
            }
        }
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    [color_format, depth_format]: [wgpu::TextureFormat; 2],
    color: bool,
    writes_depth: bool,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("classic_clouds.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("1.8.9 clouds"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("1.8.9 clouds"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x2],
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(writes_depth),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(if color { "fs_main" } else { "fs_depth" }),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: if color {
                    wgpu::ColorWrites::ALL
                } else {
                    wgpu::ColorWrites::empty()
                },
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
