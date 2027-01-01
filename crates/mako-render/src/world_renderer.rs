use mako_assets::Image;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{Animator, BlockAtlas, UvRect};
use mako_world::SectionPos;
use mako_world::blocks::render_tables;
use wgpu::util::DeviceExt;

use crate::arena::{Dirty, FreeList};
use crate::atlas::{TileMips, data_mip_chain};
use crate::cull::{GpuCull, Record};
use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::frustum::Frustum;
use crate::gpu_timing::Readback;
use crate::mesher::{FACE_SLOTS, SectionMesh, TerrainSettings};
use crate::occlusion::{CoordBuild, Occlusion};
use crate::queue_gate::GatedQueue;
use crate::v774::see_through::SeeThrough;
use crate::vertex::PackedVertex;
use crate::visibility::{facing_mask, for_each_joined_run, layout_mask};

pub const MAX_TILES: usize = 4096;
pub const MAX_SECTION_SLOTS: usize = 1 << 18;
/// The most smaller copies of the block atlas the mipmap setting offers. The texture always holds
/// them all, so a new setting only takes a new view and the picture need not stay in memory.
const ATLAS_LEVELS: u8 = 4;
const SHADER: &str = concat!(include_str!("atlas.wgsl"), include_str!("shader.wgsl"));
const PAGED_SHADER: &str = concat!(
    include_str!("atlas_paged.wgsl"),
    include_str!("shader.wgsl")
);
const CUTOUT: usize = 1;
const TRANSLUCENT: usize = 2;
/// The pipeline for cutout faces when none of them shows from behind.
const CUTOUT_ONE_SIDED: usize = 3;
const PALETTE_ENTRIES: u32 = 1 << 23;
/// The buffers beside the vertex pages start this small and double when more is loaded.
const FIRST_SECTION_SLOTS: u32 = 1 << 12;
const FIRST_PALETTE_ENTRIES: u32 = 1 << 16;
const SLOT_WRITE_GAP: u32 = 16;
const TINT_WRITE_GAP: u32 = 256;
const ORIGIN_BYTES: u64 = 16;
/// Sections whose middle is this near appear at once.
const FADE_NEAR: f32 = 27.0;
/// Steps of the fade clock in a second. The longest fade is two seconds, half the clock's round.
const FADE_STEPS: f64 = 64.0;
pub const PAGE_VERTICES: u32 = 1 << 22;
pub const PAGE_VERTICES_INTEGRATED: u32 = 1 << 18;
/// Six faces a block is not enough for a section of hoppers or scaffolding. The cull records hold
/// face counts in 16 bits, and a smallest page (`PAGE_VERTICES_INTEGRATED`) just fits this many.
pub const MAX_QUADS_PER_SECTION: u32 = 0xFFFF;
const SMALL_PAGES_PER_SIZE: usize = 4;
/// How long an empty vertex page is kept, in case new sections come right away.
const EMPTY_PAGE_KEPT: Duration = Duration::from_secs(1);
/// Sparse pages are emptied in steps of at most this many sections and vertices.
const TIDY_EVERY: Duration = Duration::from_millis(250);
const TIDY_SECTIONS: usize = 512;
const TIDY_VERTICES: u32 = 1 << 18;
/// No page is emptied this soon after a new one was needed.
const TIDY_AFTER_OPENING: Duration = Duration::from_secs(5);
/// The wait after the other pages had no gap for a section.
const TIDY_AFTER_FAILING: Duration = Duration::from_secs(30);
const VERTEX_SIZE: u64 = std::mem::size_of::<PackedVertex>() as u64;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SECTION_EXTENT: f32 = 16.0;
const INDIRECT_STRIDE: u64 = std::mem::size_of::<DrawIndexedIndirect>() as u64;
const REGION_CHUNKS: i32 = 8;
const TURN_COS: f32 = 0.996;
/// Without multi-draw each run of faces costs its own draw call. This many hidden vertices cost
/// the GPU less than that.
const HIDDEN_GAP: u32 = 128;

const fn id_layout(
    attribute: &'static [wgpu::VertexAttribute; 1],
) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 4,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: attribute,
    }
}

const fn id_attribute(location: u32) -> [wgpu::VertexAttribute; 1] {
    [wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32,
        offset: 0,
        shader_location: location,
    }]
}

const SECTION_ID: [wgpu::VertexAttribute; 1] = id_attribute(1);
pub(crate) const SECTION_ID_LAYOUT: wgpu::VertexBufferLayout<'static> = id_layout(&SECTION_ID);

fn instance_ids(device: &wgpu::Device, count: u32) -> wgpu::Buffer {
    let ids: Vec<u32> = (0..count).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("instance ids"),
        contents: bytemuck::cast_slice(&ids),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

fn storage_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn origin_buffer(device: &wgpu::Device, slots: u32) -> wgpu::Buffer {
    storage_buffer(device, "section origins", u64::from(slots) * ORIGIN_BYTES)
}

fn tint_buffer(device: &wgpu::Device, entries: u32) -> wgpu::Buffer {
    storage_buffer(device, "section tints", u64::from(entries) * 4)
}

fn page_buffer(device: &wgpu::Device, vertices: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("section vertices"),
        size: u64::from(vertices) * VERTEX_SIZE,
        usage: wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

const CPU_CULL_MAX_CHUNKS_ON_INTEGRATED: u32 = 12;
const CPU_CULL_MAX_CHUNKS_ON_DISCRETE: u32 = 16;

fn forced_gpu_culling(value: Option<std::ffi::OsString>) -> Option<bool> {
    value.map(|value| value != "0")
}

fn gpu_culling_for(forced: Option<bool>, integrated: bool, render_distance: Option<u32>) -> bool {
    let cpu_max = if integrated {
        CPU_CULL_MAX_CHUNKS_ON_INTEGRATED
    } else {
        CPU_CULL_MAX_CHUNKS_ON_DISCRETE
    };
    forced.unwrap_or_else(|| render_distance.is_none_or(|chunks| chunks > cpu_max))
}

fn has_small_pages(device_type: wgpu::DeviceType) -> bool {
    matches!(
        device_type,
        wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu
    )
}

/// The size of the next page when `open` pages exist. Pages get bigger with their number, so a
/// small world takes little memory and a big one few pages: each page costs its own draw calls.
/// `small` pages start at `full` and double after every few pages up to `largest`; the others
/// reach `full` with the third page.
fn next_page_len(full: u32, largest: u32, small: bool, open: usize) -> u32 {
    if small {
        let doublings = (open / SMALL_PAGES_PER_SIZE).min(8);
        full.saturating_mul(1 << doublings).min(largest)
    } else {
        let halvings = 2usize.saturating_sub(open);
        (full >> halvings).max(MAX_QUADS_PER_SECTION * 4).min(full)
    }
}

/// With less free room than this, the next page (of `next` vertices) is made ahead of time. It
/// covers a few frames of uploads.
fn page_reserve(next: u32) -> u64 {
    u64::from((next / 8).max(1 << 17))
}

pub fn vertex_page_len(device_type: wgpu::DeviceType, max_buffer_size: u64) -> u32 {
    let want = if has_small_pages(device_type) {
        PAGE_VERTICES_INTEGRATED
    } else {
        PAGE_VERTICES
    };
    let max_verts = (max_buffer_size / VERTEX_SIZE).min(u64::from(u32::MAX)) as u32;
    let min_verts = MAX_QUADS_PER_SECTION * 4;
    if max_verts < min_verts {
        max_verts.max(1)
    } else {
        want.clamp(min_verts, max_verts)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

impl DrawIndexedIndirect {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.draw_indexed(
            0..self.index_count,
            self.base_vertex,
            self.first_instance..self.first_instance + 1,
        );
    }
}

/// What the view tests need of a section. A region keeps these side by side, so a walk over them
/// reads little memory.
#[derive(Clone, Copy)]
struct Placed {
    pos: SectionPos,
    bounds: [[i8; 3]; 2],
    slot: u32,
    page: u32,
}

impl Placed {
    fn min(&self) -> Vec3 {
        section_min(self.pos)
    }

    fn tight_box(&self) -> (Vec3, Vec3) {
        let min = self.min();
        let [lo, hi] = self.bounds.map(|b| min + Vec3::from(b.map(f32::from)));
        (lo, hi)
    }

    fn visible(&self, translucent: bool, eye: Vec3) -> Visible {
        let min = self.min();
        let max = min + Vec3::splat(SECTION_EXTENT);
        let center = min + Vec3::splat(SECTION_EXTENT * 0.5);
        let (lo, hi) = self.tight_box();
        Visible {
            dist: (center - eye).length_squared(),
            slot: self.slot,
            page: self.page,
            faces: facing_mask(eye, lo, hi),
            cutout_faces: facing_mask(eye, min, max),
            translucent,
        }
    }
}

#[derive(Default)]
struct Region {
    /// The ones with translucent faces come first.
    sections: Vec<Placed>,
    translucent: usize,
    /// A box around everything the region held since it was last empty.
    lo: IVec3,
    hi: IVec3,
}

impl Region {
    /// `places` is where each slot is in the list of its region.
    fn insert(&mut self, placed: Placed, translucent: bool, places: &mut [u32]) {
        let base = IVec3::new(placed.pos.x, placed.pos.y, placed.pos.z) * 16;
        let [lo, hi] = placed.bounds.map(|b| base + IVec3::from(b.map(i32::from)));
        if self.sections.is_empty() {
            (self.lo, self.hi) = (lo, hi);
        } else {
            (self.lo, self.hi) = (self.lo.min(lo), self.hi.max(hi));
        }
        let at = self.sections.len();
        self.sections.push(placed);
        places[placed.slot as usize] = at as u32;
        if translucent {
            self.swap(self.translucent, at, places);
            self.translucent += 1;
        }
    }

    fn remove(&mut self, mut at: usize, places: &mut [u32]) {
        if at < self.translucent {
            self.translucent -= 1;
            self.swap(at, self.translucent, places);
            at = self.translucent;
        }
        self.swap(at, self.sections.len() - 1, places);
        self.sections.pop();
    }

    fn swap(&mut self, a: usize, b: usize, places: &mut [u32]) {
        self.sections.swap(a, b);
        for at in [a, b] {
            places[self.sections[at].slot as usize] = at as u32;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Outside,
    Partial,
    Inside,
}

fn region_of(pos: SectionPos) -> (i32, i32) {
    (
        pos.x.div_euclid(REGION_CHUNKS),
        pos.z.div_euclid(REGION_CHUNKS),
    )
}

fn region_reach(region: (i32, i32), eye: Vec3, chunks: Option<u32>) -> Reach {
    let Some(chunks) = chunks else {
        return Reach::Inside;
    };
    let chunks = i64::from(chunks);
    let span = |index: i32, eye: f32| {
        let eye = (eye / SECTION_EXTENT).floor() as i64;
        let low = i64::from(index) * i64::from(REGION_CHUNKS);
        let high = low + i64::from(REGION_CHUNKS) - 1;
        let near = if eye < low {
            low - eye
        } else if eye > high {
            eye - high
        } else {
            0
        };
        (near, (low - eye).abs().max((high - eye).abs()))
    };
    let (near_x, far_x) = span(region.0, eye.x);
    let (near_z, far_z) = span(region.1, eye.z);
    if near_x.max(near_z) > chunks {
        Reach::Outside
    } else if far_x.max(far_z) <= chunks {
        Reach::Inside
    } else {
        Reach::Partial
    }
}

/// Draws from one vertex page, as a part of `WorldRenderer::indirect`.
struct DrawGroup {
    page: u32,
    first: u32,
    count: u32,
}

/// See `WorldRenderer::terrain_key`. Two equal ones give the same picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TerrainKey {
    frame: FrameUniform,
    looks: u64,
    /// `false` while the terrain changes on its own: new sections fade in, or the hidden ones are not known yet.
    pub settled: bool,
}

impl TerrainKey {
    pub fn same_view(&self, other: &Self) -> bool {
        let view = |key: &Self| (key.frame.view_proj, key.frame.origin, key.frame.eye);
        view(self) == view(other)
    }

    #[cfg(test)]
    pub fn for_tests(view: f32, looks: u64) -> Self {
        Self {
            frame: FrameUniform {
                view_proj: [[view; 4]; 4],
                ..FrameUniform::zeroed()
            },
            looks,
            settled: true,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    extra: [f32; 4],
    origin: [i32; 4],
    eye: [f32; 4],
    fade: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelativeView {
    pub view_proj: Mat4,
    pub origin: IVec3,
    pub eye: Vec3,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StaticsUniform {
    tiles: [[f32; 4]; MAX_TILES],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorldStats {
    pub sections: u32,
    pub resident_vertices: u64,
    pub pages: u32,
    pub gpu_bytes: u64,
    pub visible_sections: u32,
    pub culled_sections: u32,
    pub occluded_sections: u32,
    pub occlusion_active: bool,
    pub draw_calls: u32,
    pub draw_api_calls: u32,
    pub drawn_quads: u64,
}

/// A page without a buffer was given back. Its place is used again, so the other pages keep their
/// numbers.
struct Page {
    buffer: Option<wgpu::Buffer>,
    /// Four bytes per vertex: which block it is from. Only there while a shader pack asks for it.
    entities: Option<wgpu::Buffer>,
    free: FreeList,
}

/// How a shader pack draws one kind of terrain. Its own bind groups have to be set already.
pub(crate) struct PackTerrain<'a> {
    pub pipeline: &'a wgpu::RenderPipeline,
    /// Where the pipeline has the terrain's own bind group.
    pub group: u32,
    /// Whether it reads the block of each vertex, from vertex buffer 2.
    pub entities: bool,
}

/// What `mc_Entity` is per block state: `(id << 4) | meta`, with an id from the pack or the block's own.
pub(crate) type EntityTable = Box<[i32]>;

/// `mc_Entity` where the block is not known.
const NO_ENTITY: i32 = -16;

const ENTITY_SIZE: u64 = std::mem::size_of::<i32>() as u64;

fn entity_buffer(device: &wgpu::Device, vertices: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("section blocks"),
        size: u64::from(vertices) * ENTITY_SIZE,
        usage: wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The entity stream of a section with `len` vertices.
fn entity_stream(table: &[i32], blocks: &[u16], len: u32, out: &mut Vec<i32>) {
    out.clear();
    for block in blocks {
        let entity = table.get(usize::from(*block)).copied();
        out.extend_from_slice(&[entity.unwrap_or(NO_ENTITY); 4]);
    }
    out.resize(len as usize, NO_ENTITY);
}

impl Page {
    fn closed() -> Self {
        Self {
            buffer: None,
            entities: None,
            free: FreeList::new(0),
        }
    }
}

struct VertexBytes(Vec<PackedVertex>);

impl AsRef<[u8]> for VertexBytes {
    fn as_ref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0)
    }
}

/// Where the vertices of a section have to be written.
struct VertexPlace {
    buffer: wgpu::Buffer,
    offset: u64,
    slot: u32,
}

struct SparePage {
    vertices: u32,
    buffer: mpsc::Receiver<wgpu::Buffer>,
}

/// The moment `clock` as a section carries it: 1 to 255, round again after four seconds.
fn fade_stamp(clock: f64) -> u8 {
    1 + ((clock * FADE_STEPS).floor() % 255.0) as u8
}

#[derive(Clone, Copy)]
struct GpuSection {
    pos: SectionPos,
    min: Vec3,
    bounds: [[i8; 3]; 2],
    page: u32,
    offset: u32,
    len: u32,
    palette: (u32, u32),
    counts: [u32; 3],
    face_counts: [[u32; FACE_SLOTS]; 3],
    /// When it came into view (`fade_stamp`), 0 once it is out of the fog.
    stamp: u8,
    /// Has cutout faces that show from both sides.
    two_sided: bool,
    /// See `SectionMesh::digest`.
    digest: u64,
}

#[derive(Clone, Copy)]
struct Visible {
    dist: f32,
    slot: u32,
    page: u32,
    faces: u8,
    cutout_faces: u8,
    translucent: bool,
}

impl Visible {
    /// Near to far. Sections equally far keep one order, the same as on the GPU.
    fn order(&self) -> u64 {
        u64::from(self.dist.to_bits()) << 32 | u64::from(self.slot)
    }

    fn mask(&self, kind: usize) -> u8 {
        if kind == CUTOUT {
            self.cutout_faces
        } else {
            self.faces
        }
    }
}

impl GpuSection {
    fn placed(&self, slot: u32) -> Placed {
        Placed {
            pos: self.pos,
            bounds: self.bounds,
            slot,
            page: self.page,
        }
    }

    fn for_each_draw(
        &self,
        kind: usize,
        v: &Visible,
        gap: u32,
        mut draw: impl FnMut(DrawIndexedIndirect),
    ) {
        let pass_start: u32 = self.counts[..kind].iter().sum();
        let mask = layout_mask(kind, v.mask(kind));
        for_each_joined_run(&self.face_counts[kind], mask, gap, |start, len| {
            draw(DrawIndexedIndirect {
                index_count: len / 4 * 6,
                instance_count: 1,
                first_index: 0,
                base_vertex: (self.offset + pass_start + start) as i32,
                first_instance: v.slot,
            });
        });
    }
}

/// A model face shows only from its front, and the shader drops its back texel by texel.
fn has_two_sided_cutout(mesh: &SectionMesh) -> bool {
    mesh.cutout()
        .iter()
        .step_by(4)
        .any(|vertex| !vertex.is_model())
}

fn pack_bounds(bounds: [i8; 3]) -> u32 {
    bounds.iter().enumerate().fold(0, |word, (axis, &b)| {
        word | (u32::from((b as u8).wrapping_add(16)) << (8 * axis))
    })
}

pub struct WorldRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    pipelines: Deferred<[wgpu::RenderPipeline; 4]>,
    /// The same passes for a 1.21.11 atlas, built when one is set.
    pipelines_v774: Option<[Deferred<[wgpu::RenderPipeline; 4]>; 2]>,
    translucent_depth: std::sync::OnceLock<wgpu::RenderPipeline>,
    /// The same for the terrain of 1.21.11 (`v774::BehindGlass`).
    glass_depth: std::sync::OnceLock<wgpu::RenderPipeline>,
    color_format: wgpu::TextureFormat,
    bind_group: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    fog_buffer: wgpu::Buffer,
    statics_buffer: wgpu::Buffer,
    origin_buffer: wgpu::Buffer,
    palette_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    section_ids: wgpu::Buffer,
    atlas_tiles: HashMap<String, UvRect>,
    /// How many smaller copies a 1.21.11 atlas brought; `None` with an atlas of 1.8.9.
    atlas_copies: Option<u8>,
    atlas_guttered: bool,
    /// A one-page copy of a paged atlas, the level it starts at and its view.
    atlas_flat: Option<(wgpu::Texture, u32)>,
    flat_view: Option<wgpu::TextureView>,
    /// How many times the atlas was halved to fit the device.
    atlas_shift: u32,
    atlas_shrunk: Option<[u32; 2]>,
    ringed_tile: Vec<u8>,
    tile_override: Option<Vec<[f32; 4]>>,
    terrain: TerrainSettings,
    texture_filter: TextureFilter,
    pages: Vec<Page>,
    spare_page: Option<SparePage>,
    trim_at: Option<Instant>,
    /// When sparse pages are looked for again, `None` to leave them alone.
    tidy_at: Option<Instant>,
    /// The page being emptied. New sections go elsewhere while there is room.
    emptying: Option<usize>,
    palettes: FreeList,
    /// What the tint buffer holds, to fill a bigger one.
    tints: Vec<u32>,
    tint_capacity: u32,
    slot_capacity: u32,
    dirty_tints: Dirty,
    dirty_slots: Dirty,
    slots: Vec<Option<GpuSection>>,
    free_slots: Vec<u32>,
    lookup: HashMap<SectionPos, u32, CoordBuild>,
    /// How long a new section takes to come out of the fog, in seconds; 0 shows it at once.
    fade_seconds: f32,
    /// Seconds since the renderer began, for the fades.
    fade_clock: f64,
    /// The sections that are coming out of the fog, and since when.
    fading: HashMap<SectionPos, f64, CoordBuild>,
    /// Sections that are here without a face. Their first block shows at once (oracle run
    /// 52338154374). Only kept once `remember_empty_sections` was called.
    empty: HashSet<SectionPos, CoordBuild>,
    remember_empty: bool,
    fade_eye: Vec3,
    regions: HashMap<(i32, i32), Region, CoordBuild>,
    /// Where each slot is in the list of its region.
    places: Vec<u32>,
    resident_vertices: u64,
    two_sided_sections: u32,
    visible: Vec<Visible>,
    by_page: Vec<Visible>,
    occlusion: Occlusion,
    occlusion_enabled: bool,
    eye_in_solid: bool,
    render_distance: Option<u32>,
    sun_brightness: f32,
    /// The sky light's colour in the 1.21.11 light map; `None` is the 1.8.9 light map.
    sky_light: Option<[f32; 3]>,
    /// How much of the 1.21.11 boss bar world darkening is applied, 0 to 1 (always 0 for 1.8.9).
    boss_darken: f32,
    gamma: f32,
    /// What 1.21.11's Darkness takes from the light and from the brightness option.
    darkness: [f32; 2],
    ambient_light: f32,
    torch_flicker: f32,
    night_vision: f32,
    fullbright: f32,
    end_light: bool,
    nether_faces: bool,
    atlas_texture: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    atlas_sampler: wgpu::Sampler,
    companion_source: Option<Box<BlockAtlas>>,
    /// The `_n` and the `_s` atlas, from when a shader pack first reads them.
    companions: [Option<wgpu::TextureView>; 2],
    checked: [bool; 2],
    animator: Option<Animator>,
    tile_mips: TileMips,
    page_vertices: u32,
    largest_page: u32,
    small_pages: bool,
    multi_draw: bool,
    indirect_buffer: Option<wgpu::Buffer>,
    page_counts: Vec<u32>,
    indirect: Vec<DrawIndexedIndirect>,
    draw_groups: [Vec<DrawGroup>; 3],
    stats: WorldStats,
    generation: u64,
    /// Counts what changes the look of the terrain without a new list of draws: light colours, textures, tiles.
    looks: u64,
    frame: FrameUniform,
    prepared: Option<(Mat4, Vec3, u64)>,
    view: Option<(Frustum, Vec3)>,
    ranked_forward: Vec3,
    view_turns: u64,
    cull: Option<GpuCull>,
    can_cull: bool,
    /// The depth buffer and its size, for culling on the GPU.
    depth: Option<(wgpu::TextureView, u32, u32)>,
    gpu_culling: Option<bool>,
    integrated: bool,
    relative: Option<RelativeView>,
    culling_now: bool,
    /// The page and draw of every visible run of translucent faces, far to near.
    translucent: Vec<(u32, DrawIndexedIndirect)>,
    see_through: SeeThrough,
    /// Distinguishes pack changes even when they happen between two queue pumps.
    block_generation: u64,
    entity_table: Option<EntityTable>,
    entity_scratch: Vec<i32>,
    shadow: ShadowDraws,
}

/// The terrain a shader pack's light sees, which is not what the camera sees.
#[derive(Default)]
struct ShadowDraws {
    /// The slots of the sections, by page.
    slots: Vec<(u32, u32)>,
    draws: Vec<DrawIndexedIndirect>,
    /// Which of `draws` are for each kind of terrain and page.
    groups: [Vec<DrawGroup>; 3],
    buffer: Option<wgpu::Buffer>,
}

fn section_min(pos: SectionPos) -> Vec3 {
    IVec3::new(pos.x * 16, pos.y * 16, pos.z * 16).as_vec3()
}

fn drawn_quads<'a>(draws: impl Iterator<Item = &'a DrawIndexedIndirect>) -> u64 {
    draws.map(|draw| u64::from(draw.index_count / 6)).sum()
}

fn section_origin(pos: SectionPos, tint_base: u32) -> [u32; 4] {
    [
        pos.x.wrapping_mul(16) as u32,
        pos.y.wrapping_mul(16) as u32,
        pos.z.wrapping_mul(16) as u32,
        tint_base,
    ]
}

pub fn within_render_distance(pos: SectionPos, eye: Vec3, chunks: Option<u32>) -> bool {
    let Some(chunks) = chunks else {
        return true;
    };
    let eye_x = (eye.x / SECTION_EXTENT).floor() as i64;
    let eye_z = (eye.z / SECTION_EXTENT).floor() as i64;
    let dx = (i64::from(pos.x) - eye_x).unsigned_abs();
    let dz = (i64::from(pos.z) - eye_z).unsigned_abs();
    dx.max(dz) <= u64::from(chunks)
}

fn tile_table(atlas_tiles: &HashMap<String, UvRect>, fancy: bool) -> [[f32; 4]; MAX_TILES] {
    let tables = render_tables();
    let rect = |name: &str| atlas_tiles.get(name).map(|r| [r.u0, r.v0, r.u1, r.v1]);
    let fallback = rect("stone")
        .or_else(|| {
            atlas_tiles
                .values()
                .next()
                .map(|r| [r.u0, r.v0, r.u1, r.v1])
        })
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let mut out = [fallback; MAX_TILES];
    let mut missing = Vec::new();
    let (first_extra, extras) = crate::block_models::installed_by_now()
        .map_or((0, &[][..]), |set| {
            (set.first_extra_tile(), set.extra_textures())
        });
    let named = tables
        .texture_names()
        .iter()
        .enumerate()
        .skip(1)
        .chain(extras.iter().enumerate().map(|(i, n)| (first_extra + i, n)));
    for (i, name) in named {
        let chosen = if !fancy && name.starts_with("leaves_") {
            rect(&format!("{name}_opaque")).or_else(|| rect(name))
        } else {
            rect(name)
        };
        match chosen {
            Some(r) if i < MAX_TILES => out[i] = r,
            Some(_) => {}
            None => missing.push(name.as_str()),
        }
    }
    if !missing.is_empty() {
        log::warn!(
            "atlas is missing {} block textures, using fallback: {}",
            missing.len(),
            missing.join(", ")
        );
    }
    out
}

/// The Texture Filtering option of 1.21.11. Terrain of 1.8.9 has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextureFilter {
    None,
    #[default]
    Rgss,
    /// At most two to the power of this many reads (1 to 3).
    Anisotropic(u8),
}

impl TextureFilter {
    /// As `terrain.wgsl` reads it.
    fn number(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Rgss => 1.0,
            Self::Anisotropic(bits) => 1.0 + f32::from(bits.clamp(1, 3)),
        }
    }
}

/// `terrain.wgsl` packs the side of a tile into 14 bits.
const _: () = assert!(mako_assets::MAX_ATLAS_SIZE < 1 << 14);

/// The tile table as the terrain shader in use reads it. The 1.21.11 one wants the outer texel edges
/// of each tile, and in the last entry the side of the atlas and the smallest copy to use, as powers
/// of two, and the [`TextureFilter`]. `copies` is how many smaller copies came with a 1.21.11 atlas.
fn shader_tiles(
    mut tiles: [[f32; 4]; MAX_TILES],
    copies: Option<u8>,
    atlas: &wgpu::Texture,
    settings: &TerrainSettings,
    filter: TextureFilter,
) -> [[f32; 4]; MAX_TILES] {
    let pages = atlas.depth_or_array_layers();
    let Some(copies) = copies else {
        // The whole part of a height is the page, see `atlas_paged.wgsl`.
        for [_, v0, _, v1] in &mut tiles {
            *v0 *= pages as f32;
            *v1 *= pages as f32;
        }
        return tiles;
    };
    let (width, height) = (atlas.width() as f32, (atlas.height() * pages) as f32);
    for [u0, v0, u1, v1] in &mut tiles {
        *u0 = (*u0 * width - 0.5).round();
        *v0 = (*v0 * height - 0.5).round();
        *u1 = (*u1 * width + 0.5).round();
        *v1 = (*v1 * height + 0.5).round();
    }
    let smallest = copies.min(settings.mipmap_levels);
    tiles[MAX_TILES - 1] = [
        atlas.width().ilog2() as f32,
        f32::from(smallest),
        filter.number(),
        0.0,
    ];
    tiles
}

/// How many smaller copies a 1.21.11 atlas brings, `None` for one of 1.8.9.
fn own_copies(atlas: &BlockAtlas) -> Option<u8> {
    let copies = atlas.mips.as_ref()?.len();
    Some(copies.min(usize::from(ATLAS_LEVELS)) as u8)
}

/// `rgba`, a square of `size`, with its outer texels repeated once around it.
fn ring(out: &mut Vec<u8>, size: usize, rgba: &[u8]) {
    out.clear();
    for row in 0..size + 2 {
        let from = row.saturating_sub(1).min(size - 1) * size * 4;
        let line = &rgba[from..from + size * 4];
        out.extend_from_slice(&line[..4]);
        out.extend_from_slice(line);
        out.extend_from_slice(&line[line.len() - 4..]);
    }
}

/// Goes through the gated queue, so the tiles share the frame's other uploads.
fn write_tile(
    queue: &GatedQueue,
    texture: &wgpu::Texture,
    level: u32,
    x: u32,
    y: u32,
    size: u32,
    rgba: &[u8],
) {
    let page = (texture.height() >> level).max(1);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d {
                x,
                y: y % page,
                z: y / page,
            },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 4),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
}

/// A texture with the levels of `chain`. Its values are read as they are, not as sRGB.
fn chain_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    chain: &[Image],
) -> wgpu::Texture {
    let size = |image: &Image| wgpu::Extent3d {
        width: image.width,
        height: image.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: chain.first().map(size).unwrap_or_default(),
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, image) in chain.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            size(image),
        );
    }
    texture
}

