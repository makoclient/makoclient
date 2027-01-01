//! v774 entity pass: mob and player models drawn from a 2048x3968 sheet of
//! 128x128 texture cells. Vertex colors carry directional shading, brightness
//! and the hurt tint, so the shader stays a plain textured-quad pass.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};
pub(crate) mod cosmetics;
pub(crate) mod glow;
pub(crate) mod hd_capes;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{HELD_ATLAS, HeldTexture};
use wgpu::util::DeviceExt;

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, VIEW_UNIFORM_SIZE, slot_binding};
use crate::gpu_timing::{GpuTimer, Section};
use crate::player_model::entity_shade;
use crate::quad_indices::{ENTITY_QUAD_WINDING, QuadIndices};
use crate::queue_gate::GatedQueue;

use super::end_crystal::BeamVertex;
use rustc_hash::FxHashMap;

use super::entity_boxes::{
    BOX_LAYOUT, BoxRecord, BoxedQuads, Cell, FACES, Lamps, Run, Shading, shader_source,
};
use super::glint_sprites::{GlintSprites, SpritePlace};
use super::mob_models::MobQuad;
use super::starfield::{SurfaceVertex, surface};
use super::still_blocks::{StillBatch, StillBlock, StillBlocks};
use crate::daylight::Lighting;

/// Sheet width in texels.
pub const SHEET_SIZE: u32 = 2048;
/// Sheet height in texels: 31 rows of cells. There can't be one more: a box has its places on the sheet
/// in sixteenths of a texel in 16 bits (`entity_boxes`).
pub const SHEET_HEIGHT: u32 = 3968;
const _: () = assert!(SHEET_HEIGHT * 16 <= u16::MAX as u32);
pub const CELL_SIZE: u32 = 128;
pub const SHEET_SLOTS: u16 = (SHEET_SIZE / CELL_SIZE) as u16 * (SHEET_HEIGHT / CELL_SIZE) as u16;
/// The maps that find no place on the sheet have a texture of their own, as wide and this high.
const MAP_SHEET_HEIGHT: u32 = 13 * CELL_SIZE;
pub const MAP_CELLS: u16 = (SHEET_SIZE / CELL_SIZE) as u16 * (MAP_SHEET_HEIGHT / CELL_SIZE) as u16;

const VERTEX_SIZE: usize = std::mem::size_of::<EntityVertex>();

const QUAD_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Unorm8x4, 4 => Float32
];

const QUAD_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &QUAD_ATTRIBUTES,
};
const INITIAL_QUADS: u32 = 8_192;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct EntityVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    /// The light on a hurt entity, which its hit colour is dimmed by, and 255; on a flashing TNT
    /// the light and [`WHITE_MARK`]; else all 0.
    pub hurt: [u8; 4],
    /// How much brighter the face is when it is seen from behind. In the charges, whose two sides are alike:
    /// how much of them is added.
    pub behind: f32,
}

impl EntityVertex {
    #[inline]
    pub(super) fn moved(mut self, by: Vec3) -> Self {
        self.pos = (Vec3::from(self.pos) + by).to_array();
        self
    }
}

/// The first texel of a cell of the sheet.
pub fn cell_origin(slot: u16) -> [u32; 2] {
    let columns = SHEET_SIZE / CELL_SIZE;
    let slot = u32::from(slot) % u32::from(SHEET_SLOTS);
    [slot % columns * CELL_SIZE, slot / columns * CELL_SIZE]
}

pub(super) fn sheet_cell(slot: u16, tex_size: [u32; 2]) -> Cell {
    Cell {
        origin: cell_origin(slot).map(|texel| texel as f32),
        size: tex_size.map(|texels| texels as f32),
    }
}

pub fn sheet_uv(slot: u16, tex_size: [u32; 2], uv: [f32; 2]) -> [f32; 2] {
    sheet_cell(slot, tex_size).uv(uv)
}

/// The corners of `quad` with a texture from `cell`; `None` when one of them is not a place.
#[inline]
pub(super) fn quad_vertices(
    quad: &MobQuad,
    cell: Cell,
    colors: [[f32; 4]; 4],
    hurt: [u8; 4],
) -> Option<[EntityVertex; 4]> {
    if !quad.corners.iter().all(|c| c.is_finite()) {
        return None;
    }
    Some(std::array::from_fn(|i| EntityVertex {
        pos: quad.corners[i].to_array(),
        uv: cell.uv(quad.uvs[i]),
        color: colors[i],
        hurt,
        behind: 1.0,
    }))
}

/// Lights the back of a quad as if it looked at the viewer (`1.21.11-shots-inner`), like the faces of a
/// [`BoxRecord`]. A quad that does not look where its normal says, a flame for one, stays as it is.
#[inline]
fn light_behind(vertices: &mut [EntityVertex; 4], quad: &MobQuad, shade: impl Fn(Vec3) -> f32) {
    if winding(quad) > 0.99 {
        let behind = behind(shade(quad.normal), shade(-quad.normal));
        for vertex in vertices {
            vertex.behind = behind;
        }
    }
}

/// 1.0 when the corners of a quad go round it as they do on the outside of a box, -1.0 when they go the
/// other way, and less when it does not look where its normal says.
#[inline]
pub(super) fn winding(quad: &MobQuad) -> f32 {
    let [a, b, c, _] = quad.corners;
    let side = (c - a).cross(b - a);
    side.normalize_or_zero().dot(quad.normal)
}

/// How much brighter a face lit by `shade` is when it is seen from behind, where the light is `across`.
#[inline]
pub(super) fn behind(shade: f32, across: f32) -> f32 {
    across / shade.max(1e-3)
}

/// The shade of a face under the entity pass's two lamps. In the Nether the second one shines from
/// below: tops are 0.87 to 0.89 of the overworld's there and the sides the same (a pot's lid, a
/// skull, a bed and a shulker box of `1.21.11-dimension-block-entities`, run 52142095607).
pub(super) fn lamps(normal: Vec3, nether: bool) -> f32 {
    if !nether {
        return entity_shade(normal);
    }
    const AMBIENT: f32 = 0.4;
    const DIFFUSE: f32 = 0.6;
    let normal = normal.normalize_or_zero();
    let sum: f32 = [Vec3::new(0.2, 1.0, -0.7), Vec3::new(-0.2, -1.0, 0.7)]
        .map(|lamp| normal.dot(lamp.normalize()).max(0.0))
        .iter()
        .sum();
    (AMBIENT + DIFFUSE * sum).min(1.0)
}

pub(super) fn vertex_color(shade: f32, brightness: f32, tint: [f32; 3], alpha: f32) -> [f32; 4] {
    let shade = shade * brightness;
    [shade * tint[0], shade * tint[1], shade * tint[2], alpha]
}

/// How much of an invisible entity's body its own team and spectators see: 0.145 to 0.167 where a
/// zombie's legs stand before a plain floor, next to a visible one (`1.21.11-shots-invisible`,
/// `16_team_names`).
const SEE_THROUGH: f32 = 0.15;
/// The two lamps on a player in a screen, in GUI space (y down, z toward the viewer), and the
/// brightness of a face in full light. Fitted to 36 faces in five poses of the real client's
/// inventory (Oracle run 52123372154): every face within 0.014, most within 0.005.
const GUI_LAMPS: [Vec3; 2] = [
    Vec3::new(-0.172, -0.985, 0.023),
    Vec3::new(0.141, -0.701, 0.699),
];
const GUI_FULL_LIGHT: f32 = 0.988;

/// A face seen from behind (a wing, the inside of a sleeve) is lit as if it looked at the viewer.
pub fn gui_shade(normal: Vec3) -> f32 {
    let normal = normal.normalize_or_zero();
    let normal = if normal.z < 0.0 { -normal } else { normal };
    let lamps: f32 = GUI_LAMPS
        .iter()
        .map(|lamp| normal.dot(*lamp).max(0.0))
        .sum();
    (0.4 + 0.6 * lamps).min(1.0) * GUI_FULL_LIGHT
}

/// The last byte of [`EntityVertex::hurt`] on a TNT that flashes white.
const WHITE_MARK: u8 = 128;

/// The mark of a hurt entity in light of this brightness and colour. The hit colour is dimmed by
/// the light but not by the shade of the face: 0.3 of it adds 75.6 to the red channel by day and
/// 21.1 on a moonlit night (`1.21.11-shots-flash4`, Oracle run 51203204574).
fn hurt_mark(brightness: f32, light: [f32; 3]) -> [u8; 4] {
    let [r, g, b] = light.map(|c| ((c * brightness).clamp(0.0, 1.0) * 255.0).round() as u8);
    [r, g, b, 255]
}

/// The vertex alpha of a solid layer: its texture's alpha is ignored.
pub const SOLID_ALPHA: f32 = 2.0;

/// Added to the vertex alpha of a see-through layer, which is drawn however faint it is.
const LAYER_ALPHA: f32 = 4.0;

/// The alpha of an opaque quad that is only seen from the front.
const ONE_SIDED: f32 = 1.25;

/// How far a hurt entity's texture is mixed toward the hit colour (measured on the real client:
/// red channel up, green and blue down by about 0.3 of the way to pure red).
pub const HURT_MIX: f32 = 0.3;

/// Side of a glint texture. The glint's sheet cell holds the item one at its left and the armour
/// one at its right.
pub const GLINT_TEX_SIZE: u32 = 64;

/// The real client's enchantment glint (`1.21.11-model-pose`, its texture matrix): the covered
/// texture's coordinates, scaled by a factor for items, armour and entities, turned by 10 degrees
/// and moved by the clock.
const GLINT_ANGLE: f32 = 10.0;
/// Milliseconds per tile along u and v of a clock that runs 8 times the Glint Speed option:
/// the matrices recorded at speeds 0, 0.25, 0.5 and 1 (`1.21.11-model-pose`, `1.21.11-rederive`)
/// are this clock at the recorded millisecond.
const GLINT_PERIODS: [f64; 2] = [110_000.0, 30_000.0];
/// Tiles of the glint per texture of an armour layer and of an entity.
const ARMOUR_GLINT_SCALE: f32 = 0.16;
const ENTITY_GLINT_SCALE: f32 = 0.5;
/// Tiles of the glint per item or block atlas.
pub(crate) const ITEM_GLINT_SCALE: f32 = 8.0;

/// How far the glint has moved: along -u and +v, in tiles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlintClock {
    shift: [f32; 2],
}

