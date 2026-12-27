//! Draws pushed and falling blocks: meshes of single blocks from [`crate::mesher::Mesher::mesh_alone`], moved by
//! parts of a block. They use the buffers of the terrain behind the entries of its sections.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use mako_world::SectionPos;

use crate::mesher::SectionMesh;
use crate::queue_gate::GatedQueue;
use crate::vertex::PackedVertex;

pub const MAX_MOVING: u32 = 1024;
pub const MOVING_TINTS: u32 = 4 * MAX_MOVING;
const VERTEX_SIZE: u64 = size_of::<PackedVertex>() as u64;

pub struct MovingBlock<'a> {
    pub section: SectionPos,
    pub mesh: &'a SectionMesh,
    pub shift: Vec3,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    slot: u32,
    shift: [f32; 3],
}

const INSTANCE: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![1 => Uint32, 2 => Float32x3];

struct Draw {
    first: u32,
    count: u32,
}

/// What the terrain shares: where its buffers have room for the moving blocks.
pub struct Shared<'a> {
    pub origins: &'a wgpu::Buffer,
    pub first_slot: u32,
    pub palettes: &'a wgpu::Buffer,
    pub first_tint: u32,
}

pub struct MovingRenderer {
    vertices: Option<wgpu::Buffer>,
    instances: wgpu::Buffer,
    draws: Vec<Draw>,
}

impl MovingRenderer {
    pub fn pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        (color, depth): (wgpu::TextureFormat, wgpu::TextureFormat),
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("moving blocks"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_moving"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_SIZE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32x3],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE,
                    }),
                ],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_moving"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            vertices: None,
            instances: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("moving block places"),
                size: u64::from(MAX_MOVING) * size_of::<Instance>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            draws: Vec::new(),
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        shared: &Shared<'_>,
        blocks: &[MovingBlock<'_>],
    ) {
        self.draws.clear();
        if blocks.is_empty() {
            return;
        }
        let (mut vertices, mut instances) = (Vec::new(), Vec::new());
        let (mut origins, mut tints) = (Vec::new(), Vec::new());
        for block in blocks.iter().take(MAX_MOVING as usize) {
            if tints.len() + block.mesh.tints.len() > MOVING_TINTS as usize {
                break;
            }
            let SectionPos { x, y, z } = block.section;
            let tint = shared.first_tint + tints.len() as u32;
            origins.push([x * 16, y * 16, z * 16, tint as i32]);
            tints.extend_from_slice(&block.mesh.tints);
            instances.push(Instance {
                slot: shared.first_slot + instances.len() as u32,
                shift: block.shift.to_array(),
            });
            self.draws.push(Draw {
                first: vertices.len() as u32,
                count: block.mesh.vertices.len() as u32,
            });
            vertices.extend_from_slice(&block.mesh.vertices);
        }
        let size = vertices.len() as u64 * VERTEX_SIZE;
        if self.vertices.as_ref().is_none_or(|b| b.size() < size) {
            self.vertices = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("moving blocks"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.vertices {
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&vertices));
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
        queue.write_buffer(
            shared.origins,
            u64::from(shared.first_slot) * 16,
            bytemuck::cast_slice(&origins),
        );
        queue.write_buffer(
            shared.palettes,
            u64::from(shared.first_tint) * 4,
            bytemuck::cast_slice(&tints),
        );
    }

    /// Expects the bind group and the quad indices of the terrain.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        let Some(vertices) = self.vertices.as_ref().filter(|_| !self.draws.is_empty()) else {
            return;
        };
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_vertex_buffer(1, self.instances.slice(..));
        pass.set_pipeline(pipeline);
        for (number, draw) in (0..).zip(&self.draws) {
            let indices = 0..draw.count / 4 * 6;
            pass.draw_indexed(indices, draw.first as i32, number..number + 1);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }
}