/// The atlas, kept only if it has `_n` or `_s` tiles for a shader pack to read.
fn companion_source(atlas: &BlockAtlas) -> Option<Box<BlockAtlas>> {
    let has = |name: &String| name.ends_with("_n") || name.ends_with("_s");
    atlas.tiles.keys().any(has).then(|| {
        Box::new(crate::block_texture::flattened(
            atlas,
            mako_assets::MAX_ATLAS_SIZE,
        ))
    })
}

fn flat_view(flat: Option<&(wgpu::Texture, u32)>) -> Option<wgpu::TextureView> {
    flat.map(|(texture, _)| texture.create_view(&Default::default()))
}

fn atlas_view_and_sampler(
    device: &wgpu::Device,
    texture: &wgpu::Texture,
    levels: u8,
    smooth: bool,
) -> (wgpu::TextureView, wgpu::Sampler) {
    let mip_level_count = (u32::from(levels) + 1).min(texture.mip_level_count());
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("block atlas"),
        mip_level_count: Some(mip_level_count),
        dimension: (texture.depth_or_array_layers() > 1)
            .then_some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let filter = if smooth {
        wgpu::FilterMode::Linear
    } else {
        wgpu::FilterMode::Nearest
    };
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("block atlas"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: if mip_level_count > 1 {
            wgpu::MipmapFilterMode::Linear
        } else {
            wgpu::MipmapFilterMode::Nearest
        },
        ..Default::default()
    });
    (view, sampler)
}

fn index_data() -> Vec<u32> {
    let mut out = Vec::with_capacity(MAX_QUADS_PER_SECTION as usize * 6);
    for q in 0..MAX_QUADS_PER_SECTION {
        let b = q * 4;
        out.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    out
}

/// Writes `draws` to `buffer`, which grows as needed.
fn upload_indirect(
    (device, queue): (&wgpu::Device, &GatedQueue),
    label: &str,
    draws: &[DrawIndexedIndirect],
    buffer: &mut Option<wgpu::Buffer>,
) {
    let bytes: &[u8] = bytemuck::cast_slice(draws);
    let size = bytes.len() as u64;
    let fits = buffer.take().filter(|buffer| buffer.size() >= size);
    let buffer = buffer.insert(fits.unwrap_or_else(|| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.next_power_of_two().max(1 << 16),
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }));
    queue.write_buffer(buffer, 0, bytes);
}

fn world_layout(device: &wgpu::Device, paged: bool) -> wgpu::BindGroupLayout {
    let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("world"),
        entries: &[
            uniform_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: if paged {
                        wgpu::TextureViewDimension::D2Array
                    } else {
                        wgpu::TextureViewDimension::D2
                    },
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

fn world_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    frame: wgpu::BindingResource<'_>,
    buffers: [&wgpu::Buffer; 4],
) -> wgpu::BindGroup {
    let [statics, origins, fog, palettes] = buffers;
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("world"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame,
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: statics.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: origins.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: fog.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: palettes.as_entire_binding(),
            },
        ],
    })
}

/// Makes pipelines of the terrain shader `source`: label, fragment function, culled side, blending,
/// whether depth is written, and the channels that are.
fn terrain_pipeline_factory(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    source: Cow<'static, str>,
    vertex: &'static str,
) -> impl Fn(
    &str,
    &str,
    Option<wgpu::Face>,
    Option<wgpu::BlendState>,
    bool,
    wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("world"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("terrain"),
        source: wgpu::ShaderSource::Wgsl(source),
    });
    let device = device.clone();
    move |label, fragment, cull, blend, depth_write, write_mask| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(vertex),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_SIZE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32x3],
                    }),
                    Some(SECTION_ID_LAYOUT),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: cull,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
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
                    write_mask,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

/// The opaque, cutout and translucent pass of a terrain shader, then the one-sided cutout pass. The
/// four names are its vertex function and their fragment functions.
fn terrain_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    source: Cow<'static, str>,
    [vertex, opaque, cutout, translucent]: [&'static str; 4],
    cutout_cull: Option<wgpu::Face>,
    see_through_depth: bool,
) -> Deferred<[wgpu::RenderPipeline; 4]> {
    let (device, layout) = (device.clone(), layout.clone());
    Deferred::after_first_frame(move || {
        let factory = terrain_pipeline_factory(&device, &layout, color_format, source, vertex);
        let make = |label, fragment, cull, blend, depth_write| {
            let all = wgpu::ColorWrites::ALL;
            factory(label, fragment, cull, blend, depth_write, all)
        };
        let back = Some(wgpu::Face::Back);
        let cutout_one_sided = make("cutout one-sided", cutout, back, None, true);
        [
            make("opaque", opaque, back, None, true),
            if cutout_cull == back {
                cutout_one_sided.clone()
            } else {
                make("cutout", cutout, cutout_cull, None, true)
            },
            make(
                "translucent",
                translucent,
                back,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                see_through_depth,
            ),
            cutout_one_sided,
        ]
    })
}

/// The terrain shader of a version, for an atlas of one page or of several.
fn terrain_source(v774: bool, paged: bool) -> &'static str {
    match (v774, paged) {
        (false, false) => SHADER,
        (false, true) => PAGED_SHADER,
        (true, false) => crate::v774::TERRAIN_SHADER,
        (true, true) => crate::v774::PAGED_TERRAIN_SHADER,
    }
}

fn base_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    paged: bool,
) -> Deferred<[wgpu::RenderPipeline; 4]> {
    terrain_pipelines(
        device,
        layout,
        color_format,
        terrain_source(false, paged).into(),
        ["vs_main", "fs_opaque", "fs_cutout", "fs_translucent"],
        None,
        false,
    )
}

fn v774_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    paged: bool,
) -> [Deferred<[wgpu::RenderPipeline; 4]>; 2] {
    [
        [
            "vs_v774",
            "fs_v774_opaque",
            "fs_v774_cutout",
            "fs_v774_translucent",
        ],
        [
            "vs_v774",
            "fs_v774_opaque_framed",
            "fs_v774_cutout_framed",
            "fs_v774_translucent_framed",
        ],
    ]
    .map(|names| {
        terrain_pipelines(
            device,
            layout,
            color_format,
            terrain_source(true, paged).into(),
            names,
            Some(wgpu::Face::Back),
            true,
        )
    })
}