impl GlintClock {
    /// The clock at `seconds` of game time, at the Glint Speed option (0 to 1).
    pub fn new(seconds: f64, speed: f32) -> Self {
        let millis = seconds * 1000.0 * f64::from(speed) * 8.0;
        let millis = if millis.is_finite() { millis } else { 0.0 };
        Self {
            shift: GLINT_PERIODS.map(|period| (millis.rem_euclid(period) / period) as f32),
        }
    }

    /// Where the glint is sampled, in tiles, for texture coordinates already scaled to tiles.
    pub fn uv(self, [u, v]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = GLINT_ANGLE.to_radians().sin_cos();
        [
            cos * u - sin * v - self.shift[0],
            sin * u + cos * v + self.shift[1],
        ]
    }

    /// [`Self::uv`] for a point of an item's texture (0 to 1 over the texture), which lies at
    /// `place` in its atlas.
    pub fn item_uv(self, place: &SpritePlace, point: [f32; 2]) -> [f32; 2] {
        self.uv([0, 1]
            .map(|i| (place.at[i] + point[i] * place.size[i]) * ITEM_GLINT_SCALE / place.atlas[i]))
    }
}

/// The Glint Speed and Glint Strength a mesh's glint is drawn with.
#[derive(Debug, Clone, Copy)]
struct Glint {
    clock: GlintClock,
    strength: f32,
}

impl Default for Glint {
    fn default() -> Self {
        Self {
            clock: GlintClock::new(0.0, 0.5),
            strength: 0.75,
        }
    }
}

/// The texture of a held item's atlas that `quad` shows.
fn texture_of(quad: &MobQuad, textures: &[HeldTexture]) -> Option<usize> {
    let middle = [0, 1].map(|i| quad.uvs.iter().map(|uv| uv[i]).sum::<f32>() / 4.0);
    let texel = middle.map(|c| c * HELD_ATLAS as f32);
    textures.iter().position(|texture| {
        (0..2).all(|i| (0.0..=texture.span).contains(&(texel[i] - texture.at[i])))
    })
}

/// Where a finer copy of the texture of a cell lies on the sheet: its first texel, and how many of its
/// texels are as wide and as high as one of the cell's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FineCopy {
    pub at: [u32; 2],
    pub scale: [f32; 2],
}

#[derive(Debug, Default)]
struct FineCells {
    /// The cells whose texture there is in a finer size, the copy if it lies on the sheet, and how near the
    /// nearest thing is that this frame shows with it.
    cells: FxHashMap<u16, (Option<FineCopy>, Option<u32>)>,
    /// How near is what is pushed now, as the square of its distance.
    near: u32,
}

/// Vertices are four a quad, drawn with the index buffer all quads share.
#[derive(Debug, Default)]
pub struct EntityMeshV774 {
    opaque: BoxedQuads,
    still: StillBlocks,
    translucent_vertices: Vec<EntityVertex>,
    layer_vertices: Vec<EntityVertex>,
    see_through_vertices: Vec<EntityVertex>,
    /// What entities wear and hold, see [`Self::toggle_worn`].
    worn: BoxedQuads,
    glint_vertices: Vec<EntityVertex>,
    charge_vertices: Vec<EntityVertex>,
    mask_vertices: Vec<EntityVertex>,
    /// See [`Self::push_map`].
    map_vertices: Vec<EntityVertex>,
    starfield: Vec<SurfaceVertex>,
    glint: Glint,
    sprites: Arc<GlintSprites>,
    origin: IVec3,
    light_tint: Option<[f32; 3]>,
    /// Turns and moves the quads pushed next.
    pose: Option<Mat4>,
    lighting: Option<Lighting>,
    nether: bool,
    shadows_hidden: bool,
    glow: glow::GlowMesh,
    gui_lamps: bool,
    fine: FineCells,
    hd_capes: hd_capes::Shown,
    hd_vertices: Vec<EntityVertex>,
}

impl EntityMeshV774 {
    /// Puts what is pushed next into another place: the mob in a spawner. Shadows and starfields
    /// stay where they are.
    pub fn set_pose(&mut self, pose: Option<Mat4>) {
        self.pose = pose;
    }

