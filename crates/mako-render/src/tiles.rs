use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4};
use mako_assets::{Image, SheetRect, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH};

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::queue_gate::GatedQueue;
use crate::tile_glow::{GlowMesh, SEGMENT_PART};
use crate::tile_mesh::TileVertex;

const VERTEX_SIZE: u64 = std::mem::size_of::<TileVertex>() as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    extra: [f32; 4],
    origin: [f32; 4],
    glow: [[f32; 4]; 3],
}

struct Stream {
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    count: u32,
}

impl Stream {
    const fn new() -> Self {
        Self {
            buffer: None,
            capacity: 0,
            count: 0,
        }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        label: &str,
        vertices: &[TileVertex],
    ) {
        self.count = vertices.len() as u32;
        if vertices.is_empty() {
            return;
        }
        let bytes = bytemuck::cast_slice::<_, u8>(vertices);
        if self.buffer.is_none() || bytes.len() as u64 > self.capacity {
            let capacity = (bytes.len() as u64)
                .next_power_of_two()
                .max(VERTEX_SIZE * 1024);
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity = capacity;
        }
        if let Some(buffer) = &self.buffer {
            queue.write_buffer(buffer, 0, bytes);
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let (Some(buffer), true) = (&self.buffer, self.count > 0) {
            pass.set_vertex_buffer(0, buffer.slice(..self.count as u64 * VERTEX_SIZE));
            pass.draw(0..self.count, 0..1);
        }
    }
}

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    beam: wgpu::RenderPipeline,
    haze: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    stars: wgpu::RenderPipeline,
}

pub struct TileRenderer {
    pipelines: Deferred<Pipelines>,
    bind_group: wgpu::BindGroup,
    sheet: wgpu::Texture,
    fog: wgpu::Buffer,
    statics: Stream,
    dynamics: Stream,
    beams: Stream,
    portal_sky: Stream,
    portal_stars: Stream,
    glow_textures: [[f32; 4]; 3],
    /// The integer block all tile vertices are relative to (`StaticMesh::origin`).
    origin: IVec3,
}

impl TileRenderer {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tile entity sheet"),
            size: wgpu::Extent3d {
                width: TILE_SHEET_WIDTH,
                height: TILE_SHEET_HEIGHT,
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
            label: Some("tile entity sheet"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let fog = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile fog"),
            size: std::mem::size_of::<FogUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile entities"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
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
                uniform_entry(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile entities"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms
                        .binding(Slot::Tiles, std::mem::size_of::<FrameUniform>() as u64),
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
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tile entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("tiles.wgsl"));
                let make = |label, vertex, fragment, blend, depth_write, cull_mode| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(wgpu::VertexBufferLayout {
                                array_stride: VERTEX_SIZE,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &wgpu::vertex_attr_array![
                                    0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2
                                ],
                            })],
                        },
                        primitive: wgpu::PrimitiveState {
                            cull_mode,
                            ..Default::default()
                        },
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: depth_format,
                            depth_write_enabled: Some(depth_write),
                            depth_compare: Some(wgpu::CompareFunction::LessEqual),
                            stencil: Default::default(),
                            bias: Default::default(),
                        }),
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some(fragment),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: color_format,
                                blend,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let opaque = make("tile entities", "vs_main", "fs_main", None, true, None);
                let beam = make("beacon beams", "vs_glow", "fs_beam", None, true, None);
                let haze = make(
                    "haze of beacon beams",
                    "vs_glow",
                    "fs_beam",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                    None,
                );
                let sum = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                let back = Some(wgpu::Face::Back);
                let sky = make("end portals", "vs_glow", "fs_portal_sky", None, true, back);
                let stars = make(
                    "stars of end portals",
                    "vs_glow",
                    "fs_portal_stars",
                    Some(wgpu::BlendState {
                        color: sum,
                        alpha: sum,
                    }),
                    true,
                    back,
                );
                Pipelines {
                    opaque,
                    beam,
                    haze,
                    sky,
                    stars,
                }
            })
        };
        Self {
            pipelines,
            bind_group,
            sheet,
            fog,
            statics: Stream::new(),
            dynamics: Stream::new(),
            beams: Stream::new(),
            portal_sky: Stream::new(),
            portal_stars: Stream::new(),
            glow_textures: [[0.0; 4]; 3],
            origin: IVec3::ZERO,
        }
    }

    pub fn set_sheet(&self, queue: &GatedQueue, image: &Image) -> bool {
        if image.width != TILE_SHEET_WIDTH
            || image.height != TILE_SHEET_HEIGHT
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_region(&self, queue: &GatedQueue, rect: SheetRect, image: &Image) -> bool {
        if image.width != rect.width
            || image.height != rect.height
            || rect.x + rect.width > TILE_SHEET_WIDTH
            || rect.y + rect.height > TILE_SHEET_HEIGHT
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: rect.x,
                    y: rect.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.fog, 0, bytemuck::bytes_of(fog));
    }

    /// Uploads the static tile mesh. Its vertices, and those of every
    /// dynamic upload after it, are relative to `origin`.
    pub fn upload_static(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        opaque: &[TileVertex],
        origin: IVec3,
    ) {
        self.origin = origin;
        self.statics.upload(device, queue, "tile entities", opaque);
    }

    pub fn upload_dynamic(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        vertices: &[TileVertex],
    ) {
        self.dynamics
            .upload(device, queue, "animated tile entities", vertices);
    }

    pub fn upload_glow(&mut self, device: &wgpu::Device, queue: &GatedQueue, glow: &GlowMesh) {
        self.glow_textures = glow.textures;
        self.beams
            .upload(device, queue, "beacon beams", &glow.beams);
        self.portal_sky
            .upload(device, queue, "end portals", &glow.sky);
        self.portal_stars
            .upload(device, queue, "stars of end portals", &glow.stars);
    }

    fn is_empty(&self) -> bool {
        let streams = [&self.statics, &self.dynamics, &self.beams, &self.portal_sky];
        streams.iter().all(|stream| stream.count == 0)
    }

    pub fn prepare(
        &self,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        light: [f32; 4],
        extra: [f32; 4],
    ) {
        if self.is_empty() {
            return;
        }
        let uniform = FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            light,
            extra,
            origin: uniforms.offset(self.origin).extend(0.0).to_array(),
            glow: self.glow_textures,
        };
        uniforms.set(Slot::Tiles, bytemuck::bytes_of(&uniform));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        for (pipeline, streams) in [
            (&self.pipelines.opaque, &[&self.statics, &self.dynamics][..]),
            (&self.pipelines.sky, &[&self.portal_sky]),
            (&self.pipelines.stars, &[&self.portal_stars]),
        ] {
            pass.set_pipeline(pipeline);
            for stream in streams {
                stream.draw(pass);
            }
        }
        self.draw_beams(pass);
    }

    /// Each segment lies over the haze of those below it.
    fn draw_beams(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(buffer) = self.beams.buffer.as_ref().filter(|_| self.beams.count > 0) else {
            return;
        };
        pass.set_vertex_buffer(0, buffer.slice(..));
        for start in (0..self.beams.count).step_by(2 * SEGMENT_PART as usize) {
            pass.set_pipeline(&self.pipelines.beam);
            pass.draw(start..start + SEGMENT_PART, 0..1);
            pass.set_pipeline(&self.pipelines.haze);
            pass.draw(start + SEGMENT_PART..start + 2 * SEGMENT_PART, 0..1);
        }
    }
}