impl WorldRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &FrameUniforms,
        atlas: &BlockAtlas,
        color_format: wgpu::TextureFormat,
        device_type: wgpu::DeviceType,
        multi_draw: bool,
    ) -> Self {
        let max_buffer = device.limits().max_buffer_size;
        let page_vertices = vertex_page_len(device_type, max_buffer);
        let largest_page =
            vertex_page_len(wgpu::DeviceType::DiscreteGpu, max_buffer).max(page_vertices);
        let small_pages = has_small_pages(device_type);
        if multi_draw {
            log::info!("chunk draws use one GPU command per pass and vertex page");
        } else {
            log::info!("chunk draws use the simple per-section path");
        }
        let can_cull = multi_draw && crate::cull::supported(device.features());
        let gpu_culling = forced_gpu_culling(std::env::var_os("MAKO_GPU_CULL"));
        let integrated = device_type == wgpu::DeviceType::IntegratedGpu;
        // The culling shaders come when a render distance first asks for them.
        let cull = (can_cull && gpu_culling == Some(true)).then(|| {
            log::info!("chunk sections are culled on the GPU (two-phase depth pyramid)");
            GpuCull::new(device)
        });
        log::info!(
            "chunk vertex pages are {} to {} MiB",
            u64::from(next_page_len(page_vertices, largest_page, small_pages, 0)) * VERTEX_SIZE
                / (1024 * 1024),
            u64::from(largest_page) * VERTEX_SIZE / (1024 * 1024)
        );
        let terrain = TerrainSettings::default();
        let atlas_copies = own_copies(atlas);
        crate::block_texture::allow_pages(device_type);
        let block = crate::block_texture::upload(device, queue, atlas, ATLAS_LEVELS);
        let atlas_texture = block.texture;
        let paged = atlas_texture.depth_or_array_layers() > 1;
        let atlas_flat = block.flat;
        let flat_view = flat_view(atlas_flat.as_ref());
        let (atlas_view, sampler) = atlas_view_and_sampler(
            device,
            &atlas_texture,
            terrain.mipmap_levels,
            atlas_copies.is_some(),
        );

        let fog_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fog"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let statics = StaticsUniform {
            tiles: shader_tiles(
                tile_table(&atlas.tiles, terrain.fancy),
                atlas_copies,
                &atlas_texture,
                &terrain,
                TextureFilter::default(),
            ),
        };
        let statics_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("statics"),
            contents: bytemuck::bytes_of(&statics),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let origin_buffer = origin_buffer(device, FIRST_SECTION_SLOTS);
        let palette_buffer = tint_buffer(device, FIRST_PALETTE_ENTRIES);
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("quad indices"),
            contents: bytemuck::cast_slice(&index_data()),
            usage: wgpu::BufferUsages::INDEX,
        });

        let layout = world_layout(device, paged);
        let frame_buffer = uniforms.buffer().clone();
        let bind_group = world_bind_group(
            device,
            &layout,
            &atlas_view,
            &sampler,
            slot_binding(
                &frame_buffer,
                Slot::World,
                std::mem::size_of::<FrameUniform>() as u64,
            ),
            [
                &statics_buffer,
                &origin_buffer,
                &fog_buffer,
                &palette_buffer,
            ],
        );
        let pipelines = base_pipelines(device, &layout, color_format, paged);

        Self {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            pipelines_v774: atlas
                .mips
                .is_some()
                .then(|| v774_pipelines(device, &layout, color_format, paged)),
            translucent_depth: Default::default(),
            glass_depth: Default::default(),
            color_format,
            bind_group,
            layout,
            frame_buffer,
            fog_buffer,
            statics_buffer,
            origin_buffer,
            palette_buffer,
            index_buffer,
            section_ids: instance_ids(device, FIRST_SECTION_SLOTS),
            atlas_tiles: atlas.tiles.clone(),
            atlas_copies,
            atlas_guttered: atlas.gutter >> block.shift > 0,
            atlas_flat,
            atlas_shift: block.shift,
            atlas_shrunk: block.shrunk,
            flat_view,
            ringed_tile: Vec::new(),
            tile_override: None,
            terrain,
            texture_filter: TextureFilter::default(),
            pages: Vec::new(),
            spare_page: None,
            trim_at: None,
            tidy_at: std::env::var_os("MAKO_PAGE_TIDY")
                .is_none_or(|value| value != "0")
                .then(Instant::now),
            emptying: None,
            palettes: FreeList::new(FIRST_PALETTE_ENTRIES),
            tints: Vec::new(),
            tint_capacity: FIRST_PALETTE_ENTRIES,
            slot_capacity: FIRST_SECTION_SLOTS,
            dirty_tints: Dirty::default(),
            dirty_slots: Dirty::default(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            lookup: HashMap::default(),
            fade_seconds: 0.0,
            fade_clock: 0.0,
            fading: HashMap::default(),
            empty: HashSet::default(),
            remember_empty: false,
            fade_eye: Vec3::ZERO,
            regions: HashMap::default(),
            places: Vec::new(),
            resident_vertices: 0,
            two_sided_sections: 0,
            visible: Vec::new(),
            by_page: Vec::new(),
            occlusion: Occlusion::default(),
            occlusion_enabled: true,
            eye_in_solid: false,
            render_distance: None,
            sun_brightness: 1.0,
            sky_light: None,
            boss_darken: 0.0,
            gamma: 0.0,
            darkness: [0.0; 2],
            ambient_light: 0.0,
            torch_flicker: 0.0,
            night_vision: 0.0,
            fullbright: 0.0,
            end_light: false,
            nether_faces: false,
            atlas_texture,
            atlas_view,
            atlas_sampler: sampler,
            companion_source: companion_source(atlas),
            companions: [None, None],
            checked: [false; 2],
            animator: None,
            tile_mips: TileMips::default(),
            page_vertices,
            largest_page,
            small_pages,
            multi_draw,
            indirect_buffer: None,
            page_counts: Vec::new(),
            indirect: Vec::new(),
            draw_groups: [Vec::new(), Vec::new(), Vec::new()],
            stats: WorldStats::default(),
            generation: 0,
            looks: 0,
            frame: FrameUniform::zeroed(),
            prepared: None,
            view: None,
            ranked_forward: Vec3::ZERO,
            view_turns: 0,
            cull,
            can_cull,
            depth: None,
            gpu_culling,
            integrated,
            relative: None,
            culling_now: false,
            translucent: Vec::new(),
            see_through: SeeThrough::default(),
            block_generation: 0,
            entity_table: None,
            entity_scratch: Vec::new(),
            shadow: ShadowDraws::default(),
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Whether synchronous section rebuilds need per-quad states too.
    pub fn needs_block_ids(&self) -> bool {
        self.entity_table.is_some()
    }

    pub(crate) fn block_generation(&self) -> Option<u64> {
        self.needs_block_ids().then_some(self.block_generation)
    }

    /// Release the terrain streams, shadow draws and depth pipeline on unload.
    pub(crate) fn clear_pack_resources(&mut self) {
        self.set_entity_table(None);
        self.shadow = ShadowDraws::default();
        self.companions = [None, None];
        self.checked = [false; 2];
        self.translucent_depth.take();
        self.glass_depth.take();
    }

    /// Starts (or stops) keeping the block of each vertex on the GPU.
    pub(crate) fn set_entity_table(&mut self, table: Option<EntityTable>) {
        if table.is_none() && self.entity_table.is_none() {
            return;
        }
        self.entity_table = table;
        let Some(table) = &self.entity_table else {
            self.entity_scratch = Vec::new();
            for page in &mut self.pages {
                page.entities = None;
            }
            return;
        };
        self.block_generation = self.block_generation.wrapping_add(1);
        for page in &mut self.pages {
            if page.buffer.is_some() {
                let vertices = page.free.capacity();
                page.entities
                    .get_or_insert_with(|| entity_buffer(&self.device, vertices));
            }
        }
        // Existing sections have no CPU copy of their states. Use the unknown
        // sentinel until the queue replaces them, not stale IDs from another pack.
        for section in self.slots.iter().flatten() {
            entity_stream(table, &[], section.len, &mut self.entity_scratch);
            if let Some(buffer) = &self.pages[section.page as usize].entities {
                self.queue.write_buffer(
                    buffer,
                    u64::from(section.offset) * ENTITY_SIZE,
                    bytemuck::cast_slice(&self.entity_scratch),
                );
            }
        }
    }

    fn upload_blocks(&mut self, mesh: &SectionMesh, page: usize, offset: u32) {
        if let (Some(table), Some(buffer)) = (&self.entity_table, &self.pages[page].entities) {
            let len = mesh.vertices.len() as u32;
            entity_stream(table, &mesh.blocks, len, &mut self.entity_scratch);
            self.queue.write_buffer(
                buffer,
                u64::from(offset) * ENTITY_SIZE,
                bytemuck::cast_slice(&self.entity_scratch),
            );
        }
    }

    /// Draws one kind of terrain (0 opaque, 1 cutout, 2 translucent), with a shader pack's pipeline if there is
    /// one. `late` is the second half of two-phase culling.
    pub(crate) fn draw_kind(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        late: bool,
        look: Option<&PackTerrain<'_>>,
    ) {
        if kind == TRANSLUCENT {
            if !late {
                self.draw_translucent_with(pass, look);
            }
        } else if self.culling_now {
            self.draw_culled_with(pass, kind..kind + 1, u32::from(late), look);
        } else if !late {
            self.draw_listed(pass, kind, look);
        }
    }

    /// The translucent terrain draws no depth, so that what is behind it can still be drawn. Shader packs need
    /// to know where the water is, though: this draws nothing but that, after the color.
    pub(crate) fn draw_translucent_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        let look = PackTerrain {
            pipeline: self.translucent_depth.get_or_init(|| {
                let make = terrain_pipeline_factory(
                    &self.device,
                    &self.layout,
                    self.color_format,
                    terrain_source(false, self.paged()).into(),
                    "vs_main",
                );
                make(
                    "translucent depth",
                    "fs_cutout",
                    Some(wgpu::Face::Back),
                    None,
                    true,
                    wgpu::ColorWrites::empty(),
                )
            }),
            group: 0,
            entities: false,
        };
        self.draw_kind(pass, TRANSLUCENT, false, Some(&look));
    }

    /// Whether see-through terrain of 1.21.11 is in view, which hides what is behind it.
    pub(crate) fn shows_glass(&self) -> bool {
        self.see_through_hides() && !self.translucent.is_empty()
    }

    /// Draws only the depth of the see-through terrain of 1.21.11.
    pub(crate) fn draw_glass_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        let look = PackTerrain {
            pipeline: self.glass_depth.get_or_init(|| {
                let make = terrain_pipeline_factory(
                    &self.device,
                    &self.layout,
                    self.color_format,
                    terrain_source(true, self.paged()).into(),
                    "vs_v774",
                );
                let back = Some(wgpu::Face::Back);
                let hidden = wgpu::ColorWrites::empty();
                make(
                    "glass depth",
                    "fs_v774_translucent",
                    back,
                    None,
                    true,
                    hidden,
                )
            }),
            group: 0,
            entities: false,
        };
        self.draw_translucent_with(pass, Some(&look));
    }

    /// Finds the sections for `draw_shadow`. `view_proj` maps positions relative to the render origin, and nothing
    /// further than `reach` from the eye casts a shadow. Call after `prepare`.
    pub(crate) fn prepare_shadow(&mut self, view_proj: &Mat4, reach: Option<f32>) {
        profiling::scope!("world prepare shadow");
        let Some(relative) = self.relative else {
            return;
        };
        let frustum = Frustum::from_view_proj(view_proj);
        let shift = relative.origin.as_vec3();
        let shadow = &mut self.shadow;
        shadow.slots.clear();
        shadow.draws.clear();
        shadow.groups.iter_mut().for_each(Vec::clear);
        for (slot, section) in (0..).zip(&self.slots) {
            let Some(section) = section else { continue };
            let min = section_min(section.pos);
            let [lo, hi] = section
                .bounds
                .map(|b| min + Vec3::from(b.map(f32::from)) - shift);
            let near = relative.eye.clamp(lo, hi);
            if reach.is_none_or(|reach| near.distance_squared(relative.eye) <= reach * reach)
                && frustum.intersects_aabb(lo, hi)
            {
                shadow.slots.push((section.page, slot));
            }
        }
        shadow.slots.sort_unstable();
        for (kind, groups) in shadow.groups.iter_mut().enumerate() {
            for (page, slot) in &shadow.slots {
                let Some(section) = &self.slots[*slot as usize] else {
                    continue;
                };
                if section.counts[kind] == 0 {
                    continue;
                }
                if groups.last().is_none_or(|group| group.page != *page) {
                    groups.push(DrawGroup {
                        page: *page,
                        first: shadow.draws.len() as u32,
                        count: 0,
                    });
                }
                if let Some(group) = groups.last_mut() {
                    group.count += 1;
                }
                let before: u32 = section.counts[..kind].iter().sum();
                shadow.draws.push(DrawIndexedIndirect {
                    index_count: section.counts[kind] / 4 * 6,
                    instance_count: 1,
                    first_index: 0,
                    base_vertex: (section.offset + before) as i32,
                    first_instance: *slot,
                });
            }
        }
        if self.multi_draw && !shadow.draws.is_empty() {
            let bytes: &[u8] = bytemuck::cast_slice(&shadow.draws);
            let size = bytes.len() as u64;
            if shadow.buffer.as_ref().is_none_or(|b| b.size() < size) {
                shadow.buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("shadow draws"),
                    size: size.next_power_of_two(),
                    usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            if let Some(buffer) = &shadow.buffer {
                self.queue.write_buffer(buffer, 0, bytes);
            }
        }
    }

    /// Draws one kind of the terrain that `prepare_shadow` found.
    pub(crate) fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        look: &PackTerrain<'_>,
    ) {
        let shadow = &self.shadow;
        let groups = &shadow.groups[kind];
        if groups.is_empty() {
            return;
        }
        self.bind_world(pass, Some(look));
        pass.set_pipeline(look.pipeline);
        for group in groups {
            if !self.set_page(pass, group.page, Some(look)) {
                continue;
            }
            match shadow.buffer.as_ref().filter(|_| self.multi_draw) {
                Some(buffer) => {
                    let offset = u64::from(group.first) * INDIRECT_STRIDE;
                    pass.multi_draw_indexed_indirect(buffer, offset, group.count);
                }
                None => {
                    let first = group.first as usize;
                    for draw in &shadow.draws[first..first + group.count as usize] {
                        pass.draw_indexed(
                            0..draw.index_count,
                            draw.base_vertex,
                            draw.first_instance..draw.first_instance + 1,
                        );
                    }
                }
            }
        }
    }

    /// Whether see-through terrain hides what is drawn after it: in 1.21.11 clouds, rain and
    /// particles behind stained glass, ice or water are not seen.
    pub fn see_through_hides(&self) -> bool {
        self.atlas_copies.is_some()
    }

    /// The atlas as one 2D texture: a smaller copy of it if it has several pages.
    pub fn atlas_view(&self) -> &wgpu::TextureView {
        self.flat_view.as_ref().unwrap_or(&self.atlas_view)
    }

    /// The finest size of a block texture that did not fit, and the size it was made.
    pub fn atlas_shrunk(&self) -> Option<[u32; 2]> {
        self.atlas_shrunk
    }

    fn paged(&self) -> bool {
        self.atlas_texture.depth_or_array_layers() > 1
    }

    /// The `_n` and the `_s` textures of the atlas, each only if it is `wanted` and there are any.
    pub(crate) fn companions(&mut self, wanted: [bool; 2]) -> [Option<wgpu::TextureView>; 2] {
        let Self {
            companion_source,
            companions,
            device,
            queue,
            terrain,
            ..
        } = self;
        let images = [
            ("block normals", "_n", crate::atlas::FLAT_NORMAL),
            ("block specular", "_s", crate::atlas::NO_SPECULAR),
        ];
        for (index, ((slot, wanted), (label, suffix, default))) in
            companions.iter_mut().zip(wanted).zip(images).enumerate()
        {
            if !wanted {
                *slot = None;
                self.checked[index] = false;
                continue;
            }
            if std::mem::replace(&mut self.checked[index], true) {
                continue;
            }
            let image = companion_source
                .as_deref()
                .and_then(|atlas| crate::atlas::companion(atlas, suffix, default));
            if let Some(image) = image {
                let chain = data_mip_chain(&image, terrain.mipmap_levels);
                let texture = chain_texture(device, queue, label, &chain);
                *slot = Some(texture.create_view(&Default::default()));
            }
        }
        companions.clone()
    }

    pub fn boss_darken(&self) -> f32 {
        self.boss_darken
    }

    /// Whether the tiles are those of [`Self::set_tile_table`].
    pub fn has_tile_table(&self) -> bool {
        self.tile_override.is_some()
    }

    pub fn light_params(&self) -> [f32; 4] {
        [
            self.sky_light
                .map_or(self.sun_brightness, |[_, green, blue]| {
                    // Two channels of 12 bits in one lane, up to 2; red goes into `light_extra`.
                    (blue * 2047.5).round() * 4096.0 + (green * 2047.5).round()
                }),
            self.brightness_option(),
            if self.dimming() > 0.0 {
                -self.dimming()
            } else {
                self.ambient_light
            },
            self.torch_flicker,
        ]
    }

    pub fn light_extra(&self) -> [f32; 4] {
        [
            if self.nether_faces {
                -1.0
            } else {
                f32::from(u8::from(self.end_light))
            },
            self.brightening(),
            self.torch_flicker,
            self.sky_light.map_or(0.0, |[red, ..]| 1.0 + red),
        ]
    }

    pub fn set_animations(&mut self, animator: Animator) {
        self.animator = (!animator.is_empty()).then_some(animator);
    }

    pub fn advance_animations(&mut self, seconds: f64, all: bool) {
        profiling::scope!("animated textures");
        let Some(animator) = &mut self.animator else {
            return;
        };
        let texture = &self.atlas_texture;
        let flat = self.atlas_flat.as_ref();
        let shift = self.atlas_shift;
        let queue = &self.queue;
        let levels = texture.mip_level_count() + shift;
        let mips = &mut self.tile_mips;
        let looks = &mut self.looks;
        let mut ringed = self.atlas_guttered.then_some(&mut self.ringed_tile);
        let mut write = |level: u32, x: u32, y: u32, size: u32, rgba: &[u8]| {
            // Copies the atlas had before it was halved to fit the device.
            let Some(level) = level.checked_sub(shift) else {
                return;
            };
            if size == 0 {
                return;
            }
            if let Some((flat, from)) = flat
                && let Some(level) = level.checked_sub(*from)
            {
                write_tile(queue, flat, level, x, y, size, rgba);
            }
            match &mut ringed {
                Some(ringed) => {
                    ring(ringed, size as usize, rgba);
                    write_tile(queue, texture, level, x - 1, y - 1, size + 2, ringed);
                }
                None => write_tile(queue, texture, level, x, y, size, rgba),
            }
        };
        animator.advance(seconds, all, |update| {
            *looks += 1;
            write(0, update.x, update.y, update.size, update.rgba);
            if !update.mips.is_empty() {
                for (level, rgba) in (1..levels).zip(update.mips) {
                    write(
                        level,
                        update.x >> level,
                        update.y >> level,
                        update.size >> level,
                        rgba,
                    );
                }
                return;
            }
            mips.for_each_level(update.rgba, update.size, levels, |level, size, rgba| {
                write(level, update.x >> level, update.y >> level, size, rgba);
            });
        });
    }

    pub fn stats(&self) -> WorldStats {
        self.stats
    }

    /// Keeps the vertices until they are written, so they are not copied first.
    pub fn update_section(&mut self, pos: SectionPos, mut mesh: SectionMesh) {
        let Some(place) = self.place_section(pos, &mesh) else {
            return;
        };
        if mesh.sorted {
            self.sort_see_through(place.slot, pos, &mut mesh);
        }
        let vertices = Box::new(VertexBytes(mesh.vertices));
        self.queue
            .write_buffer_shared(&place.buffer, place.offset, vertices);
    }

    /// Puts the see-through faces in order for the camera and keeps them, to follow it.
    fn sort_see_through(&mut self, slot: u32, pos: SectionPos, mesh: &mut SectionMesh) {
        let solid = (mesh.counts[0] + mesh.counts[CUTOUT]) as usize;
        let faces = &mut mesh.vertices[solid..];
        let sorted = self.see_through.insert(slot, section_min(pos), faces);
        faces.copy_from_slice(&sorted);
    }

    /// Gives the section its place. Returns where its vertices have to be written.
    fn place_section(&mut self, pos: SectionPos, mesh: &SectionMesh) -> Option<VertexPlace> {
        profiling::scope!("update_section");
        let opened = self.occlusion.record(pos, mesh.connectivity);
        let there = self.lookup.get(&pos).copied();
        let same = match there.and_then(|slot| self.slots[slot as usize].as_ref()) {
            Some(section) => mesh.digest != 0 && section.digest == mesh.digest,
            None => mesh.is_empty(),
        };
        let was_empty = if mesh.is_empty() {
            self.remember_empty && !self.empty.insert(pos)
        } else {
            self.empty.remove(&pos)
        };
        if same && !opened {
            return None;
        }
        self.generation += 1;
        self.looks_changed_at(pos);
        if same {
            return None;
        }
        let too_big = mesh.quad_count() > MAX_QUADS_PER_SECTION as usize;
        if too_big {
            log::warn!("{} faces are too many, dropping {pos:?}", mesh.quad_count());
        }
        if mesh.is_empty() || too_big {
            self.drop_resident(pos);
            return None;
        }
        let len = mesh.vertices.len() as u32;
        let slot = match there {
            Some(slot) => {
                self.release_allocation(slot);
                slot
            }
            None => {
                let slot = match self.free_slots.pop() {
                    Some(slot) => slot,
                    None if self.slots.len() < MAX_SECTION_SLOTS => {
                        self.slots.push(None);
                        (self.slots.len() - 1) as u32
                    }
                    None => {
                        log::warn!("out of section slots, dropping {pos:?}");
                        return None;
                    }
                };
                self.lookup.insert(pos, slot);
                let center = section_min(pos) + Vec3::splat(SECTION_EXTENT * 0.5);
                let far = center.distance(self.fade_eye) > FADE_NEAR;
                if self.fade_seconds > 0.0 && far && !was_empty {
                    self.fading.insert(pos, self.fade_clock);
                }
                slot
            }
        };
        let tints = mesh.used_tints();
        let tint_len = tints.len() as u32;
        let Some(tint_base) = self.store_tints(tints) else {
            log::warn!("out of tint palette space, dropping {pos:?}");
            self.drop_resident(pos);
            return None;
        };
        let Some((page, offset)) = self.allocate(len) else {
            log::warn!("cannot allocate {len} vertices for {pos:?}");
            self.palettes.free(tint_base, tint_len);
            self.drop_resident(pos);
            return None;
        };
        let min = section_min(pos);
        self.resident_vertices += u64::from(len);
        let two_sided = has_two_sided_cutout(mesh);
        self.two_sided_sections += u32::from(two_sided);
        self.slots[slot as usize] = Some(GpuSection {
            pos,
            min,
            bounds: mesh.bounds,
            page: page as u32,
            offset,
            len,
            palette: (tint_base, tint_len),
            counts: mesh.counts,
            face_counts: mesh.face_counts,
            stamp: self.fading.get(&pos).map_or(0, |&from| fade_stamp(from)),
            two_sided,
            digest: mesh.digest,
        });
        self.dirty_slots.mark(slot, 1);
        self.track_section(slot);
        self.upload_blocks(mesh, page, offset);
        Some(VertexPlace {
            buffer: self.pages[page].buffer.clone()?,
            offset: u64::from(offset) * VERTEX_SIZE,
            slot,
        })
    }

    fn store_tints(&mut self, tints: &[u32]) -> Option<u32> {
        let len = tints.len() as u32;
        let base = loop {
            if let Some(base) = self.palettes.alloc(len) {
                break base;
            }
            let capacity = self.palettes.capacity();
            if capacity >= PALETTE_ENTRIES {
                return None;
            }
            self.palettes.grow(capacity * 2);
        };
        let start = base as usize;
        let end = start + tints.len();
        if self.tints.len() < end {
            self.tints.resize(end, 0);
        }
        self.tints[start..end].copy_from_slice(tints);
        self.dirty_tints.mark(base, len);
        Some(base)
    }

    /// Writes the origins, tints and cull records that changed since the last frame. Every buffer
    /// write costs the queue a staging buffer, so neighbours go in one write.
    fn write_changed_sections(&mut self) {
        let slots = self.slots.len() as u32;
        let entries = self.palettes.capacity();
        let more_slots = slots > self.slot_capacity;
        let more_tints = entries > self.tint_capacity;
        if more_slots {
            self.slot_capacity = slots.next_power_of_two();
            self.origin_buffer = origin_buffer(&self.device, self.slot_capacity);
            self.section_ids = instance_ids(&self.device, self.slot_capacity);
            self.dirty_slots.mark_all(slots);
        }
        if more_tints {
            self.tint_capacity = entries;
            self.palette_buffer = tint_buffer(&self.device, entries);
            self.dirty_tints.mark_all(self.tints.len() as u32);
        }
        if more_slots || more_tints {
            self.bind();
        }
        if let Some(cull) = &mut self.cull
            && cull.needs_slots(slots)
        {
            cull.grow_slots(slots);
            self.dirty_slots.mark_all(slots);
        }
        self.dirty_tints.drain(TINT_WRITE_GAP, |range| {
            self.queue.write_buffer(
                &self.palette_buffer,
                u64::from(range.start) * 4,
                bytemuck::cast_slice(&self.tints[range.start as usize..range.end as usize]),
            );
        });
        if self.dirty_slots.is_empty() {
            return;
        }
        let mut origins: Vec<[u32; 4]> = Vec::new();
        let mut records: Vec<Record> = Vec::new();
        self.dirty_slots.drain(SLOT_WRITE_GAP, |range| {
            let changed = &self.slots[range.start as usize..range.end as usize];
            origins.clear();
            origins.extend(changed.iter().map(|s| {
                s.as_ref().map_or([0; 4], |s| {
                    section_origin(s.pos, s.palette.0 | u32::from(s.stamp) << 24)
                })
            }));
            self.queue.write_buffer(
                &self.origin_buffer,
                u64::from(range.start) * ORIGIN_BYTES,
                bytemuck::cast_slice(&origins),
            );
            if let Some(cull) = &self.cull {
                records.clear();
                records.extend(
                    changed
                        .iter()
                        .map(|s| s.as_ref().map_or_else(Record::default, Self::record)),
                );
                cull.write_records(&self.queue, range.start, &records);
            }
        });
    }

    fn bind(&mut self) {
        self.bind_group = world_bind_group(
            &self.device,
            &self.layout,
            &self.atlas_view,
            &self.atlas_sampler,
            slot_binding(
                &self.frame_buffer,
                Slot::World,
                std::mem::size_of::<FrameUniform>() as u64,
            ),
            [
                &self.statics_buffer,
                &self.origin_buffer,
                &self.fog_buffer,
                &self.palette_buffer,
            ],
        );
    }

    /// How long a new section fades in, and how many do now.
    #[cfg(test)]
    pub(crate) fn fades(&self) -> (f32, usize) {
        (self.fade_seconds, self.fading.len())
    }

    /// Forgets every fade: from now on sections show at once.
    pub fn reset_fades(&mut self) {
        self.fade_seconds = 0.0;
        self.fading.clear();
        self.empty.clear();
        self.remember_empty = false;
    }

    /// From now on the first block of a section that was here without one does not fade. Has to be
    /// called before the first section comes: most of them do while the loading screen is open.
    pub fn remember_empty_sections(&mut self) {
        self.remember_empty = true;
    }

    /// Brings new sections out of the fog, one frame of `dt` seconds on. The shader does the
    /// fade from the stamp; a finished one loses it before the clock comes round.
    pub fn advance_fades(&mut self, seconds: f32, eye: Vec3, dt: f32) {
        self.fade_seconds = seconds;
        self.fade_eye = eye;
        self.fade_clock += f64::from(dt.max(0.0));
        let mut fading = std::mem::take(&mut self.fading);
        fading.retain(|pos, from| {
            let Some(&slot) = self.lookup.get(pos) else {
                return false;
            };
            let Some(section) = &mut self.slots[slot as usize] else {
                return false;
            };
            let going = self.fade_clock - *from < f64::from(seconds);
            if !going {
                section.stamp = 0;
                self.dirty_slots.mark(slot, 1);
            }
            going
        });
        self.fading = fading;
    }

    pub(crate) fn set_atlas(&mut self, atlas: &BlockAtlas) {
        self.atlas_tiles.clone_from(&atlas.tiles);
        self.atlas_copies = own_copies(atlas);
        self.companion_source = companion_source(atlas);
        let was_paged = self.paged();
        let block = crate::block_texture::upload(&self.device, &self.queue, atlas, ATLAS_LEVELS);
        self.atlas_guttered = atlas.gutter >> block.shift > 0;
        self.atlas_texture = block.texture;
        self.flat_view = flat_view(block.flat.as_ref());
        self.atlas_flat = block.flat;
        self.atlas_shift = block.shift;
        self.atlas_shrunk = block.shrunk;
        let paged = self.paged();
        if paged != was_paged {
            self.layout = world_layout(&self.device, paged);
            self.pipelines = base_pipelines(&self.device, &self.layout, self.color_format, paged);
            self.pipelines_v774 = None;
            self.translucent_depth = Default::default();
            self.glass_depth = Default::default();
        }
        if atlas.mips.is_some() && self.pipelines_v774.is_none() {
            self.pipelines_v774 = Some(v774_pipelines(
                &self.device,
                &self.layout,
                self.color_format,
                paged,
            ));
        }
        self.view_atlas();
        self.update_tiles();
    }

    pub fn set_eye_in_solid(&mut self, solid: bool) {
        if self.eye_in_solid != solid {
            self.eye_in_solid = solid;
            self.generation += 1;
            self.looks += 1;
        }
    }

    pub fn set_occlusion_culling(&mut self, enabled: bool) {
        if self.occlusion_enabled != enabled {
            self.occlusion_enabled = enabled;
            self.generation += 1;
            self.looks += 1;
        }
    }

    pub fn set_occlusion_refresh(&mut self, refresh: std::time::Duration) {
        self.occlusion.set_refresh(refresh);
    }

    pub fn set_fog(&self, fog: &FogUniform) {
        self.queue
            .write_buffer(&self.fog_buffer, 0, bytemuck::bytes_of(fog));
    }

    pub fn set_relative_view(&mut self, relative: Option<RelativeView>) {
        self.relative = relative;
    }

    pub fn set_render_distance(&mut self, chunks: Option<u32>) {
        if self.render_distance != chunks {
            self.render_distance = chunks;
            self.occlusion.set_view_chunks(chunks);
            self.generation += 1;
            self.looks += 1;
        }
    }

    pub fn set_sun_brightness(&mut self, brightness: f32) {
        self.sun_brightness = brightness.clamp(0.0, 1.0);
    }

    /// The 1.21.11 boss bar world darkening, 0 to 1 (the wither's `darken` flag).
    pub fn set_boss_darken(&mut self, amount: f32) {
        self.boss_darken = amount.clamp(0.0, 1.0);
    }

    pub fn set_sky_light(&mut self, color: Option<[f32; 3]>) {
        self.sky_light = color.map(|c| c.map(|v| v.clamp(0.0, 2.0)));
    }

    pub fn lighting(&self) -> crate::daylight::Lighting {
        crate::daylight::Lighting {
            sun: self.sun_brightness,
            gamma: self.gamma,
            dimming: [self.dimming(), self.darkness[1]],
            boss: self.boss_darken,
            ambient: self.ambient_light,
            flicker: self.torch_flicker,
            end: self.end_light,
            night_vision: self.brightening(),
            sky_light: self.sky_light,
        }
    }

    fn brightening(&self) -> f32 {
        self.night_vision.max(self.fullbright)
    }

    pub fn set_night_vision(&mut self, strength: f32) {
        self.night_vision = strength.clamp(0.0, 1.0);
    }

    pub fn set_fullbright(&mut self, strength: f32) {
        self.fullbright = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_torch_flicker(&mut self, flicker: f32) {
        self.torch_flicker = flicker;
    }

    pub fn set_nether_faces(&mut self, nether: bool) {
        self.nether_faces = nether;
    }

    pub fn set_end_light(&mut self, end: bool) {
        self.end_light = end;
    }

    pub fn set_gamma(&mut self, gamma: f32) {
        self.gamma = gamma.clamp(0.0, 1.0);
    }

    /// `light` comes off the light in a dimension without ambient light, `option` off the
    /// brightness option.
    pub fn set_darkness(&mut self, light: f32, option: f32) {
        self.darkness = [light.max(0.0), option.max(0.0)];
    }

    fn dimming(&self) -> f32 {
        if self.ambient_light > 0.0 {
            0.0
        } else {
            self.darkness[0]
        }
    }

    fn brightness_option(&self) -> f32 {
        (self.gamma - self.darkness[1]).max(0.0)
    }

    pub fn set_ambient_light(&mut self, ambient: f32) {
        self.ambient_light = ambient.clamp(0.0, 1.0);
    }

    pub fn terrain_settings(&self) -> TerrainSettings {
        self.terrain
    }

    pub fn set_terrain_settings(&mut self, settings: TerrainSettings) {
        let settings = TerrainSettings {
            smooth_lighting: settings.smooth_lighting.min(2),
            mipmap_levels: settings.mipmap_levels.min(ATLAS_LEVELS),
            ..settings
        };
        if settings == self.terrain {
            return;
        }
        let old = self.terrain;
        self.terrain = settings;
        if settings.mipmap_levels != old.mipmap_levels {
            self.view_atlas();
        }
        if settings.fancy != old.fancy
            || (self.atlas_copies.is_some() && settings.mipmap_levels != old.mipmap_levels)
        {
            self.update_tiles();
        }
    }

    pub fn set_texture_filter(&mut self, filter: TextureFilter) {
        if filter != self.texture_filter {
            self.texture_filter = filter;
            self.update_tiles();
        }
    }

    fn view_atlas(&mut self) {
        let (view, sampler) = atlas_view_and_sampler(
            &self.device,
            &self.atlas_texture,
            self.terrain.mipmap_levels,
            self.atlas_copies.is_some(),
        );
        self.atlas_view = view;
        self.atlas_sampler = sampler;
        self.bind();
        self.companions = [None, None];
        self.checked = [false; 2];
    }

    pub fn set_tile_table(&mut self, tiles: Vec<[f32; 4]>) {
        self.tile_override = Some(tiles);
        self.update_tiles();
    }

    /// Back to the tiles of the block atlas, as before any `set_tile_table`.
    pub fn clear_tile_table(&mut self) {
        self.tile_override = None;
        self.update_tiles();
    }

    /// Takes back the light of a game's world and its tiles, see `Renderer::leave_game`.
    pub fn leave_game(&mut self) {
        let Self {
            tile_override,
            eye_in_solid,
            sun_brightness,
            sky_light,
            boss_darken,
            darkness,
            ambient_light,
            torch_flicker,
            night_vision,
            fullbright,
            end_light,
            nether_faces,
            relative,
            animator: _,
            device: _,
            queue: _,
            pipelines: _,
            bind_group: _,
            layout: _,
            frame_buffer: _,
            fog_buffer: _,
            statics_buffer: _,
            origin_buffer: _,
            palette_buffer: _,
            index_buffer: _,
            section_ids: _,
            atlas_tiles: _,
            atlas_copies: _,
            atlas_guttered: _,
            ringed_tile: _,
            terrain: _,
            texture_filter: _,
            pages: _,
            spare_page: _,
            palettes: _,
            slots: _,
            free_slots: _,
            lookup: _,
            regions: _,
            resident_vertices: _,
            visible: _,
            by_page: _,
            occlusion: _,
            occlusion_enabled: _,
            render_distance: _,
            gamma: _,
            atlas_texture: _,
            atlas_flat: _,
            atlas_shift: _,
            atlas_shrunk: _,
            flat_view: _,
            atlas_view: _,
            tile_mips: _,
            page_vertices: _,
            multi_draw: _,
            indirect_buffer: _,
            page_counts: _,
            indirect: _,
            draw_groups: _,
            stats: _,
            generation: _,
            looks: _,
            frame: _,
            prepared: _,
            view: _,
            ranked_forward: _,
            view_turns: _,
            cull: _,
            gpu_culling: _,
            integrated: _,
            culling_now: _,
            translucent: _,
            pipelines_v774: _,
            translucent_depth: _,
            glass_depth: _,
            companion_source: _,
            companions: _,
            checked: _,
            block_generation: _,
            entity_table: _,
            entity_scratch: _,
            shadow: _,
            color_format: _,
            fade_seconds: _,
            fade_clock: _,
            fading: _,
            empty: _,
            remember_empty: _,
            fade_eye: _,
            see_through: _,
            atlas_sampler: _,
            can_cull: _,
            depth: _,
            dirty_slots: _,
            dirty_tints: _,
            emptying: _,
            largest_page: _,
            places: _,
            slot_capacity: _,
            small_pages: _,
            tidy_at: _,
            tint_capacity: _,
            tints: _,
            trim_at: _,
            two_sided_sections: _,
        } = self;
        *tile_override = None;
        *eye_in_solid = false;
        *sun_brightness = 1.0;
        *sky_light = None;
        *boss_darken = 0.0;
        *darkness = [0.0; 2];
        *ambient_light = 0.0;
        *torch_flicker = 0.0;
        *night_vision = 0.0;
        *fullbright = 0.0;
        *end_light = false;
        *nether_faces = false;
        *relative = None;
        self.reset_fades();
        self.set_animations(Animator::new(Vec::new()));
    }

    /// Where each texture lies in the block atlas. The picture itself is only on the GPU.
    pub fn atlas_tiles(&self) -> &HashMap<String, UvRect> {
        &self.atlas_tiles
    }

    /// Fills the tile table again, once the block models and with them their textures are known.
    pub fn refresh_tiles(&mut self) {
        self.update_tiles();
    }

    fn update_tiles(&mut self) {
        self.looks += 1;
        let tiles = match &self.tile_override {
            Some(table) => {
                let mut out = [table.first().copied().unwrap_or([0.0, 0.0, 1.0, 1.0]); MAX_TILES];
                for (slot, rect) in out.iter_mut().zip(table) {
                    *slot = *rect;
                }
                out
            }
            None => tile_table(&self.atlas_tiles, self.terrain.fancy),
        };
        let tiles = shader_tiles(
            tiles,
            self.atlas_copies,
            &self.atlas_texture,
            &self.terrain,
            self.texture_filter,
        );
        let statics = StaticsUniform { tiles };
        self.queue
            .write_buffer(&self.statics_buffer, 0, bytemuck::bytes_of(&statics));
    }

    pub fn render_distance(&self) -> Option<u32> {
        self.render_distance
    }

    pub fn occlusion_culling(&self) -> bool {
        self.occlusion_enabled
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.looks += 1;
        self.occlusion.clear();
        self.empty.clear();
        let resident: Vec<SectionPos> = self.resident_positions().collect();
        for pos in resident {
            self.remove_section(pos);
        }
    }

    /// Notes a change of the picture, if the section can be in it. That is asked for the view of the last frame:
    /// another view asks for a new picture anyway.
    fn looks_changed_at(&mut self, pos: SectionPos) {
        // Models and the wide faces of the 1.21.11 terrain can reach out of their section.
        let around = Vec3::splat(SECTION_EXTENT);
        let hidden = self.view.is_some_and(|(frustum, shift)| {
            let min = section_min(pos) - shift;
            !frustum.intersects_aabb(min - around, min + around * 2.0)
        });
        self.looks += u64::from(!hidden);
    }

    pub fn remove_section(&mut self, pos: SectionPos) {
        self.generation += 1;
        self.looks_changed_at(pos);
        self.occlusion.forget(pos);
        self.empty.remove(&pos);
        self.drop_resident(pos);
    }

    fn record(s: &GpuSection) -> Record {
        let [opaque, cutout, _] = s.face_counts;
        Record {
            min: s.min.to_array(),
            offset: s.offset,
            bounds: s.bounds.map(pack_bounds),
            opaque_len: s.counts[0],
            solid_len: s.counts[0] + s.counts[CUTOUT],
            faces: std::array::from_fn(|face| (opaque[face] / 4) | ((cutout[face] / 4) << 16)),
            pad: 0,
        }
    }

    fn track_section(&mut self, slot: u32) {
        let Some(s) = self.slots[slot as usize] else {
            return;
        };
        if self.places.len() <= slot as usize {
            self.places.resize(slot as usize + 1, 0);
        }
        self.regions.entry(region_of(s.pos)).or_default().insert(
            s.placed(slot),
            s.counts[TRANSLUCENT] > 0,
            &mut self.places,
        );
        let Some(cull) = &mut self.cull else {
            return;
        };
        cull.add_section(slot, s.page, s.counts, s.min);
    }

    pub fn set_depth(&mut self, depth: &wgpu::TextureView, width: u32, height: u32) {
        if self.can_cull {
            self.depth = Some((depth.clone(), width, height));
        }
        if let Some(cull) = &mut self.cull {
            cull.set_depth(depth, width, height);
        }
    }

    fn wants_gpu_culling(&self) -> bool {
        !self.lookup.is_empty()
            && gpu_culling_for(self.gpu_culling, self.integrated, self.render_distance)
    }

    fn make_cull(&mut self) {
        log::info!("chunk sections are culled on the GPU from now on (two-phase depth pyramid)");
        let mut cull = if self.gpu_culling == Some(true) {
            GpuCull::new(&self.device)
        } else {
            GpuCull::compiled_ahead(&self.device)
        };
        if let Some((depth, width, height)) = &self.depth {
            cull.set_depth(depth, *width, *height);
        }
        for (slot, s) in self.slots.iter().enumerate() {
            if let Some(s) = s {
                cull.add_section(slot as u32, s.page, s.counts, s.min);
            }
        }
        self.dirty_slots.mark_all(self.slots.len() as u32);
        self.cull = Some(cull);
    }

    pub fn reset_gpu_culling(&mut self) {
        self.force_gpu_culling(forced_gpu_culling(std::env::var_os("MAKO_GPU_CULL")));
    }

    pub fn set_gpu_culling(&mut self, enabled: bool) {
        self.force_gpu_culling(Some(enabled));
    }

    fn force_gpu_culling(&mut self, forced: Option<bool>) {
        if self.gpu_culling != forced {
            self.gpu_culling = forced;
            self.prepared = None;
        }
    }

    pub fn culls_on_gpu(&self) -> bool {
        self.culling_now
    }

    pub fn culls_this_frame(&self) -> bool {
        self.culling_now && self.cull.as_ref().is_some_and(GpuCull::runs)
    }

    pub fn cull_splits(&self) -> bool {
        self.cull.as_ref().is_some_and(GpuCull::splits)
    }

    pub fn cull_early(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        match (self.culling_now, &mut self.cull) {
            (true, Some(cull)) => cull.cull_early(encoder),
            _ => None,
        }
    }

    /// `depth` as in `GpuCull::cull_late`.
    pub fn cull_late(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        depth: Option<&wgpu::TextureView>,
    ) -> Option<Readback> {
        match (self.culling_now, &mut self.cull) {
            (true, Some(cull)) => cull.cull_late(encoder, depth),
            _ => None,
        }
    }

    pub fn draw_late(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw late");
        self.draw_culled(pass, 0..2, 1);
    }

    fn draw_culled(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        phase: u32,
    ) {
        self.draw_culled_with(pass, kinds, phase, None);
    }

    fn draw_culled_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        phase: u32,
        look: Option<&PackTerrain<'_>>,
    ) {
        let Some(cull) = &self.cull else {
            return;
        };
        self.bind_world(pass, look);
        for kind in kinds {
            pass.set_pipeline(self.look_pipeline(kind, look));
            for (page, command, count, room) in cull.draws(kind, phase) {
                if !self.set_page(pass, page, look) {
                    continue;
                }
                pass.multi_draw_indexed_indirect_count(
                    &cull.commands,
                    command,
                    &cull.counts,
                    count,
                    room,
                );
            }
        }
    }

    fn drop_resident(&mut self, pos: SectionPos) {
        let Some(slot) = self.lookup.remove(&pos) else {
            return;
        };
        self.fading.remove(&pos);
        self.release_allocation(slot);
        self.slots[slot as usize] = None;
        self.free_slots.push(slot);
        self.dirty_slots.mark(slot, 1);
        let key = region_of(pos);
        if self
            .regions
            .get(&key)
            .is_some_and(|r| r.sections.is_empty())
        {
            self.regions.remove(&key);
        }
    }

    fn release_allocation(&mut self, slot: u32) {
        if let Some(s) = self.slots[slot as usize].take() {
            let page = &mut self.pages[s.page as usize].free;
            page.free(s.offset, s.len);
            if page.used() == 0 && self.trim_at.is_none() {
                self.trim_at = Some(Instant::now() + EMPTY_PAGE_KEPT);
            }
            self.palettes.free(s.palette.0, s.palette.1);
            self.resident_vertices -= u64::from(s.len);
            self.two_sided_sections -= u32::from(s.two_sided);
            self.untrack_section(slot, &s);
            if s.counts[TRANSLUCENT] > 0 {
                self.see_through.remove(slot);
            }
        }
    }

    fn untrack_section(&mut self, slot: u32, s: &GpuSection) {
        if let Some(cull) = &mut self.cull {
            cull.remove_section(slot, s.page, s.counts);
        }
        if let Some(region) = self.regions.get_mut(&region_of(s.pos)) {
            region.remove(self.places[slot as usize] as usize, &mut self.places);
        }
    }

    /// The pipeline of a pass, for the version whose atlas is set. With one-sided cutout faces only
    /// (1.21.11 has no others), the GPU skips their backs before it shades them.
    fn pipeline(&self, kind: usize) -> &wgpu::RenderPipeline {
        let one_sided = kind == CUTOUT && self.two_sided_sections == 0;
        let kind = if one_sided { CUTOUT_ONE_SIDED } else { kind };
        match &self.pipelines_v774 {
            Some(pipelines) if self.atlas_copies.is_some() => {
                &pipelines[usize::from(self.reads_once())][kind]
            }
            _ => &self.pipelines[kind],
        }
    }

    fn reads_once(&self) -> bool {
        self.atlas_guttered && !matches!(self.texture_filter, TextureFilter::Anisotropic(_))
    }

    fn open_pages(&self) -> usize {
        self.pages.iter().filter(|p| p.buffer.is_some()).count()
    }

    fn page_capacity(&self) -> u64 {
        self.pages
            .iter()
            .map(|p| u64::from(p.free.capacity()))
            .sum()
    }

    fn next_page_len(&self) -> u32 {
        next_page_len(
            self.page_vertices,
            self.largest_page,
            self.small_pages,
            self.open_pages(),
        )
    }

    fn allocate(&mut self, len: u32) -> Option<(usize, u32)> {
        let found = self
            .find_room(len, self.emptying)
            .or_else(|| {
                let page = self.emptying?;
                Some((page, self.pages.get_mut(page)?.free.alloc(len)?))
            })
            .or_else(|| self.open_page(len));
        self.keep_spare_page(len);
        found
    }

    fn find_room(&mut self, len: u32, without: Option<usize>) -> Option<(usize, u32)> {
        self.pages
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| Some(*i) != without)
            .find_map(|(i, page)| page.free.alloc(len).map(|offset| (i, offset)))
    }

    fn open_page(&mut self, len: u32) -> Option<(usize, u32)> {
        let vertices = self.next_page_len();
        if len > vertices {
            return None;
        }
        let spare = self
            .spare_page
            .take()
            .filter(|spare| spare.vertices >= len)
            .and_then(|spare| Some((spare.buffer.recv().ok()?, spare.vertices)));
        let (buffer, vertices) =
            spare.unwrap_or_else(|| (page_buffer(&self.device, vertices), vertices));
        self.put_tidying_off(TIDY_AFTER_OPENING);
        let mut free = FreeList::new(vertices);
        let offset = free.alloc(len)?;
        let page = Page {
            buffer: Some(buffer),
            entities: self
                .entity_table
                .is_some()
                .then(|| entity_buffer(&self.device, vertices)),
            free,
        };
        let index = match self.pages.iter().position(|p| p.buffer.is_none()) {
            Some(index) => {
                self.pages[index] = page;
                index
            }
            None => {
                self.pages.push(page);
                self.pages.len() - 1
            }
        };
        Some((index, offset))
    }

    fn keep_spare_page(&mut self, len: u32) {
        if self.spare_page.is_some() {
            return;
        }
        let vertices = self.next_page_len();
        let headroom = self
            .page_capacity()
            .saturating_sub(self.resident_vertices + u64::from(len));
        if headroom >= page_reserve(vertices) {
            return;
        }
        let (send, receive) = mpsc::sync_channel(1);
        let device = self.device.clone();
        let spawned = std::thread::Builder::new()
            .name("vertex page".into())
            .spawn(move || {
                let _ = send.send(page_buffer(&device, vertices));
            });
        if spawned.is_ok() {
            self.spare_page = Some(SparePage {
                vertices,
                buffer: receive,
            });
        }
    }

    /// Gives empty vertex pages back, a while after they became empty.
    fn trim_pages(&mut self) {
        if self.trim_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        self.trim_at = None;
        self.generation += 1;
        if self.lookup.is_empty() {
            self.release_storage();
            return;
        }
        for page in (0..self.pages.len()).rev() {
            let free = &self.pages[page].free;
            if self.pages[page].buffer.is_none() || free.used() > 0 {
                continue;
            }
            let left = self.page_capacity() - u64::from(free.capacity());
            let wanted = self.resident_vertices + 2 * page_reserve(self.next_page_len());
            if left >= wanted {
                self.pages[page] = Page::closed();
            } else {
                self.trim_at = Some(Instant::now() + EMPTY_PAGE_KEPT);
            }
        }
        let last_open = self.pages.iter().rposition(|p| p.buffer.is_some());
        self.pages.truncate(last_open.map_or(0, |last| last + 1));
        let headroom = self.page_capacity() - self.resident_vertices;
        if headroom >= u64::from(self.next_page_len()) {
            self.spare_page = None;
        }
    }

    fn put_tidying_off(&mut self, by: Duration) {
        self.emptying = None;
        if let Some(at) = &mut self.tidy_at {
            *at = Instant::now() + by;
        }
    }

    /// The emptiest page, when it is at most half full and the others can take its sections and
    /// still have as much room as `trim_pages` wants to keep.
    fn sparse_page(&self) -> Option<usize> {
        let share = |free: &FreeList| f64::from(free.used()) / f64::from(free.capacity());
        let (page, free) = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.buffer.is_some() && p.free.used() > 0)
            .map(|(i, p)| (i, &p.free))
            .min_by(|(_, a), (_, b)| share(a).total_cmp(&share(b)))?;
        let left = self.page_capacity() - u64::from(free.capacity());
        let wanted = self.resident_vertices + 2 * page_reserve(self.next_page_len());
        (share(free) <= 0.5 && left >= wanted).then_some(page)
    }

    /// After the loaded area got smaller, or the player went far, every page still holds a few
    /// sections and none can be given back. This moves them together, a few at a time, with a copy
    /// on the GPU.
    fn tidy_pages(&mut self) {
        if self.tidy_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        self.put_tidying_off(TIDY_EVERY);
        let Some(page) = self.sparse_page() else {
            return;
        };
        let Some(from) = self.pages[page].buffer.clone() else {
            return;
        };
        let slots: Vec<u32> = self
            .regions
            .values()
            .flat_map(|region| &region.sections)
            .filter(|s| s.page as usize == page)
            .map(|s| s.slot)
            .take(TIDY_SECTIONS)
            .collect();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tidy vertex pages"),
            });
        let mut left = TIDY_VERTICES;
        let mut fits = true;
        for slot in slots {
            let Some(mut s) = self.slots[slot as usize] else {
                continue;
            };
            let Some((to, offset)) = self.find_room(s.len, Some(page)) else {
                fits = false;
                break;
            };
            if let Some(buffer) = &self.pages[to].buffer {
                encoder.copy_buffer_to_buffer(
                    &from,
                    u64::from(s.offset) * VERTEX_SIZE,
                    buffer,
                    u64::from(offset) * VERTEX_SIZE,
                    u64::from(s.len) * VERTEX_SIZE,
                );
            }
            if let (Some(old), Some(new)) = (&self.pages[page].entities, &self.pages[to].entities) {
                encoder.copy_buffer_to_buffer(
                    old,
                    u64::from(s.offset) * ENTITY_SIZE,
                    new,
                    u64::from(offset) * ENTITY_SIZE,
                    u64::from(s.len) * ENTITY_SIZE,
                );
            }
            self.pages[page].free.free(s.offset, s.len);
            self.untrack_section(slot, &s);
            s.page = to as u32;
            s.offset = offset;
            self.slots[slot as usize] = Some(s);
            self.dirty_slots.mark(slot, 1);
            self.track_section(slot);
            left = left.saturating_sub(s.len);
            if left == 0 {
                break;
            }
        }
        // The copies read what the frames before and the waiting writes put there.
        self.queue.gate().wait_idle();
        self.queue.flush_deferred();
        self.queue.submit([encoder.finish()]);
        self.generation += 1;
        if !fits {
            self.put_tidying_off(TIDY_AFTER_FAILING);
        } else if self.pages[page].free.used() > 0 {
            self.emptying = Some(page);
        } else if self.trim_at.is_none() {
            self.trim_at = Some(Instant::now() + EMPTY_PAGE_KEPT);
        }
    }

    /// Back to the memory of a new renderer, for when no section is left.
    fn release_storage(&mut self) {
        self.pages = Vec::new();
        self.spare_page = None;
        self.emptying = None;
        self.slots = Vec::new();
        self.free_slots = Vec::new();
        self.lookup = HashMap::default();
        self.regions = HashMap::default();
        self.places = Vec::new();
        self.translucent = Vec::new();
        self.visible = Vec::new();
        self.by_page = Vec::new();
        self.indirect = Vec::new();
        self.indirect_buffer = None;
        self.draw_groups = Default::default();
        self.palettes = FreeList::new(FIRST_PALETTE_ENTRIES);
        self.tints = Vec::new();
        self.dirty_tints = Dirty::default();
        self.dirty_slots = Dirty::default();
        self.tint_capacity = FIRST_PALETTE_ENTRIES;
        self.palette_buffer = tint_buffer(&self.device, FIRST_PALETTE_ENTRIES);
        self.slot_capacity = FIRST_SECTION_SLOTS;
        self.origin_buffer = origin_buffer(&self.device, FIRST_SECTION_SLOTS);
        self.section_ids = instance_ids(&self.device, FIRST_SECTION_SLOTS);
        self.bind();
        if let Some(cull) = &mut self.cull {
            cull.release();
        }
    }

    pub fn prepare(&mut self, uniforms: &mut FrameUniforms, view_proj: &Mat4, eye: Vec3) {
        profiling::scope!("world prepare");
        self.trim_pages();
        self.tidy_pages();
        if self.can_cull && self.cull.is_none() && self.wants_gpu_culling() {
            self.make_cull();
        }
        self.write_changed_sections();
        let relative = self.relative.unwrap_or(RelativeView {
            view_proj: *view_proj,
            origin: IVec3::ZERO,
            eye,
        });
        let uniform = FrameUniform {
            view_proj: relative.view_proj.to_cols_array_2d(),
            light: self.light_params(),
            extra: self.light_extra(),
            // The fourth lane carries the boss darkening as float bits; the light map reads it.
            origin: relative
                .origin
                .extend(self.boss_darken.to_bits() as i32)
                .to_array(),
            eye: relative.eye.extend(0.0).to_array(),
            fade: [
                ((self.fade_clock * FADE_STEPS) % 255.0) as f32,
                self.fade_seconds.max(0.01) * FADE_STEPS as f32,
                0.0,
                0.0,
            ],
        };
        uniforms.set(Slot::World, bytemuck::bytes_of(&uniform));
        self.frame = uniform;
        let frustum = Frustum::from_view_proj(&relative.view_proj);
        let shift = relative.origin.as_vec3();
        let culling = self.wants_gpu_culling()
            && self
                .cull
                .as_ref()
                .is_some_and(|cull| cull.has_depth() && cull.ready());
        if self.culling_now != culling {
            self.culling_now = culling;
            self.prepared = None;
        }
        if let (false, Some(cull)) = (self.culling_now, &mut self.cull) {
            cull.forget();
        }
        if let (true, Some(cull)) = (self.culling_now, &mut self.cull) {
            cull.prepare(
                &self.queue,
                uniforms,
                &relative.view_proj,
                frustum.planes(),
                eye,
                relative.origin,
                relative.eye,
                self.render_distance,
                self.slots.len() as u32,
                self.pages.len() as u32,
                self.occlusion_enabled,
            );
        }
        self.see_through.take(|slot, faces| {
            if let Some(s) = self.slots.get(slot as usize).and_then(Option::as_ref) {
                let start = s.offset + s.counts[0] + s.counts[1];
                if let Some(buffer) = &self.pages[s.page as usize].buffer {
                    self.queue.write_buffer(
                        buffer,
                        u64::from(start) * VERTEX_SIZE,
                        bytemuck::cast_slice(faces),
                    );
                }
            }
        });
        let key = (*view_proj, eye, self.generation);
        if self.prepared == Some(key) {
            self.see_through.go_on();
            if self.culling_now {
                self.gpu_stats();
            }
            return;
        }
        self.prepared = Some(key);
        self.view = Some((frustum, shift));
        if frustum.forward().dot(self.ranked_forward) < TURN_COS {
            self.ranked_forward = frustum.forward();
            self.view_turns += 1;
        }
        self.visible.clear();
        let reached = if self.occlusion_enabled
            && !self.eye_in_solid
            && (!self.culling_now || self.regions.values().any(|r| r.translucent > 0))
        {
            self.occlusion.flood(eye)
        } else {
            None
        };
        let occlusion_active = reached.is_some();
        let mut occluded = 0u32;
        for (&key, region) in &self.regions {
            // The GPU picks the sections for the other passes itself.
            let wanted = if self.culling_now {
                region.translucent
            } else {
                region.sections.len()
            };
            let reach = region_reach(key, eye, self.render_distance);
            if wanted == 0 || reach == Reach::Outside {
                continue;
            }
            let (lo, hi) = (region.lo.as_vec3(), region.hi.as_vec3());
            let Some(crossed) = frustum.crossing(lo - shift, hi - shift) else {
                continue;
            };
            for (at, s) in region.sections[..wanted].iter().enumerate() {
                if reach == Reach::Partial
                    && !within_render_distance(s.pos, eye, self.render_distance)
                {
                    continue;
                }
                let (lo, hi) = s.tight_box();
                if !frustum.intersects_planes(crossed, lo - shift, hi - shift) {
                    continue;
                }
                if reached.is_some_and(|r| !r.contains(s.pos)) {
                    occluded += 1;
                    continue;
                }
                self.visible.push(s.visible(at < region.translucent, eye));
            }
        }
        if occlusion_active && self.occlusion.is_stale() {
            self.prepared = None;
        }
        self.visible.sort_unstable_by_key(Visible::order);
        let see_through = self.visible.iter().filter(|v| v.translucent);
        self.see_through.follow(eye, see_through.map(|v| v.slot));
        self.list_translucent();
        if self.culling_now {
            self.gpu_stats();
            return;
        }
        self.sort_by_page();
        self.list_draws();
        let sections = self.lookup.len() as u32;
        let visible = self.visible.len() as u32;
        let translucent = self.translucent.len() as u32;
        let listed = self.indirect.len() as u32;
        let commands: u32 = if self.multi_draw {
            self.draw_groups.iter().map(|g| g.len() as u32).sum()
        } else {
            listed
        };
        self.stats = WorldStats {
            sections,
            resident_vertices: self.resident_vertices,
            pages: self.open_pages() as u32,
            gpu_bytes: self.page_capacity() * VERTEX_SIZE,
            visible_sections: visible,
            culled_sections: sections - visible - occluded,
            occluded_sections: occluded,
            occlusion_active,
            draw_calls: listed + translucent,
            draw_api_calls: commands + translucent,
            drawn_quads: drawn_quads(self.indirect.iter()) + self.translucent_quads(),
        };
    }

    fn gpu_stats(&mut self) {
        let Some(cull) = &self.cull else {
            return;
        };
        let gpu = cull.stats();
        let sections = self.lookup.len() as u32;
        let translucent_draws = self.translucent.len() as u32;
        let culled_api_calls: usize = (0..2)
            .flat_map(|kind| (0..2).map(move |phase| (kind, phase)))
            .map(|(kind, phase)| cull.draws(kind, phase).count())
            .sum();
        self.stats = WorldStats {
            sections,
            resident_vertices: self.resident_vertices,
            pages: self.open_pages() as u32,
            gpu_bytes: self.page_capacity() * VERTEX_SIZE,
            visible_sections: gpu.visible,
            culled_sections: sections.saturating_sub(gpu.visible + gpu.occluded),
            occluded_sections: gpu.occluded,
            occlusion_active: cull.splits(),
            draw_calls: gpu.draws + translucent_draws,
            draw_api_calls: culled_api_calls as u32 + translucent_draws,
            drawn_quads: u64::from(gpu.quads) + self.translucent_quads(),
        };
    }

    fn sort_by_page(&mut self) {
        self.page_counts.clear();
        self.page_counts.resize(self.pages.len() + 1, 0);
        for v in &self.visible {
            self.page_counts[v.page as usize + 1] += 1;
        }
        for i in 1..self.page_counts.len() {
            self.page_counts[i] += self.page_counts[i - 1];
        }
        self.by_page.clear();
        self.by_page.resize(
            self.visible.len(),
            Visible {
                dist: 0.0,
                slot: 0,
                page: 0,
                faces: 0,
                cutout_faces: 0,
                translucent: false,
            },
        );
        for v in &self.visible {
            let at = &mut self.page_counts[v.page as usize];
            self.by_page[*at as usize] = *v;
            *at += 1;
        }
    }

    fn write_indirect(&mut self) {
        upload_indirect(
            (&self.device, &self.queue),
            "chunk draws",
            &self.indirect,
            &mut self.indirect_buffer,
        );
    }

    fn translucent_quads(&self) -> u64 {
        drawn_quads(self.translucent.iter().map(|(_, draw)| draw))
    }

    fn list_translucent(&mut self) {
        self.translucent.clear();
        for v in self.visible.iter().rev().filter(|v| v.translucent) {
            if let Some(s) = &self.slots[v.slot as usize] {
                s.for_each_draw(TRANSLUCENT, v, 0, |draw| {
                    self.translucent.push((v.page, draw));
                });
            }
        }
    }

    /// The opaque and cutout draws, page by page and near to far in each.
    fn list_draws(&mut self) {
        self.indirect.clear();
        let gap = if self.multi_draw { 0 } else { HIDDEN_GAP };
        for (kind, gap) in [gap, 0].into_iter().enumerate() {
            let groups = &mut self.draw_groups[kind];
            groups.clear();
            for v in &self.by_page {
                let Some(s) = &self.slots[v.slot as usize] else {
                    continue;
                };
                if s.counts[kind] == 0 {
                    continue;
                }
                let first = self.indirect.len() as u32;
                s.for_each_draw(kind, v, gap, |draw| self.indirect.push(draw));
                let count = self.indirect.len() as u32 - first;
                match groups.last_mut() {
                    Some(group) if group.page == v.page => group.count += count,
                    _ => groups.push(DrawGroup {
                        page: v.page,
                        first,
                        count,
                    }),
                }
            }
        }
        if self.multi_draw && !self.indirect.is_empty() {
            self.write_indirect();
        }
    }

    /// What the opaque and cutout terrain of the prepared frame looks like.
    pub(crate) fn terrain_key(&self) -> TerrainKey {
        TerrainKey {
            frame: FrameUniform {
                // Only a section that fades in reads the clock.
                fade: [0.0; 4],
                ..self.frame
            },
            looks: self.looks,
            settled: self.prepared.is_some() && self.fading.is_empty(),
        }
    }

    pub fn draw_opaque(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw opaque");
        if self.culling_now {
            self.draw_culled(pass, 0..1, 0);
            return;
        }
        self.draw_listed(pass, 0, None);
    }

    pub fn draw_cutout(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw cutout");
        if self.culling_now {
            self.draw_culled(pass, 1..2, 0);
            return;
        }
        self.draw_listed(pass, CUTOUT, None);
    }

    pub fn draw_translucent(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw translucent");
        self.draw_translucent_with(pass, None);
    }

    fn draw_translucent_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        look: Option<&PackTerrain<'_>>,
    ) {
        if self.translucent.is_empty() {
            return;
        }
        self.bind_world(pass, look);
        pass.set_pipeline(self.look_pipeline(TRANSLUCENT, look));
        let mut bound = u32::MAX;
        for (page, draw) in &self.translucent {
            if bound != *page {
                if !self.set_page(pass, *page, look) {
                    continue;
                }
                bound = *page;
            }
            draw.draw(pass);
        }
    }

    fn bind_world(&self, pass: &mut wgpu::RenderPass<'_>, look: Option<&PackTerrain<'_>>) {
        pass.set_bind_group(look.map_or(0, |look| look.group), &self.bind_group, &[]);
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.section_ids.slice(..));
    }

    fn look_pipeline<'a>(
        &'a self,
        kind: usize,
        look: Option<&PackTerrain<'a>>,
    ) -> &'a wgpu::RenderPipeline {
        look.map_or_else(|| self.pipeline(kind), |look| look.pipeline)
    }

    /// Binds the buffers of a page. `false` if the page is closed.
    fn set_page(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        page: u32,
        look: Option<&PackTerrain<'_>>,
    ) -> bool {
        let Some(page) = self.pages.get(page as usize) else {
            return false;
        };
        let Some(buffer) = &page.buffer else {
            return false;
        };
        pass.set_vertex_buffer(0, buffer.slice(..));
        if look.is_some_and(|look| look.entities)
            && let Some(entities) = &page.entities
        {
            pass.set_vertex_buffer(2, entities.slice(..));
        }
        true
    }

    fn draw_listed(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        look: Option<&PackTerrain<'_>>,
    ) {
        let groups = &self.draw_groups[kind];
        if groups.is_empty() {
            return;
        }
        let commands = self.indirect_buffer.as_ref().filter(|_| self.multi_draw);
        self.bind_world(pass, look);
        pass.set_pipeline(self.look_pipeline(kind, look));
        for group in groups.iter().filter(|group| group.count > 0) {
            if !self.set_page(pass, group.page, look) {
                continue;
            }
            if let Some(commands) = commands {
                let offset = u64::from(group.first) * INDIRECT_STRIDE;
                pass.multi_draw_indexed_indirect(commands, offset, group.count);
                continue;
            }
            let first = group.first as usize;
            for draw in &self.indirect[first..first + group.count as usize] {
                draw.draw(pass);
            }
        }
    }

    pub fn sees(&self, pos: SectionPos) -> bool {
        let Some((frustum, shift)) = &self.view else {
            return true;
        };
        let min = section_min(pos);
        frustum.intersects_aabb(min - *shift, min + Vec3::splat(SECTION_EXTENT) - *shift)
            && !(self.occlusion_enabled && self.occlusion.known_hidden(pos))
    }

    pub fn view_turns(&self) -> u64 {
        self.view_turns
    }

    /// wgpu cannot check indirect draws on its noop backend.
    #[cfg(test)]
    pub(crate) fn draw_directly_for_tests(&mut self) {
        self.multi_draw = false;
    }

    #[cfg(test)]
    pub(crate) fn device_for_tests(&self) -> wgpu::Device {
        self.device.clone()
    }

    pub fn section_count(&self) -> usize {
        self.lookup.len()
    }

    pub fn contains_section(&self, pos: SectionPos) -> bool {
        self.lookup.contains_key(&pos)
    }

    pub fn resident_positions(&self) -> impl Iterator<Item = SectionPos> + '_ {
        self.slots.iter().flatten().map(|s| s.pos)
    }
}