    fn posed<'a>(&self, quads: &'a [MobQuad]) -> Cow<'a, [MobQuad]> {
        let Some(pose) = self.pose else {
            return Cow::Borrowed(quads);
        };
        let turned = |quad: &MobQuad| MobQuad {
            corners: quad.corners.map(|corner| pose.transform_point3(corner)),
            normal: pose.transform_vector3(quad.normal).normalize_or_zero(),
            ..*quad
        };
        Cow::Owned(quads.iter().map(turned).collect())
    }

    /// The cells whose texture there is in a finer size, with the copy that lies on the sheet: whatever is
    /// pushed from such a cell shows its copy instead.
    pub fn set_fine_cells(&mut self, cells: impl Iterator<Item = (u16, Option<FineCopy>)>) {
        self.fine.cells.clear();
        self.fine
            .cells
            .extend(cells.map(|(slot, copy)| (slot, (copy, None))));
    }

    /// Which of these cells were used since then, and how near.
    pub fn used_fine_cells(&self) -> impl Iterator<Item = (u16, u32)> + '_ {
        let cells = self.fine.cells.iter();
        cells.filter_map(|(&slot, &(_, near))| Some((slot, near?)))
    }

    /// How near is what is pushed from now on, as the square of its distance.
    pub fn set_near(&mut self, near: u32) {
        self.fine.near = near;
    }

    fn cell(&mut self, slot: u16, tex_size: [u32; 2]) -> Cell {
        let mut cell = sheet_cell(slot, tex_size);
        if self.fine.cells.is_empty() {
            return cell;
        }
        if let Some((copy, near)) = self.fine.cells.get_mut(&slot) {
            *near = Some(near.map_or(self.fine.near, |near| near.min(self.fine.near)));
            if let Some(copy) = copy {
                cell.origin = copy.at.map(|texel| texel as f32);
                cell.size = [0, 1].map(|i| cell.size[i] * copy.scale[i]);
            }
        }
        cell
    }

    /// A mesh in GUI space: its faces are lit by the lamps of the screens, not the world's.
    pub fn set_gui_lamps(&mut self, on: bool) {
        self.gui_lamps = on;
    }

    /// Draws a mob of the world into a window, until [`Self::leave_window`]: what is pushed goes
    /// through `pose` and is lit by the lamps of the screens.
    pub fn place_in_window(&mut self, pose: Mat4) {
        self.gui_lamps = true;
        self.set_pose(Some(pose));
    }

    /// Ends [`Self::place_in_window`]. A window has no see-through bodies, so what the mob wears and
    /// holds simply comes after its body, in the one list that is drawn there.
    pub fn leave_window(&mut self) {
        self.gui_lamps = false;
        self.set_pose(None);
        self.opaque.append(&self.worn, Vec3::ZERO);
        self.worn.clear();
    }

    /// Cuts the mob in the window off at the frame around it (left, top, right, bottom, from where
    /// the mob stands).
    pub fn crop_window(&mut self, frame: [f32; 4]) {
        self.opaque.crop(frame);
    }

    fn shade(&self, normal: Vec3) -> f32 {
        if self.gui_lamps {
            gui_shade(normal)
        } else {
            lamps(normal, self.nether)
        }
    }

    /// Leaves out the ground shadows from now on (the Entity Shadows option).
    pub fn hide_shadows(&mut self, hidden: bool) {
        self.shadows_hidden = hidden;
    }

    /// Sets the integer block the positions pushed into this mesh are
    /// relative to (zero means absolute world positions).
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    /// Whether the world is lit by the Nether's lamps.
    pub fn set_nether(&mut self, nether: bool) {
        self.nether = nether;
    }

    pub fn nether(&self) -> bool {
        self.nether
    }

    /// The colour of the light the next quads are lit with, on top of their brightness (the warm
    /// tint of block light); `None` is white. Glowing layers ignore it.
    pub fn set_light_tint(&mut self, tint: Option<[f32; 3]>) {
        self.light_tint = tint;
    }

    /// The light map that [`Self::push_in_cell`] lights with.
    pub fn set_lighting(&mut self, lighting: Lighting) {
        self.lighting = Some(lighting);
    }

    /// A part of a block entity in a cell with these sky and block light levels.
    pub fn push_in_cell(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        tex_size: [u32; 2],
        [sky, block]: [u8; 2],
    ) {
        let (brightness, tint) = self
            .lighting
            .map_or((1.0, [1.0; 3]), |lighting| lighting.against_day(sky, block));
        self.push_tinted(quads, false, slot, tex_size, brightness, false, tint);
    }

    pub fn clear(&mut self) {
        self.opaque.clear();
        self.still.begin();
        self.translucent_vertices.clear();
        self.layer_vertices.clear();
        self.see_through_vertices.clear();
        self.worn.clear();
        self.glint_vertices.clear();
        self.charge_vertices.clear();
        self.mask_vertices.clear();
        self.map_vertices.clear();
        self.starfield.clear();
        self.glow.clear();
        self.fine.near = 0;
        self.hd_capes = Default::default();
        self.hd_vertices.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.opaque.is_empty()
            && self.still.quad_count() == 0
            && self.translucent_vertices.is_empty()
            && self.layer_vertices.is_empty()
            && self.see_through_vertices.is_empty()
            && self.worn.is_empty()
            && self.glint_vertices.is_empty()
            && self.charge_vertices.is_empty()
            && self.mask_vertices.is_empty()
            && self.map_vertices.is_empty()
            && self.hd_vertices.is_empty()
            && self.glow.vertices.is_empty()
    }

    /// The moment and the options the next glint is drawn with; [`Self::clear`] keeps them.
    pub fn set_glint(&mut self, clock: GlintClock, strength: f32) {
        self.glint = Glint {
            clock,
            strength: if strength.is_finite() {
                strength.clamp(0.0, 1.0)
            } else {
                0.0
            },
        };
    }

    /// Where the textures of the items the glint is laid over lie in the game's atlases.
    pub fn set_glint_sprites(&mut self, sprites: &Arc<GlintSprites>) {
        if !Arc::ptr_eq(&self.sprites, sprites) {
            self.sprites = Arc::clone(sprites);
        }
    }

    /// Lays the item glint over `quads` (already pushed) of a held item, whose atlas holds
    /// `textures`, with the glint textures in sheet cell `slot`.
    pub fn push_item_glint(&mut self, quads: &[MobQuad], textures: &[HeldTexture], slot: u16) {
        let clock = self.glint.clock;
        let sprites = Arc::clone(&self.sprites);
        // An entity's texture in the atlas starts at its corner.
        let whole = HeldTexture {
            name: String::new(),
            at: [0.0; 2],
            span: SpritePlace::default().size[0],
        };
        let mut from = 0;
        while from < quads.len() {
            let texture = texture_of(&quads[from], textures);
            let run = quads[from..]
                .iter()
                .take_while(|quad| texture_of(quad, textures) == texture)
                .count();
            let texture = texture.map_or(&whole, |index| &textures[index]);
            let place = sprites.place(&texture.name).unwrap_or_default();
            self.push_glint(&quads[from..from + run], slot, 0, |uv| {
                let point =
                    [0, 1].map(|i| (uv[i] * HELD_ATLAS as f32 - texture.at[i]) / texture.span);
                clock.item_uv(&place, point)
            });
            from += run;
        }
    }

    /// Lays the armour glint over armour `quads`.
    pub fn push_armour_glint(&mut self, quads: &[MobQuad], slot: u16) {
        let clock = self.glint.clock;
        self.push_glint(quads, slot, GLINT_TEX_SIZE, |uv| {
            clock.uv(uv.map(|c| c * ARMOUR_GLINT_SCALE))
        });
    }

    /// Lays the entity glint (a thrown trident's) over `quads`.
    pub fn push_entity_glint(&mut self, quads: &[MobQuad], slot: u16) {
        let clock = self.glint.clock;
        self.push_glint(quads, slot, 0, |uv| {
            clock.uv(uv.map(|c| c * ENTITY_GLINT_SCALE))
        });
    }

    /// One glint layer added onto `quads`, with the glint texture `left` texels into the cell.
    fn push_glint(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        left: u32,
        uv: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        let quads = &*self.posed(quads);
        if self.glint.strength <= 0.0 {
            return;
        }
        let [ox, oy] = cell_origin(slot);
        let origin = [
            (ox + left) as f32 / SHEET_SIZE as f32,
            oy as f32 / SHEET_HEIGHT as f32,
        ];
        for quad in quads {
            if quad.overlay || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            for (corner, texel) in quad.corners.iter().zip(quad.uvs) {
                self.glint_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: uv(texel),
                    color: [origin[0], origin[1], self.glint.strength, 1.0],
                    hurt: [0; 4],
                    behind: 1.0,
                });
            }
        }
    }

    /// The charge around a creeper or a wither, half of its texture added onto what is behind it, front and
    /// back faces alike and as bright by night. `shift` moves the texture, in textures.
    /// Measured over a blue wall in `1.21.11-shots-charge/06_charge` (oracle run 52144153204): a
    /// texel of (0, 76, 156) adds (1, 39, 79).
    pub fn push_charge(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        tex_size: [u32; 2],
        shift: [f32; 2],
    ) {
        let quads = &*self.posed(quads);
        let Cell { origin, size } = self.cell(slot, tex_size);
        let origin_and_size = [
            origin[0] / SHEET_SIZE as f32,
            origin[1] / SHEET_HEIGHT as f32,
            size[0] / SHEET_SIZE as f32,
            size[1] / SHEET_HEIGHT as f32,
        ];
        for quad in quads {
            if !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.charge_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: [uv[0] + shift[0], uv[1] + shift[1]],
                    color: origin_and_size,
                    hurt: [0; 4],
                    behind: 1.0,
                });
            }
        }
    }

    /// A face that is never seen but keeps the translucent world behind it from being drawn:
    /// the water inside a boat's hull.
    pub fn push_water_mask(&mut self, corners: [Vec3; 4]) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        self.mask_vertices
            .extend(corners.map(|corner| EntityVertex {
                pos: corner.to_array(),
                uv: [0.0; 2],
                color: [0.0; 4],
                hurt: [0; 4],
                behind: 1.0,
            }));
    }

    /// A face of an End portal or a gateway, which shows the starfield.
    pub fn push_starfield(&mut self, corners: [Vec3; 4], gateway: bool) {
        if corners.iter().all(|c| c.is_finite()) {
            self.starfield.extend(surface(corners, gateway));
        }
    }

    pub fn starfield(&self) -> &[SurfaceVertex] {
        &self.starfield
    }

    pub fn quad_count(&self) -> usize {
        let loose = self.see_through_vertices.len()
            + self.translucent_vertices.len()
            + self.layer_vertices.len()
            + self.map_vertices.len()
            + self.hd_vertices.len();
        self.opaque.quad_count() + self.worn.quad_count() + self.still.quad_count() + loose / 4
    }

    /// Between two calls, what is pushed is something an entity wears or holds. That is drawn after
    /// the see-through bodies, which hide whatever of it is behind (`1.21.11-shots-invisible`,
    /// `39_team_behind`); the other bodies are drawn before and show through.
    pub fn toggle_worn(&mut self) {
        std::mem::swap(&mut self.opaque, &mut self.worn);
        self.glow.toggle_worn();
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
        self.push_alpha(quads, overlay, slot, tex_size, brightness, hurt, tint, 1.0);
    }

    /// Like [`Self::push_tinted`], with the vertex alpha `alpha` (the
    /// experience orb is drawn half see-through).
    #[allow(clippy::too_many_arguments)]
    pub fn push_alpha(
        &mut self,
        quads: &[MobQuad],
        overlay: bool,
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
        hurt: bool,
        tint: [f32; 3],
        alpha: f32,
    ) {
        let quads = &*self.posed(quads);
        let light = self.light_tint.unwrap_or([1.0; 3]);
        let tint = [tint[0] * light[0], tint[1] * light[1], tint[2] * light[2]];
        let hurt = if hurt {
            hurt_mark(brightness, light)
        } else {
            [0; 4]
        };
        let cell = self.cell(slot, tex_size);
        let color = [tint[0], tint[1], tint[2], alpha];
        self.push_shaded(quads, overlay, cell, self.lit(brightness), color, hurt);
    }

    /// Like [`Self::push`], with the picture of a map from a cell of the maps' own texture.
    pub fn push_map(&mut self, quads: &[MobQuad], cell: u16, brightness: f32) {
        let quads = &*self.posed(quads);
        let light = self.light_tint.unwrap_or([1.0; 3]);
        let cell = sheet_cell(cell % MAP_CELLS, [CELL_SIZE; 2]);
        for quad in quads {
            let color = vertex_color(self.shade(quad.normal), brightness, light, 1.0);
            let Some(mut vertices) = quad_vertices(quad, cell, [color; 4], [0; 4]) else {
                continue;
            };
            light_behind(&mut vertices, quad, |normal| self.shade(normal));
            for vertex in &mut vertices {
                // That texture is as wide as the sheet, but not as high.
                vertex.uv[1] *= SHEET_HEIGHT as f32 / MAP_SHEET_HEIGHT as f32;
            }
            self.map_vertices.extend(vertices);
        }
    }

    /// Faces lit by the lamps of the place, in light this bright.
    fn lit(&self, brightness: f32) -> Shading {
        if self.gui_lamps {
            Shading::Gui { brightness }
        } else {
            Shading::Lit {
                brightness,
                nether: self.nether,
            }
        }
    }

    /// Faces that shine by themselves, this bright.
    fn radiant(&self, glow: f32) -> Shading {
        let lamps = if self.gui_lamps {
            Lamps::Gui
        } else {
            Lamps::World {
                nether: self.nether,
            }
        };
        Shading::Radiant { glow, lamps }
    }

    /// Quads that have their place already, `color` times what `shading` gives their faces.
    fn push_shaded(
        &mut self,
        mut quads: &[MobQuad],
        overlay: bool,
        cell: Cell,
        shading: Shading,
        color: [f32; 4],
        hurt: [u8; 4],
    ) {
        let [r, g, b, alpha] = color;
        while let Some((quad, rest)) = quads.split_first() {
            let boxed = self.opaque.push_box(
                quads,
                |quad| quad.overlay == overlay && !quad.translucent,
                |faces| BoxRecord::new(faces, cell, shading, color, hurt),
            );
            if let Some(rest) = boxed {
                quads = rest;
                continue;
            }
            quads = rest;
            if quad.overlay != overlay {
                continue;
            }
            let shade = shading.of(quad.normal);
            let color = [shade * r, shade * g, shade * b, alpha];
            let Some(mut vertices) = quad_vertices(quad, cell, [color; 4], hurt) else {
                continue;
            };
            light_behind(&mut vertices, quad, |normal| self.shade(normal));
            if quad.translucent {
                self.translucent_vertices.extend(vertices);
            } else {
                self.opaque.loose().extend(vertices);
            }
        }
    }

    /// A block entity that looks the same from frame to frame, a player's head for one. `make` adds
    /// its quads relative to the block's lowest corner, and is asked only for what was not pushed
    /// at the same place in the order in the last frame.
    pub fn push_still(&mut self, block: StillBlock, make: impl FnOnce(&mut Vec<MobQuad>)) {
        let tint = self.light_tint.unwrap_or([1.0; 3]);
        let cell = self.cell(block.slot, block.tex_size);
        self.still.push(block, cell, tint, self.nether, make);
    }

    /// Adds all of `kept`, moved from its origin to that of this mesh: for something that does not
    /// change, filled once into a mesh of its own whose origin is a block near it. It stays as it
    /// was filled, so with new light, a moving glint or sides left out for the camera it has to be
    /// filled again. It must hold no still block entities, which are kept already, and no starfield.
    pub fn append(&mut self, kept: &Self) {
        debug_assert_eq!(kept.still.quad_count(), 0);
        debug_assert!(kept.starfield.is_empty());
        let by = (kept.origin - self.origin).as_vec3();
        self.opaque.append(&kept.opaque, by);
        self.worn.append(&kept.worn, by);
        for (list, kept) in [
            (&mut self.translucent_vertices, &kept.translucent_vertices),
            (&mut self.layer_vertices, &kept.layer_vertices),
            (&mut self.see_through_vertices, &kept.see_through_vertices),
            (&mut self.glint_vertices, &kept.glint_vertices),
            (&mut self.charge_vertices, &kept.charge_vertices),
            (&mut self.mask_vertices, &kept.mask_vertices),
            (&mut self.map_vertices, &kept.map_vertices),
            (&mut self.hd_vertices, &kept.hd_vertices),
            (&mut self.glow.vertices, &kept.glow.vertices),
        ] {
            list.extend(kept.iter().map(|vertex| vertex.moved(by)));
        }
    }

    /// Like [`Self::push_tinted`] for items and blocks, whose faces are not seen from behind
    /// (`1.21.11-item-models`, oracle run 52188722072: a model with holes in its texture).
    pub fn push_one_sided(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
        tint: [f32; 3],
    ) {
        self.push_alpha(
            quads, false, slot, tex_size, brightness, false, tint, ONE_SIDED,
        );
    }

    /// The body of an invisible entity for its own team and for spectators. The hurt flash does not
    /// colour it.
    pub fn push_see_through(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
    ) {
        let quads = &*self.posed(quads);
        let light = self.light_tint.unwrap_or([1.0; 3]);
        let cell = self.cell(slot, tex_size);
        for quad in quads {
            if quad.overlay || quad.translucent {
                continue;
            }
            let shade = self.shade(quad.normal);
            let color = vertex_color(shade, brightness, light, SEE_THROUGH);
            if let Some(vertices) = quad_vertices(quad, cell, [color; 4], [0; 4]) {
                self.see_through_vertices.extend(vertices);
            }
        }
    }

    /// Quads blended in the given order over what is behind them, seen from both sides. One that is
    /// behind an earlier one does not show there (the passing elder guardian).
    pub fn push_layers(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], alpha: f32) {
        let quads = &*self.posed(quads);
        let cell = self.cell(slot, tex_size);
        for quad in quads {
            let shade = self.shade(quad.normal);
            let color = vertex_color(shade, 1.0, [1.0; 3], LAYER_ALPHA + alpha);
            if let Some(vertices) = quad_vertices(quad, cell, [color; 4], [0; 4]) {
                self.layer_vertices.extend(vertices);
            }
        }
    }

    /// The block a primed TNT or a lit TNT cart shows, in light of the colour `light`. `white`: it
    /// flashes, mixed toward white after the face shading and before the light.
    pub fn push_primed(
        &mut self,
        quads: &[MobQuad],
        slot: u16,
        tex_size: [u32; 2],
        light: [f32; 3],
        white: bool,
    ) {
        let quads = &*self.posed(quads);
        let mark = if white {
            let [r, g, b, _] = hurt_mark(1.0, light);
            [r, g, b, WHITE_MARK]
        } else {
            [0; 4]
        };
        let cell = self.cell(slot, tex_size);
        for quad in quads {
            let shade = self.shade(quad.normal);
            let [r, g, b] = light.map(|c| c * shade);
            if let Some(vertices) = quad_vertices(quad, cell, [[r, g, b, 1.0]; 4], mark) {
                self.opaque.loose().extend(vertices);
            }
        }
    }

    /// A block lit corner by corner like the chunk mesh (a falling block).
    pub fn push_block(
        &mut self,
        quad: &MobQuad,
        slot: u16,
        tex_size: [u32; 2],
        colors: [[f32; 3]; 4],
    ) {
        let cell = self.cell(slot, tex_size);
        let colors = colors.map(|[r, g, b]| [r, g, b, 1.0]);
        if let Some(vertices) = quad_vertices(quad, cell, colors, [0; 4]) {
            if quad.translucent {
                self.translucent_vertices.extend(vertices);
            } else {
                self.opaque.loose().extend(vertices);
            }
        }
    }

    /// Quads drawn in one colour without face shading (a beacon beam); an
    /// alpha under one is blended over what is behind them, back faces left out.
    pub fn push_flat(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], color: [f32; 4]) {
        let quads = &*self.posed(quads);
        let cell = self.cell(slot, tex_size);
        let vertices = if color[3] < 1.0 {
            &mut self.translucent_vertices
        } else {
            self.opaque.loose()
        };
        vertices.extend(
            quads
                .iter()
                .filter_map(|quad| quad_vertices(quad, cell, [color; 4], [0; 4]))
                .flatten(),
        );
    }

    /// An end crystal's beam: unshaded triangles, each corner with its own brightness, in the
    /// light `brightness` and the light colour. Each is sent as a quad with two corners in one
    /// place, whose second half covers nothing.
    pub fn push_beam(
        &mut self,
        triangles: &[[BeamVertex; 3]],
        slot: u16,
        tex_size: [u32; 2],
        brightness: f32,
    ) {
        let cell = self.cell(slot, tex_size);
        let light = self.light_tint.unwrap_or([1.0; 3]);
        self.without_outline(|mesh| {
            for triangle in triangles {
                if !triangle.iter().all(|v| v.pos.is_finite()) {
                    continue;
                }
                let [a, b, c] = triangle.map(|v| {
                    let [r, g, b] = light.map(|c| c * brightness * v.shade);
                    EntityVertex {
                        pos: v.pos.to_array(),
                        uv: cell.uv(v.uv),
                        color: [r, g, b, 1.0],
                        hurt: [0; 4],
                        behind: 1.0,
                    }
                });
                mesh.opaque.loose().extend([a, c, c, b]);
            }
        });
    }

    /// A glowing layer (the eyes of a spider, enderman or phantom): the model's base quads again
    /// with `slot`, at full brightness and without face shading or the hurt flash. They share the
    /// base geometry, which the pass's less-or-equal depth test lets through; the texture is
    /// transparent but for the eyes.
    pub fn push_emissive(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2]) {
        let quads = &*self.posed(quads);
        let cell = self.cell(slot, tex_size);
        let base = |quad: &MobQuad| !quad.overlay && !quad.translucent;
        let mut quads = quads;
        while let Some((quad, rest)) = quads.split_first() {
            let boxed = self.opaque.push_box(quads, base, |faces| {
                BoxRecord::new(faces, cell, Shading::Glowing, [1.0; 4], [0; 4])
            });
            if let Some(rest) = boxed {
                quads = rest;
                continue;
            }
            quads = rest;
            if base(quad)
                && let Some(vertices) = quad_vertices(quad, cell, [[1.0; 4]; 4], [0; 4])
            {
                self.opaque.loose().extend(vertices);
            }
        }
    }

    /// A glowing layer drawn at `alpha` (the warden's pulsing spots and heart): the model's base
    /// quads again with `slot`, blended over what is behind them, at full brightness.
    pub fn push_glow(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], alpha: f32) {
        let quads = &*self.posed(quads);
        if alpha <= 0.0 {
            return;
        }
        let cell = self.cell(slot, tex_size);
        let color = [1.0, 1.0, 1.0, alpha.min(1.0)];
        self.translucent_vertices.extend(
            quads
                .iter()
                .filter(|quad| !quad.overlay && !quad.translucent)
                .filter_map(|quad| quad_vertices(quad, cell, [color; 4], [0; 4]))
                .flatten(),
        );
    }

    /// A ground shadow: black, and drawn however faint it is (the other draws drop pixels
    /// under a tenth).
    pub fn push_shadow(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], alpha: f32) {
        if self.shadows_hidden {
            return;
        }
        self.without_outline(|mesh| {
            let first = mesh.translucent_vertices.len();
            mesh.push_glow(quads, slot, tex_size, alpha);
            for vertex in &mut mesh.translucent_vertices[first..] {
                vertex.color[..3].fill(0.0);
            }
        });
    }

    /// The opaque quads as vertices, boxes among them too: those of the bodies or, after
    /// [`Self::toggle_worn`], of what they wear and hold. For tests, also those of other crates.
    pub fn vertices(&self) -> Vec<EntityVertex> {
        self.opaque.flattened()
    }
}

