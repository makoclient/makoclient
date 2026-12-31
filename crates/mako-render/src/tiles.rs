use std::ops::Range;
use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{Image, SheetRect, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH, tile_banner_rect};
use wgpu::util::DeviceExt;

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::frustum::Frustum;
use crate::queue_gate::GatedQueue;
use crate::tile_mesh::{StaticMesh, TileVertex};

const VERTEX_SIZE: u64 = std::mem::size_of::<TileVertex>() as u64;
const QUAD_SIZE: u64 = 4 * VERTEX_SIZE;
/// The most quads one draw can hold with 16-bit indices. Index 65,535 stays unused: Metal reads it
/// as the end of a primitive.
const MAX_DRAW_QUADS: u32 = 16_383;
const MIN_INDEX_QUADS: u32 = 256;
const MIN_STREAM_BYTES: u64 = 16 * 1024;
const CLUSTER_QUADS: u32 = 512;
/// A bit more than the regions the static mesh is sorted by, for what hangs over an edge.
const CLUSTER_EXTENT: f32 = 36.0;
const MAX_STATIC_WRITES: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    extra: [f32; 4],
    origin: [f32; 4],
}

/// The shared index list, two triangles per quad.
#[derive(Default)]
struct Indices {
    buffer: Option<wgpu::Buffer>,
    quads: u32,
}

fn quad_indices(quads: u32) -> Vec<u16> {
    (0..quads)
        .flat_map(|quad| [0, 1, 2, 0, 2, 3].map(|corner| (quad * 4 + corner) as u16))
        .collect()
}

impl Indices {
    fn reserve(&mut self, device: &wgpu::Device, quads: u32) {
        if quads == 0 || quads.min(MAX_DRAW_QUADS) <= self.quads {
            return;
        }
        let quads = quads
            .min(MAX_DRAW_QUADS)
            .next_power_of_two()
            .clamp(MIN_INDEX_QUADS, MAX_DRAW_QUADS);
        self.buffer = Some(
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tile quad indices"),
                contents: bytemuck::cast_slice(&quad_indices(quads)),
                usage: wgpu::BufferUsages::INDEX,
            }),
        );
        self.quads = quads;
    }
}

/// Splits a run of quads into draws that 16-bit indices can reach: the first quad and how many.
fn draws(run: Range<u32>) -> impl Iterator<Item = (u32, u32)> {
    let end = run.end;
    run.step_by(MAX_DRAW_QUADS as usize)
        .map(move |first| (first, (end - first).min(MAX_DRAW_QUADS)))
}

fn draw_quads(pass: &mut wgpu::RenderPass<'_>, run: Range<u32>) {
    for (first, quads) in draws(run) {
        pass.draw_indexed(0..quads * 6, (first * 4) as i32, 0..1);
    }
}

pub(crate) const TILE_VERTICES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x2, 2 => Unorm16x4, 3 => Unorm16x2
    ],
};

pub(crate) const TILE_NORMALS: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<[f32; 4]>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![4 => Float32x4],
};

/// The normals of a vertex stream, one per vertex, only while a shader pack runs.
#[derive(Default)]
struct Normals {
    buffer: Option<wgpu::Buffer>,
    quads: u32,
}

impl Normals {
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        label: &str,
        normals: &[[f32; 4]],
    ) {
        self.quads = (normals.len() / 4) as u32;
        let bytes: &[u8] = bytemuck::cast_slice(normals);
        if bytes.is_empty() {
            return;
        }
        let len = bytes.len() as u64;
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size() < len)
        {
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: len.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.buffer {
            queue.write_buffer(buffer, 0, bytes);
        }
    }

    /// `false` if these are not the normals of a stream of `quads` quads, which then must not be
    /// drawn with them.
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, quads: u32) -> bool {
        let Some(buffer) = self
            .buffer
            .as_ref()
            .filter(|_| self.quads == quads && quads > 0)
        else {
            return false;
        };
        let len = u64::from(quads) * 4 * TILE_NORMALS.array_stride;
        pass.set_vertex_buffer(1, buffer.slice(..len));
        true
    }
}

#[derive(Default)]
struct Stream {
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    quads: u32,
}

/// The size of the buffer for `len` bytes: the present one while it fits and is not mostly empty.
fn stream_capacity(present: u64, len: u64) -> u64 {
    let roomy = (4 * len).max(2 * MIN_STREAM_BYTES);
    if (len..=roomy).contains(&present) {
        return present;
    }
    (len + len / 4)
        .next_multiple_of(QUAD_SIZE)
        .max(MIN_STREAM_BYTES)
}