#[cfg(test)]
mod tests {
    use crate::atlas::mip_chain;
    use glam::Vec3;
    use mako_world::SectionPos;

    use super::*;
    use crate::occlusion::Connectivity;
    use crate::vertex::PackedVertex;

    fn renderer() -> WorldRenderer {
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
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let queue = GatedQueue::new(queue, Default::default());
        let uniforms = FrameUniforms::new(&device);
        WorldRenderer::new(
            &device,
            &queue,
            &uniforms,
            &crate::checker_atlas(),
            wgpu::TextureFormat::Bgra8UnormSrgb,
            adapter.get_info().device_type,
            false,
        )
    }

    fn pos(x: i32) -> SectionPos {
        SectionPos { x, y: 0, z: 0 }
    }

    fn eye(x: i32) -> Vec3 {
        Vec3::new(x as f32 * 16.0 + 8.0, 8.0, 8.0)
    }

    fn empty(connectivity: Connectivity) -> SectionMesh {
        SectionMesh {
            connectivity,
            ..SectionMesh::default()
        }
    }

    fn reaches(r: &mut WorldRenderer, from: i32, target: i32) -> bool {
        r.occlusion.flood(eye(from)).unwrap().contains(pos(target))
    }

    #[test]
    fn short_render_distances_cull_on_the_cpu_unless_forced() {
        for (integrated, most) in [(true, 12), (false, 16)] {
            assert!(!gpu_culling_for(None, integrated, Some(8)));
            assert!(!gpu_culling_for(None, integrated, Some(most)));
            assert!(gpu_culling_for(None, integrated, Some(most + 1)));
            assert!(gpu_culling_for(None, integrated, None));
        }
        assert!(gpu_culling_for(Some(true), true, Some(8)));
        assert!(gpu_culling_for(Some(true), false, Some(8)));
        assert!(!gpu_culling_for(Some(false), false, Some(32)));
        assert_eq!(forced_gpu_culling(Some("0".into())), Some(false));
        assert_eq!(forced_gpu_culling(Some("1".into())), Some(true));
        assert_eq!(forced_gpu_culling(None), None);
    }