struct Batch {
    vertices: Option<ArenaSlice>,
    quads: u32,
}

impl Batch {
    const EMPTY: Self = Self {
        vertices: None,
        quads: 0,
    };

    /// Returns the number of quads to draw.
    fn prepare(&mut self, arena: &mut FrameArena, vertices: &[EntityVertex]) -> u32 {
        *self = Self::EMPTY;
        if !vertices.is_empty() {
            self.vertices = arena.upload(bytemuck::cast_slice(vertices));
        }
        if self.vertices.is_some() {
            self.quads = (vertices.len() / 4) as u32;
        }
        self.quads
    }

    /// The index buffer of the pass must be set.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(vertices) = &self.vertices {
            pass.set_vertex_buffer(0, vertices.slice());
            pass.draw_indexed(0..self.quads * 6, 0, 0..1);
        }
    }
}

/// Opaque quads and boxes, drawn in the order they were added.
#[derive(Default)]
struct BoxedBatch {
    vertices: Option<ArenaSlice>,
    boxes: Option<ArenaSlice>,
    runs: Vec<Run>,
}

impl BoxedBatch {
    /// Returns the number of quads the index buffer must hold.
    fn prepare(&mut self, arena: &mut FrameArena, quads: &BoxedQuads) -> u32 {
        self.runs.clear();
        let mut upload = |bytes: &[u8]| (!bytes.is_empty()).then(|| arena.upload(bytes)).flatten();
        self.vertices = upload(bytemuck::cast_slice(quads.vertices()));
        self.boxes = upload(bytemuck::cast_slice(quads.boxes()));
        self.runs.extend(quads.runs().filter(|run| match run {
            Run::Quads(_) => self.vertices.is_some(),
            Run::Boxes(_) => self.boxes.is_some(),
        }));
        ((quads.vertices().len() / 4) as u32).max(FACES as u32)
    }

    fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// The index buffer of the pass must be set.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipelines: &Pipelines) {
        for run in &self.runs {
            let (pipeline, vertices) = match run {
                Run::Quads(_) => (&pipelines.opaque, &self.vertices),
                Run::Boxes(_) => (&pipelines.boxes, &self.boxes),
            };
            let Some(vertices) = vertices else { continue };
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, vertices.slice());
            match run {
                Run::Quads(quads) => pass.draw_indexed(quads.start * 6..quads.end * 6, 0, 0..1),
                // The first six quads of the index buffer are the faces of one box.
                Run::Boxes(boxes) => pass.draw_indexed(0..FACES as u32 * 6, 0, boxes.clone()),
            }
        }
    }
}

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    /// The same for the records of whole boxes.
    boxes: wgpu::RenderPipeline,
    see_through: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    glint: wgpu::RenderPipeline,
    charge: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
}

struct BindGroups {
    world: wgpu::BindGroup,
    hand: wgpu::BindGroup,
    gui: wgpu::BindGroup,
}