impl Stream {
    /// Makes room for the quads. `false` when that took a new, empty buffer.
    fn reserve(&mut self, device: &wgpu::Device, label: &str, quads: usize) -> bool {
        self.quads = quads as u32;
        let len = quads as u64 * QUAD_SIZE;
        if len == 0 {
            return true;
        }
        let capacity = stream_capacity(self.capacity, len);
        if self.buffer.is_some() && capacity == self.capacity {
            return true;
        }
        self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        self.capacity = capacity;
        false
    }

    fn write(&self, queue: &GatedQueue, vertices: &[TileVertex], run: Range<u32>) {
        let quads = run.start as usize * 4..run.end as usize * 4;
        if let Some(buffer) = &self.buffer
            && !quads.is_empty()
        {
            let bytes = bytemuck::cast_slice::<_, u8>(&vertices[quads]);
            queue.write_buffer(buffer, u64::from(run.start) * QUAD_SIZE, bytes);
        }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        label: &str,
        vertices: &[TileVertex],
    ) {
        self.reserve(device, label, vertices.len() / 4);
        self.write(queue, vertices, 0..self.quads);
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, runs: &[Range<u32>]) {
        if let (Some(buffer), true) = (&self.buffer, self.quads > 0) {
            pass.set_vertex_buffer(0, buffer.slice(..u64::from(self.quads) * QUAD_SIZE));
            for run in runs {
                draw_quads(pass, run.clone());
            }
        }
    }

    fn draw_all(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw(pass, std::slice::from_ref(&(0..self.quads)));
    }
}

/// Neighbouring quads of the static mesh, culled and uploaded together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cluster {
    first: u32,
    quads: u32,
    min: Vec3,
    max: Vec3,
    hash: u64,
}

fn hash_quad(hash: u64, quad: &[TileVertex; 4]) -> u64 {
    bytemuck::cast_slice::<TileVertex, u8>(quad)
        .as_chunks::<8>()
        .0
        .iter()
        .fold(hash, |hash, word| {
            (hash.rotate_left(5) ^ u64::from_ne_bytes(*word)).wrapping_mul(0x517c_c1b7_2722_0a95)
        })
}

pub(crate) fn clusters(vertices: &[TileVertex]) -> Vec<Cluster> {
    let mut out: Vec<Cluster> = Vec::new();
    for (index, quad) in vertices.as_chunks::<4>().0.iter().enumerate() {
        let corners = quad.map(|vertex| Vec3::from_array(vertex.position));
        let min = corners[1..].iter().fold(corners[0], |a, b| a.min(*b));
        let max = corners[1..].iter().fold(corners[0], |a, b| a.max(*b));
        if let Some(last) = out.last_mut()
            && last.quads < CLUSTER_QUADS
        {
            let (low, high) = (last.min.min(min), last.max.max(max));
            if (high - low).max_element() <= CLUSTER_EXTENT {
                last.quads += 1;
                (last.min, last.max) = (low, high);
                last.hash = hash_quad(last.hash, quad);
                continue;
            }
        }
        out.push(Cluster {
            first: index as u32,
            quads: 1,
            min,
            max,
            hash: hash_quad(0, quad),
        });
    }
    out
}

fn push_run(runs: &mut Vec<Range<u32>>, cluster: &Cluster) {
    let end = cluster.first + cluster.quads;
    match runs.last_mut() {
        Some(run) if run.end == cluster.first => run.end = end,
        _ => runs.push(cluster.first..end),
    }
}

/// The quads of `new` that a buffer holding `old` does not have yet.
fn changed(old: &[Cluster], new: &[Cluster]) -> Vec<Range<u32>> {
    let key = |cluster: &Cluster| (cluster.first, cluster.quads, cluster.hash);
    let mut runs: Vec<Range<u32>> = Vec::new();
    for (index, cluster) in new.iter().enumerate() {
        if old.get(index).map(key) != Some(key(cluster)) {
            push_run(&mut runs, cluster);
        }
    }
    if runs.len() > MAX_STATIC_WRITES {
        let end = runs[runs.len() - 1].end;
        runs.truncate(1);
        runs[0].end = end;
    }
    runs
}