    #[test]
    fn a_fade_stamp_is_never_zero_and_goes_round_after_the_longest_fade() {
        assert_eq!(fade_stamp(0.0), 1);
        assert_eq!(fade_stamp(1.0), 65);
        assert_eq!(fade_stamp(255.0 / FADE_STEPS), 1);
        assert!((0..100_000).all(|i| fade_stamp(f64::from(i) * 0.0137) > 0));
        let two_seconds = (2.0 * FADE_STEPS) as u32;
        assert!(two_seconds < 255);
        const { assert!(PALETTE_ENTRIES <= 1 << 24) };
    }

    #[test]
    fn sections_do_not_fade_after_a_reset() {
        let mut r = renderer();
        let far = SectionPos { x: 9, y: 4, z: 9 };
        r.advance_fades(0.75, Vec3::ZERO, 0.05);
        r.update_section(far, quad());
        assert_eq!(r.fading.len(), 1);
        r.clear();
        r.reset_fades();
        assert_eq!(r.fading.len(), 0);
        r.update_section(far, quad());
        assert_eq!(r.fading.len(), 0);
    }

    #[test]
    fn a_section_that_comes_back_fades_from_its_new_start() {
        let mut r = renderer();
        let far = SectionPos { x: 9, y: 4, z: 9 };
        r.advance_fades(0.75, Vec3::ZERO, 0.05);
        r.update_section(far, quad());
        r.advance_fades(0.75, Vec3::ZERO, 0.5);
        r.remove_section(far);
        r.update_section(far, quad());
        assert_eq!(r.fading.len(), 1);
        r.advance_fades(0.75, Vec3::ZERO, 0.5);
        assert_eq!(r.fading.len(), 1);
        r.advance_fades(0.75, Vec3::ZERO, 0.5);
        assert_eq!(r.fading.len(), 0);
    }

