//! v774 entity pass: mob and player models drawn from a 2048x2048 sheet of
//! 128x128 texture cells. Vertex colors carry directional shading, brightness
//! and the hurt tint, so the shader stays a plain textured-quad pass.

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::daylight::FogUniform;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, VIEW_UNIFORM_SIZE};
use crate::player_model::entity_shade;
use crate::queue_gate::GatedQueue;

use super::mob_models::MobQuad;

pub const SHEET_SIZE: u32 = 2048;
pub const CELL_SIZE: u32 = 128;
pub const SHEET_SLOTS: u16 = (SHEET_SIZE / CELL_SIZE) as u16 * (SHEET_SIZE / CELL_SIZE) as u16;

const VERTEX_SIZE: usize = std::mem::size_of::<EntityVertex>();

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct EntityVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

fn cell_origin(slot: u16) -> [u32; 2] {
    let columns = SHEET_SIZE / CELL_SIZE;
    let slot = u32::from(slot) % (columns * columns);
    [slot % columns * CELL_SIZE, slot / columns * CELL_SIZE]
}

pub fn sheet_uv(slot: u16, tex_size: [u32; 2], uv: [f32; 2]) -> [f32; 2] {
    let [ox, oy] = cell_origin(slot);
    [
        (ox as f32 + uv[0] * tex_size[0] as f32) / SHEET_SIZE as f32,
        (oy as f32 + uv[1] * tex_size[1] as f32) / SHEET_SIZE as f32,
    ]
}

fn vertex_color(normal: Vec3, brightness: f32, hurt: bool, tint: [f32; 3]) -> [f32; 4] {
    let shade = entity_shade(normal) * brightness;
    let gb = if hurt { HURT_TINT_GB } else { 1.0 };
    [
        shade * tint[0],
        shade * gb * tint[1],
        shade * gb * tint[2],
        1.0,
    ]
}

const HURT_TINT_GB: f32 = 0.7;

#[derive(Debug, Default)]
pub struct EntityMeshV774 {
    vertices: Vec<EntityVertex>,
    indices: Vec<u32>,
    origin: IVec3,
}

impl EntityMeshV774 {
    /// Sets the integer block the positions pushed into this mesh are
    /// relative to (zero means absolute world positions).
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn quad_count(&self) -> usize {
        self.indices.len() / 6
    }

    pub fn push(
        &mut self,
        quads: &[MobQuad],
        overlay: bool,
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
        hurt: bool,
    ) {
        self.push_tinted(quads, overlay, slot, tex_size, brightness, hurt, [1.0; 3]);
    }

    /// Like [`Self::push`], with the texture multiplied by `tint` (dyed leather).
    #[allow(clippy::too_many_arguments)]
    pub fn push_tinted(
        &mut self,
        quads: &[MobQuad],
        overlay: bool,
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
        hurt: bool,
        tint: [f32; 3],
    ) {
        for quad in quads {
            if quad.overlay != overlay || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let color = vertex_color(quad.normal, brightness, hurt, tint);
            let base = self.vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color,
                });
            }
            self.indices
                .extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
        }
    }

    #[cfg(test)]
    pub fn vertices(&self) -> &[EntityVertex] {
        &self.vertices
    }
}

struct Batch {
    vertices: Option<ArenaSlice>,
    indices: Option<ArenaSlice>,
    index_count: u32,
}

impl Batch {
    const EMPTY: Self = Self {
        vertices: None,
        indices: None,
        index_count: 0,
    };