fn create_sheet(device: &wgpu::Device, label: &str, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: SHEET_SIZE,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

pub struct EntitiesV774 {
    device: wgpu::Device,
    pipelines: Deferred<Pipelines>,
    quad_indices: QuadIndices,
    mask: Batch,
    /// Made with the first texture: 28 MB that a 1.8.9 game never needs.
    sheet: OnceLock<wgpu::Texture>,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    bind_groups: OnceLock<BindGroups>,
    /// Made with the first map that has no place on the sheet: 13 MB few servers need.
    map_sheet: OnceLock<(wgpu::Texture, wgpu::BindGroup)>,
    uniforms: wgpu::Buffer,
    fog: wgpu::Buffer,
    hand_fog: wgpu::Buffer,
    gui_fog: wgpu::Buffer,
    world: BoxedBatch,
    still: StillBatch,
    see_through: Batch,
    worn: BoxedBatch,
    translucent: Batch,
    layers: Batch,
    glint: Batch,
    charge: Batch,
    hand_glint: Batch,
    hand: BoxedBatch,
    gui: BoxedBatch,
    gui_charge: Batch,
    glowing: Batch,
    maps: Batch,
    hd_sheet: Option<wgpu::TextureView>,
    hd_bind_groups: OnceLock<BindGroups>,
    hd: Batch,
    gui_hd: Batch,
}

impl EntitiesV774 {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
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
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let gui_fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("v774 gui"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("v774 entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("v774 entities"),
                    source: wgpu::ShaderSource::Wgsl(shader_source().into()),
                });
                let quads = ("vs_quad", &QUAD_LAYOUT);
                let boxes = ("vs_box", &BOX_LAYOUT);
                let pipeline = |(vertex, buffer): (&str, &wgpu::VertexBufferLayout<'_>),
                                cull_mode: Option<wgpu::Face>,
                                depth_write: bool,
                                fragment: &'static str,
                                blend: wgpu::BlendState,
                                write_mask: wgpu::ColorWrites| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("v774 entities"),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(buffer.clone())],
                        },
                        primitive: wgpu::PrimitiveState {
                            cull_mode,
                            ..Default::default()
                        },
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: depth_format,
                            depth_write_enabled: Some(depth_write),
                            // The glint lies only where its model left depth, not on clear texels.
                            depth_compare: Some(if fragment == "fs_glint" {
                                wgpu::CompareFunction::Equal
                            } else {
                                wgpu::CompareFunction::LessEqual
                            }),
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
                                blend: Some(blend),
                                write_mask,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let back = Some(wgpu::Face::Back);
                let alpha = wgpu::BlendState::ALPHA_BLENDING;
                let all = wgpu::ColorWrites::ALL;
                let add = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                let adding = wgpu::BlendState {
                    color: add,
                    alpha: add,
                };
                Pipelines {
                    opaque: pipeline(quads, None, true, "fs_main", alpha, all),
                    boxes: pipeline(boxes, None, true, "fs_main", alpha, all),
                    see_through: pipeline(quads, back, true, "fs_main", alpha, all),
                    translucent: pipeline(quads, back, false, "fs_main", alpha, all),
                    glint: pipeline(quads, None, false, "fs_glint", adding, all),
                    charge: pipeline(quads, None, false, "fs_charge", adding, all),
                    mask: pipeline(
                        quads,
                        None,
                        true,
                        "fs_mask",
                        alpha,
                        wgpu::ColorWrites::empty(),
                    ),
                }
            })
        };
        let quad_indices = QuadIndices::new(
            device,
            "v774 entity quad indices",
            INITIAL_QUADS,
            ENTITY_QUAD_WINDING,
        );
        Self {
            device: device.clone(),
            pipelines,
            quad_indices,
            mask: Batch::EMPTY,
            glint: Batch::EMPTY,
            charge: Batch::EMPTY,
            hand_glint: Batch::EMPTY,
            sheet: OnceLock::new(),
            sampler,
            layout,
            bind_groups: OnceLock::new(),
            map_sheet: OnceLock::new(),
            hd_sheet: None,
            hd_bind_groups: OnceLock::new(),
            hd: Batch::EMPTY,
            gui_hd: Batch::EMPTY,
            uniforms: uniforms.buffer().clone(),
            fog,
            hand_fog,
            gui_fog,
            world: BoxedBatch::default(),
            still: StillBatch::default(),
            see_through: Batch::EMPTY,
            worn: BoxedBatch::default(),
            translucent: Batch::EMPTY,
            layers: Batch::EMPTY,
            hand: BoxedBatch::default(),
            gui: BoxedBatch::default(),
            gui_charge: Batch::EMPTY,
            glowing: Batch::EMPTY,
            maps: Batch::EMPTY,
        }
    }

    /// Writes a picture anywhere on the sheet.
    pub fn write_region(
        &self,
        queue: &GatedQueue,
        at: [u32; 2],
        image: &mako_assets::Image,
    ) -> bool {
        self.write_rect(queue, at, [image.width, image.height], &image.rgba)
    }

    fn write_rect(&self, queue: &GatedQueue, at: [u32; 2], size: [u32; 2], rgba: &[u8]) -> bool {
        let fits = |axis: usize, side: u32| size[axis] > 0 && at[axis] + size[axis] <= side;
        if !fits(0, SHEET_SIZE)
            || !fits(1, SHEET_HEIGHT)
            || rgba.len() != size[0] as usize * size[1] as usize * 4
        {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.sheet(),
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: at[0],
                    y: at[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * 4),
                rows_per_image: Some(size[1]),
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub(crate) fn free_sheets(&mut self) {
        self.sheet = OnceLock::new();
        self.bind_groups = OnceLock::new();
        self.map_sheet = OnceLock::new();
    }

    #[cfg(test)]
    pub(crate) fn holds_sheets(&self) -> bool {
        self.sheet.get().is_some() || self.map_sheet.get().is_some()
    }

    pub(crate) fn sheet_view(&self) -> wgpu::TextureView {
        self.sheet().create_view(&Default::default())
    }

    fn sheet(&self) -> &wgpu::Texture {
        self.sheet
            .get_or_init(|| create_sheet(&self.device, "v774 entity sheet", SHEET_HEIGHT))
    }

    pub(crate) fn set_hd_sheet(&mut self, view: wgpu::TextureView) {
        self.hd_sheet = Some(view);
        self.hd_bind_groups = OnceLock::new();
    }

    fn hd_bind_groups(&self) -> Option<&BindGroups> {
        let view = self.hd_sheet.as_ref()?;
        Some(self.hd_bind_groups.get_or_init(|| self.groups_of(view)))
    }

    fn groups_of(&self, view: &wgpu::TextureView) -> BindGroups {
        let group = |slot: Slot, fog: &wgpu::Buffer| self.bind_group(view, slot, fog);
        BindGroups {
            world: group(Slot::EntitiesV774, &self.fog),
            hand: group(Slot::HandV774, &self.hand_fog),
            gui: group(Slot::GuiV774, &self.gui_fog),
        }
    }

    fn map_sheet(&self) -> &(wgpu::Texture, wgpu::BindGroup) {
        self.map_sheet.get_or_init(|| {
            let sheet = create_sheet(&self.device, "v774 maps", MAP_SHEET_HEIGHT);
            let view = sheet.create_view(&Default::default());
            let group = self.bind_group(&view, Slot::EntitiesV774, &self.fog);
            (sheet, group)
        })
    }

    /// Writes the picture of a map to a cell of the maps' own texture.
    pub fn write_map(&self, queue: &GatedQueue, cell: u16, rgba: &[u8]) -> bool {
        if cell >= MAP_CELLS || rgba.len() != (CELL_SIZE * CELL_SIZE * 4) as usize {
            return false;
        }
        let [x, y] = cell_origin(cell);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.map_sheet().0,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(CELL_SIZE * 4),
                rows_per_image: Some(CELL_SIZE),
            },
            wgpu::Extent3d {
                width: CELL_SIZE,
                height: CELL_SIZE,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    fn bind_group(
        &self,
        view: &wgpu::TextureView,
        slot: Slot,
        fog: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("v774 entities"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot_binding(&self.uniforms, slot, VIEW_UNIFORM_SIZE),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: fog.as_entire_binding(),
                },
            ],
        })
    }

    fn bind_groups(&self) -> &BindGroups {
        self.bind_groups
            .get_or_init(|| self.groups_of(&self.sheet_view()))
    }

    pub fn write_texture(
        &self,
        queue: &GatedQueue,
        slot: u16,
        tex_size: [u32; 2],
        rgba: &[u8],
    ) -> bool {
        // A texture of up to two cells a side takes the block of cells to the right and below.
        let columns = (SHEET_SIZE / CELL_SIZE) as u16;
        let rows = (SHEET_HEIGHT / CELL_SIZE) as u16;
        let wide = tex_size[0] > CELL_SIZE || tex_size[1] > CELL_SIZE;
        if slot >= SHEET_SLOTS
            || tex_size[0] > 2 * CELL_SIZE
            || tex_size[1] > 2 * CELL_SIZE
            || (wide && (slot % columns + 1 >= columns || slot / columns + 1 >= rows))
            || tex_size[0] == 0
            || tex_size[1] == 0
            || rgba.len() != tex_size[0] as usize * tex_size[1] as usize * 4
        {
            return false;
        }
        let [ox, oy] = cell_origin(slot);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.sheet(),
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
        // The hand stands in the fog of the eye too: powder snow, lava and water veil it.
        let hand = fog.in_view_space();
        queue.write_buffer(&self.hand_fog, 0, bytemuck::bytes_of(&hand));
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        mesh: &EntityMeshV774,
    ) {
        self.world.runs.clear();
        self.still.hide();
        self.see_through = Batch::EMPTY;
        self.worn.runs.clear();
        self.translucent = Batch::EMPTY;
        self.layers = Batch::EMPTY;
        self.glint = Batch::EMPTY;
        self.charge = Batch::EMPTY;
        self.mask = Batch::EMPTY;
        self.glowing = Batch::EMPTY;
        self.maps = Batch::EMPTY;
        self.hd = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(
            Slot::EntitiesV774,
            view_proj,
            uniforms.offset(mesh.origin()),
        );
        let quads = self
            .world
            .prepare(arena, &mesh.opaque)
            .max(self.see_through.prepare(arena, &mesh.see_through_vertices))
            .max(self.worn.prepare(arena, &mesh.worn))
            .max(self.translucent.prepare(arena, &mesh.translucent_vertices))
            .max(self.layers.prepare(arena, &mesh.layer_vertices))
            .max(self.glint.prepare(arena, &mesh.glint_vertices))
            .max(self.charge.prepare(arena, &mesh.charge_vertices))
            .max(self.mask.prepare(arena, &mesh.mask_vertices))
            .max(self.glowing.prepare(arena, &mesh.glow.vertices))
            .max(self.maps.prepare(arena, &mesh.map_vertices))
            .max(self.hd.prepare(arena, &mesh.hd_vertices))
            .max(self.still.prepare(&self.device, &mesh.still, mesh.origin()));
        self.quad_indices.ensure(&self.device, quads);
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
        self.hand.runs.clear();
        self.hand_glint = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(Slot::HandV774, projection, Vec3::ZERO);
        let quads = self
            .hand
            .prepare(arena, &mesh.opaque)
            .max(self.hand_glint.prepare(arena, &mesh.glint_vertices));
        self.quad_indices.ensure(&self.device, quads);
    }

    /// Prepares a model drawn in the GUI (the inventory's player). Its vertices are in GUI
    /// pixels around the origin; `view_proj` is the GUI projection moved to where the model
    /// stands. The mesh is uploaded as it is each frame, so it is only rebuilt when the model
    /// changes.
    pub fn prepare_gui(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        mesh: &EntityMeshV774,
    ) {
        self.gui.runs.clear();
        self.gui_charge = Batch::EMPTY;
        self.gui_hd = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(Slot::GuiV774, view_proj, Vec3::ZERO);
        let quads = self
            .gui
            .prepare(arena, &mesh.opaque)
            .max(self.gui_charge.prepare(arena, &mesh.charge_vertices))
            .max(self.gui_hd.prepare(arena, &mesh.hd_vertices));
        self.quad_indices.ensure(&self.device, quads);
    }

    /// Sets what every batch of a view needs.
    fn begin(&self, pass: &mut wgpu::RenderPass<'_>, view: &wgpu::BindGroup) {
        pass.set_bind_group(0, view, &[]);
        pass.set_index_buffer(
            self.quad_indices.buffer().slice(..),
            wgpu::IndexFormat::Uint32,
        );
    }

    pub fn has_gui(&self) -> bool {
        !self.gui.is_empty()
    }

    /// Draws the model of a screen, of which only the part in `window` is seen, if there is one.
    pub fn draw_gui(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        window: Option<[u32; 4]>,
        target: (u32, u32),
    ) {
        if self.gui.is_empty() {
            return;
        }
        if let Some(window) = window {
            let Some([x, y, width, height]) = crate::sky::clamp_rect(window, target) else {
                return;
            };
            pass.set_scissor_rect(x, y, width, height);
        }
        if self.gui_hd.quads > 0
            && let Some(groups) = self.hd_bind_groups()
        {
            self.begin(pass, &groups.gui);
            pass.set_pipeline(&self.pipelines.opaque);
            self.gui_hd.draw(pass);
        }
        self.begin(pass, &self.bind_groups().gui);
        self.gui.draw(pass, &self.pipelines);
        if self.gui_charge.quads > 0 {
            pass.set_pipeline(&self.pipelines.charge);
            self.gui_charge.draw(pass);
        }
        if window.is_some() {
            pass.set_scissor_rect(0, 0, target.0, target.1);
        }
    }

    pub fn has_hand(&self) -> bool {
        !self.hand.is_empty()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, timer: Option<&GpuTimer>) {
        let mark = |pass: &mut wgpu::RenderPass<'_>, section| {
            if let Some(timer) = timer {
                timer.mark(pass, section);
            }
        };
        if self.world.is_empty()
            && self.still.is_empty()
            && self.see_through.quads == 0
            && self.worn.is_empty()
            && self.translucent.quads == 0
            && self.layers.quads == 0
            && self.glint.quads == 0
            && self.charge.quads == 0
            && self.maps.quads == 0
            && self.hd.quads == 0
        {
            return;
        }
        // Before the rest: the markers on them are on the sheet.
        if self.maps.quads > 0 {
            self.begin(pass, &self.map_sheet().1);
            pass.set_pipeline(&self.pipelines.opaque);
            self.maps.draw(pass);
        }
        if self.hd.quads > 0
            && let Some(groups) = self.hd_bind_groups()
        {
            self.begin(pass, &groups.world);
            pass.set_pipeline(&self.pipelines.opaque);
            self.hd.draw(pass);
        }
        mark(pass, Section::EntityPictures);
        self.begin(pass, &self.bind_groups().world);
        self.world.draw(pass, &self.pipelines);
        if !self.still.is_empty() {
            pass.set_pipeline(&self.pipelines.opaque);
            self.still.draw(pass);
        }
        mark(pass, Section::Entities);
        if self.see_through.quads > 0 {
            pass.set_pipeline(&self.pipelines.see_through);
            self.see_through.draw(pass);
        }
        self.worn.draw(pass, &self.pipelines);
        mark(pass, Section::EntityWorn);
        if self.translucent.quads > 0 {
            pass.set_pipeline(&self.pipelines.translucent);
            self.translucent.draw(pass);
        }
        if self.glint.quads > 0 {
            pass.set_pipeline(&self.pipelines.glint);
            self.glint.draw(pass);
        }
        if self.charge.quads > 0 {
            pass.set_pipeline(&self.pipelines.charge);
            self.charge.draw(pass);
        }
        // After the glints: they lie on the depth of their models, which these would cover.
        if self.layers.quads > 0 {
            pass.set_pipeline(&self.pipelines.opaque);
            self.layers.draw(pass);
        }
        mark(pass, Section::EntityEffects);
    }

    /// Lays the hull masks into the depth buffer. After everything opaque and before the
    /// translucent world, so only that is held back.
    pub fn draw_water_masks(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.mask.quads == 0 {
            return;
        }
        self.begin(pass, &self.bind_groups().world);
        pass.set_pipeline(&self.pipelines.mask);
        self.mask.draw(pass);
    }

    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.hand.is_empty() {
            return;
        }
        self.begin(pass, &self.bind_groups().hand);
        self.hand.draw(pass, &self.pipelines);
        if self.hand_glint.quads > 0 {
            pass.set_pipeline(&self.pipelines.glint);
            self.hand_glint.draw(pass);
        }
    }
}