    /// Blocks placed over 50 blocks away into sections without any, and into one that was emptied before,
    /// stand there in full from their first picture on (`s0_first_block`, oracle run 52338154374).
    #[test]
    fn the_first_block_of_an_empty_section_shows_at_once() {
        let mut r = renderer();
        let far = SectionPos { x: 9, y: 4, z: 9 };
        r.remember_empty_sections();
        // It came while the loading screen was open, before the first frame of the world.
        r.update_section(far, empty(Connectivity::OPEN));
        r.advance_fades(0.75, Vec3::ZERO, 0.05);
        r.update_section(far, quad());
        assert!(r.fading.is_empty());
        r.update_section(far, empty(Connectivity::OPEN));
        r.update_section(far, quad());
        assert!(r.fading.is_empty());
        r.update_section(far, empty(Connectivity::OPEN));
        r.remove_section(far);
        r.update_section(far, quad());
        assert_eq!(r.fading.len(), 1, "it was unloaded in between");
    }

    #[test]
    fn a_fading_section_carries_its_start_until_it_is_out_of_the_fog() {
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        let far = SectionPos { x: 9, y: 4, z: 9 };
        let stamp = |r: &WorldRenderer| r.slots[r.lookup[&far] as usize].unwrap().stamp;
        r.advance_fades(0.75, Vec3::ZERO, 0.05);
        r.update_section(far, quad());
        assert_eq!(stamp(&r), fade_stamp(0.05));
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        r.advance_fades(0.75, Vec3::ZERO, 0.5);
        assert_eq!(stamp(&r), fade_stamp(0.05));
        assert!(r.dirty_slots.is_empty());
        r.advance_fades(0.75, Vec3::ZERO, 0.5);
        assert_eq!(stamp(&r), 0);
        assert!(!r.dirty_slots.is_empty(), "the new origin is written");
        r.update_section(SectionPos { x: 0, y: 0, z: 0 }, quad());
        assert!(r.fading.is_empty(), "near sections show at once");
    }