/// The mesh of all block entities at rest, drawn only where the camera looks.
#[derive(Default)]
struct Statics {
    stream: Stream,
    clusters: Vec<Cluster>,
    visible: Vec<Range<u32>>,
}

impl Statics {
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        vertices: &[TileVertex],
        clusters: Vec<Cluster>,
    ) {
        let kept = self
            .stream
            .reserve(device, "tile entities", vertices.len() / 4);
        if !kept {
            self.clusters.clear();
        }
        for run in changed(&self.clusters, &clusters) {
            self.stream.write(queue, vertices, run);
        }
        self.clusters = clusters;
        self.visible.clear();
    }

    /// `offset` is what the shader subtracts from the vertices.
    fn cull(&mut self, frustum: &Frustum, offset: Vec3) {
        self.visible.clear();
        for cluster in &self.clusters {
            if frustum.intersects_aabb(cluster.min - offset, cluster.max - offset) {
                push_run(&mut self.visible, cluster);
            }
        }
    }
}

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    beams: wgpu::RenderPipeline,
}

struct Sheet {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

pub struct TileRenderer {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    pipelines: Deferred<Pipelines>,
    /// Made with the first picture, so a game that draws its block entities elsewhere (1.21.11)
    /// does not pay for these 9 MB.
    sheet: OnceLock<Sheet>,
    uniforms: wgpu::Buffer,
    fog: wgpu::Buffer,
    indices: Indices,
    statics: Statics,
    dynamics: Stream,
    beams: Stream,
    static_normals: Normals,
    dynamic_normals: Normals,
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tile entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("tiles.wgsl"));
                let make = |label, vertex, fragment, blend, depth_write| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(TILE_VERTICES)],
                        },
                        primitive: wgpu::PrimitiveState::default(),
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
                let opaque = make("tile entities", "vs_main", "fs_main", None, true);
                let beams = make(
                    "beacon beams",
                    "vs_beam",
                    "fs_beam",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                );
                Pipelines { opaque, beams }
            })
        };
        Self {
            device: device.clone(),
            layout,
            pipelines,
            sheet: OnceLock::new(),
            uniforms: uniforms.buffer().clone(),
            fog,
            indices: Indices::default(),
            statics: Statics::default(),
            dynamics: Stream::default(),
            beams: Stream::default(),
            static_normals: Normals::default(),
            dynamic_normals: Normals::default(),
            origin: IVec3::ZERO,
        }
    }

    fn sheet(&self) -> &Sheet {
        self.sheet.get_or_init(|| {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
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
            let view = texture.create_view(&Default::default());
            let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("tile entity sheet"),
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            });
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tile entities"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: slot_binding(
                            &self.uniforms,
                            Slot::Tiles,
                            std::mem::size_of::<FrameUniform>() as u64,
                        ),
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
                        resource: self.fog.as_entire_binding(),
                    },
                ],
            });
            Sheet {
                texture,
                view,
                bind_group,
            }
        })
    }

    pub fn set_sheet(&self, queue: &GatedQueue, image: &Image) -> bool {
        if image.width != TILE_SHEET_WIDTH
            || image.height != TILE_SHEET_HEIGHT
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return false;
        }
        // The rows below hold banners and sign glyphs, each written when it is first drawn.
        let rows = tile_banner_rect(0).map_or(image.height, |rect| rect.y);
        let filled = (rows * image.width * 4) as usize;
        self.write(
            queue,
            SheetRect {
                x: 0,
                y: 0,
                width: image.width,
                height: rows,
            },
            &image.rgba[..filled],
        );
        true
    }

    pub(crate) fn free(&mut self) {
        self.sheet = OnceLock::new();
        self.indices = Indices::default();
        self.statics = Statics::default();
        self.dynamics = Stream::default();
        self.beams = Stream::default();
        self.clear_normals();
    }

    #[cfg(test)]
    pub(crate) fn holds_sheet(&self) -> bool {
        self.sheet.get().is_some()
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
        self.write(queue, rect, &image.rgba);
        true
    }

    fn write(&self, queue: &GatedQueue, rect: SheetRect, rgba: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet().texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: rect.x,
                    y: rect.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(rect.width * 4),
                rows_per_image: Some(rect.height),
            },
            wgpu::Extent3d {
                width: rect.width,
                height: rect.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.fog, 0, bytemuck::bytes_of(fog));
    }

    /// Uploads the static tile mesh. Its vertices, and those of every
    /// dynamic upload after it, are relative to its origin. One from a
    /// `TileMesher` brings its clusters along, so that only the changed ones
    /// cost time here.
    pub fn upload_mesh(&mut self, device: &wgpu::Device, queue: &GatedQueue, mesh: &StaticMesh) {
        let known = if mesh.clusters.is_empty() {
            clusters(&mesh.opaque)
        } else {
            mesh.clusters.clone()
        };
        self.static_normals.quads = 0;
        self.origin = mesh.origin;
        self.statics.upload(device, queue, &mesh.opaque, known);
        self.beams
            .upload(device, queue, "beacon beams", &mesh.beams);
        self.indices
            .reserve(device, self.statics.stream.quads.max(self.beams.quads));
    }

    pub fn upload_dynamic(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        vertices: &[TileVertex],
    ) {
        self.dynamic_normals.quads = 0;
        self.dynamics
            .upload(device, queue, "animated tile entities", vertices);
        self.indices.reserve(device, self.dynamics.quads);
    }

    /// The normals of the static mesh just uploaded. The next upload of vertices drops them.
    pub(crate) fn upload_static_normals(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        normals: &[[f32; 4]],
    ) {
        self.static_normals
            .upload(device, queue, "tile normals", normals);
    }

    pub(crate) fn upload_dynamic_normals(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        normals: &[[f32; 4]],
    ) {
        self.dynamic_normals
            .upload(device, queue, "animated tile normals", normals);
    }

    pub(crate) fn clear_normals(&mut self) {
        self.static_normals = Normals::default();
        self.dynamic_normals = Normals::default();
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(crate) fn sheet_view(&self) -> &wgpu::TextureView {
        &self.sheet().view
    }

    pub(crate) fn has_beams(&self) -> bool {
        self.beams.quads > 0
    }

    /// Draws with the pipeline of a shader pack, which has the tiles' own bind group at `group`.
    pub(crate) fn draw_opaque_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        group: u32,
    ) {
        if self.statics.visible.is_empty() && self.dynamics.quads == 0 {
            return;
        }
        let (Some(sheet), Some(indices)) = (self.sheet.get(), &self.indices.buffer) else {
            return;
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(group, &sheet.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        if self.static_normals.bind(pass, self.statics.stream.quads) {
            self.statics.stream.draw(pass, &self.statics.visible);
        }
        if self.dynamic_normals.bind(pass, self.dynamics.quads) {
            self.dynamics.draw_all(pass);
        }
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        light: [f32; 4],
        extra: [f32; 4],
        boss: f32,
    ) {
        let offset = uniforms.offset(self.origin);
        self.statics
            .cull(&Frustum::from_view_proj(view_proj), offset);
        if self.statics.visible.is_empty() && self.dynamics.quads == 0 && self.beams.quads == 0 {
            return;
        }
        let uniform = FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            light,
            extra,
            origin: offset.extend(boss).to_array(),
        };
        uniforms.set(Slot::Tiles, bytemuck::bytes_of(&uniform));
    }

    pub fn draw_opaque(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.statics.visible.is_empty() && self.dynamics.quads == 0 {
            return;
        }
        let (Some(sheet), Some(indices)) = (self.sheet.get(), &self.indices.buffer) else {
            return;
        };
        pass.set_pipeline(&self.pipelines.opaque);
        pass.set_bind_group(0, &sheet.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        self.statics.stream.draw(pass, &self.statics.visible);
        self.dynamics.draw_all(pass);
    }

    pub fn draw_beams(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.beams.quads == 0 {
            return;
        }
        let (Some(sheet), Some(indices)) = (self.sheet.get(), &self.indices.buffer) else {
            return;
        };
        pass.set_pipeline(&self.pipelines.beams);
        pass.set_bind_group(0, &sheet.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        self.beams.draw_all(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quads_share_one_index_list() {
        assert_eq!(quad_indices(2), [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
        let all = quad_indices(MAX_DRAW_QUADS);
        assert!(all.iter().all(|&index| index < u16::MAX));
        assert_eq!(all.len(), MAX_DRAW_QUADS as usize * 6);
    }

    #[test]
    fn long_runs_are_split_into_draws() {
        let split = |run| draws(run).collect::<Vec<_>>();
        assert!(split(5..5).is_empty());
        assert_eq!(split(3..10), [(3, 7)]);
        let max = MAX_DRAW_QUADS;
        assert_eq!(split(1..max + 1), [(1, max)]);
        assert_eq!(
            split(1..2 * max + 6),
            [(1, max), (max + 1, max), (2 * max + 1, 5)]
        );
    }

    fn quad_at(x: f32, light: u16) -> [TileVertex; 4] {
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[dx, dy]| TileVertex {
            position: [x + dx, dy, 0.0],
            uv: [dx, dy],
            color: [u16::MAX; 4],
            light: [light; 2],
        })
    }

    fn mesh(quads: &[(f32, u16)]) -> Vec<TileVertex> {
        quads
            .iter()
            .flat_map(|&(x, light)| quad_at(x, light))
            .collect()
    }

    fn sizes(clusters: &[Cluster]) -> Vec<(u32, u32)> {
        clusters.iter().map(|c| (c.first, c.quads)).collect()
    }

    #[test]
    fn neighbouring_quads_form_clusters() {
        let near = mesh(&[(0.0, 1), (10.0, 1), (30.0, 1), (100.0, 1), (101.0, 1)]);
        let near = clusters(&near);
        assert_eq!(sizes(&near), [(0, 3), (3, 2)]);
        assert_eq!(
            (near[0].min, near[0].max),
            (Vec3::ZERO, Vec3::new(31.0, 1.0, 0.0))
        );
        let many = clusters(&mesh(&[(0.0, 1); CLUSTER_QUADS as usize + 5]));
        assert_eq!(sizes(&many), [(0, CLUSTER_QUADS), (CLUSTER_QUADS, 5)]);
        assert!(clusters(&[]).is_empty());
    }

    #[test]
    fn only_changed_clusters_are_written_again() {
        let quads: Vec<(f32, u16)> = (0..4).map(|i| (i as f32 * 100.0, 1)).collect();
        let old = clusters(&mesh(&quads));
        assert_eq!(old.len(), 4);
        assert!(changed(&old, &clusters(&mesh(&quads))).is_empty());
        assert_eq!(changed(&[], &old), std::slice::from_ref(&(0..4)));
        let mut lit = quads.clone();
        lit[2].1 = 2;
        assert_eq!(
            changed(&old, &clusters(&mesh(&lit))),
            std::slice::from_ref(&(2..3))
        );
        assert_eq!(
            changed(&old, &clusters(&mesh(&quads[1..]))),
            std::slice::from_ref(&(0..3))
        );
        let long: Vec<(f32, u16)> = (0..40).map(|i| (i as f32 * 100.0, 1)).collect();
        let mut striped = long.clone();
        for quad in striped.iter_mut().skip(1).step_by(2) {
            quad.1 = 3;
        }
        let writes = changed(&clusters(&mesh(&long)), &clusters(&mesh(&striped)));
        assert_eq!(writes, std::slice::from_ref(&(1..40)));
    }

    #[test]
    fn clusters_behind_the_camera_are_not_drawn() {
        let camera = crate::Camera::new(Vec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_view_proj(&camera.view_proj(1.0));
        let place = |z: f32| {
            let mut quad = quad_at(0.0, 1);
            quad.iter_mut().for_each(|vertex| vertex.position[2] = z);
            quad
        };
        let vertices = [place(-10.0), place(200.0), place(-60.0), place(-61.0)].concat();
        let mut statics = Statics {
            clusters: clusters(&vertices),
            ..Statics::default()
        };
        statics.cull(&frustum, Vec3::ZERO);
        assert_eq!(statics.visible, [0..1, 2..4]);
        statics.cull(&frustum, Vec3::new(0.0, 0.0, 300.0));
        assert_eq!(statics.visible, std::slice::from_ref(&(0..4)));
    }

    #[test]
    fn buffers_grow_with_room_and_shrink_when_mostly_empty() {
        assert_eq!(stream_capacity(0, QUAD_SIZE), MIN_STREAM_BYTES);
        assert_eq!(
            stream_capacity(MIN_STREAM_BYTES, QUAD_SIZE),
            MIN_STREAM_BYTES
        );
        let len = 1000 * QUAD_SIZE;
        let big = stream_capacity(MIN_STREAM_BYTES, len);
        assert_eq!(big, 1250 * QUAD_SIZE);
        assert_eq!(stream_capacity(big, len + QUAD_SIZE), big);
        assert_eq!(stream_capacity(big, len / 2), big);
        assert_eq!(
            stream_capacity(big, 100 * QUAD_SIZE),
            stream_capacity(0, 100 * QUAD_SIZE)
        );
    }
}