    fn prepare(&mut self, arena: &mut FrameArena, mesh: &EntityMeshV774) {
        *self = Self::EMPTY;
        let vertices = arena.reserve((mesh.vertices.len() * VERTEX_SIZE) as u64);
        let indices = arena.reserve((mesh.indices.len() * 4) as u64);
        let (Some(vertices), Some(indices)) = (vertices, indices) else {
            return;
        };
        arena.write(&vertices, 0, bytemuck::cast_slice(&mesh.vertices));
        arena.write(&indices, 0, bytemuck::cast_slice(&mesh.indices));
        self.vertices = Some(vertices);
        self.indices = Some(indices);
        self.index_count = mesh.indices.len() as u32;
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.index_count == 0 {
            return;
        }
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return;
        };
        pass.set_vertex_buffer(0, vertices.slice());
        pass.set_index_buffer(indices.slice(), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

pub struct EntitiesV774 {
    pipeline: wgpu::RenderPipeline,
    hand_pipeline: wgpu::RenderPipeline,
    sheet: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    hand_bind_group: wgpu::BindGroup,
    fog: wgpu::Buffer,
    world: Batch,
    hand: Batch,
}

impl EntitiesV774 {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("v774 entity sheet"),
            size: wgpu::Extent3d {
                width: SHEET_SIZE,
                height: SHEET_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = sheet.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("v774 entity sheet"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("v774 entities"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("v774 entities"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let hand_fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("v774 hand"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = |slot: Slot, fog: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("v774 entities"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(slot, VIEW_UNIFORM_SIZE),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: fog.as_entire_binding(),
                    },
                ],
            })
        };
        let bind_group = bind(Slot::EntitiesV774, &fog);
        let hand_bind_group = bind(Slot::HandV774, &hand_fog);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("v774 entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("entities.wgsl"));
        let pipeline = |cull_mode: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("v774 entities"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_SIZE as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3, 1 => Float32x2, 2 => Float32x4
                        ],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            pipeline: pipeline(Some(wgpu::Face::Back)),
            hand_pipeline: pipeline(None),
            sheet,
            bind_group,
            hand_bind_group,
            fog,
            world: Batch::EMPTY,
            hand: Batch::EMPTY,
        }
    }

    pub fn write_texture(
        &self,
        queue: &GatedQueue,
        slot: u16,
        tex_size: [u32; 2],
        rgba: &[u8],
    ) -> bool {
        if slot >= SHEET_SLOTS
            || tex_size[0] > CELL_SIZE
            || tex_size[1] > CELL_SIZE
            || tex_size[0] == 0
            || tex_size[1] == 0
            || rgba.len() != tex_size[0] as usize * tex_size[1] as usize * 4
        {
            return false;
        }
        let [ox, oy] = cell_origin(slot);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d { x: ox, y: oy, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(tex_size[0] * 4),
                rows_per_image: Some(tex_size[1]),
            },
            wgpu::Extent3d {
                width: tex_size[0],
                height: tex_size[1],
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.fog, 0, bytemuck::bytes_of(fog));
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        mesh: &EntityMeshV774,
    ) {
        self.world = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(
            Slot::EntitiesV774,
            view_proj,
            uniforms.offset(mesh.origin()),
        );
        self.world.prepare(arena, mesh);
    }

    /// Prepares the first-person hand. Its vertices are in view space, so
    /// `projection` is the hand projection alone.
    pub fn prepare_hand(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        projection: &Mat4,
        mesh: &EntityMeshV774,
    ) {
        self.hand = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(Slot::HandV774, projection, Vec3::ZERO);
        self.hand.prepare(arena, mesh);
    }

    pub fn has_hand(&self) -> bool {
        self.hand.index_count > 0
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.world.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        self.world.draw(pass);
    }

    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.hand.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.hand_pipeline);
        pass.set_bind_group(0, &self.hand_bind_group, &[]);
        self.hand.draw(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop_device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    #[test]
    fn pipeline_builds_and_texture_writes_validate_on_a_gpu_less_device() {
        let (device, queue) = noop_device();
        let gate = std::sync::Arc::new(crate::queue_gate::Gate::default());
        let queue = GatedQueue::new(queue, gate);
        let uniforms = FrameUniforms::new(&device);
        let pass = EntitiesV774::new(
            &device,
            &uniforms,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Depth32Float,
        );
        let rgba = vec![255u8; 64 * 64 * 4];
        assert!(pass.write_texture(&queue, 0, [64, 64], &rgba));
        assert!(pass.write_texture(&queue, SHEET_SLOTS - 1, [64, 64], &rgba));
        assert!(!pass.write_texture(&queue, SHEET_SLOTS, [64, 64], &rgba));
        assert!(!pass.write_texture(&queue, 0, [256, 64], &rgba));
        assert!(!pass.write_texture(&queue, 0, [64, 64], &rgba[..100]));
        assert!(!pass.write_texture(&queue, 0, [0, 64], &rgba));

        let mut uniforms = uniforms;
        let mut arena = FrameArena::new(&device);
        let mut pass = pass;
        let mesh = EntityMeshV774::default();
        pass.prepare(&mut uniforms, &mut arena, &Mat4::IDENTITY, &mesh);
        let mut mesh = mesh;
        let model = &crate::v774::mob_models::MOB_MODELS[0];
        let quads = model.quads(&crate::v774::mob_models::MobPose::default());
        mesh.push(&quads, false, 0, model.tex_size, 1.0, false);
        pass.prepare(&mut uniforms, &mut arena, &Mat4::IDENTITY, &mesh);
        assert!(pass.world.index_count > 0);
    }

    #[test]
    fn sheet_uv_maps_cells_and_texel_ranges() {
        assert_eq!(sheet_uv(0, [64, 64], [0.0, 0.0]), [0.0, 0.0]);
        let size = SHEET_SIZE as f32;
        let columns = (SHEET_SIZE / CELL_SIZE) as u16;
        assert_eq!(
            sheet_uv(0, [64, 64], [1.0, 1.0]),
            [64.0 / size, 64.0 / size]
        );
        let top_right = sheet_uv(columns - 1, [128, 128], [1.0, 0.0]);
        assert_eq!(top_right, [1.0, 0.0]);
        let second_row = sheet_uv(columns, [64, 64], [0.0, 1.0]);
        assert_eq!(second_row, [0.0, (128.0 + 64.0) / size]);
    }

    #[test]
    fn hurt_tint_keeps_red_and_dims_green_blue() {
        let normal = Vec3::Y;
        let plain = vertex_color(normal, 1.0, false, [1.0; 3]);
        let hurt = vertex_color(normal, 1.0, true, [1.0; 3]);
        assert_eq!(plain[0], plain[1]);
        assert_eq!(hurt[0], plain[0]);
        assert!(hurt[1] < plain[1] && hurt[2] < plain[2]);
    }

    #[test]
    fn a_tint_multiplies_each_channel() {
        let plain = vertex_color(Vec3::Y, 1.0, false, [1.0; 3]);
        let dyed = vertex_color(Vec3::Y, 1.0, false, [0.5, 0.25, 1.0]);
        assert_eq!(dyed, [plain[0] * 0.5, plain[1] * 0.25, plain[2], 1.0]);
    }

    #[test]
    fn mesh_push_emits_four_vertices_and_six_indices_per_quad() {
        let model = &crate::v774::mob_models::MOB_MODELS[0];
        let pose = crate::v774::mob_models::MobPose::default();
        let quads = model.quads(&pose);
        let mut mesh = EntityMeshV774::default();
        let base_count = quads.iter().filter(|q| !q.overlay).count();
        mesh.push(&quads, false, 3, model.tex_size, 1.0, false);
        assert_eq!(mesh.quad_count(), base_count);
        assert_eq!(mesh.vertices().len(), base_count * 4);
        for v in mesh.vertices() {
            assert!(v.uv[0] >= 0.0 && v.uv[0] <= 1.0 && v.uv[1] >= 0.0 && v.uv[1] <= 1.0);
            let cell_x = v.uv[0] * SHEET_SIZE as f32 / CELL_SIZE as f32;
            let cell_y = v.uv[1] * SHEET_SIZE as f32 / CELL_SIZE as f32;
            assert!((3.0..4.0).contains(&cell_x), "{:?}", v.uv);
            assert!((0.0..1.0).contains(&cell_y), "{:?}", v.uv);
        }
        mesh.clear();
        assert!(mesh.is_empty());
        mesh.push(&quads, false, 3, model.tex_size, 1.0, false);
        assert_eq!(mesh.quad_count(), base_count);
    }
}