    #[test]
    fn a_section_that_was_rebuilt_without_a_change_is_not_written_again() {
        let named = |mut mesh: SectionMesh| {
            mesh.digest = mesh.contents();
            mesh
        };
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        r.update_section(pos(0), named(quad()));
        r.update_section(pos(5), empty(Connectivity::OPEN));
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        let before = (r.generation, r.looks);
        r.update_section(pos(0), named(quad()));
        r.update_section(pos(5), empty(Connectivity::OPEN));
        assert_eq!((r.generation, r.looks), before);
        assert!(r.dirty_slots.is_empty());
        // Other faces, a way through that closed, and a mesh that nobody named.
        let mut moved = quad();
        moved.vertices[0].w0 ^= 1;
        r.update_section(pos(0), named(moved.clone()));
        assert!(!r.dirty_slots.is_empty());
        assert_eq!(r.generation, before.0 + 1);
        moved.connectivity = Connectivity::CLOSED;
        r.update_section(pos(0), named(moved.clone()));
        assert_eq!(r.generation, before.0 + 2);
        assert_eq!(r.section_count(), 1);
        r.update_section(pos(0), moved.clone());
        r.update_section(pos(0), moved);
        assert_eq!(r.generation, before.0 + 4);
        r.update_section(pos(0), empty(Connectivity::CLOSED));
        assert_eq!(r.section_count(), 0);
    }

    #[test]
    fn only_what_the_view_can_see_changes_the_picture() {
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 512.0)
            * Mat4::look_to_rh(eye(0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, eye(0));
        let before = r.looks;
        r.update_section(pos(-4), quad());
        r.remove_section(pos(-4));
        assert_eq!(r.looks, before, "it is behind the camera");
        r.update_section(pos(4), quad());
        assert_eq!(r.looks, before + 1);
        r.remove_section(pos(4));
        assert_eq!(r.looks, before + 2);
        r.clear();
        assert!(r.looks > before + 2);
    }