#[cfg(test)]
pub(super) fn noop_device() -> (wgpu::Device, wgpu::Queue) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mob_parts::c;
    use crate::v774::mob_models::push_cube;

    #[test]
    fn the_shader_knows_the_size_of_the_sheet() {
        let tile = format!("vec2<f32>(64.0 / {SHEET_SIZE}.0, 64.0 / {SHEET_HEIGHT}.0)");
        assert!(include_str!("entities.wgsl").contains(&tile), "{tile}");
        let parts = format!("vec2<f32>({SHEET_SIZE}.0 * 16.0, {SHEET_HEIGHT}.0 * 16.0)");
        assert!(
            include_str!("entity_boxes.wgsl").contains(&parts),
            "{parts}"
        );
    }

    #[test]
    fn a_map_of_the_maps_texture_is_lit_like_one_of_the_sheet() {
        let map = MobQuad {
            uvs: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            ..quad(2.0)
        };
        let mut mesh = EntityMeshV774::default();
        mesh.set_light_tint(Some([1.0, 0.9, 0.8]));
        mesh.push(&[map], false, 0, [CELL_SIZE; 2], 0.7, false);
        let on_sheet = mesh.vertices();
        mesh.clear();
        let last = MAP_CELLS - 1;
        mesh.push_map(&[map], last, 0.7);
        assert!(!mesh.is_empty());
        assert_eq!(mesh.quad_count(), 1);
        for (own, sheet) in mesh.map_vertices.iter().zip(&on_sheet) {
            assert_eq!((own.pos, own.color), (sheet.pos, sheet.color));
            assert_eq!(own.behind, sheet.behind);
        }
        // The last cell ends in the corner of the texture.
        assert!((mesh.map_vertices[2].uv[0] - 1.0).abs() < 1e-6);
        assert!((mesh.map_vertices[2].uv[1] - 1.0).abs() < 1e-6);
        let mut other = EntityMeshV774::default();
        other.append(&mesh);
        assert_eq!(other.map_vertices.len(), 4);
        mesh.clear();
        assert!(mesh.is_empty());
    }

    #[test]
    fn the_nether_lights_tops_and_undersides_alike() {
        for (normal, overworld, nether) in [
            (Vec3::Y, 1.0, 0.885),
            (Vec3::NEG_Y, 0.4, 0.885),
            (Vec3::NEG_Z, 0.74, 0.74),
            (Vec3::X, 0.497, 0.497),
        ] {
            assert!((lamps(normal, false) - overworld).abs() < 1e-3);
            assert!((lamps(normal, true) - nether).abs() < 1e-3);
        }
    }

    #[test]
    fn a_box_in_the_nether_is_shaded_like_its_quads() {
        let zombie = crate::v774::mob_models::mob_model("minecraft:zombie").unwrap();
        let pose = crate::v774::mob_models::MobPose {
            head_yaw: 30.0,
            head_pitch: -20.0,
            ..Default::default()
        };
        let mut quads = zombie.quads(&pose);
        quads.retain(|quad| !quad.overlay);
        let mut mesh = EntityMeshV774::default();
        mesh.set_nether(true);
        mesh.push(&quads, false, 1, zombie.tex_size, 0.7, false);
        assert!(!mesh.opaque.boxes().is_empty());
        for (vertices, quad) in mesh.vertices().as_chunks::<4>().0.iter().zip(&quads) {
            let shade = lamps(quad.normal, true) * 0.7;
            assert!((vertices[0].color[0] - shade).abs() < 1e-6);
        }
    }

    /// Few boxes are sent as vertices once something else follows them, such as the bow in the hand of a stray.
    /// Their two sides keep the light they have as records, also in a mesh that is added to another one,
    /// and a box that leaves out faces has it, too. A box that a server's display turns inside out
    /// (a scale below zero) is never a record and has one light on both sides.
    #[test]
    fn a_box_has_the_same_light_on_both_sides_however_it_is_sent() {
        let cubes = |count: usize, mirror: f32| {
            let mut quads = Vec::new();
            for i in 0..count {
                let m = Mat4::from_translation(Vec3::new(i as f32, 1.0, -2.0))
                    * Mat4::from_rotation_y(0.4)
                    * Mat4::from_rotation_x(1.2)
                    * Mat4::from_scale(Vec3::new(mirror, -1.0, 1.0) / 16.0);
                let cube = c([4.0, 8.0], [-1.0, 2.0, -3.0], [2.0, 5.0, 4.0]);
                let cube = if i % 2 == 0 { cube } else { cube.flip() };
                push_cube(&mut quads, m, &cube, [1.0 / 64.0; 2], "part", false, false);
            }
            quads
        };
        let light = |v: &EntityVertex| (v.color[0], v.color[0] * v.behind);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-5;
        for (nether, mirror) in [(false, -1.0), (true, -1.0), (false, 1.0), (true, 1.0)] {
            let mesh = |quads: &[MobQuad], other: bool| {
                let mut mesh = EntityMeshV774::default();
                mesh.set_nether(nether);
                mesh.push(quads, false, 0, [64, 64], 0.7, false);
                if other {
                    mesh.push(&[quad(5.0)], false, 0, [64, 64], 0.7, false);
                }
                mesh
            };
            let quads = cubes(3, mirror);
            let inside_out = mirror > 0.0;
            let records = mesh(&quads, false);
            let count = if inside_out { 0 } else { 3 };
            assert_eq!(records.opaque.boxes().len(), count);
            let sent = mesh(&quads, true);
            assert!(sent.opaque.boxes().is_empty());
            let mut added = EntityMeshV774::default();
            added.append(&records);
            added.push(&[quad(5.0)], false, 0, [64, 64], 0.7, false);
            assert!(added.opaque.boxes().is_empty());
            let expected: Vec<_> = quads
                .iter()
                .map(|quad| {
                    let back = if inside_out {
                        quad.normal
                    } else {
                        -quad.normal
                    };
                    [quad.normal, back].map(|n| lamps(n, nether) * 0.7)
                })
                .collect();
            for vertices in [
                records.opaque.flattened(),
                sent.vertices(),
                added.vertices(),
            ] {
                for (face, [front, back]) in vertices.as_chunks::<4>().0.iter().zip(&expected) {
                    assert!(face.iter().all(|v| near(light(v), (*front, *back))));
                }
            }
            let cut = mesh(&quads[1..6], false);
            assert_eq!(cut.vertices().len(), 5 * 4);
            for (face, [front, back]) in
                cut.vertices().as_chunks::<4>().0.iter().zip(&expected[1..])
            {
                assert!(face.iter().all(|v| near(light(v), (*front, *back))));
            }
        }
        // A quad that looks elsewhere than its normal says keeps its light from behind.
        let mut mesh = EntityMeshV774::default();
        let flame = MobQuad {
            normal: Vec3::Y,
            ..quad(0.0)
        };
        mesh.push(&[flame], false, 0, [64, 64], 0.7, false);
        assert!(mesh.vertices().iter().all(|v| v.behind == 1.0));
    }

    /// The clock, the speed option and the translation of the real client's glint matrix.
    #[test]
    fn the_glint_clock_matches_the_recorded_matrices() {
        let real: [(f64, f32, f32, f32); 6] = [
            (25410.0, 0.0, 0.0, 0.0),
            (27212.0, 0.0, 0.0, 0.0),
            (29504.0, 0.25, -0.536436, 0.966933),
            (31311.0, 0.25, -0.569291, 0.0874),
            (33502.0, 1.0, -0.436509, 0.933867),
            (35351.0, 1.0, -0.570982, 0.426933),
        ];
        for (millis, speed, u, v) in real {
            let [x, y] = GlintClock::new(millis / 1000.0, speed).uv([0.0, 0.0]);
            assert!((x - u).abs() < 1e-5, "u at {millis} and {speed}: {x} {u}");
            assert!((y - v).abs() < 1e-5, "v at {millis} and {speed}: {y} {v}");
        }
    }

    fn quad(z: f32) -> MobQuad {
        MobQuad {
            corners: [
                Vec3::new(0.0, 0.0, z),
                Vec3::new(1.0, 0.0, z),
                Vec3::new(1.0, 1.0, z),
                Vec3::new(0.0, 1.0, z),
            ],
            uvs: [[0.0; 2]; 4],
            normal: Vec3::Z,
            part: "test",
            overlay: false,
            translucent: false,
        }
    }

    #[test]
    fn the_glint_uses_the_real_clients_texture_matrices() {
        // Recorded at 20445 ms and speed 0.5: turned by 10 degrees, moved by (-0.743455,
        // 0.726), and scaled by 0.5 for an entity, 0.16 for armour and 8 for an item.
        let clock = GlintClock::new(20.445, 0.5);
        for (scale, column) in [
            (0.5, [0.492404, 0.086824]),
            (0.16, [0.157569, 0.027784]),
            (8.0, [7.878462, 1.389185]),
        ] {
            for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.25, 0.75]] {
                let [u, v] = clock.uv(uv.map(|c| c * scale));
                let real = [
                    column[0] * uv[0] - column[1] * uv[1] - 0.743455,
                    column[1] * uv[0] + column[0] * uv[1] + 0.726,
                ];
                assert!((u - real[0]).abs() < 2e-5, "{u} {real:?}");
                assert!((v - real[1]).abs() < 2e-5, "{v} {real:?}");
            }
        }
        assert_eq!(GlintClock::new(5.0, 0.0).uv([0.0; 2]), [0.0; 2]);
        assert_eq!(GlintClock::new(f64::NAN, 0.5).uv([0.0; 2]), [0.0; 2]);
    }

    #[test]
    fn a_glint_is_one_layer_and_none_at_strength_zero() {
        let mut mesh = EntityMeshV774::default();
        let mut bad = quad(0.0);
        bad.corners[0].x = f32::NAN;
        mesh.push_item_glint(&[quad(0.0), bad], &[], 7);
        assert_eq!(mesh.glint_vertices.len(), 4);
        mesh.clear();
        mesh.set_glint(GlintClock::new(1.0, 0.5), 0.0);
        mesh.push_item_glint(&[quad(0.0)], &[], 7);
        assert!(mesh.is_empty());
    }

    #[test]
    fn a_charge_repeats_its_texture_and_stays_out_of_the_other_batches() {
        let mut mesh = EntityMeshV774::default();
        assert!(mesh.is_empty());
        let mut bad = quad(0.0);
        bad.corners[0].x = f32::NAN;
        mesh.push_charge(&[quad(0.0), bad], 17, [64, 32], [0.9, 0.4]);
        assert_eq!(mesh.charge_vertices.len(), 4);
        assert!(!mesh.is_empty() && mesh.quad_count() == 0);
        let [x, y] = sheet_uv(17, [64, 32], [0.0, 0.0]);
        let vertex = mesh.charge_vertices[0];
        assert_eq!(vertex.color[..2], [x, y]);
        let [u, v] = quad(0.0).uvs[0];
        assert_eq!(vertex.uv, [u + 0.9, v + 0.4]);
        mesh.clear();
        assert!(mesh.is_empty());
    }

    /// Quad coordinates run 0 to 1 over their texture: a 16 texel item covers 16 atlas texels of
    /// glint, and an armour layer 0.16 of a tile.
    #[test]
    fn glint_coordinates_cover_the_recorded_part_of_the_texture() {
        let mut mesh = EntityMeshV774::default();
        mesh.set_glint(GlintClock::new(0.0, 0.5), 0.75);
        let span = |mesh: &EntityMeshV774| {
            let uv: Vec<[f32; 2]> = mesh.glint_vertices.iter().map(|v| v.uv).collect();
            uv.iter()
                .map(|a| (a[0] - uv[0][0]).hypot(a[1] - uv[0][1]))
                .fold(0.0, f32::max)
        };
        let mut whole = quad(0.0);
        let side = 16.0 / HELD_ATLAS as f32;
        whole.uvs = [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]];
        mesh.push_item_glint(std::slice::from_ref(&whole), &[], 7);
        assert!((span(&mesh) - 0.125f32.hypot(0.25)).abs() < 1e-6);
        whole.uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        mesh.clear();
        mesh.push_armour_glint(&[whole], 7);
        assert!((span(&mesh) - 0.16f32.hypot(0.16)).abs() < 1e-6);
    }

    /// Each layer of an item shows the part of the glint its own texture lies under.
    #[test]
    fn a_layers_glint_starts_at_its_texture_in_the_atlas() {
        let mut sprites = GlintSprites::default();
        let names = ["minecraft:item/a", "minecraft:item/b"];
        sprites.pack(names.map(|name| (name.to_string(), [16; 2])).to_vec(), 1);
        let textures = [(names[0], 1.0), (names[1], 19.0)].map(|(name, x)| HeldTexture {
            name: name.to_string(),
            at: [x, 1.0],
            span: 16.0,
        });
        let mut mesh = EntityMeshV774::default();
        mesh.set_glint(GlintClock::new(0.0, 0.5), 0.75);
        mesh.set_glint_sprites(&Arc::new(sprites.clone()));
        let layer = |x: f32| {
            let corner =
                |dx: f32, dy: f32| [(x + dx) / HELD_ATLAS as f32, (1.0 + dy) / HELD_ATLAS as f32];
            let mut layer = quad(0.0);
            layer.uvs = [
                corner(0.0, 0.0),
                corner(16.0, 0.0),
                corner(16.0, 16.0),
                corner(0.0, 16.0),
            ];
            layer
        };
        mesh.push_item_glint(&[layer(1.0), layer(19.0)], &textures, 7);
        for (vertices, name) in mesh.glint_vertices.chunks(4).zip(names) {
            let place = sprites.place(name).unwrap();
            for (vertex, point) in vertices.iter().zip([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]) {
                let expected = GlintClock::new(0.0, 0.5).item_uv(&place, point);
                assert!((0..2).all(|i| (vertex.uv[i] - expected[i]).abs() < 1e-5));
            }
        }
        assert_ne!(sprites.place(names[0]), sprites.place(names[1]));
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
        assert!(matches!(pass.world.runs[..], [Run::Boxes(_)]));
        // Builds the shader and all pipelines.
        let _ = &pass.pipelines.boxes;
    }

    #[test]
    fn still_blocks_stay_on_the_gpu_while_nothing_changes() {
        let (device, _) = noop_device();
        let mut uniforms = FrameUniforms::new(&device);
        let mut arena = FrameArena::new(&device);
        let mut pass = EntitiesV774::new(
            &device,
            &uniforms,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Depth32Float,
        );
        let mut mesh = EntityMeshV774::default();
        let mut made = 0;
        for x in [0, 0, 1] {
            mesh.clear();
            let block = StillBlock {
                at: IVec3::new(x, 64, 0),
                shape: 1,
                slot: 3,
                tex_size: [64, 64],
                brightness: 1.0,
            };
            mesh.push_still(block, |quads| {
                made += 1;
                quads.push(quad(0.0));
            });
            assert!(!mesh.is_empty());
            assert_eq!(mesh.quad_count(), 1);
            pass.prepare(&mut uniforms, &mut arena, &Mat4::IDENTITY, &mesh);
            assert!(!pass.still.is_empty());
        }
        assert_eq!(made, 2);
        mesh.clear();
        assert!(mesh.is_empty());
        pass.prepare(&mut uniforms, &mut arena, &Mat4::IDENTITY, &mesh);
        assert!(pass.still.is_empty());
    }

    #[test]
    fn the_sheet_is_made_with_its_first_texture() {
        let (device, queue) = noop_device();
        let gate = std::sync::Arc::new(crate::queue_gate::Gate::default());
        let queue = GatedQueue::new(queue, gate);
        let pass = EntitiesV774::new(
            &device,
            &FrameUniforms::new(&device),
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Depth32Float,
        );
        assert!(pass.sheet.get().is_none());
        assert!(!pass.write_texture(&queue, SHEET_SLOTS, [64, 64], &[255; 64 * 64 * 4]));
        assert!(pass.sheet.get().is_none());
        assert!(pass.write_texture(&queue, 0, [64, 64], &[255; 64 * 64 * 4]));
        assert!(pass.sheet.get().is_some());
        let _ = pass.bind_groups();
    }

    #[test]
    fn sheet_uv_maps_cells_and_texel_ranges() {
        assert_eq!(sheet_uv(0, [64, 64], [0.0, 0.0]), [0.0, 0.0]);
        let size = SHEET_SIZE as f32;
        let columns = (SHEET_SIZE / CELL_SIZE) as u16;
        assert_eq!(
            sheet_uv(0, [64, 64], [1.0, 1.0]),
            [64.0 / size, 64.0 / SHEET_HEIGHT as f32]
        );
        let top_right = sheet_uv(columns - 1, [128, 128], [1.0, 0.0]);
        assert_eq!(top_right, [1.0, 0.0]);
        let second_row = sheet_uv(columns, [64, 64], [0.0, 1.0]);
        assert_eq!(second_row, [0.0, (128.0 + 64.0) / SHEET_HEIGHT as f32]);
    }

    #[test]
    fn the_hit_colour_is_dimmed_by_the_light_but_not_by_the_face() {
        let model = &crate::v774::mob_models::MOB_MODELS[0];
        let quads = model.quads(&crate::v774::mob_models::MobPose::default());
        let mut mesh = EntityMeshV774::default();
        mesh.set_light_tint(Some([0.5, 0.75, 1.0]));
        mesh.push(&quads, false, 3, model.tex_size, 0.4, true);
        assert!(mesh.vertices().iter().all(|v| v.hurt == [51, 77, 102, 255]));
        let mut shades: Vec<_> = mesh.vertices().iter().map(|v| v.color[0]).collect();
        shades.dedup();
        assert!(shades.len() > 1);
        mesh.clear();
        mesh.push(&quads, false, 3, model.tex_size, 0.4, false);
        assert!(mesh.vertices().iter().all(|v| v.hurt == [0; 4]));
    }

    #[test]
    fn a_white_flash_is_marked_with_the_light() {
        let mut mesh = EntityMeshV774::default();
        let light = [1.0, 0.9, 0.8];
        mesh.push_primed(&[quad(0.0)], 0, [64, 64], light, true);
        mesh.push_primed(&[quad(0.0)], 0, [64, 64], light, false);
        let [flash, plain] = [mesh.vertices()[0], mesh.vertices()[4]];
        assert_eq!(flash.hurt, [255, 230, 204, WHITE_MARK]);
        assert_eq!(plain.hurt, [0; 4]);
        assert_eq!(flash.color, plain.color);
        // The shader mixes by the measured amount.
        let mix = format!("const FLASH_MIX: f32 = {};", crate::v774::primed::FLASH_MIX);
        assert!(include_str!("entities.wgsl").contains(&mix));
    }

    #[test]
    fn a_kept_mesh_is_added_where_it_belongs_from_any_origin() {
        let zombie = crate::v774::mob_models::mob_model("minecraft:zombie").unwrap();
        let slime = crate::v774::mob_models::mob_model("minecraft:slime").unwrap();
        let fill = |mesh: &mut EntityMeshV774| {
            let at = IVec3::new(1000, 64, -2000) - mesh.origin();
            let pose = crate::v774::mob_models::MobPose {
                position: at.as_vec3() + Vec3::splat(0.5),
                ..Default::default()
            };
            let quads = zombie.quads(&pose);
            mesh.push(&quads, false, 1, zombie.tex_size, 0.7, true);
            mesh.push_armour_glint(&quads, 2);
            mesh.push_flat(&[quad(0.0)], 3, [64, 64], [1.0; 4]);
            mesh.push(&slime.quads(&pose), false, 4, slime.tex_size, 0.7, false);
            mesh.push_see_through(&quads, 1, zombie.tex_size, 0.7);
            mesh.push_charge(&quads, 5, [64, 32], [0.1, 0.0]);
            mesh.toggle_worn();
            mesh.push_armour_glint(&quads, 2);
            mesh.push(&quads, false, 6, zombie.tex_size, 0.7, false);
            mesh.toggle_worn();
        };
        let mut kept = EntityMeshV774::default();
        kept.set_origin(IVec3::new(1000, 64, -2000));
        fill(&mut kept);
        for origin in [kept.origin(), IVec3::new(990, 70, -1996)] {
            let mut mesh = EntityMeshV774::default();
            mesh.set_origin(origin);
            mesh.push_flat(&[quad(1.0)], 3, [64, 64], [1.0; 4]);
            mesh.append(&kept);
            assert_eq!(mesh.quad_count(), kept.quad_count() + 1);
            let by = (kept.origin() - origin).as_vec3();
            let same = |added: &[EntityVertex], kept: &[EntityVertex]| {
                assert_eq!(added.len(), kept.len());
                for (added, kept) in added.iter().zip(kept) {
                    assert_eq!(Vec3::from(added.pos), Vec3::from(kept.pos) + by);
                    assert_eq!((added.uv, added.color), (kept.uv, kept.color));
                    assert_eq!(added.hurt, kept.hurt);
                }
            };
            same(&mesh.vertices()[4..], &kept.vertices());
            same(&mesh.translucent_vertices, &kept.translucent_vertices);
            same(&mesh.glint_vertices, &kept.glint_vertices);
            same(&mesh.see_through_vertices, &kept.see_through_vertices);
            same(&mesh.charge_vertices, &kept.charge_vertices);
            same(&mesh.worn.flattened(), &kept.worn.flattened());
            assert!(!kept.translucent_vertices.is_empty() && !kept.worn.is_empty());
        }
    }

    /// A window's y points down, so a mob is mirrored on its way there, and its light with it.
    #[test]
    fn a_mob_in_a_window_is_lit_from_above_with_what_it_wears_on_top() {
        let face = |normal: Vec3| MobQuad {
            normal,
            ..quad(0.0)
        };
        let mut mesh = EntityMeshV774::default();
        mesh.place_in_window(Mat4::from_scale(Vec3::new(17.0, -17.0, 17.0)));
        mesh.toggle_worn();
        mesh.push(&[face(Vec3::Y)], false, 2, [64, 64], 1.0, false);
        mesh.toggle_worn();
        mesh.push(&[face(Vec3::Y)], false, 1, [64, 64], 1.0, false);
        mesh.push(&[face(Vec3::NEG_Y)], false, 1, [64, 64], 1.0, false);
        mesh.leave_window();
        let drawn = mesh.vertices();
        assert_eq!(drawn.len(), 12, "the saddle too");
        let [back, belly, saddle] = [0, 4, 8].map(|first| drawn[first]);
        assert!(back.color[0] > belly.color[0]);
        assert_eq!(saddle.color, back.color);
        assert_ne!(saddle.uv, back.uv, "the saddle comes last");
        assert_eq!(mesh.worn.quad_count(), 0);
    }

    /// The shared indices draw the corners 0, 3, 2 and 0, 2, 1 of each quad.
    #[test]
    fn a_beam_triangle_is_the_first_half_of_a_quad() {
        let corner = |x: f32, y: f32| BeamVertex {
            pos: Vec3::new(x, y, 0.0),
            uv: [x, y],
            shade: 1.0,
        };
        let mut mesh = EntityMeshV774::default();
        mesh.push_beam(
            &[[corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0)]],
            0,
            [64, 64],
            1.0,
        );
        let vertices = mesh.vertices();
        let drawn = |corners: [usize; 3]| corners.map(|i| vertices[i].pos);
        let [first, second] = [drawn([0, 3, 2]), drawn([0, 2, 1])];
        assert_eq!(first, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]);
        assert_eq!(second[1], second[2]);
    }

    #[test]
    fn a_tint_multiplies_each_channel() {
        let plain = vertex_color(1.0, 1.0, [1.0; 3], 1.0);
        let dyed = vertex_color(1.0, 1.0, [0.5, 0.25, 1.0], 1.0);
        assert_eq!(dyed, [plain[0] * 0.5, plain[1] * 0.25, plain[2], 1.0]);
    }

    #[test]
    fn mesh_push_emits_four_vertices_per_quad() {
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
            let cell_y = v.uv[1] * SHEET_HEIGHT as f32 / CELL_SIZE as f32;
            assert!((3.0..4.0).contains(&cell_x), "{:?}", v.uv);
            assert!((0.0..1.0).contains(&cell_y), "{:?}", v.uv);
        }
        mesh.clear();
        assert!(mesh.is_empty());
        mesh.push(&quads, false, 3, model.tex_size, 1.0, false);
        assert_eq!(mesh.quad_count(), base_count);

        let slime = crate::v774::mob_models::mob_model("minecraft:slime").unwrap();
        let slime_quads = slime.quads(&pose);
        mesh.clear();
        mesh.push(&slime_quads, false, 0, slime.tex_size, 1.0, false);
        // 24 of the body, and the skin from both sides.
        assert_eq!(mesh.quad_count(), 24 + 12);
        assert_eq!(mesh.vertices().len(), 24 * 4);
    }
}