    #[test]
    fn overlapping_see_through_faces_are_uploaded_far_to_near() {
        let mut r = renderer();
        let pane = |x: u32| {
            [PackedVertex::pack_model(crate::vertex::ModelVertexFields {
                x: x * 128 + crate::vertex::MODEL_BIAS,
                y: 0,
                z: 0,
                u: 0,
                v: 0,
                tile: x,
                tint: 0,
                shade: 0,
                sky: 0,
                block: 0,
                ao: 0,
            }); 4]
        };
        let solid = [quad().vertices[0]; 4];
        let panes = |order: [u32; 2]| SectionMesh {
            vertices: [solid, pane(order[0]), pane(order[1])].concat(),
            counts: [4, 0, 8],
            face_counts: [[4, 0, 0, 0, 0, 0, 0], [0; 7], [0, 0, 0, 0, 0, 0, 8]],
            sorted: true,
            ..quad()
        };
        let mut uniforms = FrameUniforms::new(&r.device);
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(-1));
        let mut mesh = panes([1, 2]);
        r.sort_see_through(0, pos(0), &mut mesh);
        assert_eq!(mesh, panes([2, 1]));
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(1));
        r.sort_see_through(0, pos(0), &mut mesh);
        assert_eq!(mesh, panes([1, 2]));
    }

    /// Without `faded` the Chunk Fade Time option would do nothing to that pass. Only 1.21.11 has
    /// the option, and its atlas always selects these passes.
    #[test]
    fn every_terrain_pass_fades() {
        let passes = include_str!("v774/terrain.wgsl").split("@fragment");
        for pass in passes.skip(1) {
            let body = pass.split("\n}").next().unwrap_or_default();
            assert!(body.contains("faded("), "{body}");
        }
    }

    #[test]
    fn an_atlas_of_two_pages_gets_passes_and_a_flat_copy() {
        let mut r = renderer();
        let mut tall = crate::checker_atlas();
        let (width, height) = (tall.image.width, 2 * tall.image.width);
        let share = tall.image.height as f32 / height as f32;
        tall.image
            .rgba
            .resize(width as usize * height as usize * 4, 0);
        tall.image.height = height;
        for rect in tall.tiles.values_mut() {
            rect.v0 *= share;
            rect.v1 *= share;
        }
        for mips in [None, Some(Vec::new())] {
            tall.mips = mips;
            r.set_atlas(&tall);
            assert_eq!(r.atlas_texture.depth_or_array_layers(), 2);
            assert_eq!(r.atlas_view().texture().depth_or_array_layers(), 1);
            assert_eq!(r.pipelines.len(), 4);
        }
        for passes in r.pipelines_v774.iter().flatten() {
            assert_eq!(passes.len(), 4);
        }
        r.set_atlas(&crate::checker_atlas());
        assert_eq!(r.atlas_texture.depth_or_array_layers(), 1);
        assert_eq!(r.pipelines.len(), 4);
    }

    #[test]
    fn the_atlas_of_the_newer_version_selects_its_own_passes_and_tiles() {
        let mut r = renderer();
        assert!(!r.see_through_hides() && r.pipelines_v774.is_none());
        let old = crate::checker_atlas();
        let mut new = old.clone();
        let copies = mip_chain(&old.image, 2).split_off(1);
        new.mips = Some(copies.into_iter().map(Cow::into_owned).collect());
        r.set_atlas(&new);
        assert!(r.see_through_hides() && r.pipelines_v774.is_some());
        assert_eq!(r.atlas_texture.mip_level_count(), 3);
        let settings = |mipmap_levels| TerrainSettings {
            mipmap_levels,
            ..TerrainSettings::default()
        };
        let (width, height) = (old.image.width, old.image.height);
        let [w, h] = [width, height].map(|side| side as f32);
        let tiles = [[0.5 / w, 0.5 / h, 15.5 / w, 15.5 / h]; MAX_TILES];
        let table = |copies, levels| {
            let filter = TextureFilter::Anisotropic(9);
            shader_tiles(tiles, copies, &r.atlas_texture, &settings(levels), filter)
        };
        assert_eq!(table(None, 4), tiles);
        assert_eq!(table(Some(2), 4)[0], [0.0, 0.0, 16.0, 16.0]);
        let last = |copies, levels| table(copies, levels)[MAX_TILES - 1];
        assert_eq!(last(Some(2), 4), [width.ilog2() as f32, 2.0, 4.0, 0.0]);
        assert_eq!(last(Some(2), 1)[1], 1.0);
        assert!(!r.reads_once());
        r.set_atlas(&BlockAtlas { gutter: 16, ..new });
        assert!(r.reads_once());
        r.set_texture_filter(TextureFilter::Anisotropic(1));
        assert!(!r.reads_once());
        r.set_atlas(&old);
        assert!(!r.see_through_hides());
    }

    #[test]
    fn a_ring_repeats_the_outer_texels() {
        let rgba: Vec<u8> = (1..=4).flat_map(|i| [i; 4]).collect();
        let mut out = vec![9; 128];
        ring(&mut out, 2, &rgba);
        let texels: Vec<u8> = out
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| texel[0])
            .collect();
        assert_eq!(texels, [1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]);
    }

    #[test]
    fn far_section_origins_stay_exact_integers() {
        let section = SectionPos {
            x: 433344 / 16,
            y: 5,
            z: -433488 / 16,
        };
        let origin = section_origin(section, 77);
        let block = IVec3::new(origin[0] as i32, origin[1] as i32, origin[2] as i32);
        assert_eq!(block, IVec3::new(433344, 80, -433488));
        assert_eq!(origin[3], 77);
        let camera = IVec3::new(433357, 92, -433496);
        let relative = (block - camera).as_vec3() + Vec3::new(0.0625, 0.5, 15.9375);
        assert_eq!(relative, Vec3::new(-12.9375, -11.5, 23.9375));
    }

    #[test]
    fn solid_section_with_an_empty_mesh_keeps_blocking_until_it_is_unloaded() {
        let mut r = renderer();
        for x in -2..=4 {
            r.update_section(pos(x), empty(Connectivity::OPEN));
        }
        r.update_section(pos(1), empty(Connectivity::CLOSED));
        assert!(reaches(&mut r, 0, 1));
        assert!(!reaches(&mut r, 0, 2));
        assert_eq!(r.section_count(), 0);

        r.remove_section(pos(1));
        assert!(reaches(&mut r, 0, 2));
    }

    #[test]
    fn replacing_a_resident_mesh_by_an_empty_closed_one_keeps_the_entry() {
        let mut r = renderer();
        for x in -2..=4 {
            r.update_section(pos(x), empty(Connectivity::OPEN));
        }
        r.update_section(
            pos(1),
            SectionMesh {
                vertices: vec![
                    PackedVertex {
                        w0: 0,
                        w1: 0,
                        w2: 0
                    };
                    4
                ],
                counts: [4, 0, 0],
                face_counts: [[4, 0, 0, 0, 0, 0, 0], [0; 7], [0; 7]],
                connectivity: Connectivity::OPEN,
                tints: [0xFF_FFFF; crate::mesher::PALETTE_SIZE],
                bounds: crate::mesher::SECTION_BOUNDS,
                sorted: false,
                blocks: vec![1 << 4],
                digest: 0,
            },
        );
        assert_eq!(r.section_count(), 1);
        r.update_section(pos(1), empty(Connectivity::CLOSED));
        assert_eq!(r.section_count(), 0);
        assert!(!reaches(&mut r, 0, 2));
    }

    fn quad() -> SectionMesh {
        SectionMesh {
            vertices: vec![
                PackedVertex {
                    w0: 0,
                    w1: 0,
                    w2: 0
                };
                4
            ],
            counts: [4, 0, 0],
            face_counts: [[4, 0, 0, 0, 0, 0, 0], [0; 7], [0; 7]],
            connectivity: Connectivity::OPEN,
            tints: [0xFF_FFFF; crate::mesher::PALETTE_SIZE],
            bounds: crate::mesher::SECTION_BOUNDS,
            sorted: false,
            blocks: vec![2 << 4],
            digest: 0,
        }
    }

    #[test]
    fn sections_with_two_sided_cutout_faces_are_counted() {
        let mut r = renderer();
        let model = PackedVertex::pack_model(crate::vertex::ModelVertexFields {
            x: 0,
            y: 0,
            z: 0,
            u: 0,
            v: 0,
            tile: 0,
            tint: 0,
            shade: 0,
            sky: 0,
            block: 0,
            ao: 0,
        });
        let cutout = |vertex: PackedVertex| SectionMesh {
            vertices: [[quad().vertices[0]; 4], [model; 4], [vertex; 4]].concat(),
            counts: [4, 8, 0],
            face_counts: [[4, 0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0, 8], [0; 7]],
            ..quad()
        };
        r.update_section(pos(0), quad());
        r.update_section(pos(1), cutout(model));
        assert_eq!(r.two_sided_sections, 0);
        let plant = quad().vertices[0];
        r.update_section(pos(2), cutout(plant));
        r.update_section(pos(1), cutout(plant));
        assert_eq!(r.two_sided_sections, 2);
        r.update_section(pos(1), cutout(model));
        r.remove_section(pos(2));
        assert_eq!(r.two_sided_sections, 0);
    }

    #[test]
    fn side_buffers_start_small_and_grow_with_the_loaded_sections() {
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        let first = u64::from(FIRST_SECTION_SLOTS);
        assert_eq!(r.origin_buffer.size(), first * ORIGIN_BYTES);
        let mut colourful = quad();
        colourful.tints = [7; crate::mesher::PALETTE_SIZE];
        let tints = crate::mesher::PALETTE_SIZE as u32;
        for x in 0..FIRST_SECTION_SLOTS + 1 {
            r.update_section(pos(x as i32), colourful.clone());
        }
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        assert_eq!(r.origin_buffer.size(), 2 * first * ORIGIN_BYTES);
        assert_eq!(r.section_ids.size(), 2 * first * 4);
        let used = (FIRST_SECTION_SLOTS + 1) * tints;
        assert_eq!(r.palettes.used(), used);
        assert_eq!(
            r.palette_buffer.size(),
            u64::from(used.next_power_of_two()) * 4
        );
        assert!(r.dirty_slots.is_empty() && r.dirty_tints.is_empty());
    }

    fn translucent_slots(r: &WorldRenderer) -> Vec<u32> {
        let mut slots: Vec<u32> = r
            .regions
            .values()
            .flat_map(|region| &region.sections[..region.translucent])
            .map(|s| s.slot)
            .collect();
        slots.sort_unstable();
        slots
    }

    #[test]
    fn regions_keep_translucent_sections_first_and_know_every_place() {
        let mut region = Region::default();
        let mut places = vec![0; 40];
        let mut held: Vec<(u32, bool)> = Vec::new();
        for i in 0..400u32 {
            let slot = i * 7 % 40;
            if let Some(at) = held.iter().position(|(s, _)| *s == slot) {
                held.swap_remove(at);
                region.remove(places[slot as usize] as usize, &mut places);
            } else {
                let translucent = i.is_multiple_of(3);
                held.push((slot, translucent));
                let placed = Placed {
                    pos: pos(slot as i32),
                    bounds: [[0, -3, 0], [16, 8, 17]],
                    slot,
                    page: 0,
                };
                region.insert(placed, translucent, &mut places);
            }
            assert_eq!(region.sections.len(), held.len());
            assert_eq!(region.translucent, held.iter().filter(|(_, t)| *t).count());
            for (slot, translucent) in &held {
                let at = places[*slot as usize] as usize;
                assert_eq!(region.sections[at].slot, *slot);
                assert_eq!(at < region.translucent, *translucent);
            }
        }
        assert_eq!((region.lo.y, region.hi.y, region.hi.z), (-3, 8, 17));
    }

    #[test]
    fn gpu_culling_builds_its_shaders_and_tracks_translucent_sections() {
        let mut r = renderer();
        r.multi_draw = true;
        let mut cull = GpuCull::new(&r.device);
        let depth = r
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 64,
                    height: 48,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        cull.set_depth(&depth, 64, 48);
        r.cull = Some(cull);
        let mut water = quad();
        water.counts = [4, 0, 4];
        water.vertices = vec![water.vertices[0]; 8];
        water.face_counts[2] = [4, 0, 0, 0, 0, 0, 0];
        r.update_section(pos(0), water.clone());
        r.update_section(pos(1), water);
        r.update_section(pos(2), quad());
        assert_eq!(translucent_slots(&r), [0, 1]);
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(8.0, 8.0, -40.0);
        let view = Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
            * Mat4::look_to_rh(eye, Vec3::Z, Vec3::Y);
        r.prepare(&mut uniforms, &view, eye);
        assert!(r.culls_on_gpu());
        let mut encoder = r.device.create_command_encoder(&Default::default());
        let _ = r.cull_early(&mut encoder);
        let _ = r.cull_late(&mut encoder, None);
        r.queue.raw().submit([encoder.finish()]);
        r.prepare(&mut uniforms, &view, eye);
        assert!(r.culls_on_gpu());
        assert!(!r.culls_this_frame());
        let moved = eye + Vec3::new(0.5, 0.0, 0.0);
        r.prepare(&mut uniforms, &view, moved);
        assert!(r.culls_this_frame());
        let listed = |r: &WorldRenderer| {
            r.cull.as_ref().map(|c| {
                let mut slots = c.listed(0).to_vec();
                slots.sort_unstable();
                slots
            })
        };
        assert_eq!(listed(&r), Some(vec![0, 1, 2]));
        r.remove_section(pos(0));
        assert_eq!(translucent_slots(&r), [1]);
        assert_eq!(r.places[1], 0);
        assert_eq!(listed(&r), Some(vec![1, 2]));
        r.update_section(pos(1), quad());
        assert!(translucent_slots(&r).is_empty());
        assert_eq!(listed(&r).map(|l| l.len()), Some(2));
    }

    #[test]
    fn culling_made_while_drawing_knows_every_section() {
        let mut r = renderer();
        for x in 0..5 {
            r.update_section(pos(x), quad());
        }
        r.remove_section(pos(1));
        let mut uniforms = FrameUniforms::new(&r.device);
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        assert!(r.cull.is_none());
        let depth = r.atlas_view.clone();
        r.can_cull = true;
        r.set_depth(&depth, 64, 48);
        r.make_cull();
        let cull = r.cull.as_ref().unwrap();
        assert!(cull.has_depth());
        let mut listed = cull.listed(0).to_vec();
        listed.sort_unstable();
        assert_eq!(listed, [0, 2, 3, 4]);
        assert!(!r.dirty_slots.is_empty());
        assert!(GpuCull::new(&r.device).ready());
    }

    #[test]
    fn a_camera_that_stands_still_after_a_jump_leaves_no_section_unsorted() {
        let mut r = renderer();
        r.set_occlusion_culling(false);
        let mut glass = quad();
        glass.counts = [0, 0, 8];
        glass.face_counts = [[0; 7], [0; 7], [8, 0, 0, 0, 0, 0, 0]];
        glass.vertices = vec![glass.vertices[0]; 8];
        glass.sorted = true;
        for x in 0..8 {
            for z in 0..5 {
                r.update_section(SectionPos { x, y: 0, z }, glass.clone());
            }
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(64.0, 8.0, -60.0);
        let view = Mat4::perspective_rh(1.6, 16.0 / 9.0, 0.05, 2000.0)
            * Mat4::look_to_rh(eye, Vec3::Z, Vec3::Y);
        r.prepare(&mut uniforms, &view, eye);
        assert_eq!(r.stats().visible_sections, 40);
        assert!(r.see_through.waits());
        for _ in 0..2 {
            r.prepare(&mut uniforms, &view, eye);
        }
        assert!(!r.see_through.waits());
    }

    #[test]
    fn render_distance_is_a_square_of_chunks_around_the_eye() {
        let at = |x, z| SectionPos { x, y: 3, z };
        let eye = Vec3::new(-0.5, 70.0, 40.0);
        assert!(within_render_distance(at(-1, 2), eye, Some(0)));
        assert!(!within_render_distance(at(0, 2), eye, Some(0)));
        assert!(within_render_distance(at(-3, 4), eye, Some(2)));
        assert!(!within_render_distance(at(-4, 2), eye, Some(2)));
        assert!(!within_render_distance(at(-1, 5), eye, Some(2)));
        assert!(within_render_distance(at(i32::MAX, i32::MIN), eye, None));
    }

    #[test]
    fn integrated_gpus_get_smaller_vertex_pages() {
        let cap = 1u64 << 30;
        let integrated = vertex_page_len(wgpu::DeviceType::IntegratedGpu, cap);
        let discrete = vertex_page_len(wgpu::DeviceType::DiscreteGpu, cap);
        assert!(integrated < discrete);
        assert_eq!(integrated, PAGE_VERTICES_INTEGRATED);
        assert_eq!(discrete, PAGE_VERTICES);
        let tight = VERTEX_SIZE * 10_000;
        assert_eq!(
            vertex_page_len(wgpu::DeviceType::DiscreteGpu, tight),
            10_000
        );
    }

    #[test]
    fn pages_grow_with_their_number() {
        let sizes = |full, small| -> Vec<u32> {
            (0..5)
                .map(|open| next_page_len(full, PAGE_VERTICES, small, open))
                .collect()
        };
        assert_eq!(
            sizes(PAGE_VERTICES, false),
            [1 << 20, 1 << 21, 1 << 22, 1 << 22, 1 << 22]
        );
        assert_eq!(
            sizes(PAGE_VERTICES_INTEGRATED, true),
            [1 << 18, 1 << 18, 1 << 18, 1 << 18, 1 << 19]
        );
        assert_eq!(
            next_page_len(PAGE_VERTICES_INTEGRATED, PAGE_VERTICES, true, 1000),
            PAGE_VERTICES
        );
        for open in 0..4 {
            assert_eq!(next_page_len(10_000, 10_000, false, open), 10_000);
        }
        assert!(page_reserve(PAGE_VERTICES) < u64::from(PAGE_VERTICES / 4));
    }

    fn trim_now(r: &mut WorldRenderer) {
        assert!(r.trim_at.is_some());
        r.trim_at = Some(Instant::now());
        let mut uniforms = FrameUniforms::new(&r.device);
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
    }

    fn big(quads: usize) -> SectionMesh {
        SectionMesh {
            vertices: vec![quad().vertices[0]; quads * 4],
            counts: [quads as u32 * 4, 0, 0],
            face_counts: [[quads as u32 * 4, 0, 0, 0, 0, 0, 0], [0; 7], [0; 7]],
            ..quad()
        }
    }

    #[test]
    fn a_section_full_of_many_faced_blocks_is_drawn() {
        let mut r = renderer();
        // Three layers of 1.8.9 hoppers with 42 faces each.
        r.update_section(pos(0), big(3 * 256 * 42));
        r.update_section(pos(1), big(MAX_QUADS_PER_SECTION as usize));
        assert!(r.contains_section(pos(0)) && r.contains_section(pos(1)));
        // The smallest page takes the biggest section.
        const { assert!(MAX_QUADS_PER_SECTION * 4 <= PAGE_VERTICES_INTEGRATED) };
        assert_eq!(index_data().last(), Some(&(MAX_QUADS_PER_SECTION * 4 - 1)));
    }

    #[test]
    fn empty_pages_are_given_back_and_their_places_used_again() {
        let mut r = renderer();
        let most = MAX_QUADS_PER_SECTION as usize;
        r.page_vertices = MAX_QUADS_PER_SECTION * 4;
        r.largest_page = r.page_vertices;
        for x in 0..12 {
            r.update_section(pos(x), big(most));
        }
        assert_eq!(r.open_pages(), 12);
        for x in 2..12 {
            r.remove_section(pos(x));
        }
        r.update_section(pos(11), quad());
        assert_eq!(r.slots.iter().flatten().filter(|s| s.page == 2).count(), 1);
        trim_now(&mut r);
        let kept = r.open_pages();
        assert!((3..12).contains(&kept));
        assert_eq!(r.pages.len(), kept);
        assert_eq!(r.stats().pages as usize, kept);
        r.remove_section(pos(0));
        r.pages[0] = Page::closed();
        for x in 20..20 + kept as i32 {
            r.update_section(pos(x), big(most));
        }
        assert!(r.pages.iter().all(|p| p.buffer.is_some()));
        assert!(r.slots.iter().flatten().any(|s| s.page == 0));
    }

    #[test]
    fn sparse_pages_are_emptied_and_given_back() {
        let mut r = renderer();
        r.page_vertices = MAX_QUADS_PER_SECTION * 4;
        r.largest_page = r.page_vertices;
        let quads = MAX_QUADS_PER_SECTION as usize / 4;
        for x in 0..80 {
            r.update_section(pos(x), big(quads));
        }
        assert_eq!(r.open_pages(), 20);
        for x in (0..80).filter(|x| x % 4 != 0) {
            r.remove_section(pos(x));
        }
        assert!(r.pages.iter().all(|p| p.free.used() > 0));
        let mut uniforms = FrameUniforms::new(&r.device);
        for _ in 0..100 {
            r.tidy_at = Some(Instant::now());
            r.trim_at = r.trim_at.map(|_| Instant::now());
            r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        }
        let kept = r.open_pages();
        assert!((5..20).contains(&kept), "{kept}");
        assert_eq!(r.section_count(), 20);
        let mut used = vec![0; r.pages.len()];
        let mut places = Vec::new();
        for s in r.slots.iter().flatten() {
            used[s.page as usize] += s.len;
            places.push((s.page, s.offset));
        }
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), 20);
        let expected: Vec<u32> = r.pages.iter().map(|p| p.free.used()).collect();
        assert_eq!(used, expected);
        for region in r.regions.values() {
            for s in &region.sections {
                assert_eq!(r.slots[s.slot as usize].map(|g| g.page), Some(s.page));
            }
        }
    }

    #[test]
    fn an_empty_world_gives_all_section_memory_back() {
        let mut r = renderer();
        for x in 0..FIRST_SECTION_SLOTS as i32 + 1 {
            r.update_section(pos(x), quad());
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        r.clear();
        assert_eq!(r.open_pages(), 1);
        trim_now(&mut r);
        assert_eq!(r.open_pages(), 0);
        assert!(r.spare_page.is_none() && r.trim_at.is_none());
        assert_eq!(
            r.origin_buffer.size(),
            u64::from(FIRST_SECTION_SLOTS) * ORIGIN_BYTES
        );
        assert_eq!((r.slots.capacity(), r.tints.capacity()), (0, 0));
        r.update_section(pos(3), quad());
        r.prepare(&mut uniforms, &Mat4::IDENTITY, eye(0));
        assert_eq!(r.section_count(), 1);
        assert_eq!(r.stats().resident_vertices, 4);
    }

    #[test]
    fn sections_beyond_the_render_distance_are_not_drawn() {
        let mut r = renderer();
        for x in 0..6 {
            r.update_section(pos(x), quad());
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        r.set_occlusion_culling(false);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 6);
        r.set_render_distance(Some(2));
        assert_eq!(r.render_distance(), Some(2));
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 2);
    }

    #[test]
    fn region_reach_matches_every_chunk_inside_it() {
        for eye in [
            Vec3::new(0.5, 70.0, 0.5),
            Vec3::new(-130.0, 70.0, 260.0),
            Vec3::new(1000.0, 70.0, -5.0),
        ] {
            for chunks in [Some(0), Some(3), Some(12), Some(64), None] {
                for rx in -12..12 {
                    for rz in -12..12 {
                        let inside: Vec<bool> = (0..REGION_CHUNKS)
                            .flat_map(|dx| (0..REGION_CHUNKS).map(move |dz| (dx, dz)))
                            .map(|(dx, dz)| {
                                let pos = SectionPos {
                                    x: rx * REGION_CHUNKS + dx,
                                    y: 4,
                                    z: rz * REGION_CHUNKS + dz,
                                };
                                within_render_distance(pos, eye, chunks)
                            })
                            .collect();
                        let expected = if inside.iter().all(|i| *i) {
                            Reach::Inside
                        } else if inside.iter().any(|i| *i) {
                            Reach::Partial
                        } else {
                            Reach::Outside
                        };
                        assert_eq!(region_reach((rx, rz), eye, chunks), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn region_culling_keeps_exactly_the_sections_a_full_scan_keeps() {
        let mut r = renderer();
        r.set_occlusion_culling(false);
        let mut placed = Vec::new();
        for x in (-40..40).step_by(3) {
            for z in (-40..40).step_by(5) {
                let pos = SectionPos {
                    x,
                    y: (x + z).rem_euclid(6),
                    z,
                };
                r.update_section(pos, quad());
                placed.push(pos);
            }
        }
        for pos in placed.iter().step_by(7) {
            r.remove_section(*pos);
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(30.0, 40.0, -70.0);
        for (distance, forward) in [
            (Some(12), Vec3::X),
            (Some(30), Vec3::new(-1.0, -0.3, 1.0).normalize()),
            (None, Vec3::Z),
        ] {
            r.set_render_distance(distance);
            let view = Mat4::perspective_rh(1.2, 1.6, 0.05, 4000.0)
                * Mat4::look_to_rh(eye, forward, Vec3::Y);
            r.prepare(&mut uniforms, &view, eye);
            let frustum = Frustum::from_view_proj(&view);
            let expected = r
                .resident_positions()
                .filter(|pos| within_render_distance(*pos, eye, distance))
                .filter(|pos| {
                    let min = Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32) * 16.0;
                    frustum.intersects_aabb(min, min + Vec3::splat(16.0))
                })
                .count();
            assert!(expected > 0);
            assert_eq!(r.stats().visible_sections as usize, expected);
            assert_eq!(r.stats().sections as usize, r.section_count());
            assert_eq!(r.stats().resident_vertices, 4 * r.section_count() as u64);
        }
        for pos in &placed {
            r.remove_section(*pos);
        }
        assert!(r.regions.is_empty());
        assert_eq!(r.resident_vertices, 0);
        assert_eq!(r.palettes.used(), 0);
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn prepare_cost_at_render_distance_64() {
        let mut r = renderer();
        r.multi_draw = true;
        r.set_render_distance(Some(64));
        let mut mesh = quad();
        mesh.vertices = vec![mesh.vertices[0]; 4 * 9];
        mesh.counts = [24, 8, 4];
        mesh.face_counts = [
            [4, 4, 4, 4, 4, 4, 0],
            [4, 0, 0, 0, 0, 0, 4],
            [4, 0, 0, 0, 0, 0, 0],
        ];
        for x in -64..=64 {
            for z in -64..=64 {
                for y in 2..7 {
                    r.update_section(SectionPos { x, y, z }, mesh.clone());
                }
            }
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(8.0, 90.0, 8.0);
        let frames = 200;
        let started = std::time::Instant::now();
        for i in 0..frames {
            let yaw = i as f32 * 0.01;
            let view = Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
                * Mat4::look_to_rh(eye, Vec3::new(yaw.cos(), -0.1, yaw.sin()), Vec3::Y);
            r.prepare(&mut uniforms, &view, eye);
        }
        let stats = r.stats();
        println!(
            "{} sections, {} visible, {} draws: prepare {:.0} us per frame",
            stats.sections,
            stats.visible_sections,
            r.indirect.len(),
            started.elapsed().as_secs_f64() * 1e6 / f64::from(frames)
        );
    }

    #[test]
    fn a_far_render_distance_reaches_far_sections() {
        let mut r = renderer();
        r.update_section(pos(0), empty(Connectivity::OPEN));
        r.update_section(pos(60), empty(Connectivity::OPEN));
        assert!(!reaches(&mut r, 0, 50));
        r.set_render_distance(Some(64));
        assert!(reaches(&mut r, 0, 50));
    }

    #[test]
    fn solid_draws_are_grouped_by_vertex_page() {
        let mut r = renderer();
        r.page_vertices = 8;
        r.multi_draw = true;
        r.set_occlusion_culling(false);
        for x in [0, 5, 1, 4, 2, 3] {
            r.update_section(pos(x), quad());
        }
        assert_eq!(r.pages.len(), 3);
        let mut uniforms = FrameUniforms::new(&r.device);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 6);
        assert_eq!(r.stats().draw_calls, 6);
        assert_eq!(r.stats().draw_api_calls, 3);
    }

    #[test]
    fn direct_draws_go_over_a_few_hidden_faces() {
        let mut r = renderer();
        r.set_occlusion_culling(false);
        // The second group holds the faces that look east, away from an eye in the west.
        let mesh = |hidden: u32| SectionMesh {
            vertices: vec![quad().vertices[0]; 8 + hidden as usize],
            counts: [8 + hidden, 0, 0],
            face_counts: [[4, hidden, 4, 0, 0, 0, 0], [0; 7], [0; 7]],
            ..quad()
        };
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(-8.0, 8.0, 8.0);
        let view =
            Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0) * Mat4::look_to_rh(eye, Vec3::X, Vec3::Y);
        let mut draws = |multi_draw, hidden| {
            r.multi_draw = multi_draw;
            r.update_section(pos(0), mesh(hidden));
            r.prepare(&mut uniforms, &view, eye);
            r.stats().draw_calls
        };
        assert_eq!(draws(true, 8), 2);
        assert_eq!(draws(false, 8), 1);
        assert_eq!(draws(false, HIDDEN_GAP), 1);
        assert_eq!(draws(false, HIDDEN_GAP + 4), 2);
    }

    #[test]
    fn translucent_sections_are_drawn_directly_from_back_to_front() {
        let mut r = renderer();
        r.page_vertices = 8;
        r.multi_draw = true;
        r.set_occlusion_culling(false);
        let water = || SectionMesh {
            counts: [0, 0, 4],
            face_counts: [[0; 7], [0; 7], [4, 0, 0, 0, 0, 0, 0]],
            ..quad()
        };
        for x in [0, 5, 1, 4] {
            r.update_section(pos(x), water());
        }
        r.update_section(pos(2), quad());
        let mut uniforms = FrameUniforms::new(&r.device);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 5);
        assert!(r.draw_groups[TRANSLUCENT].is_empty());
        assert!(r.indirect.iter().all(|draw| draw.index_count == 6));
        assert_eq!(r.indirect.len(), 1);
        assert_eq!(r.stats().draw_calls, 1 + 4);
        assert_eq!(r.stats().draw_api_calls, 1 + 4);
        assert_eq!(r.stats().drawn_quads, 5);
    }

    #[test]
    fn pack_resources_are_opt_in_and_released() {
        let mut r = renderer();
        r.update_section(pos(0), quad());
        assert!(r.translucent_depth.get().is_none());
        assert!(r.pages[0].entities.is_none());
        assert_eq!(r.entity_scratch.capacity(), 0);
        r.set_entity_table(Some(vec![42; 64].into_boxed_slice()));
        assert!(r.pages[0].entities.is_some());
        r.update_section(pos(1), quad());
        assert_eq!(r.entity_scratch, [42; 4]);
        r.clear_pack_resources();
        assert!(r.pages[0].entities.is_none());
        assert_eq!(r.entity_scratch.capacity(), 0);
        assert!(!r.needs_block_ids());
    }

    #[test]
    fn shadows_come_from_sections_the_camera_does_not_see() {
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        for x in [-3, 0, 3, 40] {
            r.update_section(pos(x), quad());
        }
        let eye = eye(0);
        let look = Mat4::look_to_rh(eye, Vec3::X, Vec3::Y);
        let camera = Mat4::perspective_rh(1.0, 1.0, 0.05, 1000.0) * look;
        r.set_relative_view(Some(RelativeView {
            view_proj: camera,
            origin: IVec3::ZERO,
            eye,
        }));
        r.prepare(&mut uniforms, &camera, eye);
        let down = Mat4::look_to_rh(eye + Vec3::Y * 100.0, Vec3::NEG_Y, Vec3::Z);
        let light = Mat4::orthographic_rh(-100.0, 100.0, -100.0, 100.0, 0.05, 256.0) * down;
        let mut found = |reach| {
            r.prepare_shadow(&light, reach);
            assert_eq!(r.shadow.draws.len(), r.shadow.slots.len());
            r.shadow.slots.len()
        };
        // Also the one behind the camera, but not the one outside of the light's box.
        assert_eq!(found(None), 3);
        assert_eq!(found(Some(20.0)), 1);
        assert_eq!(found(None), 3);
    }

    #[test]
    fn terrain_settings_clamp_and_rebuild_without_panicking() {
        let mut r = renderer();
        assert_eq!(r.terrain_settings(), TerrainSettings::default());
        r.set_terrain_settings(TerrainSettings {
            smooth_lighting: 9,
            mipmap_levels: 9,
            fancy: false,
            alternate_blocks: false,
        });
        let s = r.terrain_settings();
        assert_eq!(s.smooth_lighting, 2);
        assert_eq!(s.mipmap_levels, 4);
        assert!(!s.fancy);
        let texture = r.atlas_texture.clone();
        assert_eq!(texture.mip_level_count(), u32::from(ATLAS_LEVELS) + 1);
        r.set_terrain_settings(TerrainSettings {
            mipmap_levels: 0,
            ..s
        });
        assert!(r.atlas_texture == texture);
        r.set_terrain_settings(TerrainSettings {
            mipmap_levels: 4,
            fancy: true,
            ..s
        });
        r.set_terrain_settings(r.terrain_settings());
    }

    #[test]
    fn shader_tile_table_matches_the_cpu_table() {
        let src = include_str!("shader.wgsl");
        assert!(src.contains(&format!("array<vec4<f32>, {MAX_TILES}>")));
        assert!(src.contains("var<storage, read> statics"));
        assert_eq!(MAX_TILES, 1 << 12);
    }

    #[test]
    fn fast_mode_points_leaves_at_the_opaque_tiles() {
        let atlas = crate::checker_atlas();
        let tables = render_tables();
        let leaf = tables.texture_id("leaves_oak").unwrap() as usize;
        let fancy = tile_table(&atlas.tiles, true);
        let fast = tile_table(&atlas.tiles, false);
        let cutout = atlas.tiles["leaves_oak"];
        let opaque = atlas.tiles["leaves_oak_opaque"];
        assert_eq!(fancy[leaf], [cutout.u0, cutout.v0, cutout.u1, cutout.v1]);
        assert_eq!(fast[leaf], [opaque.u0, opaque.v0, opaque.u1, opaque.v1]);
        assert_ne!(fancy[leaf], fast[leaf]);
    }
}
