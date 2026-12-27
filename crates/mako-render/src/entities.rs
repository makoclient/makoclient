use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat3, Mat4, Vec3};
use mako_assets::{
    ARMOUR_HEIGHT, ARMOUR_TEXTURES, ARMOUR_WIDTH, Builtin, GLINT_SIZE, GUI_ATLAS_HEIGHT,
    GUI_ATLAS_SIZE, GUI_FONT, GUI_GALACTIC, GUI_ICONS, GUI_ICONS_EXTRA_HEIGHT, GUI_ICONS_EXTRA_TOP,
    GUI_SKULL_TOP, GUI_WINDOWS_TOP, HeldModel, Image, MOB_AREA_HEIGHT, MOB_ORIGINS,
    MOB_TEXTURE_COUNT, MOB_TEXTURES, SKULL_TEXTURE_AT, TINT_NONE,
};
use mako_world::SkinModel;
use wgpu::util::DeviceExt;

use crate::badge::{BADGE_ADVANCE, BADGE_RUNS, Badge};
use crate::cosmetic_animation::Animation;
use crate::cosmetic_model::{Attach, CosmeticModel};
use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::entity_boxes::{BOX_LAYOUT, BOX_SIZE, BoxInstance, QUADS_PER_BOX};
use crate::first_person::MapArms;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, ViewUniform};
use crate::hearts::{self, HeartBar};
use crate::player_draw::PlayerExtras;
use crate::player_model::{
    ARMOUR_SLOTS, ArmPose, CAPE_BOX, CAPE_SEGMENTS, CapeShape, DRAW_ORDER, FACE_POINTS,
    INVENTORY_DEPTH, InventoryLook, MODEL_LIFT, MODEL_SCALE, PARTS, PIXEL, PartKind, PlayerPose,
    Skeleton, SkinBox, box_faces, box_points, box_uvs, corpse_root_matrix, display_matrix,
    entity_light, entity_lights, entity_shade, inventory_light, inventory_matrix, render_feet,
    root_matrix, skin_boxes, sleep_root_matrix,
};
use crate::quad_indices::{ENTITY_QUAD_WINDING, QuadIndices};
use crate::queue_gate::GatedQueue;
use crate::ui::Color;

pub const SHEET_WIDTH: u32 = 2048;
const SKIN_AREA_HEIGHT: u32 = 768;
const ARMOUR_TOP: u32 = SKIN_AREA_HEIGHT;
const ARMOUR_AREA_HEIGHT: u32 = 64;
pub(crate) const GUI_TOP: u32 = ARMOUR_TOP + ARMOUR_AREA_HEIGHT;
pub(crate) const MOB_TOP: u32 = GUI_TOP + GUI_ATLAS_SIZE;
const GLINT_TOP: u32 = MOB_TOP + MOB_AREA_HEIGHT;
const MAP_TOP: u32 = GLINT_TOP + GLINT_SIZE;
const MAP_COLUMNS: u32 = SHEET_WIDTH / MAP_PIXELS;
const MAP_SLOT_ROWS: u32 = (MAP_SLOTS as u32).div_ceil(MAP_COLUMNS);
const MAP_AREA_HEIGHT: u32 = MAP_SLOT_ROWS * MAP_PIXELS + BORDER_TEXTURE_SIZE;
const BANNER_BAND_TOP: u32 = GUI_GALACTIC.y;
const BANNER_BAND_HEIGHT: u32 = GUI_WINDOWS_TOP - GUI_GALACTIC.y;
const BANNER_TOP: u32 = MAP_TOP + MAP_AREA_HEIGHT;
pub(crate) const ENTITY_ICONS_TOP: u32 = BANNER_TOP + BANNER_BAND_HEIGHT;
pub const SHEET_HEIGHT: u32 = ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT;
const _: () = assert!(SHEET_HEIGHT <= 8192);
pub const HD_CAPES: u16 = 3;
const FLOATING_MODEL_TILT: f32 = 24.0;

pub const HD_CAPE_SCALE: u32 = 15;
pub const HD_CAPE_WIDTH: u32 = 22 * HD_CAPE_SCALE;
pub const HD_CAPE_HEIGHT: u32 = 17 * HD_CAPE_SCALE;
pub const HD_CAPE_FRONT: (u32, u32) = (10 * HD_CAPE_SCALE, 16 * HD_CAPE_SCALE);
const HD_CAPE_ROWS: u32 = HD_CAPE_HEIGHT.div_ceil(SKIN_SIZE);
const HD_CAPE_TOP: u32 = SKIN_AREA_HEIGHT - HD_CAPE_ROWS * SKIN_SIZE;
const _: () = assert!(HD_CAPES as u32 * HD_CAPE_WIDTH <= SHEET_WIDTH);
pub const COSMETIC_TEXTURE_SIZE: u32 = SKIN_SIZE;
const COSMETIC_ROWS: u32 = 2;
pub const COSMETIC_TEXTURES: u16 = (COLUMNS * COSMETIC_ROWS) as u16;
const COSMETIC_TOP: u32 = HD_CAPE_TOP - COSMETIC_ROWS * SKIN_SIZE;

fn cosmetic_origin(index: u16) -> (u32, u32) {
    let index = u32::from(index.min(COSMETIC_TEXTURES - 1));
    (
        index % COLUMNS * COSMETIC_TEXTURE_SIZE,
        COSMETIC_TOP + index / COLUMNS * COSMETIC_TEXTURE_SIZE,
    )
}

pub const fn hd_cape_slot(index: u16) -> u16 {
    u16::MAX - index
}

pub(crate) fn hd_cape_index(slot: u16) -> Option<u16> {
    (slot > u16::MAX - HD_CAPES).then_some(u16::MAX - slot)
}

pub(crate) fn hd_cape_origin(index: u16) -> (u32, u32) {
    (u32::from(index) * HD_CAPE_WIDTH, HD_CAPE_TOP)
}
pub const MAP_SLOTS: u16 = 216;
pub const MAP_PIXELS: u32 = 128;
pub(crate) const GHOST_ALPHA: f32 = 0.15;
pub(crate) const HEAD_ITEM_LIFT: f32 = 0.25;
const BLOCK_ON_HEAD: f32 = 0.625;
const SKULL_ON_HEAD: f32 = 0.593_75;
const SKULL_HAT_GROW: f32 = 0.25;
const MAP_ART_TOP: u32 = MAP_TOP + MAP_SLOT_ROWS * MAP_PIXELS;
const BORDER_ORIGIN: (u32, u32) = (0, MAP_ART_TOP);
pub const BORDER_TEXTURE_SIZE: u32 = 256;
const MAP_BACKGROUND_ORIGIN: (u32, u32) = (BORDER_TEXTURE_SIZE, MAP_ART_TOP);
const MAP_ICONS_ORIGIN: (u32, u32) = (BORDER_TEXTURE_SIZE + MAP_PIXELS, MAP_ART_TOP);
pub const SKIN_SIZE: u32 = 64;
pub(crate) const SKULL_SKIN_ROWS: u32 = 16;
pub(crate) const STEVE_ORIGIN: (u32, u32) = (0, 0);
pub(crate) const ALEX_ORIGIN: (u32, u32) = (64, 0);
const FONT_ORIGIN: (u32, u32) = (128, 0);
const TOP_SLOT_COLUMN: u32 = 4;
const TOP_SLOT_ROWS: u32 = 2;
const COLUMNS: u32 = SHEET_WIDTH / SKIN_SIZE;
const TOP_SLOTS: u32 = (COLUMNS - TOP_SLOT_COLUMN) * TOP_SLOT_ROWS;
pub const SKIN_SLOTS: u16 = (TOP_SLOTS
    + COLUMNS * (SKIN_AREA_HEIGHT / SKIN_SIZE - TOP_SLOT_ROWS - HD_CAPE_ROWS - COSMETIC_ROWS))
    as u16;

fn map_slot_origin(slot: u16) -> (u32, u32) {
    let slot = u32::from(slot);
    (
        slot % MAP_COLUMNS * MAP_PIXELS,
        MAP_TOP + slot / MAP_COLUMNS * MAP_PIXELS,
    )
}

pub fn slot_origin(slot: u16) -> (u32, u32) {
    let slot = u32::from(slot.min(SKIN_SLOTS - 1));
    if slot < TOP_SLOTS {
        let per_row = COLUMNS - TOP_SLOT_COLUMN;
        (
            (TOP_SLOT_COLUMN + slot % per_row) * SKIN_SIZE,
            slot / per_row * SKIN_SIZE,
        )
    } else {
        let slot = slot - TOP_SLOTS;
        (
            slot % COLUMNS * SKIN_SIZE,
            (TOP_SLOT_ROWS + slot / COLUMNS) * SKIN_SIZE,
        )
    }
}

pub(crate) fn skull_gui_origin(slot: u16) -> (u32, u32) {
    const COLUMNS: u32 = GUI_ATLAS_SIZE / SKIN_SIZE;
    const {
        assert!(
            (SKIN_SLOTS as u32).div_ceil(COLUMNS) * SKULL_SKIN_ROWS
                <= GUI_ATLAS_HEIGHT - GUI_SKULL_TOP
        )
    };
    (
        u32::from(slot) % COLUMNS * SKIN_SIZE,
        GUI_SKULL_TOP + u32::from(slot) / COLUMNS * SKULL_SKIN_ROWS,
    )
}

pub const LAYER_JACKET: u8 = 0x02;
pub fn skull_gui_uv_shift(slot: u16) -> [f32; 2] {
    let (x, y) = skull_gui_origin(slot);
    [
        x as f32 - SKULL_TEXTURE_AT.0 as f32,
        y as f32 - SKULL_TEXTURE_AT.1 as f32,
    ]
}

pub const LAYER_LEFT_SLEEVE: u8 = 0x04;
pub const LAYER_RIGHT_SLEEVE: u8 = 0x08;
pub const LAYER_LEFT_PANTS: u8 = 0x10;
pub const LAYER_RIGHT_PANTS: u8 = 0x20;
pub const LAYER_HAT: u8 = 0x40;

pub(crate) fn layer_bit(part: PartKind) -> u8 {
    match part {
        PartKind::Head => LAYER_HAT,
        PartKind::Body => LAYER_JACKET,
        PartKind::RightArm => LAYER_RIGHT_SLEEVE,
        PartKind::LeftArm => LAYER_LEFT_SLEEVE,
        PartKind::RightLeg => LAYER_RIGHT_PANTS,
        PartKind::LeftLeg => LAYER_LEFT_PANTS,
    }
}
const GLYPH_CELL: f32 = 8.0;
pub const NAME_TAG_SCALE: f32 = 1.6 / 60.0;
const SNEAK_LABEL_SHIFT: f32 = 9.375;
const LABEL_BACKGROUND: Color = [0.0, 0.0, 0.0, 0.25];
const LABEL_FAINT_ALPHA: f32 = 32.0 / 255.0;
const LABEL_SHADOW_FACTOR: f32 = 0.25;
const LABEL_BASELINE: f32 = 8.0;
const LABEL_SCALE_RANGE: (f32, f32) = (0.5, 2.0);
pub(crate) const HURT_TINT: f32 = 0.3;
pub(crate) const PLAIN_COLOR: Color = [0.03, 0.45, 1.0, 1.0];

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct EntityVertex {
    pub(crate) pos: [f32; 3],
    pub(crate) uv: [f32; 2],
    pub(crate) color: Color,
    pub(crate) extra: [f32; 2],
    /// Light of the place, which also dims the red of a hurt mob. In `Emissive` the last byte picks the texture size.
    pub(crate) lamp: [u8; 4],
}

const FULL_LAMP: [u8; 4] = [255; 4];

pub(crate) fn lamp_bytes(lamp: [f32; 3]) -> [u8; 4] {
    let [r, g, b] = lamp.map(|c| (c * 255.0).round() as u8);
    [r, g, b, 255]
}

/// Turns normals the way the client's `GL_RESCALE_NORMAL` does, which is not to their full length
/// in a box that is squashed. With `raw` they stay as long as the scale of the box makes them.
fn client_normals(m: Mat4, raw: bool) -> Mat3 {
    let normals = Mat3::from_mat4(m).inverse().transpose();
    if raw {
        normals
    } else {
        normals * normals.z_axis.length_recip()
    }
}

/// How the client draws a block that is not part of the terrain.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Turned {
    Block,
    /// Chests, whose normals keep their length.
    Chest,
    /// With the brightness of each side instead of the entity lamps, and not turned.
    Terrain(fn(Vec3) -> f32),
}

/// A tint in the light of the entity lamps, which the client cuts off at white.
fn lit(tint: Color, normal: Vec3) -> Color {
    tinted(tint, entity_light(normal))
}

fn tinted([r, g, b, a]: Color, light: f32) -> Color {
    let [r, g, b] = [r, g, b].map(|c| (c * light).min(1.0));
    [r, g, b, a]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Model = 0,
    /// Players, mobs and what they wear: the client shows the insides of their boxes as well.
    Living = 1,
    Translucent = 2,
    SeeThrough = 3,
    DepthOnly = 4,
    Label = 5,
    Glint = 6,
    Emissive = 7,
    /// Glows around cosmetics, which hide nothing and show their outsides only.
    Aura = 8,
    Border = 9,
    /// Bodies that only a friend or a spectator sees. Drawn between the quads of `Living`, see `GhostCut`.
    Ghost = 10,
    /// Light that hides nothing behind it.
    Flare = 11,
}

/// Size of the texture that an `Emissive` quad repeats, see `emissive_cell` in entities.wgsl.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlowSheet {
    Wide = 0,
    Square = 1,
    Large = 2,
}

/// The client looks up the light of eyes at the very edge of its light texture, where the card
/// blends in as much of the black border.
const EYE_LAMP: [u8; 4] = [126, 126, 126, 255];
/// In place of 1 as the first extra value: shows texels of any alpha.
const TEXTURED_FAINTLY: f32 = 0.75;
/// Added to the `GlowSheet` of a layer whose empty texels hide nothing behind them.
const SKIPS_HOLES: u8 = 4;

/// A layer that adds its light to what is behind it.
pub(crate) struct Glow {
    pub origin: (u32, u32),
    pub tint: f32,
    pub scroll: [f32; 2],
    pub size: GlowSheet,
    /// Eyes are as bright at night, but shaded by their direction.
    pub eyes: bool,
}

impl Glow {
    pub(crate) fn eyes(texture: mako_assets::MobTexture, size: GlowSheet) -> Self {
        Self {
            origin: crate::mob_model::texture_origin(texture),
            tint: 1.0,
            scroll: [0.0; 2],
            size,
            eyes: true,
        }
    }
}

/// An alpha that makes every pixel that is drawn at all solid, see entities.wgsl.
const SOLID: f32 = 2.0;
const LAYERS: usize = 12;

/// Where `Living` is interrupted for a ghost: a ghost hides nothing, so what it wears has to come after it.
/// Both count quads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GhostCut {
    living: u32,
    ghost_end: u32,
}
const INITIAL_ENTITY_QUADS: u32 = 16_384;
/// Glint tiles per block of model space: an item model is one block wide, so
/// it shows one tile like its 16 pixel inventory icon (`ui.wgsl` `GLINT_TILE`).
const GLINT_SCALE: f32 = 1.0;
/// Marks the shine of 1.8.9 items for `fs_glint`.
pub(crate) const ITEM_GLINT: f32 = 0.0;
pub(crate) const WORN_GLINT: f32 = 0.5;
const GLINT_VANILLA_TINT: [f32; 3] = [0.5, 0.25, 0.8];
/// Seconds per tile of the two glint layers, the same as `ui.wgsl`
/// `glint_color`; the second layer runs the other way.
const GLINT_LAYER_PERIODS: [f32; 2] = [3.0, -4.873];

/// The scroll of the two glint layers in tiles at `seconds` on the glint clock:
/// first layer in `x, y`, second in `z, w`. Wrapped to one tile so the shader
/// keeps its precision however long the clock runs.
pub(crate) fn glint_offsets(seconds: f32) -> [f32; 4] {
    let t = if seconds.is_finite() { seconds } else { 0.0 };
    let [a, b] = GLINT_LAYER_PERIODS.map(|period| (t / period).rem_euclid(1.0));
    [a, 0.0, b, 0.0]
}

/// What the entity shader sees in its frame uniform: the shared view and the
/// glint scroll, which the shader adds to the static glint coordinates.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EntityFrame {
    view: ViewUniform,
    glint: [f32; 4],
}

const ENTITY_FRAME_SIZE: u64 = std::mem::size_of::<EntityFrame>() as u64;

/// Boxes drawn between the vertices of a batch.
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// The number of vertices drawn before them.
    at: usize,
    first: usize,
    len: usize,
}

/// A run of a layer, in drawing order.
#[derive(Debug, Clone, Copy)]
enum Piece<'a> {
    Quads(&'a [EntityVertex]),
    Boxes(&'a [BoxInstance]),
}

/// Fewer boxes than this between other quads are cheaper as vertices than as a draw of their own.
const SHORTEST_BOX_RUN: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub(crate) vertices: Vec<EntityVertex>,
    boxes: Vec<BoxInstance>,
    cuts: Vec<Cut>,
    /// Cuts before this one take no more boxes: meshes inserted here are drawn after them.
    sealed: usize,
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.boxes.is_empty()
    }

    fn quads(&self) -> usize {
        self.vertices.len() / 4 + self.boxes.len() * QUADS_PER_BOX as usize
    }

    fn push_box(&mut self, instance: BoxInstance) {
        let at = self.vertices.len();
        match self.cuts[self.sealed..].last_mut() {
            Some(cut) if cut.at == at => cut.len += 1,
            _ => self.cuts.push(Cut {
                at,
                first: self.boxes.len(),
                len: 1,
            }),
        }
        self.boxes.push(instance);
    }

    fn clear(&mut self) {
        self.vertices.clear();
        self.boxes.clear();
        self.cuts.clear();
        self.sealed = 0;
    }

    /// Called before quads are added. A short run of boxes before them is written as vertices
    /// instead, as `vs_box` would make them, so a crowd that holds things does not cost a draw
    /// call or two for each of its mobs.
    #[inline]
    fn before_quads(&mut self) {
        if let Some(&cut) = self.cuts[self.sealed..].last()
            && cut.at == self.vertices.len()
            && cut.len < SHORTEST_BOX_RUN
        {
            for instance in &self.boxes[cut.first..] {
                self.vertices.extend(instance.vertices());
            }
            self.boxes.truncate(cut.first);
            self.cuts.pop();
        }
    }

    /// The number of quads before `end`.
    fn quads_before(&self, (vertices, cuts): (usize, usize)) -> usize {
        let boxes: usize = self.cuts[..cuts].iter().map(|cut| cut.len).sum();
        vertices / 4 + boxes * QUADS_PER_BOX as usize
    }

    /// Where the end of the batch is, as a number of vertices and of cuts.
    fn end(&self) -> (usize, usize) {
        (self.vertices.len(), self.cuts.len())
    }

    fn pieces<'a>(
        &'a self,
        (mut at, first_cut): (usize, usize),
        (end, last_cut): (usize, usize),
        each: &mut impl FnMut(Piece<'a>),
    ) {
        for cut in &self.cuts[first_cut..last_cut] {
            if cut.at > at {
                each(Piece::Quads(&self.vertices[at..cut.at]));
                at = cut.at;
            }
            each(Piece::Boxes(&self.boxes[cut.first..cut.first + cut.len]));
        }
        if end > at {
            each(Piece::Quads(&self.vertices[at..end]));
        }
    }

    #[cfg(test)]
    pub(crate) fn quad_count(&self) -> usize {
        self.quads()
    }

    #[cfg(test)]
    pub(crate) fn index_count(&self) -> usize {
        self.quad_count() * 6
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cape {
    pub slot: u16,
    pub shape: CapeShape,
}

/// A model cosmetic a player wears, with the slot of its texture in the cosmetic band of the entity sheet.
#[derive(Debug, Clone)]
pub struct WornModel {
    pub model: std::sync::Arc<CosmeticModel>,
    pub texture: u16,
    pub over_armour: bool,
    pub replaces_helmet: bool,
    /// How far through the loop of the model's animation this wearer is, from 0 to 1.
    pub phase: f32,
}

pub const LEATHER_DEFAULT: u32 = 0xa06540;
const LEATHER_MATERIAL: u8 = 0;
const GLOW_FLOOR: f32 = 0.82;
const AURA: [(f32, f32); 2] = [(0.3, 0.2), (0.75, 0.08)];
const TEXEL_MIDDLE: [f32; 2] = [0.5; 2];
const SPARKLE_EDGE: f32 = 0.75;
const SPARKLE_SHARPEN: f32 = 1.6;
const SPARKLE_FAINTEST: f32 = 0.08;
const CUBE_FACES: [[u8; 4]; 6] = [
    [0, 1, 3, 2],
    [4, 6, 7, 5],
    [0, 2, 6, 4],
    [1, 5, 7, 3],
    [0, 4, 5, 1],
    [2, 3, 7, 6],
];
const OVERLAY_LAYERS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Armour {
    pub material: u8,
    pub dye: Option<u32>,
    pub enchanted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandArm {
    pub model: SkinModel,
    pub skin: Option<u16>,
    pub textured: bool,
    pub sleeve: bool,
    pub light: Mat3,
}

#[derive(Debug, Clone, Copy)]
pub struct MapCard<'a> {
    pub slot: u16,
    pub icons: &'a [MapCardIcon],
}

#[derive(Clone, Copy)]
pub enum FrameContent<'a> {
    Empty,
    Item(&'a HeldItem<'a>),
    Map(Option<&'a MapCard<'a>>),
}

pub fn shown_in_frames(icon_kind: u8) -> bool {
    !matches!(icon_kind, 0 | 2 | 3 | 6 | 7)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapCardIcon {
    pub kind: u8,
    pub rotation: u8,
    pub x: i8,
    pub z: i8,
}

#[derive(Debug, Clone, Copy)]
pub struct HeldItem<'a> {
    pub model: &'a HeldModel,
    pub enchanted: bool,
    pub uv_shift: [f32; 2],
    pub skull_skin: Option<u16>,
    pub tints: [Color; 5],
}

#[derive(Debug, Clone, Copy)]
pub struct HeadItem<'a> {
    pub held: HeldItem<'a>,
    pub skull: bool,
}

/// How `crown` sits on a head, `lift` above its middle.
pub(crate) fn crown_matrix(crown: &HeadItem<'_>, lift: f32) -> Mat4 {
    let m = head_item_lifted(crown, lift);
    if crown.held.model.builtin == Builtin::Chest {
        let half = Vec3::new(0.5, 0.0, 0.5);
        m * Mat4::from_translation(half)
            * Mat4::from_rotation_y(std::f32::consts::PI)
            * Mat4::from_translation(-half)
    } else {
        m
    }
}

/// An item in the helmet slot, in the space of the head. A block follows the `head` display of its model, which
/// resource packs use for hats; skulls have their own place.
fn head_item_lifted(crown: &HeadItem<'_>, lift: f32) -> Mat4 {
    if crown.skull {
        return Mat4::from_scale(Vec3::new(SKULL_ON_HEAD, -SKULL_ON_HEAD, -SKULL_ON_HEAD))
            * Mat4::from_translation(Vec3::new(-0.5, 0.0, -0.5));
    }
    Mat4::from_translation(Vec3::new(0.0, -lift, 0.0))
        * Mat4::from_rotation_y(std::f32::consts::PI)
        * Mat4::from_scale(Vec3::new(BLOCK_ON_HEAD, -BLOCK_ON_HEAD, -BLOCK_ON_HEAD))
        * display_matrix(&crown.held.model.head)
}

fn hidden_by_gear(
    item: &WornModel,
    armour: &[Option<Armour>; ARMOUR_SLOTS],
    crowned: bool,
) -> bool {
    if item.over_armour {
        return false;
    }
    let attach = item.model.attach();
    if crowned && attach == Attach::Head {
        return true;
    }
    !replaces_helmet(item, crowned)
        && attach
            .armour_slot()
            .is_some_and(|slot| armour[slot].is_some())
}

fn replaces_helmet(item: &WornModel, crowned: bool) -> bool {
    item.replaces_helmet && !item.over_armour && !crowned && item.model.attach() == Attach::Head
}

fn texel_of(origin: (u32, u32), uv: [[f32; 2]; 4]) -> [f32; 2] {
    let middle = |axis: usize| (uv.iter().map(|at| at[axis]).sum::<f32>() / 4.0).floor();
    [origin.0 as f32 + middle(0), origin.1 as f32 + middle(1)]
}

fn fit_square(image: &Image, size: u32) -> Option<Vec<u8>> {
    let side = image.width;
    let valid = (1..=4096).contains(&side)
        && image.height >= side
        && image.rgba.len() >= (side * side * 4) as usize;
    if !valid {
        return None;
    }
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let from = ((y * side / size) * side + x * side / size) as usize * 4;
            let to = (y * size + x) as usize * 4;
            out[to..to + 4].copy_from_slice(&image.rgba[from..from + 4]);
        }
    }
    Some(out)
}

fn armour_origin(index: usize) -> (u32, u32) {
    (index as u32 * ARMOUR_WIDTH, ARMOUR_TOP)
}

/// Where the texture of an armour piece is, and that of the parts of leather that take no dye.
#[expect(clippy::type_complexity, reason = "two places in the sheet")]
pub(crate) fn armour_index(material: u8, layer: u8) -> Option<((u32, u32), Option<(u32, u32)>)> {
    let overlays = ARMOUR_TEXTURES - OVERLAY_LAYERS;
    let index = usize::from(material) * 2 + usize::from(layer);
    let overlay = (material == LEATHER_MATERIAL).then(|| overlays + usize::from(layer));
    (index < overlays).then(|| (armour_origin(index), overlay.map(armour_origin)))
}

pub(crate) fn unpack(color: u32) -> Color {
    let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0), 1.0]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerInstance {
    pub position: Vec3,
    pub body_yaw: f32,
    pub pose: PlayerPose,
    pub model: SkinModel,
    pub textured: bool,
    pub hurt: bool,
    pub death: f32,
    pub skin: Option<u16>,
    pub cape: Option<Cape>,
    pub layers: u8,
    pub local: bool,
    pub armour: [Option<Armour>; ARMOUR_SLOTS],
    pub extras: PlayerExtras,
}

/// Meshes built on other threads. In every layer they are drawn after what the mesh that holds
/// them had when they were added, up to `at`, and before the rest, so they are not copied into it.
#[derive(Debug, Default)]
struct Inserted {
    /// Shared with the queue while their vertices wait to be written.
    parts: Vec<Arc<EntityMesh>>,
    /// Parts of an earlier frame the queue still held when they were wanted again.
    held: Vec<Arc<EntityMesh>>,
    used: usize,
    /// Vertices and cuts, as `Batch::end` counts them.
    at: [(usize, usize); LAYERS],
    /// How many ghost cuts the mesh had before them.
    cuts: usize,
}

#[derive(Debug)]
pub struct EntityMesh {
    pub(crate) batches: [Batch; LAYERS],
    ghost_cuts: Vec<GhostCut>,
    ghosting: bool,
    /// Whether soft pixels show what is behind them. The client draws most entities without.
    pub(crate) blended: bool,
    /// Whether the viewer is a spectator, who sees everything invisible as a ghost.
    pub(crate) sees_invisible: bool,
    inserted: Inserted,
    pub(crate) lamp: [f32; 3],
    pub(crate) glint_speed: f32,
    pub(crate) glint_tint: [f32; 3],
    pub(crate) old_held: bool,
    pub(crate) armour_hurt: bool,
    pub(crate) ghost: bool,
    /// Whether a living entity is drawn now, see `Layer::Living`.
    pub(crate) living: bool,
    /// Set while a matrix mirrors, so that the outsides stay the outsides.
    pub(crate) mirrored: bool,
    /// See `client_normals`.
    pub(crate) raw_normals: bool,
    /// Normals of full length, which the client only asks for around a slime.
    pub(crate) full_normals: bool,
    pub(crate) hd_capes: u8,
    /// Whether whole boxes are sent as one record each instead of as vertices.
    box_instances: bool,
    still_capes: bool,
    worn: Vec<WornModel>,
    /// 3D skin layers per skin slot, classic and slim (`skin_mesh`).
    skin_meshes: std::collections::HashMap<u16, [Option<Arc<crate::skin_mesh::SkinMesh>>; 2]>,
    /// The camera, for the distance at which skin meshes give way to the flat layer; `None` draws them at any range.
    pub(crate) eye: Option<Vec3>,
    /// Whether the player drawn now is close enough for its skin mesh.
    pub(crate) mesh_here: bool,
    /// The integer block world positions in this mesh are relative to; zero
    /// means absolute positions.
    origin: IVec3,
    /// Builds boxes the slow, plain way that the fast one is compared with.
    #[cfg(test)]
    pub(crate) reference: bool,
}

impl Default for EntityMesh {
    fn default() -> Self {
        Self {
            batches: Default::default(),
            inserted: Inserted::default(),
            lamp: [1.0; 3],
            glint_speed: 1.0,
            ghost_cuts: Vec::new(),
            ghosting: false,
            blended: false,
            sees_invisible: false,
            glint_tint: GLINT_VANILLA_TINT,
            old_held: false,
            armour_hurt: false,
            ghost: false,
            living: false,
            mirrored: false,
            raw_normals: false,
            full_normals: false,
            box_instances: false,
            hd_capes: 0,
            still_capes: false,
            worn: Vec::new(),
            skin_meshes: std::collections::HashMap::new(),
            eye: None,
            mesh_here: true,
            origin: IVec3::ZERO,
            #[cfg(test)]
            reference: false,
        }
    }
}

pub(crate) fn held_uv(u: f32, v: f32) -> [f32; 2] {
    if v >= GUI_ICONS_EXTRA_TOP as f32 {
        sheet_uv((0, ENTITY_ICONS_TOP - GUI_ICONS_EXTRA_TOP), u, v)
    } else if v >= BANNER_BAND_TOP as f32 {
        sheet_uv((0, BANNER_TOP - BANNER_BAND_TOP), u, v)
    } else {
        sheet_uv((0, GUI_TOP), u, v)
    }
}

pub(crate) fn sheet_uv(origin: (u32, u32), u: f32, v: f32) -> [f32; 2] {
    [
        (origin.0 as f32 + u) / SHEET_WIDTH as f32,
        (origin.1 as f32 + v) / SHEET_HEIGHT as f32,
    ]
}

impl EntityMesh {
    /// A mesh that leaves the faces of whole boxes to the vertex shader.
    pub fn with_box_instances() -> Self {
        Self {
            box_instances: true,
            ..Self::default()
        }
    }

    /// Draws something that has quads between its boxes. Its boxes are written as vertices at
    /// once: its runs of records would be too short to be worth a draw call.
    pub(crate) fn between_quads(&mut self, holds: bool, draw: impl FnOnce(&mut Self)) {
        let records = self.box_instances;
        self.box_instances &= !holds;
        draw(self);
        self.box_instances = records;
    }

    pub fn lamp_rgb(&self) -> [f32; 3] {
        self.lamp
    }

    /// Sets the 3D skin layers of a skin slot (classic, slim); `None` for both clears them.
    pub fn set_skin_mesh(
        &mut self,
        slot: u16,
        meshes: [Option<Arc<crate::skin_mesh::SkinMesh>>; 2],
    ) {
        if meshes.iter().all(Option::is_none) {
            self.skin_meshes.remove(&slot);
        } else {
            self.skin_meshes.insert(slot, meshes);
        }
    }

    pub fn clear_skin_meshes(&mut self) {
        self.skin_meshes.clear();
    }

    /// Sets the integer block the positions pushed into this mesh are
    /// relative to. Callers far from 0,0 subtract it in f64 before handing
    /// positions over, so vertices keep their precision; zero (the default)
    /// means absolute world positions.
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    /// The camera position this frame, so far players show the flat outer layer.
    pub fn set_eye(&mut self, eye: Vec3) {
        self.eye = Some(eye);
    }

    pub fn set_sees_invisible(&mut self, sees: bool) {
        self.sees_invisible = sees;
    }

    /// Draws something that shimmers through everything behind it.
    pub(crate) fn as_ghost(&mut self, draw: impl FnOnce(&mut Self)) {
        self.ghosting = true;
        draw(self);
        self.ghosting = false;
        let quads = |layer: Layer| self.batches[layer as usize].quads() as u32;
        self.ghost_cuts.push(GhostCut {
            living: quads(Layer::Living),
            ghost_end: quads(Layer::Ghost),
        });
    }

    /// How fast the shine of armour moves, 1 as in the client.
    pub fn set_glint_speed(&mut self, speed: f32) {
        self.glint_speed = speed;
    }

    pub(crate) fn skin_mesh_of(
        &self,
        slot: u16,
        model: SkinModel,
    ) -> Option<std::sync::Arc<crate::skin_mesh::SkinMesh>> {
        self.skin_meshes.get(&slot)?[usize::from(model == SkinModel::Slim)].clone()
    }

    pub fn set_ghost(&mut self, ghost: bool) {
        self.ghost = ghost;
    }

    pub fn set_old_look(&mut self, old_held: bool, armour_hurt: bool) {
        self.old_held = old_held;
        self.armour_hurt = armour_hurt;
    }

    pub fn set_glint_tint(&mut self, tint: [f32; 3]) {
        self.glint_tint = if tint.iter().all(|c| c.is_finite()) {
            tint
        } else {
            GLINT_VANILLA_TINT
        };
    }

    pub(crate) fn glint_quad(&mut self, corners: [Vec3; 4], local: [Vec3; 4], base: [[f32; 2]; 4]) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        let [tr, tg, tb] = self.glint_tint;
        let batch = &mut self.batches[Layer::Glint as usize];
        for ((pos, l), base) in corners.iter().zip(local).zip(base) {
            // Static coordinates; `fs_glint` turns and scrolls them by the
            // frame's glint clock. A front face (x right, y up) maps like the
            // inventory icon (x right, y down); z shears in so side and top
            // faces of boxes never collapse to a line.
            let u = (l.x + l.z) * GLINT_SCALE;
            let v = (l.z * 0.5 - l.y) * GLINT_SCALE;
            batch.vertices.push(EntityVertex {
                pos: pos.to_array(),
                uv: [u, v],
                color: [tr, tg, tb, 1.0],
                extra: base,
                lamp: FULL_LAMP,
            });
        }
    }

    pub fn set_lamp(&mut self, lamp: [f32; 3]) {
        self.lamp = lamp;
    }

    pub fn clear(&mut self) {
        self.lamp = [1.0; 3];
        self.hd_capes = 0;
        self.still_capes = false;
        self.worn.clear();
        self.ghost_cuts.clear();
        self.inserted.used = 0;
        for batch in &mut self.batches {
            batch.clear();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.batches.iter().all(Batch::is_empty) && self.parts().iter().all(|part| part.is_empty())
    }

    fn parts(&self) -> &[Arc<Self>] {
        &self.inserted.parts[..self.inserted.used]
    }

    /// The runs of a layer in drawing order, each with the inserted mesh it lies in, if any.
    fn pieces<'a>(&'a self, layer: usize, mut each: impl FnMut(Option<&'a Arc<Self>>, Piece<'a>)) {
        let own = &self.batches[layer];
        let at = if self.inserted.used == 0 {
            own.end()
        } else {
            self.inserted.at[layer]
        };
        own.pieces((0, 0), at, &mut |piece| each(None, piece));
        for part in self.parts() {
            let batch = &part.batches[layer];
            batch.pieces((0, 0), batch.end(), &mut |piece| each(Some(part), piece));
        }
        own.pieces(at, own.end(), &mut |piece| each(None, piece));
    }

    /// The vertices of a layer in drawing order, boxes turned into vertices as `vs_box` does.
    #[cfg(test)]
    pub(crate) fn flattened(&self, layer: usize) -> Vec<EntityVertex> {
        let mut vertices = Vec::new();
        self.pieces(layer, |_, piece| match piece {
            Piece::Quads(run) => vertices.extend_from_slice(run),
            Piece::Boxes(run) => vertices.extend(run.iter().flat_map(BoxInstance::vertices)),
        });
        vertices
    }

    /// The ghost cuts of the mesh and its inserted meshes together, in drawing order.
    pub(crate) fn all_ghost_cuts(&self) -> Vec<GhostCut> {
        if self.inserted.used == 0 {
            return self.ghost_cuts.clone();
        }
        let layers = [Layer::Living as usize, Layer::Ghost as usize];
        let shifted = |cuts: &[GhostCut], [living, ghost]: [usize; 2]| {
            cuts.iter()
                .map(|cut| GhostCut {
                    living: cut.living + living as u32,
                    ghost_end: cut.ghost_end + ghost as u32,
                })
                .collect::<Vec<_>>()
        };
        let (before, after) = self.ghost_cuts.split_at(self.inserted.cuts);
        let mut all = before.to_vec();
        let mut start =
            layers.map(|layer| self.batches[layer].quads_before(self.inserted.at[layer]));
        for part in self.parts() {
            all.extend(shifted(&part.ghost_cuts, start));
            for (start, layer) in start.iter_mut().zip(layers) {
                *start += part.batches[layer].quads();
            }
        }
        all.extend(shifted(after, layers.map(|layer| self.crowd_quads(layer))));
        all
    }

    fn crowd_quads(&self, layer: usize) -> usize {
        self.parts()
            .iter()
            .map(|part| part.batches[layer].quads())
            .sum()
    }

    #[cfg(test)]
    pub(crate) fn holds_boxes(&self) -> bool {
        self.batches.iter().any(|batch| !batch.boxes.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn reference() -> Self {
        Self {
            reference: true,
            ..Self::default()
        }
    }

    /// Empties this mesh and gives it the settings of `of`, so what is drawn here can be appended there.
    pub(crate) fn start_part(&mut self, of: &Self) {
        self.clear();
        self.lamp = of.lamp;
        self.glint_tint = of.glint_tint;
        self.glint_speed = of.glint_speed;
        self.blended = of.blended;
        self.sees_invisible = of.sees_invisible;
        self.old_held = of.old_held;
        self.armour_hurt = of.armour_hurt;
        self.ghost = of.ghost;
        self.box_instances = of.box_instances;
        self.eye = of.eye;
        self.origin = of.origin;
        #[cfg(test)]
        {
            self.reference = of.reference;
        }
    }

    /// `count` empty meshes with this mesh's settings, drawn after what it holds now and before
    /// whatever it is given later. `None` if it already holds such meshes.
    pub(crate) fn insert_parts(&mut self, count: usize) -> Option<Vec<&mut Self>> {
        if self.inserted.used != 0 {
            return None;
        }
        let mut parts = std::mem::take(&mut self.inserted.parts);
        let mut held = std::mem::take(&mut self.inserted.held);
        if parts.len() < count {
            parts.resize_with(count, Arc::default);
        }
        for part in &mut parts[..count] {
            if Arc::get_mut(part).is_none() {
                let free = held.iter_mut().position(|h| Arc::get_mut(h).is_some());
                let next = free.map_or_else(Arc::default, |i| held.swap_remove(i));
                held.push(std::mem::replace(part, next));
            }
            if let Some(part) = Arc::get_mut(part) {
                part.start_part(self);
            }
        }
        for batch in &mut self.batches {
            batch.sealed = batch.cuts.len();
        }
        self.inserted = Inserted {
            parts,
            held,
            used: count,
            at: std::array::from_fn(|layer| self.batches[layer].end()),
            cuts: self.ghost_cuts.len(),
        };
        Some(
            self.inserted.parts[..count]
                .iter_mut()
                .filter_map(Arc::get_mut)
                .collect(),
        )
    }

    /// Adds a model cosmetic to the next player drawn; the player draw uses it once and forgets it.
    pub fn wear(&mut self, item: WornModel) {
        self.worn.push(item);
    }

    /// Draws a cosmetic model with `matrix` taking its body space (blocks, y down, origin at the neck) into the
    /// scene, for previews.
    pub fn cosmetic_model(&mut self, worn: &WornModel, matrix: Mat4, light: Mat3, hurt: f32) {
        self.cosmetic_quads(worn, &[matrix; 6], light, hurt);
    }

    fn cosmetic_quads(&mut self, worn: &WornModel, matrices: &[Mat4; 6], light: Mat3, hurt: f32) {
        let model = &worn.model;
        let origin = cosmetic_origin(worn.texture);
        let animation = model.animation();
        let motion = animation.map_or(Mat4::IDENTITY, |a| a.motion(worn.phase, model.pivot()));
        let glow = animation.and_then(|a| a.brightness(worn.phase));
        for quad in model.quads() {
            let m = &matrices[quad.part as usize];
            let normal = m
                .transform_vector3(motion.transform_vector3(quad.normal))
                .normalize_or_zero();
            let corners = quad
                .corners
                .map(|c| m.transform_point3(motion.transform_point3(c) * PIXEL));
            let uv = quad.uv.map(|[u, v]| sheet_uv(origin, u, v));
            if let Some(glow) = glow {
                let shade = entity_shade(light * normal);
                let level = glow * (GLOW_FLOOR + (1.0 - GLOW_FLOOR) * shade);
                let color = [level, level, level, 1.0];
                self.quad(Layer::Model, corners, uv, color, [1.0, hurt]);
            } else {
                let color = lit([1.0; 4], light * normal);
                self.lamp_quad(Layer::Model, corners, uv, color, [1.0, hurt]);
            }
        }
        if let Some(glow) = glow {
            self.cosmetic_aura(model, origin, matrices, motion, glow);
        }
        if let Some(animation) = animation {
            self.cosmetic_sparkles(model, matrices, animation, worn.phase, hurt);
        }
    }

    fn cosmetic_aura(
        &mut self,
        model: &CosmeticModel,
        origin: (u32, u32),
        matrices: &[Mat4; 6],
        motion: Mat4,
        glow: f32,
    ) {
        for (spread, strength) in AURA {
            let level = strength * glow * glow;
            for quad in model.quads() {
                let m = &matrices[quad.part as usize];
                let middle = quad.corners.iter().copied().sum::<Vec3>() / 4.0;
                let corners = quad.corners.map(|c| {
                    let out = c + ((c - middle).normalize_or_zero() + quad.normal) * spread;
                    m.transform_point3(motion.transform_point3(out) * PIXEL)
                });
                let color = [level, level, level, 1.0];
                self.push_quad(
                    Layer::Aura,
                    corners,
                    [TEXEL_MIDDLE; 4],
                    color,
                    texel_of(origin, quad.uv),
                    [255, 255, 255, GlowSheet::Wide as u8 | SKIPS_HOLES],
                );
            }
        }
    }

    fn cosmetic_sparkles(
        &mut self,
        model: &CosmeticModel,
        matrices: &[Mat4; 6],
        animation: &Animation,
        phase: f32,
        hurt: f32,
    ) {
        let Some(first) = model.quads().first() else {
            return;
        };
        let m = matrices[first.part as usize];
        let spark = model.spark();
        for index in 0..animation.sparkles {
            let (at, strength) = animation.sparkle(index, phase, model.bounds());
            if strength < SPARKLE_FAINTEST {
                continue;
            }
            let half = SPARKLE_EDGE * 0.5 * animation.sparkle_size(index) * (0.4 + 0.6 * strength);
            let color = [
                spark.x,
                spark.y,
                spark.z,
                (strength * SPARKLE_SHARPEN).min(1.0),
            ];
            for face in CUBE_FACES {
                let corners = face.map(|corner| {
                    let side = |bit: u8| if corner & bit == 0 { -half } else { half };
                    m.transform_point3((at + Vec3::new(side(1), side(2), side(4))) * PIXEL)
                });
                self.quad(
                    Layer::Translucent,
                    corners,
                    [TEXEL_MIDDLE; 4],
                    color,
                    [0.0, hurt],
                );
            }
        }
    }

    /// What shows of `armour` under the cosmetics that the next player wears.
    pub(crate) fn armour_beside_worn(
        &self,
        mut armour: [Option<Armour>; ARMOUR_SLOTS],
        crowned: bool,
    ) -> [Option<Armour>; ARMOUR_SLOTS] {
        if let Some(helmet) = Attach::Head.armour_slot()
            && !self.ghost
            && self.worn.iter().any(|item| replaces_helmet(item, crowned))
        {
            armour[helmet] = None;
        }
        armour
    }

    pub(crate) fn worn_models(
        &mut self,
        player: &PlayerInstance,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        crowned: bool,
        hurt: f32,
    ) {
        let worn = std::mem::take(&mut self.worn);
        if !self.ghost {
            let rest = PlayerPose::default().skeleton(player.model);
            for item in &worn {
                if hidden_by_gear(item, &player.armour, crowned) {
                    continue;
                }
                let mut matrices = [Mat4::IDENTITY; 6];
                for part in PARTS {
                    if item.model.follows(part) {
                        matrices[part as usize] = root
                            * skeleton.joint(part).matrix()
                            * Mat4::from_translation(-rest.joint(part).pivot * PIXEL);
                    }
                }
                self.cosmetic_quads(item, &matrices, light, hurt);
            }
        }
        self.worn = worn;
        self.worn.clear();
    }

    pub fn uses_hd_cape(&self, index: u16) -> bool {
        self.hd_capes & (1 << index) != 0
    }

    pub fn holds_capes(&self) -> bool {
        self.still_capes
    }

    #[cfg(test)]
    pub(crate) fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.batches
            .iter()
            .flat_map(|b| b.vertices.iter().map(|v| Vec3::from(v.pos)))
    }

    pub fn quad_count(&self) -> usize {
        std::iter::once(&self.batches)
            .chain(self.parts().iter().map(|part| &part.batches))
            .flatten()
            .map(Batch::quads)
            .sum()
    }

    pub(crate) fn quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
    ) {
        self.push_quad(layer, corners, uv, color, extra, FULL_LAMP);
    }

    /// A quad in the light of the place set with `set_lamp`.
    pub(crate) fn lamp_quad(
        &mut self,
        layer: Layer,
        mut corners: [Vec3; 4],
        mut uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
    ) {
        if self.mirrored {
            corners.reverse();
            uv.reverse();
        }
        self.push_quad(layer, corners, uv, color, extra, lamp_bytes(self.lamp));
    }

    pub(crate) fn push_quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
        lamp: [u8; 4],
    ) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        self.emit(layer, corners, uv, color, extra, lamp);
    }

    #[inline]
    fn emit(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
        lamp: [u8; 4],
    ) {
        let vertex = |i: usize| EntityVertex {
            pos: corners[i].to_array(),
            uv: uv[i],
            color,
            extra,
            lamp,
        };
        // A range knows its length, so the vertices are written in place after one capacity check.
        let batch = &mut self.batches[layer as usize];
        batch.before_quads();
        batch.vertices.extend((0..4).map(vertex));
    }

    pub fn border_wall(&mut self, corners: [Vec3; 4], tile: [[f32; 2]; 4], color: Color) {
        self.quad(Layer::Border, corners, tile, color, [0.0, 0.0]);
    }

    pub fn map_card(&mut self, m: Mat4, map: &MapCard<'_>, lamp: [f32; 3]) {
        self.map_card_on(m, map, lamp, true);
    }

    pub fn framed_map_card(&mut self, m: Mat4, map: &MapCard<'_>, lamp: [f32; 3]) {
        self.map_card_on(m, map, lamp, false);
    }

    fn map_card_on(&mut self, m: Mat4, map: &MapCard<'_>, lamp: [f32; 3], paper: bool) {
        let card = |origin: (u32, u32), uv: [f32; 4]| {
            let size = MAP_PIXELS as f32;
            let px = |u: f32, v: f32| sheet_uv(origin, u * size, v * size);
            [
                px(uv[0], uv[1]),
                px(uv[2], uv[1]),
                px(uv[2], uv[3]),
                px(uv[0], uv[3]),
            ]
        };
        let tint = [lamp[0], lamp[1], lamp[2], 1.0];
        let flat = |x0: f32, y0: f32, x1: f32, y1: f32, z: f32| {
            [
                m.transform_point3(Vec3::new(x0, y0, z)),
                m.transform_point3(Vec3::new(x1, y0, z)),
                m.transform_point3(Vec3::new(x1, y1, z)),
                m.transform_point3(Vec3::new(x0, y1, z)),
            ]
        };
        let full = [0.0, 0.0, 1.0, 1.0];
        if paper {
            self.quad(
                Layer::Model,
                flat(-7.0, 135.0, 135.0, -7.0, 0.0),
                card(MAP_BACKGROUND_ORIGIN, full),
                tint,
                [1.0, 0.0],
            );
        }
        let (map_z, icon_z, icon_step) = if paper {
            (0.02, 0.04, 0.01)
        } else {
            (0.01, 0.02, 0.003)
        };
        let slot_origin = map_slot_origin(map.slot);
        self.quad(
            Layer::Model,
            flat(0.0, 128.0, 128.0, 0.0, map_z),
            card(slot_origin, full),
            tint,
            [TEXTURED_FAINTLY, 0.0],
        );
        let shown = map
            .icons
            .iter()
            .filter(|icon| paper || shown_in_frames(icon.kind));
        for (index, icon) in shown.enumerate() {
            let z = icon_z + index as f32 * icon_step;
            let cell = |n: u8| f32::from(n) / 4.0;
            let uv = [
                cell(icon.kind % 4),
                cell(icon.kind / 4),
                cell(icon.kind % 4 + 1),
                cell(icon.kind / 4 + 1),
            ];
            let centre = m.transform_point3(Vec3::new(
                f32::from(icon.x) / 2.0 + 64.0,
                64.0 - f32::from(icon.z) / 2.0,
                z,
            ));
            let turn = Mat4::from_rotation_z(
                (180.0 - f32::from(icon.rotation) * 360.0 / 16.0).to_radians(),
            );
            let at = |x: f32, y: f32| {
                centre + m.transform_vector3(turn.transform_vector3(Vec3::new(x, y, 0.0)))
            };
            self.quad(
                Layer::Model,
                [at(-4.5, 4.5), at(3.5, 4.5), at(3.5, -3.5), at(-4.5, -3.5)],
                card(MAP_ICONS_ORIGIN, uv),
                tint,
                [1.0, 0.0],
            );
        }
    }

    pub fn player(&mut self, player: &PlayerInstance) {
        self.player_held(player, None);
    }

    pub fn player_held(&mut self, player: &PlayerInstance, held: Option<&HeldItem<'_>>) {
        self.player_dressed(player, held, None);
    }

    pub fn player_dressed(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        head: Option<&HeadItem<'_>>,
    ) {
        let sneaking = player.pose.sneaking;
        let feet = if player.local {
            player.position
        } else {
            render_feet(player.position, sneaking)
        };
        let root = corpse_root_matrix(feet, player.body_yaw, false, player.death);
        self.mesh_here = self.eye.is_none_or(|eye| {
            eye.distance_squared(feet) <= crate::skin_mesh::MESH_DISTANCE.powi(2)
        });
        self.between_quads(held.is_some() || head.is_some(), |mesh| {
            mesh.model(player, root, Mat3::IDENTITY, held, head);
        });
        self.mesh_here = true;
    }

    pub fn player_sleeping(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        bed_head: [f32; 2],
    ) {
        self.player_sleeping_dressed(player, held, None, bed_head);
    }

    pub fn player_sleeping_dressed(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
        head: [f32; 2],
    ) {
        let root = sleep_root_matrix(player.position, head);
        self.model(player, root, Mat3::IDENTITY, held, crown);
    }

    pub fn inventory_player(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        mouse: (f32, f32),
        scale: f32,
    ) {
        self.inventory_player_items(player, anchor, mouse, scale, None, None);
    }

    pub fn inventory_player_items(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        (mouse_dx, mouse_dy): (f32, f32),
        scale: f32,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        let look = InventoryLook::new(mouse_dx, mouse_dy);
        self.posed_player(player, anchor, look, scale, held, crown);
    }

    pub fn floating_model(&mut self, worn: &WornModel, anchor: (f32, f32), height: f32, yaw: f32) {
        let (low, high) = worn.model.bounds();
        let (low, high) = (low * PIXEL, high * PIXEL);
        let size = high - low;
        let span = size.x.max(size.y).max(size.z).max(0.05);
        let centre = (low + high) * 0.5;
        let look = InventoryLook {
            body_yaw: yaw,
            head_yaw: 0.0,
            head_pitch: 0.0,
            tilt: FLOATING_MODEL_TILT,
        };
        let gui = inventory_matrix(anchor.0, anchor.1, height / span / MODEL_SCALE, look);
        let shift = Mat4::from_translation(Vec3::new(-centre.x, MODEL_LIFT - centre.y, -centre.z));
        let matrix = gui * root_matrix(Vec3::ZERO, yaw, false) * shift;
        self.cosmetic_model(worn, matrix, inventory_light(), 0.0);
    }

    pub fn showcase_player(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        yaw: f32,
        scale: f32,
    ) {
        let look = InventoryLook {
            body_yaw: yaw,
            head_yaw: 0.0,
            head_pitch: 0.0,
            tilt: 0.0,
        };
        self.still_capes = true;
        self.posed_player(player, anchor, look, scale, None, None);
    }

    fn posed_player(
        &mut self,
        player: &PlayerInstance,
        (x, y): (f32, f32),
        look: InventoryLook,
        scale: f32,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        let gui = inventory_matrix(x, y, scale, look);
        let player = PlayerInstance {
            body_yaw: look.body_yaw,
            pose: PlayerPose {
                head_yaw: look.head_yaw,
                head_pitch: look.head_pitch,
                ..player.pose
            },
            ..*player
        };
        let root = gui * root_matrix(Vec3::ZERO, look.body_yaw, false);
        let lamp = std::mem::replace(&mut self.lamp, [1.0; 3]);
        self.model(&player, root, inventory_light(), held, crown);
        self.lamp = lamp;
    }

    pub fn hand_arm(&mut self, matrix: Mat4, arm: &HandArm) {
        self.arm_part(matrix, arm, PartKind::RightArm, ArmPose::Empty);
    }

    pub fn hand_map_arms(&mut self, arms: MapArms, arm: &HandArm) {
        self.arm_part(arms.right, arm, PartKind::RightArm, ArmPose::Holding);
        self.arm_part(arms.left, arm, PartKind::LeftArm, ArmPose::Holding);
    }

    fn arm_part(&mut self, matrix: Mat4, arm: &HandArm, part: PartKind, pose: ArmPose) {
        let origin = match (arm.skin, arm.model) {
            (Some(slot), _) => slot_origin(slot),
            (None, SkinModel::Classic) => STEVE_ORIGIN,
            (None, SkinModel::Slim) => ALEX_ORIGIN,
        };
        let textured = arm.textured || arm.skin.is_some();
        let extra = [if textured { 1.0 } else { 0.0 }, 0.0];
        let base = if textured { [1.0; 4] } else { PLAIN_COLOR };
        let skeleton = PlayerPose {
            arm: pose,
            ..PlayerPose::default()
        }
        .skeleton(arm.model);
        let m = matrix * skeleton.joint(part).matrix();
        for b in skin_boxes(arm.model) {
            if b.part != part || (b.outer && !(textured && arm.sleeve)) {
                continue;
            }
            self.skin_box(&b, m, arm.light, origin, base, extra);
        }
    }

    pub fn held_item(&mut self, m: Mat4, held: &HeldItem<'_>, light: Mat3, hurt: f32) {
        let normals = light * client_normals(m, false);
        self.held_quads(m, held, hurt, |tint, normal| lit(tint, normals * normal));
    }

    pub fn held_lit(&mut self, m: Mat4, held: &HeldItem<'_>, lamp: [f32; 3], hurt: f32) {
        let before = std::mem::replace(&mut self.lamp, lamp);
        let normals = client_normals(m, false);
        self.held_quads(m, held, hurt, |tint, normal| lit(tint, normals * normal));
        self.lamp = before;
    }

    pub fn hand_item(&mut self, m: Mat4, held: &HeldItem<'_>, light: Mat3) {
        let normals = light * client_normals(m, false);
        self.held_quads(m, held, 0.0, |tint, normal| lit(tint, normals * normal));
    }

    /// An item in the light of lamps that turn along with it.
    pub(crate) fn held_as_it_is(&mut self, m: Mat4, held: &HeldItem<'_>) {
        self.held_quads(m, held, 0.0, lit);
    }

    /// Draws a block the way the client does at an entity, with the lamp of the mesh.
    /// `flash`: how much white a lit fuse adds.
    pub(crate) fn turned_block(
        &mut self,
        m: Mat4,
        held: &HeldItem<'_>,
        how: Turned,
        brightness: f32,
        flash: f32,
    ) {
        if let Turned::Terrain(shade) = how {
            return self.held_quads(m, held, 0.0, |[r, g, b, a], normal| {
                let shade = shade(normal);
                [r * shade, g * shade, b * shade, a]
            });
        }
        let m = m * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let normals = client_normals(m, matches!(how, Turned::Block));
        let added = if flash > 0.0 { -1.0 - flash } else { 0.0 };
        self.held_quads(m, held, added, |[r, g, b, a], normal| {
            let tint = [r * brightness, g * brightness, b * brightness, a];
            lit(tint, normals * normal)
        });
    }

    /// A quad with its corners in the order in which the client lists them.
    pub(crate) fn gl_quad(
        &mut self,
        m: Mat4,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        normal: Vec3,
        tint: Color,
    ) {
        let color = lit(tint, client_normals(m, self.raw_normals) * normal);
        self.gl_card(m, corners, uv, color);
    }

    /// The same without light from the side.
    pub(crate) fn gl_card(
        &mut self,
        m: Mat4,
        corners: [[f32; 3]; 4],
        mut uv: [[f32; 2]; 4],
        color: Color,
    ) {
        let mut corners = corners.map(|c| m.transform_point3(Vec3::from(c)));
        corners.reverse();
        uv.reverse();
        self.lamp_quad(self.model_layer(), corners, uv, color, [1.0, 0.0]);
    }

    /// Draws in the light of a place.
    pub(crate) fn lit_by(&mut self, lamp: [f32; 3], draw: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.lamp, lamp);
        draw(self);
        self.lamp = before;
    }

    fn held_quads(
        &mut self,
        m: Mat4,
        held: &HeldItem<'_>,
        hurt: f32,
        shade: impl Fn(Color, Vec3) -> Color,
    ) {
        let skin = held.skull_skin.map(slot_origin);
        let [du, dv] = held.uv_shift;
        for q in &held.model.quads {
            let tint = if q.tint == TINT_NONE {
                [1.0; 4]
            } else {
                held.tints[usize::from(q.tint).min(held.tints.len() - 1)]
            };
            let color = shade(tint, Vec3::from(q.normal));
            let corners = q.corners.map(|c| m.transform_point3(Vec3::from(c)));
            let uv = q.uv.map(|[u, v]| match skin {
                Some(origin) => sheet_uv(
                    origin,
                    u - SKULL_TEXTURE_AT.0 as f32,
                    v - SKULL_TEXTURE_AT.1 as f32,
                ),
                None => held_uv(u + du, v + dv),
            });
            self.lamp_quad(self.model_layer(), corners, uv, color, [1.0, hurt]);
            match q.atlas {
                // Items that the client draws with code have no shine.
                _ if !held.enchanted || held.model.builtin != Builtin::None => {}
                Some(shift) => self.item_glint(corners, q, shift),
                None => self.glint_quad(corners, q.corners.map(Vec3::from), uv),
            }
        }
    }

    pub fn skull_head(&mut self, matrix: Mat4, skin: Option<u16>) {
        let origin = skin.map_or(STEVE_ORIGIN, slot_origin);
        let head = SkinBox {
            part: PartKind::Head,
            uv: [0.0, 0.0],
            origin: Vec3::new(-4.0, -8.0, -4.0),
            size: Vec3::splat(8.0),
            inflate: 0.0,
            outer: false,
            mirror: false,
        };
        let hat = SkinBox {
            uv: [32.0, 0.0],
            inflate: SKULL_HAT_GROW,
            outer: true,
            ..head
        };
        for b in [head, hat] {
            self.skin_box(&b, matrix, Mat3::IDENTITY, origin, [1.0; 4], [1.0, 0.0]);
        }
    }

    /// Draws the faces of a 3D skin layer mesh, each showing its one skin pixel.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn skin_mesh(
        &mut self,
        mesh: &crate::skin_mesh::SkinMesh,
        layers: u8,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        origin: (u32, u32),
        base: Color,
        extra: [f32; 2],
    ) {
        let mut part = None;
        let mut m = Mat4::IDENTITY;
        for face in mesh.faces() {
            if layers & layer_bit(face.part) == 0 {
                continue;
            }
            if part != Some(face.part) {
                part = Some(face.part);
                m = root * skeleton.joint(face.part).matrix();
            }
            let normal = m.transform_vector3(face.normal).normalize_or_zero();
            let color = lit(base, light * normal);
            let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
            // The middle of the pixel, so filtering never reaches a neighbour.
            let (u, v) = (f32::from(face.texel[0]), f32::from(face.texel[1]));
            let uv = [
                sheet_uv(origin, u + 0.25, v + 0.25),
                sheet_uv(origin, u + 0.75, v + 0.25),
                sheet_uv(origin, u + 0.75, v + 0.75),
                sheet_uv(origin, u + 0.25, v + 0.75),
            ];
            self.lamp_quad(Layer::Model, corners, uv, color, extra);
        }
    }

    pub(crate) fn skin_box(
        &mut self,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        origin: (u32, u32),
        base: Color,
        extra: [f32; 2],
    ) {
        self.scaled_box(b, m, light, (origin, 1.0), base, extra);
    }

    /// Draws a living entity in the light of its place.
    pub(crate) fn living_in(&mut self, lamp: [f32; 3], draw: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.lamp, lamp);
        self.living = true;
        draw(self);
        self.living = false;
        self.lamp = before;
    }

    fn model_layer(&self) -> Layer {
        if self.ghosting {
            Layer::Ghost
        } else if self.living {
            Layer::Living
        } else {
            Layer::Model
        }
    }

    pub(crate) fn scaled_box(
        &mut self,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
        base: Color,
        extra: [f32; 2],
    ) {
        let layer = self.model_layer();
        let mut base = base;
        if self.ghosting {
            base[3] *= GHOST_ALPHA;
        } else if !self.blended && base[3] >= 1.0 {
            base[3] = SOLID;
        }
        let normals = client_normals(m, self.raw_normals);
        #[cfg(test)]
        if self.reference {
            self.scaled_box_reference(layer, b, m, light, (origin, scale), base, extra);
            return;
        }
        let points = box_points(b).map(|c| m.transform_point3(c * PIXEL));
        // Opposite faces share their normal up to the sign, so each axis is worked out once.
        let [(x, neg_x), (y, neg_y), (z, neg_z)] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| {
            let mut normal = normals * axis;
            if self.full_normals {
                normal = normal.normalize_or_zero();
            }
            entity_lights(light * normal)
        });
        let lights = [neg_z, z, neg_x, x, neg_y, y];
        let uvs = box_uvs(b);
        // The box pipelines exist for the layers boxes are drawn in.
        if self.box_instances
            && !self.mirrored
            && matches!(layer, Layer::Model | Layer::Living | Layer::Translucent)
            && points.iter().all(|p| p.is_finite())
            && base.iter().all(|c| c.is_finite())
        {
            let instance = BoxInstance::new(
                points,
                b,
                (origin, scale),
                lights,
                base,
                lamp_bytes(self.lamp),
                extra,
            );
            self.batches[layer as usize].push_box(instance);
            return;
        }
        self.batches[layer as usize].vertices.reserve(24);
        for side in DRAW_ORDER {
            let [u0, v0, u1, v1] = uvs[side].map(|c| c * scale);
            let [left, top] = sheet_uv(origin, u0, v0);
            let [right, bottom] = sheet_uv(origin, u1, v1);
            self.lamp_quad(
                layer,
                FACE_POINTS[side].map(|i| points[i]),
                [[left, top], [right, top], [right, bottom], [left, bottom]],
                tinted(base, lights[side]),
                extra,
            );
        }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn scaled_box_reference(
        &mut self,
        layer: Layer,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
        base: Color,
        extra: [f32; 2],
    ) {
        let normals = client_normals(m, self.raw_normals);
        for face in box_faces(b) {
            let mut normal = normals * face.normal;
            if self.full_normals {
                normal = normal.normalize_or_zero();
            }
            let color = lit(base, light * normal);
            let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
            let [u0, v0, u1, v1] = face.uv.map(|c| c * scale);
            let uv = [
                sheet_uv(origin, u0, v0),
                sheet_uv(origin, u1, v0),
                sheet_uv(origin, u1, v1),
                sheet_uv(origin, u0, v1),
            ];
            self.lamp_quad(layer, corners, uv, color, extra);
        }
    }

    pub(crate) fn cape_cloth(
        &mut self,
        rows: &[Mat4; CAPE_SEGMENTS + 1],
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
    ) {
        let segments = CAPE_SEGMENTS as f32;
        for face in box_faces(&CAPE_BOX) {
            let [u0, v0, u1, v1] = face.uv.map(|c| c * scale);
            let [c0, c1, c2, c3] = face.corners;
            let flat = face.normal.y != 0.0;
            let strips = if flat { 1 } else { CAPE_SEGMENTS };
            for strip in 0..strips {
                let (near, far) = match (flat, face.normal.y > 0.0) {
                    (true, false) => (0, 0),
                    (true, true) => (CAPE_SEGMENTS, CAPE_SEGMENTS),
                    (false, _) => (strip, strip + 1),
                };
                let normal = client_normals(rows[near], self.raw_normals) * face.normal;
                let color = lit([1.0, 1.0, 1.0, SOLID], light * normal);
                let corners = [(c0, near), (c1, near), (c2, far), (c3, far)]
                    .map(|(c, row)| rows[row].transform_point3(Vec3::new(c.x, 0.0, c.z) * PIXEL));
                let (va, vb) = if flat {
                    (v0, v1)
                } else {
                    (
                        v0 + (v1 - v0) * strip as f32 / segments,
                        v0 + (v1 - v0) * (strip + 1) as f32 / segments,
                    )
                };
                let uv = [
                    sheet_uv(origin, u0, va),
                    sheet_uv(origin, u1, va),
                    sheet_uv(origin, u1, vb),
                    sheet_uv(origin, u0, vb),
                ];
                self.lamp_quad(Layer::Model, corners, uv, color, [1.0, 0.0]);
            }
        }
    }

    pub(crate) fn glow_box(&mut self, cube: &SkinBox, m: Mat4, glow: &Glow) {
        let cell = [glow.origin.0 as f32, glow.origin.1 as f32];
        let [r, g, b, _] = if glow.eyes {
            EYE_LAMP
        } else {
            lamp_bytes(self.lamp)
        };
        let holes = if glow.eyes { 0 } else { SKIPS_HOLES };
        let lamp = [r, g, b, glow.size as u8 | holes];
        let tint = [glow.tint, glow.tint, glow.tint, 1.0];
        let [du, dv] = glow.scroll;
        let points = box_points(cube).map(|c| m.transform_point3(c * PIXEL));
        for (face, side) in box_faces(cube).iter().zip(DRAW_ORDER) {
            let corners = FACE_POINTS[side].map(|i| points[i]);
            let [u0, v0, u1, v1] = face.uv;
            let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|[u, v]| [u + du, v + dv]);
            let color = if glow.eyes {
                lit(tint, m.transform_vector3(face.normal).normalize_or_zero())
            } else {
                tint
            };
            self.push_quad(Layer::Emissive, corners, uv, color, cell, lamp);
        }
    }

    pub fn label(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        glyphs: impl Iterator<Item = (u8, f32)> + Clone,
        sneaking: bool,
    ) {
        self.label_colored(
            anchor,
            right,
            up,
            width,
            glyphs.map(|(code, x)| (code, x, [1.0; 4])),
            sneaking,
        );
    }

    pub fn label_colored(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        glyphs: impl Iterator<Item = (u8, f32, Color)> + Clone,
        sneaking: bool,
    ) {
        self.label_decorated(
            anchor,
            right,
            up,
            width,
            (
                glyphs.map(|(code, x, color)| (code, x, color, false)),
                std::iter::empty(),
            ),
            sneaking,
        );
    }

    pub fn label_decorated(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        sneaking: bool,
    ) {
        self.label_badged(anchor, (right, up), width, (glyphs, lines), sneaking, false);
    }

    pub fn label_badged(
        &mut self,
        anchor: Vec3,
        axes: (Vec3, Vec3),
        width: f32,
        content: (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        sneaking: bool,
        badge: bool,
    ) {
        self.label_styled(
            anchor,
            axes,
            width,
            content,
            (sneaking, badge),
            LabelStyle::default(),
        );
    }

    pub fn label_styled(
        &mut self,
        anchor: Vec3,
        (right, up): (Vec3, Vec3),
        width: f32,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        (sneaking, badge): (bool, impl Into<Badge>),
        style: LabelStyle,
    ) {
        let badge: Badge = badge.into();
        let scale = style.scale();
        let s = NAME_TAG_SCALE * scale;
        let anchor = if sneaking {
            anchor - up * (SNEAK_LABEL_SHIFT * NAME_TAG_SCALE)
        } else {
            anchor
        };
        let anchor = anchor + up * (LABEL_BASELINE * NAME_TAG_SCALE * (scale - 1.0));
        let at = |x: f32, y: f32| anchor + right * (x * s) - up * (y * s);
        let rect =
            |x0: f32, y0: f32, x1: f32, y1: f32| [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        let below = |x0: f32, y0: f32, x1: f32, y1: f32| rect(x0, y0 + 1.0, x1, y1 + 1.0);
        let badge_width = if badge.is_some() { BADGE_ADVANCE } else { 0.0 };
        let half = ((width + badge_width) / 2.0).trunc();
        let background = if sneaking {
            Layer::DepthOnly
        } else {
            Layer::SeeThrough
        };
        if style.background {
            let (x0, x1, y1) = if style.modern_box {
                (
                    -(width + badge_width) / 2.0 - 1.0,
                    (width + badge_width) / 2.0,
                    9.0,
                )
            } else {
                (-half - 1.0, half + 1.0, 8.0)
            };
            self.lamp_quad(
                background,
                rect(x0, -1.0, x1, y1),
                [[0.0; 2]; 4],
                LABEL_BACKGROUND,
                [0.0, 0.0],
            );
        }
        let faint = if sneaking {
            Layer::Label
        } else {
            Layer::SeeThrough
        };
        let left = -half + badge_width;
        let shadowed = glyphs.clone().map(|(code, x, [r, g, b, a], italic)| {
            (
                code,
                x,
                [
                    r * LABEL_SHADOW_FACTOR,
                    g * LABEL_SHADOW_FACTOR,
                    b * LABEL_SHADOW_FACTOR,
                    a,
                ],
                italic,
            )
        });
        if badge.is_some() {
            self.badge(faint, &rect, -half, LABEL_FAINT_ALPHA, badge);
        }
        if style.shadow {
            self.text(
                faint,
                &below,
                left + 1.0,
                shadowed.clone(),
                LABEL_FAINT_ALPHA,
            );
        }
        self.text(faint, &rect, left, glyphs.clone(), LABEL_FAINT_ALPHA);
        self.lines(faint, &rect, left, lines.clone(), LABEL_FAINT_ALPHA);
        if !sneaking {
            if badge.is_some() {
                self.badge(Layer::Label, &rect, -half, 1.0, badge);
            }
            if style.shadow {
                self.text(Layer::Label, &below, left + 1.0, shadowed, 1.0);
            }
            self.text(Layer::Label, &rect, left, glyphs, 1.0);
            self.lines(Layer::Label, &rect, left, lines, 1.0);
        }
    }

    /// A coloured rectangle of a display entity's text plane: `m` maps text units (x right, y
    /// down) to the render origin's space. Depth-tested unless `see_through`.
    pub fn display_rect(
        &mut self,
        m: &Mat4,
        see_through: bool,
        [x0, y0, x1, y1]: [f32; 4],
        color: Color,
    ) {
        let layer = if see_through {
            Layer::SeeThrough
        } else {
            Layer::DepthOnly
        };
        let at = |x: f32, y: f32| m.transform_point3(Vec3::new(x, -y, 0.0));
        self.quad(
            layer,
            [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)],
            [[0.0; 2]; 4],
            color,
            [0.0, 0.0],
        );
    }

    /// One line of a display entity's text with its top at `y` text units and its left edge at
    /// `left`. `shadow` draws a copy a unit down and right in a quarter of the colour.
    pub fn display_line(
        &mut self,
        m: &Mat4,
        see_through: bool,
        (left, y): (f32, f32),
        shadow: bool,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
    ) {
        let layer = if see_through {
            Layer::SeeThrough
        } else {
            Layer::Label
        };
        let at = |x: f32, y: f32| m.transform_point3(Vec3::new(x, -y, 0.0));
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                at(x0, y + y0),
                at(x1, y + y0),
                at(x1, y + y1),
                at(x0, y + y1),
            ]
        };
        if shadow {
            let below = |x0: f32, y0: f32, x1: f32, y1: f32| rect(x0, y0 + 1.0, x1, y1 + 1.0);
            let dark = glyphs.clone().map(|(code, x, [r, g, b, a], italic)| {
                (
                    code,
                    x,
                    [
                        r * LABEL_SHADOW_FACTOR,
                        g * LABEL_SHADOW_FACTOR,
                        b * LABEL_SHADOW_FACTOR,
                        a,
                    ],
                    italic,
                )
            });
            self.text(layer, &below, left + 1.0, dark, 1.0);
        }
        self.text(layer, &rect, left, glyphs, 1.0);
        self.lines(layer, &rect, left, lines, 1.0);
    }

    /// Text lying on a surface in the world (sign text): the glyph sheet
    /// drawn on the plane through `anchor` spanned by `right` and `up`, one
    /// font pixel being `px` blocks. `lift` moves it toward the viewer. The
    /// outline of glowing text is drawn first, one font pixel around every
    /// glyph and a little behind the text.
    pub fn world_text(
        &mut self,
        plane: WorldTextPlane,
        glyphs: impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
        lines: impl Iterator<Item = LabelLine> + Clone,
        outline: Option<Color>,
    ) {
        let WorldTextPlane {
            anchor,
            right,
            up,
            px,
            lift,
        } = plane;
        let at =
            |x: f32, y: f32, depth: f32| anchor + lift * depth + right * (x * px) - up * (y * px);
        if let Some(color) = outline {
            let shade = glyphs
                .clone()
                .map(move |(code, x, _, italic)| (code, x, color, italic));
            for (dx, dy) in WORLD_OUTLINE {
                let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
                    [
                        at(x0 + dx, y0 + dy, 0.5),
                        at(x1 + dx, y0 + dy, 0.5),
                        at(x1 + dx, y1 + dy, 0.5),
                        at(x0 + dx, y1 + dy, 0.5),
                    ]
                };
                self.text(Layer::Label, &rect, 0.0, shade.clone(), 1.0);
            }
        }
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                at(x0, y0, 1.0),
                at(x1, y0, 1.0),
                at(x1, y1, 1.0),
                at(x0, y1, 1.0),
            ]
        };
        self.text(Layer::Label, &rect, 0.0, glyphs, 1.0);
        self.lines(Layer::Label, &rect, 0.0, lines, 1.0);
    }

    fn badge(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        alpha: f32,
        kind: Badge,
    ) {
        for run in BADGE_RUNS {
            let [r, g, b, a] = kind.tint(run.color);
            self.lamp_quad(
                layer,
                rect(
                    left + run.x,
                    run.y,
                    left + run.x + run.width,
                    run.y + run.height,
                ),
                [[0.0; 2]; 4],
                [r, g, b, a * alpha],
                [0.0, 0.0],
            );
        }
    }

    pub fn health_label(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
        sneaking: bool,
    ) {
        let anchor = if sneaking {
            anchor - up * (SNEAK_LABEL_SHIFT * NAME_TAG_SCALE)
        } else {
            anchor
        };
        self.health_label_at(
            anchor,
            right * NAME_TAG_SCALE,
            up * NAME_TAG_SCALE,
            content,
            color,
        );
    }

    pub fn gui_health_label(
        &mut self,
        (x, y): (f32, f32),
        scale: f32,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
    ) {
        self.health_label_at(
            Vec3::new(x, y, INVENTORY_DEPTH),
            Vec3::X * scale,
            Vec3::NEG_Y * scale,
            content,
            color,
        );
    }

    fn health_label_at(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
    ) {
        let at = |x: f32, y: f32| anchor + right * x - up * y;
        let rect =
            |x0: f32, y0: f32, x1: f32, y1: f32| [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        match content {
            HealthLabel::Hearts(bar) => {
                for row in 0..bar.rows() {
                    let half = bar.row_width(row) / 2.0;
                    let y = -(row as f32 * hearts::ROW_HEIGHT);
                    self.lamp_quad(
                        Layer::DepthOnly,
                        rect(-half - 1.0, y, half + 1.0, y + hearts::ROW_HEIGHT),
                        [[0.0; 2]; 4],
                        LABEL_BACKGROUND,
                        [0.0, 0.0],
                    );
                }
                for slot in bar.icons().rev() {
                    let x = slot.column as f32 * hearts::ADVANCE - bar.row_width(slot.row) / 2.0;
                    let y = -(slot.row as f32 * hearts::ROW_HEIGHT);
                    let corners = rect(x, y, x + hearts::SIZE, y + hearts::SIZE);
                    self.heart_icon(corners, hearts::EMPTY_ICON, [1.0; 4]);
                    if let Some(fill) = slot.fill {
                        self.heart_icon(
                            corners,
                            fill,
                            if slot.tintable { color } else { [1.0; 4] },
                        );
                    }
                }
            }
            HealthLabel::Text { width, glyphs } => {
                let half = (width / 2.0).trunc();
                self.lamp_quad(
                    Layer::DepthOnly,
                    rect(-half - 1.0, -1.0, half + 1.0, 8.0),
                    [[0.0; 2]; 4],
                    LABEL_BACKGROUND,
                    [0.0, 0.0],
                );
                self.text(
                    Layer::Label,
                    &rect,
                    -half,
                    glyphs.map(|(code, x)| (code, x, color, false)),
                    1.0,
                );
            }
        }
    }

    fn heart_icon(&mut self, corners: [Vec3; 4], u: u8, color: Color) {
        let origin = (GUI_ICONS.x, GUI_TOP + GUI_ICONS.y);
        let u = f32::from(u);
        let end = u + hearts::SIZE;
        self.quad(
            Layer::Label,
            corners,
            [
                sheet_uv(origin, u, 0.0),
                sheet_uv(origin, end, 0.0),
                sheet_uv(origin, end, hearts::SIZE),
                sheet_uv(origin, u, hearts::SIZE),
            ],
            color,
            [if color == [1.0; 4] { 1.0 } else { 2.0 }, 0.0],
        );
    }

    fn lines(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        lines: impl Iterator<Item = LabelLine>,
        alpha: f32,
    ) {
        for line in lines {
            let [r, g, b, a] = line.color;
            self.lamp_quad(
                layer,
                rect(left + line.from, line.y, left + line.to, line.y + 1.0),
                [[0.0; 2]; 4],
                [r, g, b, a * alpha],
                [0.0, 0.0],
            );
        }
    }

    fn text(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        glyphs: impl Iterator<Item = (u8, f32, Color, bool)>,
        alpha: f32,
    ) {
        for (code, x, tint, italic) in glyphs {
            if code == b' ' || code >= 128 {
                continue;
            }
            let x = left + x;
            let u = f32::from(code % 16) * GLYPH_CELL;
            let v = f32::from(code / 16) * GLYPH_CELL;
            let uv = [
                sheet_uv(FONT_ORIGIN, u, v),
                sheet_uv(FONT_ORIGIN, u + GLYPH_CELL, v),
                sheet_uv(FONT_ORIGIN, u + GLYPH_CELL, v + GLYPH_CELL),
                sheet_uv(FONT_ORIGIN, u, v + GLYPH_CELL),
            ];
            let lean = if italic { 1.0 } else { 0.0 };
            let top = rect(x + lean, 0.0, x + GLYPH_CELL + lean, GLYPH_CELL);
            let bottom = rect(x - lean, 0.0, x + GLYPH_CELL - lean, GLYPH_CELL);
            self.lamp_quad(
                layer,
                [top[0], top[1], bottom[2], bottom[3]],
                uv,
                [tint[0], tint[1], tint[2], tint[3] * alpha],
                [1.0, 0.0],
            );
        }
    }
}

pub enum HealthLabel<G> {
    Hearts(HeartBar),
    Text { width: f32, glyphs: G },
}

/// Where `EntityMesh::world_text` puts text: the top-left corner of the
/// first line (`anchor`), the reading direction and downward direction
/// (`right` and `up`, unit vectors), the size of a font pixel and the unit
/// vector that points off the surface toward the reader scaled by the gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTextPlane {
    pub anchor: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub px: f32,
    pub lift: Vec3,
}

const WORLD_OUTLINE: [(f32, f32); 8] = [
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 1.0),
    (0.0, 1.0),
    (1.0, 1.0),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelStyle {
    pub background: bool,
    pub shadow: bool,
    pub scale: f32,
    /// The 1.21.11 box: one unit of padding either side of the exact text width and one unit
    /// more below (measured on the real client), where 1.8.9 pads the halved width.
    pub modern_box: bool,
}

impl Default for LabelStyle {
    fn default() -> Self {
        Self {
            background: true,
            shadow: false,
            scale: 1.0,
            modern_box: false,
        }
    }
}

/// How far `label_styled` moves a label along the camera's up axis from the
/// anchor it is given: down when sneaking, and with the scale so the text's
/// bottom stays put. Callers that place labels exactly subtract it.
pub fn label_lift(sneaking: bool, style: LabelStyle) -> f32 {
    let sneak = if sneaking { -SNEAK_LABEL_SHIFT } else { 0.0 };
    (sneak + LABEL_BASELINE * (style.scale() - 1.0)) * NAME_TAG_SCALE
}

impl LabelStyle {
    fn scale(&self) -> f32 {
        if self.scale.is_finite() {
            self.scale.clamp(LABEL_SCALE_RANGE.0, LABEL_SCALE_RANGE.1)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelLine {
    pub from: f32,
    pub to: f32,
    pub y: f32,
    pub color: Color,
}

/// The vertices or boxes of one layer of an inserted mesh, as the queue reads them.
struct PartVertices(Arc<EntityMesh>, usize);

impl AsRef<[u8]> for PartVertices {
    fn as_ref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0.batches[self.1].vertices)
    }
}

struct PartBoxes(Arc<EntityMesh>, usize);

impl AsRef<[u8]> for PartBoxes {
    fn as_ref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0.batches[self.1].boxes)
    }
}

/// One draw call: `count` vertices or boxes from `first` of the frame's own buffer or the crowd's.
#[derive(Debug, Clone, Copy)]
struct Draw {
    boxes: bool,
    crowd: bool,
    first: u32,
    count: u32,
}

impl Draw {
    fn quads(self) -> u32 {
        if self.boxes {
            self.count * QUADS_PER_BOX
        } else {
            self.count / 4
        }
    }
}

/// What a stream draws. Own vertices and boxes go through the frame arena; those of inserted
/// meshes are written from where they were built into buffers of their own.
#[derive(Clone, Default)]
struct Geometry {
    own: Option<ArenaSlice>,
    own_boxes: Option<ArenaSlice>,
    crowd: Option<wgpu::Buffer>,
    crowd_boxes: Option<wgpu::Buffer>,
    draws: Vec<Draw>,
    /// Where in `draws` each layer ends.
    ends: [usize; LAYERS],
    ghost_cuts: Vec<GhostCut>,
}

impl Geometry {
    fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }

    fn clear(&mut self) {
        self.own = None;
        self.own_boxes = None;
        self.draws.clear();
        self.ends = [0; LAYERS];
    }

    /// Returns the most quads any one draw takes from the index buffer.
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        arena: &mut FrameArena,
        mesh: &EntityMesh,
    ) -> u32 {
        self.clear();
        self.ghost_cuts = mesh.all_ghost_cuts();
        let bytes = |batches: &[Batch; LAYERS]| {
            batches.iter().fold((0, 0), |(vertices, boxes), batch| {
                (
                    vertices + (batch.vertices.len() * VERTEX_SIZE) as u64,
                    boxes + (batch.boxes.len() * BOX_SIZE) as u64,
                )
            })
        };
        let (crowd, crowd_boxes) = mesh.parts().iter().fold((0, 0), |sum, part| {
            let (vertices, boxes) = bytes(&part.batches);
            (sum.0 + vertices, sum.1 + boxes)
        });
        let (own, own_boxes) = bytes(&mesh.batches);
        // As when the arena cannot hold a frame, one too large for any buffer is not drawn.
        if crowd.max(crowd_boxes) > device.limits().max_buffer_size {
            return 0;
        }
        // Both are asked for even if the first does not fit, so the arena grows for the two at once.
        if own > 0 {
            self.own = arena.reserve(own);
        }
        if own_boxes > 0 {
            self.own_boxes = arena.reserve(own_boxes);
        }
        if (own > 0 && self.own.is_none()) || (own_boxes > 0 && self.own_boxes.is_none()) {
            return 0;
        }
        if crowd > 0 {
            reserve_crowd(&mut self.crowd, device, crowd);
        }
        if crowd_boxes > 0 {
            reserve_crowd(&mut self.crowd_boxes, device, crowd_boxes);
        }
        // Vertices and boxes written so far, to the own buffers and to the crowd's.
        let mut own_at = [0usize; 2];
        let mut crowd_at = [0usize; 2];
        let mut max_quads = 0u32;
        for layer in 0..LAYERS {
            let start = self.draws.len();
            mesh.pieces(layer, |part, piece| {
                let (boxes, data, count): (bool, &[u8], usize) = match piece {
                    Piece::Quads(run) => (false, bytemuck::cast_slice(run), run.len()),
                    Piece::Boxes(run) => (true, bytemuck::cast_slice(run), run.len()),
                };
                let size = if boxes { BOX_SIZE } else { VERTEX_SIZE };
                let crowd = part.is_some();
                let written = if crowd { &mut crowd_at } else { &mut own_at };
                let first = written[usize::from(boxes)];
                written[usize::from(boxes)] += count;
                if !crowd {
                    let slice = if boxes { &self.own_boxes } else { &self.own };
                    if let Some(slice) = slice {
                        arena.write(slice, (first * size) as u64, data);
                    }
                }
                let (first, count) = (first as u32, count as u32);
                match self.draws[start..].last_mut() {
                    Some(last)
                        if last.boxes == boxes
                            && last.crowd == crowd
                            && last.first + last.count == first =>
                    {
                        last.count += count;
                    }
                    _ => self.draws.push(Draw {
                        boxes,
                        crowd,
                        first,
                        count,
                    }),
                }
            });
            self.ends[layer] = self.draws.len();
            for draw in &self.draws[start..] {
                max_quads = max_quads.max(if draw.boxes {
                    QUADS_PER_BOX
                } else {
                    draw.count / 4
                });
            }
        }
        // An inserted mesh's vertices and boxes are each drawn in the order it holds them, so
        // they are handed to the queue whole.
        let mut crowd_at = [0u64; 2];
        for layer in 0..LAYERS {
            for part in mesh.parts() {
                let batch = &part.batches[layer];
                if let Some(buffer) = &self.crowd
                    && !batch.vertices.is_empty()
                {
                    let data = Box::new(PartVertices(part.clone(), layer));
                    queue.write_buffer_shared(buffer, crowd_at[0], data);
                    crowd_at[0] += (batch.vertices.len() * VERTEX_SIZE) as u64;
                }
                if let Some(buffer) = &self.crowd_boxes
                    && !batch.boxes.is_empty()
                {
                    let data = Box::new(PartBoxes(part.clone(), layer));
                    queue.write_buffer_shared(buffer, crowd_at[1], data);
                    crowd_at[1] += (batch.boxes.len() * BOX_SIZE) as u64;
                }
            }
        }
        max_quads
    }
}

fn reserve_crowd(buffer: &mut Option<wgpu::Buffer>, device: &wgpu::Device, size: u64) {
    if buffer.as_ref().is_some_and(|b| b.size() >= size) {
        return;
    }
    let size = size
        .next_power_of_two()
        .min(device.limits().max_buffer_size);
    *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("entity crowd"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | read_back_in_tests(),
        mapped_at_creation: false,
    }));
}

pub(crate) fn read_back_in_tests() -> wgpu::BufferUsages {
    if cfg!(test) {
        wgpu::BufferUsages::COPY_SRC
    } else {
        wgpu::BufferUsages::empty()
    }
}

struct Stream {
    bind_group: wgpu::BindGroup,
    slot: Slot,
    fog: wgpu::Buffer,
    geometry: Geometry,
}

impl Stream {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        uniforms: &FrameUniforms,
        slot: Slot,
        layout: &wgpu::BindGroupLayout,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(slot, ENTITY_FRAME_SIZE),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: fog.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            bind_group,
            slot,
            fog,
            geometry: Geometry::default(),
        }
    }

    fn is_empty(&self) -> bool {
        self.geometry.is_empty()
    }

    fn prepare(
        &mut self,
        (device, queue): (&wgpu::Device, &GatedQueue),
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        (view_proj, origin): (&Mat4, Vec3),
        mesh: &EntityMesh,
        glint_time: f32,
    ) -> u32 {
        self.geometry.clear();
        if mesh.is_empty() {
            return 0;
        }
        let frame = EntityFrame {
            view: ViewUniform::new(view_proj, origin),
            glint: glint_offsets(glint_time),
        };
        uniforms.set(self.slot, bytemuck::bytes_of(&frame));
        self.geometry.upload(device, queue, arena, mesh)
    }

    fn draw(
        &self,
        pipelines: &Deferred<[wgpu::RenderPipeline; PIPELINES]>,
        indices: &wgpu::Buffer,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        if self.is_empty() {
            return;
        }
        let geometry = &self.geometry;
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        let part = |pass: &mut wgpu::RenderPass<'_>, layer: usize, quads: std::ops::Range<u32>| {
            let start = layer.checked_sub(1).map_or(0, |below| geometry.ends[below]);
            let mut first = 0;
            for draw in &geometry.draws[start..geometry.ends[layer]] {
                let end = first + draw.quads();
                let run = quads.start.max(first)..quads.end.min(end);
                let skipped = run.start - first;
                first = end;
                let vertices = match (draw.boxes, draw.crowd) {
                    (false, false) => geometry.own.as_ref().map(ArenaSlice::slice),
                    (true, false) => geometry.own_boxes.as_ref().map(ArenaSlice::slice),
                    (false, true) => geometry.crowd.as_ref().map(|b| b.slice(..)),
                    (true, true) => geometry.crowd_boxes.as_ref().map(|b| b.slice(..)),
                };
                let Some(vertices) = vertices else { continue };
                if run.is_empty() {
                    continue;
                }
                pass.set_vertex_buffer(0, vertices);
                if draw.boxes {
                    pass.set_pipeline(&pipelines[box_pipeline(layer)]);
                    // A run is cut between boxes only.
                    let from = draw.first + skipped / QUADS_PER_BOX;
                    let instances = from..from + (run.end - run.start) / QUADS_PER_BOX;
                    // The first six quads of the index buffer are the faces of one box.
                    pass.draw_indexed(0..QUADS_PER_BOX * 6, 0, instances);
                } else {
                    pass.set_pipeline(&pipelines[layer]);
                    let indices = skipped * 6..(skipped + run.end - run.start) * 6;
                    pass.draw_indexed(indices, draw.first as i32, 0..1);
                }
            }
        };
        let (living, ghost) = (Layer::Living as usize, Layer::Ghost as usize);
        let mut start = 0;
        for (layer, &end) in geometry.ends.iter().enumerate() {
            let count: u32 = geometry.draws[start..end].iter().map(|d| d.quads()).sum();
            let mut drawn = 0;
            if layer == living {
                let mut ghosts = 0;
                for cut in &geometry.ghost_cuts {
                    let [until, ghost_end] = [cut.living, cut.ghost_end];
                    if until > drawn {
                        part(pass, living, drawn..until);
                    }
                    if ghost_end > ghosts {
                        part(pass, ghost, ghosts..ghost_end);
                    }
                    (drawn, ghosts) = (until, ghost_end);
                }
            }
            if layer != ghost && count > drawn {
                part(pass, layer, drawn..count);
            }
            start = end;
        }
    }
}

/// The pipelines of the layers, then those that draw boxes in the model, living and translucent
/// layers.
const PIPELINES: usize = LAYERS + 3;

fn box_pipeline(layer: usize) -> usize {
    if layer == Layer::Model as usize {
        LAYERS
    } else if layer == Layer::Living as usize {
        LAYERS + 1
    } else {
        LAYERS + 2
    }
}

pub struct EntityRenderer {
    pipelines: Deferred<[wgpu::RenderPipeline; PIPELINES]>,
    depth_reset: Deferred<wgpu::RenderPipeline>,
    sheet: wgpu::Texture,
    quad_indices: QuadIndices,
    world: Stream,
    gui: Stream,
    hand: Stream,
    /// The glint clock in seconds, shared by the world, GUI and hand streams.
    glint_time: f32,
}

const VERTEX_SIZE: usize = std::mem::size_of::<EntityVertex>();

impl EntityRenderer {
    pub(crate) fn sheet_view(&self) -> wgpu::TextureView {
        self.sheet.create_view(&Default::default())
    }

    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("entity sheet"),
            size: wgpu::Extent3d {
                width: SHEET_WIDTH,
                height: SHEET_HEIGHT,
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
            label: Some("entity sheet"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entities"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
        let world = Stream::new(
            device,
            "world entities",
            uniforms,
            Slot::Entities,
            &layout,
            &view,
            &sampler,
        );
        let gui = Stream::new(
            device,
            "gui entities",
            uniforms,
            Slot::Gui,
            &layout,
            &view,
            &sampler,
        );
        let hand = Stream::new(
            device,
            "hand entities",
            uniforms,
            Slot::Hand,
            &layout,
            &view,
            &sampler,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("entities"),
                    source: wgpu::ShaderSource::Wgsl(
                        concat!(
                            include_str!("entities.wgsl"),
                            include_str!("entity_boxes.wgsl")
                        )
                        .into(),
                    ),
                });
                let vertices = wgpu::VertexBufferLayout {
                    array_stride: VERTEX_SIZE as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2,
                        4 => Unorm8x4
                    ],
                };
                let make_full =
                    |label,
                     cull,
                     compare,
                     depth_write,
                     entry: &str,
                     blend: wgpu::BlendState,
                     (vertex_entry, buffer): (&str, &wgpu::VertexBufferLayout<'_>)| {
                        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vertex_entry),
                        compilation_options: Default::default(),
                        buffers: &[Some(buffer.clone())],
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: cull,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(depth_write),
                        depth_compare: Some(compare),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color_format,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
                };
                let make = |label, cull, compare, depth_write| {
                    make_full(
                        label,
                        cull,
                        compare,
                        depth_write,
                        "fs_main",
                        wgpu::BlendState::ALPHA_BLENDING,
                        ("vs_main", &vertices),
                    )
                };
                let make_box = |label, cull, depth_write| {
                    make_full(
                        label,
                        cull,
                        wgpu::CompareFunction::LessEqual,
                        depth_write,
                        "fs_main",
                        wgpu::BlendState::ALPHA_BLENDING,
                        ("vs_box", &BOX_LAYOUT),
                    )
                };
                let additive = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                };
                [
                    make(
                        "entity models",
                        Some(wgpu::Face::Back),
                        wgpu::CompareFunction::LessEqual,
                        true,
                    ),
                    make(
                        "living entities",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        true,
                    ),
                    make(
                        "translucent entity layers",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                    ),
                    make(
                        "labels see-through",
                        None,
                        wgpu::CompareFunction::Always,
                        false,
                    ),
                    make(
                        "labels depth-tested",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                    ),
                    make("labels", None, wgpu::CompareFunction::LessEqual, true),
                    make_full(
                        "glint",
                        None,
                        wgpu::CompareFunction::Equal,
                        false,
                        "fs_glint",
                        additive,
                        ("vs_main", &vertices),
                    ),
                    make_full(
                        "emissive",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        true,
                        "fs_emissive",
                        additive,
                        ("vs_main", &vertices),
                    ),
                    make_full(
                        "auras",
                        Some(wgpu::Face::Back),
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_emissive",
                        additive,
                        ("vs_main", &vertices),
                    ),
                    make_full(
                        "world border",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_border",
                        wgpu::BlendState::ALPHA_BLENDING,
                        ("vs_main", &vertices),
                    ),
                    make_full(
                        "ghosts",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_ghost",
                        wgpu::BlendState::ALPHA_BLENDING,
                        ("vs_main", &vertices),
                    ),
                    make_full(
                        "flares",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_emissive",
                        additive,
                        ("vs_main", &vertices),
                    ),
                    make_box("entity model boxes", Some(wgpu::Face::Back), true),
                    make_box("living entity boxes", None, true),
                    make_box("translucent entity boxes", None, false),
                ]
            })
        };
        let depth_reset = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("depth_reset.wgsl"));
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("depth reset"),
                    bind_group_layouts: &[],
                    immediate_size: 0,
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("depth reset"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Always),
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
                            blend: None,
                            write_mask: wgpu::ColorWrites::empty(),
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
        };
        let quad_indices = QuadIndices::new(
            device,
            "entity quad indices",
            INITIAL_ENTITY_QUADS,
            ENTITY_QUAD_WINDING,
        );
        Self {
            pipelines,
            depth_reset,
            sheet,
            quad_indices,
            world,
            gui,
            hand,
            glint_time: 0.0,
        }
    }

    /// Sets the glint clock (seconds, already scaled by the Glint colour
    /// mod's speed). Read at prepare, so every glint drawn this frame moves,
    /// whatever mesh it comes from.
    pub fn set_glint_time(&mut self, seconds: f32) {
        self.glint_time = if seconds.is_finite() { seconds } else { 0.0 };
    }

    fn write_region(&self, queue: &GatedQueue, data: &[u8], origin: (u32, u32), layout: Region) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: origin.0,
                    y: origin.1,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &data[layout.bytes()],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(layout.stride),
                rows_per_image: Some(layout.height),
            },
            wgpu::Extent3d {
                width: layout.width,
                height: layout.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn set_skins(&self, queue: &GatedQueue, steve: &Image, alex: &Image) -> bool {
        let valid = |image: &Image| {
            image.width == SKIN_SIZE
                && image.height == SKIN_SIZE
                && image.rgba.len() == (SKIN_SIZE * SKIN_SIZE * 4) as usize
        };
        if !valid(steve) || !valid(alex) {
            return false;
        }
        let layout = Region::image(SKIN_SIZE, SKIN_SIZE);
        self.write_region(queue, &steve.rgba, STEVE_ORIGIN, layout);
        self.write_region(queue, &alex.rgba, ALEX_ORIGIN, layout);
        true
    }

    pub fn set_slot(&self, queue: &GatedQueue, slot: u16, image: &Image) -> bool {
        let fits = slot < SKIN_SLOTS
            && image.width == SKIN_SIZE
            && (1..=SKIN_SIZE).contains(&image.height)
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if !fits {
            return false;
        }
        let layout = Region::image(image.width, image.height);
        self.write_region(queue, &image.rgba, slot_origin(slot), layout);
        true
    }

    pub fn set_hd_cape(&self, queue: &GatedQueue, index: u16, image: &Image) -> bool {
        let fits = index < HD_CAPES
            && image.width == HD_CAPE_WIDTH
            && image.height == HD_CAPE_HEIGHT
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if fits {
            let layout = Region::image(image.width, image.height);
            self.write_region(queue, &image.rgba, hd_cape_origin(index), layout);
        }
        fits
    }

    pub fn set_cosmetic_texture(&self, queue: &GatedQueue, index: u16, image: &Image) -> bool {
        let sides = 1..=COSMETIC_TEXTURE_SIZE;
        let fits = index < COSMETIC_TEXTURES
            && sides.contains(&image.width)
            && sides.contains(&image.height)
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if fits {
            let layout = Region::image(image.width, image.height);
            self.write_region(queue, &image.rgba, cosmetic_origin(index), layout);
        }
        fits
    }

    pub fn set_hd_cape_front(&self, queue: &GatedQueue, index: u16, face: &[u8]) -> bool {
        let (w, h) = HD_CAPE_FRONT;
        let fits = index < HD_CAPES && face.len() == (w * h * 4) as usize;
        if fits {
            let (x, y) = hd_cape_origin(index);
            let origin = (x + HD_CAPE_SCALE, y + HD_CAPE_SCALE);
            self.write_region(queue, face, origin, Region::image(w, h));
        }
        fits
    }

    /// Writes a 128x128 glyph sheet (`font/ascii.png`) where world labels
    /// read their glyphs, for clients that bring their own font image.
    pub fn set_label_font(&self, queue: &GatedQueue, sheet: &Image) -> bool {
        let fits = sheet.width == GUI_FONT.size
            && sheet.height == GUI_FONT.size
            && sheet.rgba.len() == (sheet.width * sheet.height * 4) as usize;
        if fits {
            self.write_region(
                queue,
                &sheet.rgba,
                FONT_ORIGIN,
                Region::image(sheet.width, sheet.height),
            );
        }
        fits
    }

    /// Replaces a part of the picture of the menus that held items show.
    pub(crate) fn set_icon(&self, queue: &GatedQueue, [x, y]: [u32; 2], size: u32, rgba: &[u8]) {
        let [u, v] = held_uv(x as f32, y as f32);
        let origin = (
            (u * SHEET_WIDTH as f32).round() as u32,
            (v * SHEET_HEIGHT as f32).round() as u32,
        );
        self.write_region(queue, rgba, origin, Region::image(size, size));
    }

    pub fn set_font(&self, queue: &GatedQueue, gui_rgba: &[u8]) -> bool {
        if gui_rgba.len() != (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize {
            return false;
        }
        let layout = Region {
            offset: u64::from((GUI_FONT.y * GUI_ATLAS_SIZE + GUI_FONT.x) * 4),
            stride: GUI_ATLAS_SIZE * 4,
            width: GUI_FONT.size,
            height: GUI_FONT.size,
        };
        self.write_region(queue, gui_rgba, FONT_ORIGIN, layout);
        self.write_region(
            queue,
            gui_rgba,
            (0, GUI_TOP),
            Region::image(GUI_ATLAS_SIZE, GUI_ATLAS_SIZE),
        );
        self.write_region(
            queue,
            gui_rgba,
            (0, ENTITY_ICONS_TOP),
            Region {
                offset: u64::from(GUI_ICONS_EXTRA_TOP * GUI_ATLAS_SIZE * 4),
                stride: GUI_ATLAS_SIZE * 4,
                width: GUI_ATLAS_SIZE,
                height: GUI_ICONS_EXTRA_HEIGHT,
            },
        );
        true
    }

    pub fn set_gui_region(&self, queue: &GatedQueue, x: u32, y: u32, image: &Image) -> bool {
        let (width, height) = (image.width, image.height);
        let valid = width > 0
            && height > 0
            && width <= GUI_ATLAS_SIZE.saturating_sub(x)
            && image.rgba.len() == (width * height * 4) as usize;
        if !valid {
            return false;
        }
        let layout = Region::image(width, height);
        if y + height <= GUI_ATLAS_SIZE {
            self.write_region(queue, &image.rgba, (x, GUI_TOP + y), layout);
        } else if y >= BANNER_BAND_TOP && y + height <= GUI_WINDOWS_TOP {
            let top = BANNER_TOP + y - BANNER_BAND_TOP;
            self.write_region(queue, &image.rgba, (x, top), layout);
        }
        true
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.world.fog, 0, bytemuck::bytes_of(fog));
    }

    pub fn set_mob_textures(&self, queue: &GatedQueue, textures: &[Option<Image>]) {
        for (index, image) in textures.iter().take(MOB_TEXTURE_COUNT).enumerate() {
            let Some(image) = image else { continue };
            let spec = MOB_TEXTURES[index];
            let fits = image.width == spec.width
                && image.height == spec.height
                && image.rgba.len() == (spec.width * spec.height * 4) as usize;
            if fits {
                let (x, y) = MOB_ORIGINS[index];
                let layout = Region::image(spec.width, spec.height);
                self.write_region(queue, &image.rgba, (x, MOB_TOP + y), layout);
            }
        }
    }

    pub fn set_map(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        if slot >= MAP_SLOTS || rgba.len() != (MAP_PIXELS * MAP_PIXELS * 4) as usize {
            return false;
        }
        let layout = Region::image(MAP_PIXELS, MAP_PIXELS);
        let origin = map_slot_origin(slot);
        self.write_region(queue, rgba, origin, layout);
        true
    }

    pub fn set_map_art(
        &self,
        queue: &GatedQueue,
        background: &Image,
        icons: &Image,
        border: &Image,
    ) -> bool {
        let background = fit_square(background, MAP_PIXELS);
        let icons = fit_square(icons, MAP_PIXELS);
        let border = fit_square(border, BORDER_TEXTURE_SIZE);
        let (Some(background), Some(icons), Some(border)) = (background, icons, border) else {
            return false;
        };
        let small = Region::image(MAP_PIXELS, MAP_PIXELS);
        self.write_region(queue, &background, MAP_BACKGROUND_ORIGIN, small);
        self.write_region(queue, &icons, MAP_ICONS_ORIGIN, small);
        let large = Region::image(BORDER_TEXTURE_SIZE, BORDER_TEXTURE_SIZE);
        self.write_region(queue, &border, BORDER_ORIGIN, large);
        true
    }

    pub fn set_glint(&self, queue: &GatedQueue, image: &Image) -> bool {
        let fits = image.width == GLINT_SIZE
            && image.height == GLINT_SIZE
            && image.rgba.len() == (GLINT_SIZE * GLINT_SIZE * 4) as usize;
        if !fits {
            return false;
        }
        let layout = Region::image(GLINT_SIZE, GLINT_SIZE);
        self.write_region(queue, &image.rgba, (0, GLINT_TOP), layout);
        true
    }

    pub fn set_armour(&self, queue: &GatedQueue, textures: &[Option<Image>]) {
        for (index, image) in textures.iter().take(ARMOUR_TEXTURES).enumerate() {
            let Some(image) = image else { continue };
            let fits = image.width == ARMOUR_WIDTH
                && image.height == ARMOUR_HEIGHT
                && image.rgba.len() == (ARMOUR_WIDTH * ARMOUR_HEIGHT * 4) as usize;
            if fits {
                let layout = Region::image(ARMOUR_WIDTH, ARMOUR_HEIGHT);
                self.write_region(queue, &image.rgba, armour_origin(index), layout);
            }
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        mesh: &EntityMesh,
    ) {
        let origin = uniforms.offset(mesh.origin());
        let quads = self.world.prepare(
            (device, queue),
            uniforms,
            arena,
            (view_proj, origin),
            mesh,
            self.glint_time,
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn prepare_gui(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        projection: &Mat4,
        mesh: &EntityMesh,
    ) {
        let quads = self.gui.prepare(
            (device, queue),
            uniforms,
            arena,
            (projection, Vec3::ZERO),
            mesh,
            self.glint_time,
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn prepare_hand(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        projection: &Mat4,
        mesh: &EntityMesh,
    ) {
        let quads = self.hand.prepare(
            (device, queue),
            uniforms,
            arena,
            (projection, Vec3::ZERO),
            mesh,
            self.glint_time,
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn has_hand(&self) -> bool {
        !self.hand.is_empty()
    }

    pub fn reset_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.depth_reset);
        pass.draw(0..3, 0..1);
    }

    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.hand
            .draw(&self.pipelines, self.quad_indices.buffer(), pass);
    }

    pub fn has_gui(&self) -> bool {
        !self.gui.is_empty()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.world
            .draw(&self.pipelines, self.quad_indices.buffer(), pass);
    }

    pub fn draw_gui(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.gui
            .draw(&self.pipelines, self.quad_indices.buffer(), pass);
    }
}

#[derive(Debug, Clone, Copy)]
struct Region {
    offset: u64,
    stride: u32,
    width: u32,
    height: u32,
}

impl Region {
    /// The queue copies all bytes it is given, so callers pass the region and not the whole sheet.
    fn bytes(&self) -> std::ops::Range<usize> {
        let start = self.offset as usize;
        let last_row = self.stride as usize * (self.height as usize).saturating_sub(1);
        start..start + last_row + self.width as usize * 4
    }

    fn image(width: u32, height: u32) -> Self {
        Self {
            offset: 0,
            stride: width * 4,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::SKIN_PARTS_ALL;

    /// The size and place compared with pictures of the real client wearing a hat from a resource pack.
    #[test]
    fn a_block_on_the_head_follows_the_head_display_of_its_model() {
        let on_head = |head: mako_assets::ItemDisplay, skull| {
            let model = HeldModel {
                quads: Vec::new(),
                block: true,
                builtin: Builtin::None,
                third_person: Default::default(),
                first_person: Default::default(),
                head,
            };
            let crown = HeadItem {
                held: HeldItem {
                    model: &model,
                    enchanted: false,
                    uv_shift: [0.0; 2],
                    skull_skin: None,
                    tints: [[1.0; 4]; 5],
                },
                skull,
            };
            crown_matrix(&crown, HEAD_ITEM_LIFT)
        };
        let plain = mako_assets::ItemDisplay::default();
        let grown = mako_assets::ItemDisplay {
            scale: [1.6; 3],
            ..plain
        };
        let moved = mako_assets::ItemDisplay {
            translation: [3.0 / 16.0, 5.0 / 16.0, -4.0 / 16.0],
            ..plain
        };
        let centre = |display| on_head(display, false).transform_point3(Vec3::splat(0.5));
        let width = |display| on_head(display, false).transform_vector3(Vec3::X).length();
        assert!((width(plain) - 0.625).abs() < 1e-5);
        assert!((width(grown) - 1.0).abs() < 1e-5);
        assert!((centre(plain) - Vec3::new(0.0, -0.25, 0.0)).length() < 1e-5);
        assert!((centre(grown) - centre(plain)).length() < 1e-5);
        let shift = centre(moved) - centre(plain);
        assert!(
            (shift - 1.25 * Vec3::new(-3.0, -5.0, -4.0) / 16.0).length() < 1e-5,
            "{shift}"
        );
        assert_eq!(on_head(plain, true), on_head(moved, true));
    }

    fn player(model: SkinModel, textured: bool) -> PlayerInstance {
        PlayerInstance {
            position: Vec3::new(0.5, 64.0, 0.5),
            body_yaw: 30.0,
            pose: PlayerPose::default(),
            model,
            textured,
            hurt: false,
            death: 0.0,
            skin: None,
            cape: None,
            layers: SKIN_PARTS_ALL,
            local: false,
            armour: [None; ARMOUR_SLOTS],
            extras: PlayerExtras::default(),
        }
    }

    fn suit(material: u8, dye: Option<u32>) -> [Option<Armour>; ARMOUR_SLOTS] {
        [Some(Armour {
            material,
            dye,
            enchanted: false,
        }); ARMOUR_SLOTS]
    }

    fn sword() -> HeldModel {
        let quad = |z: f32, tint: u8| mako_assets::HeldQuad {
            atlas: None,
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[10.0, 20.0], [26.0, 20.0], [26.0, 36.0], [10.0, 36.0]],
            normal: [0.0, 0.0, 1.0],
            tint,
        };
        HeldModel {
            quads: vec![quad(0.53, 0), quad(0.47, TINT_NONE)],
            block: false,
            builtin: mako_assets::Builtin::None,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn quads_in_rows(mesh: &EntityMesh, top: u32, height: u32) -> usize {
        [Layer::Model, Layer::Living]
            .iter()
            .flat_map(|layer| mesh.batches[*layer as usize].vertices.chunks(4))
            .filter(|quad| {
                quad.iter().all(|v| {
                    let y = (v.uv[1] * SHEET_HEIGHT as f32).round() as u32;
                    (top..=top + height).contains(&y)
                })
            })
            .count()
    }

    #[test]
    fn a_sleeping_player_lies_flat_with_the_head_at_the_pillow() {
        let at = Vec3::new(0.5, 64.6875, 0.5);
        for (head, axis, sign) in [
            ([0.0, 1.0], 2, 1.0),
            ([0.0, -1.0], 2, -1.0),
            ([1.0, 0.0], 0, 1.0),
            ([-1.0, 0.0], 0, -1.0),
        ] {
            let mut mesh = EntityMesh::default();
            let mut instance = player(SkinModel::Classic, true);
            instance.position = at;
            mesh.player_sleeping(&instance, None, head);
            let points: Vec<Vec3> = mesh.positions().collect();
            let along = |p: &Vec3| (p[axis] - at[axis]) * sign;
            let top = points.iter().map(along).fold(f32::MIN, f32::max);
            let bottom = points.iter().map(along).fold(f32::MAX, f32::min);
            assert!(top < 0.2 && top > -0.1, "{head:?} head end {top}");
            assert!((1.7..2.1).contains(&(top - bottom)), "{head:?} {bottom}");
            let low = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let high = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            assert!(high - low < 0.6, "{head:?} thickness {}", high - low);
            assert!(low > at.y - 0.4 && high < at.y + 0.4);
        }
    }

    #[test]
    fn armour_pieces_add_their_boxes_from_the_armour_rows() {
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let base = plain.quad_count();
        for (slot, boxes) in [(0, 2), (1, 3), (2, 3), (3, 2)] {
            let mut mesh = EntityMesh::default();
            let mut armour = [None; ARMOUR_SLOTS];
            armour[slot] = Some(Armour {
                material: 3,
                dye: None,
                enchanted: false,
            });
            mesh.player(&PlayerInstance {
                armour,
                ..player(SkinModel::Classic, true)
            });
            assert_eq!(mesh.quad_count(), base + boxes * 6, "slot {slot}");
            assert_eq!(
                quads_in_rows(&mesh, ARMOUR_TOP, 32),
                boxes * 6,
                "slot {slot}"
            );
        }
    }

    #[test]
    fn armour_picks_layer_one_or_two_and_the_material_cell() {
        let mut mesh = EntityMesh::default();
        let mut armour = [None; ARMOUR_SLOTS];
        armour[1] = Some(Armour {
            material: 2,
            dye: None,
            enchanted: false,
        });
        mesh.player(&PlayerInstance {
            armour,
            ..player(SkinModel::Classic, true)
        });
        let cell = (2 * 2 + 1) as f32 * 64.0;
        let in_leggings_cell = mesh.batches[Layer::Living as usize]
            .vertices
            .iter()
            .filter(|v| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32)
            .all(|v| {
                let x = v.uv[0] * SHEET_WIDTH as f32;
                (cell..=cell + 64.0).contains(&x)
            });
        assert!(in_leggings_cell);
    }

    #[test]
    fn leather_is_tinted_and_gets_an_overlay_pass() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            armour: suit(0, Some(0xff0000)),
            ..player(SkinModel::Classic, true)
        });
        let mut iron = EntityMesh::default();
        iron.player(&PlayerInstance {
            armour: suit(2, None),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count() - iron.quad_count(), 10 * 6);
        let reds = mesh.batches[Layer::Living as usize]
            .vertices
            .iter()
            .filter(|v| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32)
            .filter(|v| v.color[0] > 0.2 && v.color[1] == 0.0 && v.color[2] == 0.0)
            .count();
        assert!(reds >= 9 * 6 * 4 / 2, "{reds}");
        let mut default_dye = EntityMesh::default();
        default_dye.player(&PlayerInstance {
            armour: suit(0, None),
            ..player(SkinModel::Classic, true)
        });
        let brown = unpack(LEATHER_DEFAULT);
        assert!(
            default_dye.batches[Layer::Living as usize]
                .vertices
                .iter()
                .any(|v| v.color[0] <= brown[0] && v.color[0] > 0.3 && v.color[2] < v.color[0])
        );
    }

    #[test]
    fn armour_follows_the_hurt_tint_only_while_the_old_look_asks_for_it() {
        let hurt_armour = |armour_hurt: bool| {
            let mut mesh = EntityMesh::default();
            mesh.set_old_look(false, armour_hurt);
            mesh.player(&PlayerInstance {
                armour: suit(2, None),
                hurt: true,
                ..player(SkinModel::Classic, true)
            });
            let vertices = &mesh.batches[Layer::Living as usize].vertices;
            let armour = |v: &&EntityVertex| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32;
            let body = |v: &&EntityVertex| !armour(v);
            let tinted = |vertices: Vec<&EntityVertex>| {
                !vertices.is_empty() && vertices.iter().all(|v| v.extra[1] > 0.0)
            };
            (
                tinted(vertices.iter().filter(armour).collect()),
                tinted(vertices.iter().filter(body).collect()),
            )
        };
        assert_eq!(hurt_armour(true), (true, true));
        assert_eq!(hurt_armour(false), (false, true));
        assert!(!EntityMesh::default().armour_hurt);
    }

    #[test]
    fn unknown_materials_draw_nothing() {
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            armour: suit(9, None),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), plain.quad_count());
    }

    #[test]
    fn a_held_item_adds_its_quads_tinted_by_layer() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0, 0.0, 0.0, 1.0]; 5],
        };
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.player_held(&player(SkinModel::Classic, true), Some(&held));
        assert_eq!(mesh.quad_count(), plain.quad_count() + 2);
        let vertices = &mesh.batches[Layer::Living as usize].vertices;
        let added = &vertices[vertices.len() - 8..];
        assert!(
            added[..4]
                .iter()
                .all(|v| v.color[1] == 0.0 && v.color[0] > 0.0)
        );
        assert!(added[4..].iter().all(|v| v.color[1] > 0.0));
        assert!(
            added
                .iter()
                .all(|v| v.uv[1] * SHEET_HEIGHT as f32 > GUI_TOP as f32)
        );
        assert!(added.iter().all(|v| v.extra == [1.0, 0.0]));
    }

    #[test]
    fn the_old_held_look_moves_only_the_held_item() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let draw = |old: bool| {
            let mut mesh = EntityMesh::default();
            mesh.set_old_look(old, true);
            mesh.player_held(&player(SkinModel::Classic, true), Some(&held));
            mesh.batches[Layer::Living as usize]
                .vertices
                .iter()
                .map(|v| v.pos)
                .collect::<Vec<_>>()
        };
        let (new, old) = (draw(false), draw(true));
        assert_eq!(new.len(), old.len());
        let split = new.len() - 8;
        assert_eq!(new[..split], old[..split]);
        assert_ne!(new[split..], old[split..]);
    }

    #[test]
    fn a_held_item_follows_the_right_hand() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let centre = |p: &PlayerInstance| {
            let mut mesh = EntityMesh::default();
            mesh.player_held(p, Some(&held));
            let vertices = &mesh.batches[Layer::Living as usize].vertices;
            let added = &vertices[vertices.len() - 8..];
            added.iter().map(|v| Vec3::from(v.pos)).sum::<Vec3>() / 8.0
        };
        let at_rest = centre(&PlayerInstance {
            body_yaw: 0.0,
            ..player(SkinModel::Classic, true)
        });
        let raised = centre(&PlayerInstance {
            body_yaw: 0.0,
            pose: PlayerPose {
                arm: crate::ArmPose::Blocking,
                ..PlayerPose::default()
            },
            ..player(SkinModel::Classic, true)
        });
        assert!((at_rest - raised).length() > 0.05);
        let feet = Vec3::new(0.5, 64.0, 0.5);
        assert!(at_rest.x < feet.x, "{at_rest}");
        assert!(at_rest.y > feet.y && at_rest.y < feet.y + 1.6, "{at_rest}");
    }

    #[test]
    fn the_first_person_arm_is_one_box_with_an_optional_sleeve() {
        let arm = |model, sleeve| HandArm {
            model,
            skin: None,
            textured: true,
            sleeve,
            light: Mat3::IDENTITY,
        };
        let mut mesh = EntityMesh::default();
        mesh.hand_arm(Mat4::IDENTITY, &arm(SkinModel::Classic, false));
        assert_eq!(mesh.quad_count(), 6);
        mesh.clear();
        mesh.hand_arm(Mat4::IDENTITY, &arm(SkinModel::Slim, true));
        assert_eq!(mesh.quad_count(), 12);
        let vertices = &mesh.batches[Layer::Model as usize].vertices;
        assert_eq!(vertices.len(), 48);
        assert!(vertices.iter().all(|v| v.extra[0] == 1.0));
        mesh.clear();
        let untextured = HandArm {
            textured: false,
            ..arm(SkinModel::Classic, true)
        };
        mesh.hand_arm(Mat4::IDENTITY, &untextured);
        assert_eq!(mesh.quad_count(), 6);
    }

    #[test]
    fn map_arms_apply_the_holding_pitch_to_the_right_arm_only() {
        let arm = HandArm {
            model: SkinModel::Classic,
            skin: None,
            textured: true,
            sleeve: false,
            light: Mat3::IDENTITY,
        };
        let mut empty = EntityMesh::default();
        empty.hand_arm(Mat4::IDENTITY, &arm);
        let mut map = EntityMesh::default();
        map.hand_map_arms(
            MapArms {
                right: Mat4::IDENTITY,
                left: Mat4::IDENTITY,
            },
            &arm,
        );
        assert_eq!(map.quad_count(), 12);
        let empty_pos: Vec<Vec3> = empty.positions().collect();
        let map_pos: Vec<Vec3> = map.positions().collect();
        let right_diff = empty_pos
            .iter()
            .zip(&map_pos[..empty_pos.len()])
            .map(|(a, b)| (*a - *b).length())
            .fold(0.0f32, f32::max);
        assert!(right_diff > 0.1, "{right_diff}");
    }

    #[test]
    fn map_card_icons_follow_vanilla_axes_and_cardinal_rotations() {
        let icons = [
            MapCardIcon {
                kind: 0,
                rotation: 0,
                x: 0,
                z: 0,
            },
            MapCardIcon {
                kind: 3,
                rotation: 4,
                x: 40,
                z: -30,
            },
            MapCardIcon {
                kind: 1,
                rotation: 8,
                x: -40,
                z: 30,
            },
        ];
        let mut mesh = EntityMesh::default();
        mesh.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &icons,
            },
            [1.0; 3],
        );
        let verts = &mesh.batches[Layer::Model as usize].vertices;
        let icon_verts = |i: usize| &verts[(2 + i) * 4..(3 + i) * 4];
        let south = icon_verts(0);
        assert!(south[0].pos[1] < south[2].pos[1]);
        let west = icon_verts(1);
        let west_center_y = (west[0].pos[1] + west[2].pos[1]) * 0.5;
        assert!(
            west_center_y > 75.0 && west_center_y < 82.0,
            "{west_center_y}"
        );
        assert!(west[0].pos[0] < west[2].pos[0]);
        let north = icon_verts(2);
        let north_center_y = (north[0].pos[1] + north[2].pos[1]) * 0.5;
        assert!(
            north_center_y > 46.0 && north_center_y < 52.0,
            "{north_center_y}"
        );
        assert!(north[0].pos[1] > north[2].pos[1]);
    }

    fn model_colors(mesh: &EntityMesh) -> Vec<[f32; 4]> {
        [Layer::Model, Layer::Living]
            .iter()
            .flat_map(|layer| &mesh.batches[*layer as usize].vertices)
            .map(|v| {
                let [r, g, b, a] = v.color;
                let lamp = v.lamp.map(|c| f32::from(c) / 255.0);
                [r * lamp[0], g * lamp[1], b * lamp[2], a]
            })
            .collect()
    }

    #[test]
    fn the_lamp_darkens_the_first_person_arm_and_item() {
        let arm = HandArm {
            model: SkinModel::Classic,
            skin: None,
            textured: true,
            sleeve: false,
            light: Mat3::IDENTITY,
        };
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut lit = EntityMesh::default();
        lit.hand_arm(Mat4::IDENTITY, &arm);
        lit.hand_item(Mat4::IDENTITY, &held, Mat3::IDENTITY);
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.25, 0.5, 0.125]);
        dark.hand_arm(Mat4::IDENTITY, &arm);
        dark.hand_item(Mat4::IDENTITY, &held, Mat3::IDENTITY);
        let (lit, dark) = (model_colors(&lit), model_colors(&dark));
        assert_eq!(lit.len(), dark.len());
        assert!(!lit.is_empty());
        for (l, d) in lit.iter().zip(&dark) {
            assert!((d[0] - l[0] * 0.25).abs() < 0.002);
            assert!((d[1] - l[1] * 0.5).abs() < 0.002);
            assert!((d[2] - l[2] * 0.125).abs() < 0.002);
            assert_eq!(d[3], l[3]);
        }
    }

    #[test]
    fn the_lamp_darkens_a_player_with_armour_and_a_held_item() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let instance = PlayerInstance {
            armour: suit(2, None),
            ..player(SkinModel::Classic, true)
        };
        let mut lit = EntityMesh::default();
        lit.player_held(&instance, Some(&held));
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.5; 3]);
        dark.player_held(&instance, Some(&held));
        let (lit, dark) = (model_colors(&lit), model_colors(&dark));
        assert_eq!(lit.len(), dark.len());
        for (l, d) in lit.iter().zip(&dark) {
            assert!((d[0] - l[0] * 0.5).abs() < 0.002);
        }
    }

    #[test]
    fn the_inventory_preview_and_name_tags_ignore_the_lamp() {
        let instance = player(SkinModel::Classic, true);
        let mut lit = EntityMesh::default();
        lit.inventory_player(&instance, (0.0, 0.0), (0.0, 0.0), 1.0);
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.1; 3]);
        dark.inventory_player(&instance, (0.0, 0.0), (0.0, 0.0), 1.0);
        assert_eq!(model_colors(&lit), model_colors(&dark));
        let mut tag = EntityMesh::default();
        tag.set_lamp([0.1; 3]);
        tag.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            10.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        let mut reference = EntityMesh::default();
        reference.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            10.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        for layer in 0..LAYERS {
            assert_eq!(
                tag.batches[layer]
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .collect::<Vec<_>>(),
                reference.batches[layer]
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn the_shader_knows_the_sheet_layout() {
        let wgsl = include_str!("entities.wgsl");
        assert!(wgsl.contains(&format!("vec2<f32>({}.0, {}.0)", SHEET_WIDTH, SHEET_HEIGHT)));
        assert!(wgsl.contains(&format!("vec2<f32>(0.0, {}.0)", GLINT_TOP)));
        assert!(wgsl.contains(&format!(
            "BORDER_ORIGIN: vec2<f32> = vec2<f32>(0.0, {}.0)",
            BORDER_ORIGIN.1
        )));
        assert_eq!(SHEET_WIDTH, 2048);
    }

    #[test]
    fn every_map_slot_has_its_own_cell_above_the_border_art() {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..MAP_SLOTS {
            let (x, y) = map_slot_origin(slot);
            assert!(seen.insert((x, y)));
            assert!(x + MAP_PIXELS <= SHEET_WIDTH);
            assert!(y >= MAP_TOP && y + MAP_PIXELS <= BORDER_ORIGIN.1);
        }
        const { assert!(MAP_SLOTS >= 64) };
    }

    #[test]
    fn the_sheet_height_matches_the_shader_constant() {
        assert_eq!(SHEET_HEIGHT, 8064);
    }

    #[test]
    fn held_banner_textures_come_from_the_banner_band_below_the_maps() {
        let band = BANNER_BAND_TOP as f32;
        let [_, v] = held_uv(192.0, band + 64.0);
        assert_eq!((v * SHEET_HEIGHT as f32).round(), (BANNER_TOP + 64) as f32);
        let [_, v] = held_uv(10.0, 384.0);
        assert_eq!((v * SHEET_HEIGHT as f32).round(), (GUI_TOP + 384) as f32);
        const { assert!(BANNER_TOP + BANNER_BAND_HEIGHT == ENTITY_ICONS_TOP) };
        const { assert!(ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT == SHEET_HEIGHT) };
        const { assert!(BANNER_BAND_TOP >= GUI_ATLAS_SIZE) };
    }
    #[test]
    fn the_sheet_leaves_room_for_armour_and_the_gui_copy() {
        const { assert!(ARMOUR_TOP + 32 <= GUI_TOP) };
        assert_eq!(MOB_TOP, GUI_TOP + GUI_ATLAS_SIZE);
        assert_eq!(GLINT_TOP, MOB_TOP + MOB_AREA_HEIGHT);
        assert_eq!(MAP_TOP, GLINT_TOP + GLINT_SIZE);
        assert_eq!(BANNER_TOP, MAP_TOP + MAP_AREA_HEIGHT);
        assert_eq!(ENTITY_ICONS_TOP, BANNER_TOP + BANNER_BAND_HEIGHT);
        assert_eq!(SHEET_HEIGHT, ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT);
        assert!(BORDER_ORIGIN.1 + BORDER_TEXTURE_SIZE <= SHEET_HEIGHT);
        assert!(MAP_ICONS_ORIGIN.0 + MAP_PIXELS <= SHEET_WIDTH);
        assert!(armour_origin(ARMOUR_TEXTURES - 1).0 + ARMOUR_WIDTH <= SHEET_WIDTH);
        assert_eq!(SKIN_SLOTS, 184);
    }

    #[test]
    fn entity_shader_parses_and_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("entities.wgsl")).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
        assert!(module.entry_points.iter().any(|e| e.name == "fs_emissive"));
    }

    #[test]
    fn glowing_eyes_ignore_the_lamp() {
        let p = crate::mob_model::MobInstance::new(
            crate::mob_model::MobKind::Enderman,
            crate::mob_model::MobLook::default(),
            glam::Vec3::ZERO,
        );
        let mut mesh = EntityMesh::default();
        mesh.set_lamp([0.2; 3]);
        mesh.mob(&p);
        let glow = &mesh.batches[Layer::Emissive as usize].vertices;
        assert!(!glow.is_empty());
        assert!(glow.iter().all(|v| v.lamp[..3] == EYE_LAMP[..3]));
    }

    #[test]
    fn glint_quads_carry_the_tint_and_fall_back_to_vanilla() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let mut mesh = EntityMesh::default();
        mesh.glint_quad(corners, corners, [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert!(vertices.iter().all(|v| v.color == [0.5, 0.25, 0.8, 1.0]));
        mesh.clear();
        mesh.set_glint_tint([0.1, 0.9, 0.3]);
        mesh.glint_quad(corners, corners, [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert!(vertices.iter().all(|v| v.color == [0.1, 0.9, 0.3, 1.0]));
        mesh.set_glint_tint([f32::NAN, 0.0, 0.0]);
        assert_eq!(mesh.glint_tint, GLINT_VANILLA_TINT);
    }

    #[test]
    fn glint_offsets_move_with_time_like_the_inventory_glint() {
        let still = glint_offsets(0.0);
        assert_eq!(still, [0.0; 4]);
        let later = glint_offsets(1.0);
        assert_ne!(later, still);
        // ui.wgsl: first layer t / 3, second -t / 4.873, in tiles.
        assert!((later[0] - 1.0 / 3.0).abs() < 1e-6);
        assert!((later[2] - (1.0 - 1.0 / 4.873)).abs() < 1e-6);
        assert_ne!(glint_offsets(1.5), later);
        // Wrapped to one tile, also deep into the clock, and safe on bad input.
        for t in [0.25, 59.9, 3599.0] {
            assert!(glint_offsets(t).iter().all(|o| (0.0..1.0).contains(o)));
        }
        assert_eq!(glint_offsets(f32::NAN), [0.0; 4]);
    }

    #[test]
    fn glint_quads_are_static_and_the_shader_scrolls_them() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let mut mesh = EntityMesh::default();
        mesh.glint_quad(corners, corners, [[0.0; 2]; 4]);
        let uv: Vec<_> = mesh.batches[Layer::Glint as usize]
            .vertices
            .iter()
            .map(|v| v.uv)
            .collect();
        assert_eq!(uv, [[0.0, 0.0], [1.0, 0.0], [1.0, -1.0], [0.0, -1.0]]);
        assert_eq!(
            ENTITY_FRAME_SIZE,
            crate::frame_uniforms::VIEW_UNIFORM_SIZE + 16
        );
        let wgsl = include_str!("entities.wgsl");
        let glint = &wgsl[wgsl.find("fn fs_glint").unwrap()..];
        assert!(glint.contains("frame.glint.xy") && glint.contains("frame.glint.zw"));
    }

    fn in_cell(vertices: &[EntityVertex], origin: (u32, u32), width: f32, height: f32) -> bool {
        let (x0, y0) = (origin.0 as f32, origin.1 as f32);
        vertices.iter().all(|v| {
            let (x, y) = (v.uv[0] * SHEET_WIDTH as f32, v.uv[1] * SHEET_HEIGHT as f32);
            (x0 - 0.01..=x0 + width + 0.01).contains(&x)
                && (y0 - 0.01..=y0 + height + 0.01).contains(&y)
        })
    }

    #[test]
    fn a_skinned_player_has_twelve_boxes() {
        let mut mesh = EntityMesh::default();
        mesh.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.batches[Layer::Living as usize].vertices.len(), 12 * 24);
        assert_eq!(mesh.quad_count(), 12 * 6);
        mesh.clear();
        assert!(mesh.is_empty());
        mesh.player(&player(SkinModel::Slim, false));
        assert_eq!(mesh.quad_count(), 6 * 6);
        let v = mesh.batches[Layer::Living as usize].vertices[0];
        assert_eq!(v.extra, [0.0, 0.0]);
    }

    #[test]
    fn skin_parts_hide_outer_layers() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            layers: 0,
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 6 * 6);
        mesh.clear();
        mesh.player(&PlayerInstance {
            layers: LAYER_HAT | LAYER_LEFT_PANTS,
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 8 * 6);
    }

    #[test]
    fn skin_uvs_land_in_the_right_sheet_cell() {
        let size = SKIN_SIZE as f32;
        let mut mesh = EntityMesh::default();
        mesh.player(&player(SkinModel::Slim, true));
        assert!(in_cell(
            &mesh.batches[Layer::Living as usize].vertices,
            ALEX_ORIGIN,
            size,
            size
        ));
        mesh.clear();
        mesh.player(&PlayerInstance {
            hurt: true,
            ..player(SkinModel::Classic, true)
        });
        assert!(in_cell(
            &mesh.batches[Layer::Living as usize].vertices,
            STEVE_ORIGIN,
            size,
            size
        ));
        assert_eq!(
            mesh.batches[Layer::Living as usize].vertices[0].extra,
            [1.0, HURT_TINT]
        );
        mesh.clear();
        mesh.player(&PlayerInstance {
            skin: Some(30),
            ..player(SkinModel::Slim, false)
        });
        assert_eq!(mesh.quad_count(), 12 * 6, "a downloaded skin is textured");
        assert!(in_cell(
            &mesh.batches[Layer::Living as usize].vertices,
            slot_origin(30),
            size,
            size
        ));
    }

    #[test]
    fn slots_fill_the_sheet_without_overlap() {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..SKIN_SLOTS {
            let (x, y) = slot_origin(slot);
            assert!(x + SKIN_SIZE <= SHEET_WIDTH && y + SKIN_SIZE <= SHEET_HEIGHT);
            assert!(seen.insert((x, y)), "{slot}");
            assert!(x >= FONT_ORIGIN.0 + 128 || y >= 128, "{slot}");
        }
        assert_eq!(SKIN_SLOTS, 184);
    }

    #[test]
    fn capes_add_one_box_from_their_slot() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            layers: 0,
            cape: Some(Cape {
                slot: 3,
                shape: Default::default(),
            }),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 6 * 6 + 4 * CAPE_SEGMENTS + 2);
        let cape = &mesh.batches[Layer::Model as usize].vertices;
        assert!(!cape.is_empty());
        assert!(in_cell(cape, slot_origin(3), 22.0, 17.0));
    }

    #[test]
    fn no_skin_slot_overlaps_the_hd_cape_band() {
        for slot in 0..SKIN_SLOTS {
            let (x, y) = slot_origin(slot);
            assert!(y + SKIN_SIZE <= HD_CAPE_TOP, "slot {slot} at {x},{y}");
            assert!(hd_cape_index(slot).is_none());
        }
        const { assert!(HD_CAPE_TOP + HD_CAPE_HEIGHT <= SKIN_AREA_HEIGHT) };
        for index in 0..HD_CAPES {
            assert_eq!(hd_cape_index(hd_cape_slot(index)), Some(index));
        }
        assert_eq!(hd_cape_index(u16::MAX - HD_CAPES), None);
    }

    #[test]
    fn an_hd_cape_reads_the_hd_band_at_its_scale() {
        let mut mesh = EntityMesh::default();
        assert!(!mesh.uses_hd_cape(1));
        mesh.player(&PlayerInstance {
            layers: 0,
            cape: Some(Cape {
                slot: hd_cape_slot(1),
                shape: Default::default(),
            }),
            ..player(SkinModel::Classic, true)
        });
        assert!(mesh.uses_hd_cape(1) && !mesh.uses_hd_cape(0));
        let cape = &mesh.batches[Layer::Model as usize].vertices;
        assert!(!cape.is_empty());
        assert!(in_cell(
            cape,
            hd_cape_origin(1),
            HD_CAPE_WIDTH as f32,
            HD_CAPE_HEIGHT as f32
        ));
        assert!(!in_cell(cape, hd_cape_origin(1), 22.0, 17.0));
        mesh.clear();
        assert!(!mesh.uses_hd_cape(1));
    }

    #[test]
    fn the_inventory_model_faces_the_viewer_and_stands_on_its_anchor() {
        let mut mesh = EntityMesh::default();
        mesh.inventory_player(
            &PlayerInstance {
                layers: 0,
                ..player(SkinModel::Classic, true)
            },
            (100.0, 200.0),
            (0.0, 0.0),
            30.0,
        );
        let vertices = &mesh.batches[Layer::Living as usize].vertices;
        let lowest = vertices.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        let highest = vertices.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min);
        assert!((lowest - 200.0).abs() < 1.0, "{lowest}");
        assert!((200.0 - highest - 60.0 * 0.9375).abs() < 1.0, "{highest}");
        let center = |quad: &[EntityVertex]| quad.iter().map(|v| v.pos[2]).sum::<f32>() / 4.0;
        assert!(center(&vertices[16..20]) > center(&vertices[20..24]));
        assert!(vertices[16].color[0] > 0.5);
    }

    #[test]
    fn health_labels_only_use_the_depth_tested_layers() {
        for sneaking in [false, true] {
            let mut mesh = EntityMesh::default();
            mesh.health_label(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                HealthLabel::Text {
                    width: 12.0,
                    glyphs: [(b'1', 0.0), (b'2', 6.0)].into_iter(),
                },
                [1.0; 4],
                sneaking,
            );
            mesh.health_label(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                    3.0,
                    20.0,
                    0.0,
                    hearts::HeartColor::Normal,
                )),
                [1.0; 4],
                sneaking,
            );
            for (index, batch) in mesh.batches.iter().enumerate() {
                let allowed = index == Layer::DepthOnly as usize || index == Layer::Label as usize;
                assert!(allowed || batch.is_empty(), "layer {index}");
            }
            assert!(!mesh.batches[Layer::DepthOnly as usize].is_empty());
            assert!(!mesh.batches[Layer::Label as usize].is_empty());
        }
    }

    #[test]
    fn heart_coloring_only_tints_filled_normal_icons() {
        let mut mesh = EntityMesh::default();
        let colour = [1.0, 0.0, 0.0, 1.0];
        mesh.health_label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                2.0,
                2.0,
                0.0,
                hearts::HeartColor::Normal,
            )),
            colour,
            false,
        );
        let label = &mesh.batches[Layer::Label as usize];
        assert_eq!(label.vertices.len(), 8);
        assert!(
            label.vertices[..4]
                .iter()
                .all(|v| v.color == [1.0; 4] && v.extra[0] == 1.0)
        );
        assert!(
            label.vertices[4..]
                .iter()
                .all(|v| v.color == colour && v.extra[0] == 2.0)
        );
    }

    /// A practice arena far from 0,0 (eu.minemen.club arenas sit here).
    const FAR_FEET: glam::DVec3 = glam::DVec3::new(898_700.3, 93.0, 898_745.7);
    const NEAR_FEET: glam::DVec3 = glam::DVec3::new(0.3, 93.0, 0.7);

    /// Builds a name tag over a player at `feet` the way the client does:
    /// relative to the render origin of a camera a few blocks away, with the
    /// subtraction done in f64. Returns the text vertices as offsets from the
    /// player's feet.
    fn tag_offsets(feet: glam::DVec3) -> Vec<Vec3> {
        let eye = feet + glam::DVec3::new(2.4, 1.62, -3.1);
        let origin = eye.floor().as_ivec3();
        let mut mesh = EntityMesh::default();
        mesh.set_origin(origin);
        let anchor = (feet + glam::DVec3::Y * 2.3 - origin.as_dvec3()).as_vec3();
        let glyphs = [(b'M', 0.0), (b'a', 6.0), (b'k', 12.0), (b'o', 17.0)];
        mesh.label(anchor, Vec3::X, Vec3::Y, 23.0, glyphs.into_iter(), false);
        let feet = (feet - origin.as_dvec3()).as_vec3();
        mesh.batches[Layer::Label as usize]
            .vertices
            .iter()
            .map(|v| Vec3::from(v.pos) - feet)
            .collect()
    }

    #[test]
    fn far_name_tags_keep_the_glyph_spacing_they_have_at_zero() {
        let near = tag_offsets(NEAR_FEET);
        let far = tag_offsets(FAR_FEET);
        assert_eq!(near.len(), 4 * 4);
        assert_eq!(near.len(), far.len());
        for (a, b) in near.iter().zip(&far) {
            assert!((*a - *b).abs().max_element() < 1e-3, "{a} vs {b}");
        }
        // The same tag in absolute f32 world positions, as before: a glyph
        // pixel (~0.026 blocks) is below the 1/16 block f32 step out there.
        let mut absolute = EntityMesh::default();
        let glyphs = [(b'M', 0.0), (b'a', 6.0), (b'k', 12.0), (b'o', 17.0)];
        let anchor = (FAR_FEET + glam::DVec3::Y * 2.3).as_vec3();
        absolute.label(anchor, Vec3::X, Vec3::Y, 23.0, glyphs.into_iter(), false);
        let feet = FAR_FEET.as_vec3();
        let worst = absolute.batches[Layer::Label as usize]
            .vertices
            .iter()
            .zip(&near)
            .map(|(v, n)| ((Vec3::from(v.pos) - feet) - *n).abs().max_element())
            .fold(0.0, f32::max);
        assert!(worst > 1e-3, "absolute positions lost {worst}");
    }

    #[test]
    fn labels_use_vanilla_layers() {
        let glyphs = [(b'H', 0.0), (b' ', 6.0), (b'i', 10.0)];
        let mut mesh = EntityMesh::default();
        mesh.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.0,
            glyphs.into_iter(),
            false,
        );
        assert_eq!(
            mesh.batches[Layer::SeeThrough as usize].index_count(),
            3 * 6
        );
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 2 * 6);
        assert!(mesh.batches[Layer::DepthOnly as usize].is_empty());
        let bg = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
        let s = NAME_TAG_SCALE;
        assert!((bg[0].pos[0] + 7.0 * s).abs() < 1e-6);
        assert!((bg[0].pos[1] - s).abs() < 1e-6);
        assert!((bg[2].pos[1] + 8.0 * s).abs() < 1e-6);

        mesh.clear();
        mesh.label(Vec3::ZERO, Vec3::X, Vec3::Y, 12.0, glyphs.into_iter(), true);
        assert!(mesh.batches[Layer::SeeThrough as usize].is_empty());
        assert_eq!(mesh.batches[Layer::DepthOnly as usize].index_count(), 6);
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 2 * 6);
        let text = mesh.batches[Layer::Label as usize].vertices[0];
        assert_eq!(text.color, [1.0, 1.0, 1.0, LABEL_FAINT_ALPHA]);
        assert!((text.pos[1] + SNEAK_LABEL_SHIFT * s).abs() < 1e-6);
    }

    fn styled(style: LabelStyle) -> EntityMesh {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0, 1.0, 1.0, 1.0], false)];
        mesh.label_styled(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (glyphs.into_iter(), std::iter::empty()),
            (false, false),
            style,
        );
        mesh
    }

    #[test]
    fn the_modern_box_pads_one_unit_either_side_of_the_exact_width_and_one_more_below() {
        // Measured on the real 1.21.11 client (`22_tag_light`, `28_tag_riding`): the box ends one
        // unit after the text and is one unit taller than the 1.8.9 one.
        let old = styled(LabelStyle::default());
        let modern = styled(LabelStyle {
            modern_box: true,
            ..LabelStyle::default()
        });
        let s = NAME_TAG_SCALE;
        let old_bg = &old.batches[Layer::SeeThrough as usize].vertices[0..4];
        let new_bg = &modern.batches[Layer::SeeThrough as usize].vertices[0..4];
        // Width 8: 1.8.9 spans -5 to 5, the modern box -5 to 4; the bottom is at 8 and 9.
        assert!((old_bg[0].pos[0] + 5.0 * s).abs() < 1e-6);
        assert!((old_bg[1].pos[0] - 5.0 * s).abs() < 1e-6);
        assert!((new_bg[0].pos[0] + 5.0 * s).abs() < 1e-6);
        assert!((new_bg[1].pos[0] - 4.0 * s).abs() < 1e-6);
        assert!((old_bg[2].pos[1] + 8.0 * s).abs() < 1e-6);
        assert!((new_bg[2].pos[1] + 9.0 * s).abs() < 1e-6);
    }

    #[test]
    fn the_default_label_style_is_vanilla() {
        let plain = styled(LabelStyle::default());
        let mut vanilla = EntityMesh::default();
        vanilla.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            8.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        for layer in 0..LAYERS {
            assert_eq!(
                plain.batches[layer].vertices.len(),
                vanilla.batches[layer].vertices.len()
            );
            for (a, b) in plain.batches[layer]
                .vertices
                .iter()
                .zip(&vanilla.batches[layer].vertices)
            {
                assert_eq!(a.pos, b.pos);
                assert_eq!(a.color, b.color);
            }
        }
    }

    #[test]
    fn a_label_without_background_draws_only_text() {
        let mesh = styled(LabelStyle {
            background: false,
            ..LabelStyle::default()
        });
        assert_eq!(mesh.batches[Layer::SeeThrough as usize].index_count(), 6);
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 6);
    }

    #[test]
    fn a_label_shadow_is_a_dark_copy_one_unit_down_and_right() {
        let mesh = styled(LabelStyle {
            shadow: true,
            ..LabelStyle::default()
        });
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), 8);
        assert_eq!(solid[0].color, [0.25, 0.25, 0.25, 1.0]);
        assert_eq!(solid[4].color, [1.0, 1.0, 1.0, 1.0]);
        let s = NAME_TAG_SCALE;
        assert!((solid[0].pos[0] - solid[4].pos[0] - s).abs() < 1e-6);
        assert!((solid[4].pos[1] - solid[0].pos[1] - s).abs() < 1e-6);
    }

    #[test]
    fn a_scaled_label_keeps_its_bottom_edge() {
        let bottom = |scale: f32| {
            let mesh = styled(LabelStyle {
                scale,
                ..LabelStyle::default()
            });
            let background = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
            (
                background[2].pos[1],
                background[2].pos[0] - background[0].pos[0],
            )
        };
        let (base, base_width) = bottom(1.0);
        for scale in [0.5, 1.5, 2.0] {
            let (low, width) = bottom(scale);
            assert!((low - base).abs() < 1e-6, "{scale}");
            assert!((width - base_width * scale).abs() < 1e-5, "{scale}");
        }
    }

    #[test]
    fn a_label_scale_is_limited_and_ignores_nan() {
        let wide = styled(LabelStyle {
            scale: 100.0,
            ..LabelStyle::default()
        });
        let capped = styled(LabelStyle {
            scale: LABEL_SCALE_RANGE.1,
            ..LabelStyle::default()
        });
        let nan = styled(LabelStyle {
            scale: f32::NAN,
            ..LabelStyle::default()
        });
        let plain = styled(LabelStyle::default());
        let layer = Layer::SeeThrough as usize;
        assert_eq!(
            wide.batches[layer].vertices[0].pos,
            capped.batches[layer].vertices[0].pos
        );
        assert_eq!(
            nan.batches[layer].vertices[0].pos,
            plain.batches[layer].vertices[0].pos
        );
    }

    #[test]
    fn coloured_labels_tint_both_passes() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0, 0.0, 0.0, 1.0])];
        mesh.label_colored(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, glyphs.into_iter(), false);
        let faint = mesh.batches[Layer::SeeThrough as usize]
            .vertices
            .last()
            .unwrap();
        assert_eq!(faint.color, [1.0, 0.0, 0.0, LABEL_FAINT_ALPHA]);
        let solid = mesh.batches[Layer::Label as usize].vertices.last().unwrap();
        assert_eq!(solid.color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn label_lines_are_flat_quads_in_both_passes() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false)];
        let lines = vec![LabelLine {
            from: 0.0,
            to: 6.0,
            y: 8.0,
            color: [0.0, 1.0, 0.0, 1.0],
        }];
        mesh.label_decorated(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            8.0,
            (glyphs.into_iter(), lines.into_iter()),
            false,
        );
        let s = NAME_TAG_SCALE;
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), 2 * 4);
        let line = &solid[4..];
        assert!(line.iter().all(|v| v.color == [0.0, 1.0, 0.0, 1.0]));
        assert!((line[0].pos[0] - (-4.0 * s)).abs() < 1e-6);
        assert!((line[1].pos[0] - (2.0 * s)).abs() < 1e-6);
        assert!((line[0].pos[1] + 8.0 * s).abs() < 1e-6);
        assert!((line[2].pos[1] + 9.0 * s).abs() < 1e-6);
        let faint = &mesh.batches[Layer::SeeThrough as usize].vertices;
        let last = faint.last().unwrap();
        assert_eq!(last.color, [0.0, 1.0, 0.0, LABEL_FAINT_ALPHA]);
    }

    #[test]
    fn a_badged_label_draws_the_badge_left_of_the_shifted_name() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false)];
        mesh.label_badged(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (glyphs.into_iter(), std::iter::empty()),
            false,
            true,
        );
        let s = NAME_TAG_SCALE;
        let half = ((8.0 + BADGE_ADVANCE) / 2.0_f32).trunc();
        let background = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
        assert!((background[0].pos[0] + (half + 1.0) * s).abs() < 1e-6);
        assert!((background[1].pos[0] - (half + 1.0) * s).abs() < 1e-6);
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), (BADGE_RUNS.len() + 1) * 4);
        let first = &solid[0..4];
        assert!((first[0].pos[0] - (-half + BADGE_RUNS[0].x) * s).abs() < 1e-6);
        assert_eq!(first[0].color, BADGE_RUNS[0].color);
        let text = &solid[BADGE_RUNS.len() * 4..];
        assert!((text[0].pos[0] - (-half + BADGE_ADVANCE) * s).abs() < 1e-6);

        mesh.clear();
        mesh.label_badged(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (
                vec![(b'a', 0.0, [1.0; 4], false)].into_iter(),
                std::iter::empty(),
            ),
            true,
            true,
        );
        let faint = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(faint.len(), (BADGE_RUNS.len() + 1) * 4);
        assert_eq!(
            faint[0].color[3],
            BADGE_RUNS[0].color[3] * LABEL_FAINT_ALPHA
        );
    }

    #[test]
    fn italic_label_glyphs_lean_one_pixel_each_way() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false), (b'a', 8.0, [1.0; 4], true)];
        mesh.label_decorated(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            16.0,
            (glyphs.into_iter(), std::iter::empty()),
            false,
        );
        let s = NAME_TAG_SCALE;
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        let (upright, italic) = (&solid[0..4], &solid[4..8]);
        assert!((upright[0].pos[0] - upright[3].pos[0]).abs() < 1e-6);
        assert!((italic[0].pos[0] - s).abs() < 1e-6);
        assert!((italic[1].pos[0] - (8.0 + 1.0) * s).abs() < 1e-6);
        assert!((italic[2].pos[0] - (8.0 - 1.0) * s).abs() < 1e-6);
        assert!((italic[3].pos[0] + s).abs() < 1e-6);
    }

    #[test]
    fn the_half_heart_uses_the_gui_icon_sheet() {
        let mut mesh = EntityMesh::default();
        mesh.health_label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                1.0,
                20.0,
                0.0,
                hearts::HeartColor::Normal,
            )),
            [1.0; 4],
            false,
        );
        let expected = sheet_uv((0, GUI_TOP), 317.0, 0.0);
        let hearts = &mesh.batches[Layer::Label as usize].vertices;
        assert!(hearts.iter().any(|v| v.extra[0] > 0.5 && v.uv == expected));
    }

    #[test]
    fn non_finite_positions_are_dropped() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            position: Vec3::splat(f32::NAN),
            ..player(SkinModel::Classic, true)
        });
        assert!(mesh.is_empty());
    }

    const HAT: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":32,"texture_height":32},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;

    fn hat(over_armour: bool, texture: u16) -> WornModel {
        let model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        WornModel {
            model: std::sync::Arc::new(model),
            texture,
            over_armour,
            replaces_helmet: false,
            phase: 0.0,
        }
    }

    fn top(mesh: &EntityMesh) -> f32 {
        mesh.positions().map(|p| p.y).fold(f32::MIN, f32::max)
    }

    #[test]
    fn the_cosmetic_band_sits_between_the_skin_slots_and_the_hd_cape_band() {
        let mut seen = std::collections::HashSet::new();
        for index in 0..COSMETIC_TEXTURES {
            let (x, y) = cosmetic_origin(index);
            assert!(x + COSMETIC_TEXTURE_SIZE <= SHEET_WIDTH);
            assert!(y + COSMETIC_TEXTURE_SIZE <= HD_CAPE_TOP);
            assert!(seen.insert((x, y)), "{index}");
        }
        for slot in 0..SKIN_SLOTS {
            let (_, y) = slot_origin(slot);
            assert!(y + SKIN_SIZE <= COSMETIC_TOP, "slot {slot}");
        }
    }

    #[test]
    fn a_worn_hat_rides_on_top_of_the_head_and_reads_the_cosmetic_band() {
        let mut bare = EntityMesh::default();
        bare.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 5));
        mesh.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.quad_count(), bare.quad_count() + 6);
        let rise = top(&mesh) - top(&bare);
        assert!((0.05..0.16).contains(&rise), "{rise}");
        let (_, y) = cosmetic_origin(5);
        assert_eq!(quads_in_rows(&mesh, y, COSMETIC_TEXTURE_SIZE), 6);
    }

    #[test]
    fn a_worn_hat_is_used_once() {
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 0));
        mesh.player(&player(SkinModel::Classic, true));
        let first = mesh.quad_count();
        mesh.player(&player(SkinModel::Classic, true));
        let mut bare = EntityMesh::default();
        bare.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.quad_count(), first + bare.quad_count());
    }

    #[test]
    fn with_the_setting_off_a_helmet_or_a_ghost_hides_the_hat() {
        let dressed = PlayerInstance {
            armour: suit(1, None),
            ..player(SkinModel::Classic, true)
        };
        let mut plain = EntityMesh::default();
        plain.player(&dressed);
        let mut covered = EntityMesh::default();
        covered.wear(hat(false, 0));
        covered.player(&dressed);
        assert_eq!(covered.quad_count(), plain.quad_count());
        let mut over = EntityMesh::default();
        over.wear(hat(true, 0));
        over.player(&dressed);
        assert_eq!(over.quad_count(), plain.quad_count() + 6);

        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(hat(false, 0));
        ghost.player(&player(SkinModel::Classic, true));
        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&player(SkinModel::Classic, true));
        assert_eq!(ghost.quad_count(), faint.quad_count());
    }

    fn helmeted() -> PlayerInstance {
        PlayerInstance {
            armour: suit(1, None),
            ..player(SkinModel::Classic, true)
        }
    }

    fn headless(mut player: PlayerInstance) -> PlayerInstance {
        player.armour[3] = None;
        player
    }

    fn replacing(over_armour: bool) -> WornModel {
        WornModel {
            replaces_helmet: true,
            ..hat(over_armour, 0)
        }
    }

    fn drawn(item: Option<WornModel>, player: &PlayerInstance) -> EntityMesh {
        let mut mesh = EntityMesh::default();
        if let Some(item) = item {
            mesh.wear(item);
        }
        mesh.player(player);
        mesh
    }

    fn same(a: &EntityMesh, b: &EntityMesh) -> bool {
        a.quad_count() == b.quad_count() && a.positions().zip(b.positions()).all(|(a, b)| a == b)
    }

    #[test]
    fn with_the_setting_on_a_hat_replaces_the_helmet_and_keeps_the_rest() {
        let mut leather = PlayerInstance {
            armour: suit(LEATHER_MATERIAL, Some(0x123456)),
            ..player(SkinModel::Classic, true)
        };
        if let Some(helmet) = &mut leather.armour[3] {
            helmet.enchanted = true;
        }
        let sneaking = PlayerInstance {
            pose: PlayerPose {
                sneaking: true,
                head_pitch: 25.0,
                head_yaw: 40.0,
                ..PlayerPose::default()
            },
            ..helmeted()
        };
        for wearer in [helmeted(), leather, sneaking] {
            let with_hat = drawn(Some(replacing(false)), &wearer);
            let bare_head = drawn(Some(replacing(false)), &headless(wearer));
            assert!(same(&with_hat, &bare_head));
            let armour_only = drawn(None, &headless(wearer));
            assert_eq!(with_hat.quad_count(), armour_only.quad_count() + 6);
        }
    }

    #[test]
    fn the_helmet_is_back_when_the_hat_is_hidden() {
        let plain = drawn(None, &helmeted());
        assert!(same(&drawn(Some(hat(false, 0)), &helmeted()), &plain));

        let model = sword();
        let crowned = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut blocked = EntityMesh::default();
        blocked.player_dressed(&helmeted(), None, Some(&crowned));
        let mut hidden = EntityMesh::default();
        hidden.wear(replacing(false));
        hidden.player_dressed(&helmeted(), None, Some(&crowned));
        assert!(same(&hidden, &blocked));

        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&helmeted());
        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(replacing(false));
        ghost.player(&helmeted());
        assert!(same(&ghost, &faint));

        let mut next = drawn(Some(replacing(false)), &helmeted());
        let first = next.quad_count();
        next.player(&helmeted());
        assert_eq!(next.quad_count() - first, plain.quad_count());
    }

    #[test]
    fn an_over_armour_hat_or_another_cosmetic_keeps_the_helmet() {
        let plain = drawn(None, &helmeted());
        let over = drawn(Some(replacing(true)), &helmeted());
        assert_eq!(over.quad_count(), plain.quad_count() + 6);
        let shoulder = WornModel {
            model: std::sync::Arc::new(
                CosmeticModel::parse(HAT.as_bytes(), Attach::Back, (32, 32)).unwrap(),
            ),
            ..replacing(false)
        };
        let back = drawn(Some(shoulder), &helmeted());
        assert_eq!(back.quad_count(), plain.quad_count() + 6);
    }

    fn halo(phase: f32) -> WornModel {
        let mut model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        model.animate_by_default(Animation::HALO);
        WornModel {
            model: std::sync::Arc::new(model),
            phase,
            replaces_helmet: true,
            ..hat(false, 0)
        }
    }

    #[test]
    fn an_animated_model_moves_glows_and_sparkles_and_loops() {
        let bare = drawn(None, &headless(helmeted()));
        let still = drawn(Some(replacing(false)), &headless(helmeted()));
        let moving = drawn(Some(halo(0.2)), &headless(helmeted()));
        assert!(moving.quad_count() > still.quad_count() + 12);
        assert!(!moving.batches[Layer::Aura as usize].vertices.is_empty());
        assert!(still.batches[Layer::Aura as usize].vertices.is_empty());
        assert!(same(
            &drawn(Some(halo(0.0)), &headless(helmeted())),
            &drawn(Some(halo(1.0)), &headless(helmeted()))
        ));
        assert!(!same(
            &drawn(Some(halo(0.2)), &headless(helmeted())),
            &drawn(Some(halo(0.3)), &headless(helmeted()))
        ));
        assert!(bare.batches[Layer::Aura as usize].vertices.is_empty());
    }

    #[test]
    fn sparks_are_small_bright_cubes() {
        let still = drawn(Some(replacing(false)), &headless(helmeted()));
        assert!(
            still.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );
        for step in 0..48 {
            let moving = drawn(Some(halo(step as f32 / 48.0)), &headless(helmeted()));
            let sparks = &moving.batches[Layer::Translucent as usize].vertices;
            assert!(!sparks.is_empty());
            assert!(sparks.len() <= usize::from(Animation::HALO.sparkles) * 6 * 4);
            for cube in sparks.chunks(6 * 4) {
                let first = Vec3::from(cube[0].pos);
                for vertex in cube {
                    let across = (Vec3::from(vertex.pos) - first).length();
                    assert!(across <= SPARKLE_EDGE * PIXEL * 1.8, "{across}");
                    assert!(vertex.color[..3].iter().all(|c| *c > 0.6));
                    assert!(vertex.color[3] > 0.1 && vertex.color[3] <= 1.0);
                    assert_eq!(vertex.extra[0], 0.0);
                }
            }
        }
    }

    #[test]
    fn a_glowing_model_ignores_the_light_of_the_world() {
        let lit = |lamp: f32| {
            let mut mesh = EntityMesh::default();
            mesh.set_lamp([lamp; 3]);
            let worn = halo(0.1);
            mesh.cosmetic_model(&worn, Mat4::IDENTITY, Mat3::IDENTITY, 0.0);
            mesh.batches[Layer::Model as usize].vertices[0].color
        };
        assert_eq!(lit(1.0), lit(0.1));
        assert!(lit(0.1)[0] > 0.5);
    }

    #[test]
    fn a_hidden_animated_model_leaves_nothing_behind() {
        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&helmeted());
        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(halo(0.3));
        ghost.player(&helmeted());
        assert!(same(&ghost, &faint));
        assert!(ghost.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(
            ghost.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );

        let model = sword();
        let crowned = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut blocked = EntityMesh::default();
        blocked.player_dressed(&helmeted(), None, Some(&crowned));
        let mut hidden = EntityMesh::default();
        hidden.wear(halo(0.3));
        hidden.player_dressed(&helmeted(), None, Some(&crowned));
        assert!(same(&hidden, &blocked));
        assert!(hidden.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(
            hidden.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );
    }

    #[test]
    fn a_worn_hat_follows_a_sneaking_head() {
        let sneaking = PlayerInstance {
            pose: PlayerPose {
                sneaking: true,
                ..PlayerPose::default()
            },
            ..player(SkinModel::Classic, true)
        };
        let mut bare = EntityMesh::default();
        bare.player(&sneaking);
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 0));
        mesh.player(&sneaking);
        let rise = top(&mesh) - top(&bare);
        assert!((0.05..0.16).contains(&rise), "{rise}");
    }

    #[test]
    fn a_worn_hat_stays_put_on_the_head_in_every_pose() {
        let on_head = |pose: PlayerPose, position: Vec3, body_yaw: f32| {
            let wearer = PlayerInstance {
                pose,
                position,
                body_yaw,
                ..player(SkinModel::Classic, true)
            };
            let mut bare = EntityMesh::default();
            bare.player(&wearer);
            let bare: Vec<Vec3> = bare.positions().collect();
            let mut mesh = EntityMesh::default();
            mesh.wear(hat(false, 0));
            mesh.player(&wearer);
            let feet = render_feet(position, pose.sneaking);
            let head = root_matrix(feet, body_yaw, pose.sneaking)
                * pose
                    .skeleton(SkinModel::Classic)
                    .joint(PartKind::Head)
                    .matrix();
            let to_head = head.inverse();
            mesh.positions()
                .filter(|corner| !bare.contains(corner))
                .map(|corner| to_head.transform_point3(corner))
                .collect::<Vec<Vec3>>()
        };
        let rest = on_head(PlayerPose::default(), Vec3::ZERO, 0.0);
        assert!(!rest.is_empty());
        for step in 0..300 {
            let t = step as f32;
            let pose = PlayerPose {
                head_yaw: (t * 0.7).sin() * 75.0,
                head_pitch: (t * 0.31).cos() * 90.0,
                limb_swing: t * 0.4,
                limb_amount: (t % 11.0) / 10.0,
                age: t,
                swing: (t % 7.0) / 7.0,
                sneaking: step % 3 == 0,
                sitting: step % 5 == 0,
                ..PlayerPose::default()
            };
            let moved = on_head(pose, Vec3::new(t * 0.1, 3.0, -t * 0.05), t * 17.0);
            assert_eq!(moved.len(), rest.len(), "step {step}");
            for (now, then) in moved.iter().zip(&rest) {
                assert!((*now - *then).length() < 2e-4, "step {step}: {now} {then}");
            }
        }
    }

    #[test]
    fn a_preview_draws_the_model_at_the_given_matrix() {
        let model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        let mut mesh = EntityMesh::default();
        let lift = Vec3::new(1.0, 2.0, 3.0);
        let worn = WornModel {
            model: std::sync::Arc::new(model),
            ..hat(false, 1)
        };
        mesh.cosmetic_model(&worn, Mat4::from_translation(lift), Mat3::IDENTITY, 0.0);
        assert_eq!(mesh.quad_count(), 6);
        let low = mesh.positions().fold(Vec3::splat(f32::MAX), Vec3::min);
        let high = mesh.positions().fold(Vec3::splat(f32::MIN), Vec3::max);
        assert!((low - (lift + Vec3::new(-0.25, -0.625, -0.25))).length() < 1e-4);
        assert!((high - (lift + Vec3::new(0.25, -0.5, 0.25))).length() < 1e-4);
    }

    fn noop_device() -> (wgpu::Device, GatedQueue) {
        noop_device_with(wgpu::Limits::default())
    }

    fn noop_device_with(required_limits: wgpu::Limits) -> (wgpu::Device, GatedQueue) {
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
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits,
            ..Default::default()
        }))
        .unwrap();
        (device, GatedQueue::new(queue, Default::default()))
    }

    fn read_back(device: &wgpu::Device, queue: &GatedQueue, from: &wgpu::Buffer) -> Vec<u8> {
        let to = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: from.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(from, 0, &to, 0, from.size());
        queue.raw().submit([encoder.finish()]);
        to.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        to.get_mapped_range(..).unwrap().to_vec()
    }

    /// The bytes the draws of each layer would read, in the order they are drawn.
    fn uploaded(device: &wgpu::Device, queue: &GatedQueue, geometry: &Geometry) -> Vec<Vec<u8>> {
        let arena = |slice: &Option<ArenaSlice>| {
            slice.as_ref().map(|s| {
                let bytes = read_back(device, queue, s.buffer());
                bytes[s.offset() as usize..].to_vec()
            })
        };
        let crowd =
            |buffer: &Option<wgpu::Buffer>| buffer.as_ref().map(|b| read_back(device, queue, b));
        let sources = [
            [arena(&geometry.own), arena(&geometry.own_boxes)],
            [crowd(&geometry.crowd), crowd(&geometry.crowd_boxes)],
        ];
        let mut start = 0;
        geometry
            .ends
            .iter()
            .map(|&end| {
                let mut layer = Vec::new();
                for draw in &geometry.draws[start..end] {
                    let bytes = sources[usize::from(draw.crowd)][usize::from(draw.boxes)]
                        .as_ref()
                        .unwrap();
                    let size = if draw.boxes { BOX_SIZE } else { VERTEX_SIZE };
                    let from = draw.first as usize * size;
                    let run = &bytes[from..from + draw.count as usize * size];
                    if draw.boxes {
                        let boxes: Vec<BoxInstance> = bytemuck::pod_collect_to_vec(run);
                        for vertices in boxes.iter().map(BoxInstance::vertices) {
                            layer.extend_from_slice(bytemuck::cast_slice(&vertices));
                        }
                    } else {
                        layer.extend_from_slice(run);
                    }
                }
                start = end;
                layer
            })
            .collect()
    }

    fn mobs(count: usize, turn: f32) -> Vec<crate::MobDraw<'static>> {
        (0..count)
            .map(|i| {
                let kind = if i % 2 == 0 {
                    crate::MobKind::Sheep
                } else {
                    crate::MobKind::Slime
                };
                let at = Vec3::new(i as f32, 64.0, 0.0);
                let mut mob = crate::MobInstance::new(kind, Default::default(), at);
                mob.body_yaw = turn + i as f32;
                crate::MobDraw::new(mob)
            })
            .collect()
    }

    fn crowd_frame(mesh: &mut EntityMesh, builder: &mut crate::MobCrowd, turn: f32) {
        mesh.clear();
        mesh.player(&player(SkinModel::Classic, true));
        builder.draw(mesh, &mobs(200, turn));
        mesh.player(&player(SkinModel::Slim, true));
    }

    fn expected(mesh: &EntityMesh) -> Vec<Vec<u8>> {
        (0..LAYERS)
            .map(|layer| bytemuck::cast_slice(&mesh.flattened(layer)).to_vec())
            .collect()
    }

    #[test]
    fn a_crowd_reaches_the_buffers_in_draw_order_while_two_frames_wait_to_be_written() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        queue.set_deferred(true);
        for round in 0..3 {
            // Two frames are built and encoded before the render thread writes either.
            let waiting = [0.0, 45.0].map(|turn| {
                crowd_frame(&mut mesh, &mut builder, turn + round as f32);
                let want = expected(&mesh);
                geometry.upload(&device, &queue, &mut arena, &mesh);
                arena.flush(&device, &queue);
                (
                    want,
                    geometry.clone(),
                    queue.take_deferred(Default::default()),
                )
            });
            // And a third is being built while they wait.
            crowd_frame(&mut mesh, &mut builder, 123.0);
            for (want, geometry, mut writes) in waiting {
                writes.apply(queue.raw());
                assert!(
                    uploaded(&device, &queue, &geometry) == want,
                    "round {round}"
                );
            }
        }
    }

    #[test]
    fn crowd_writes_still_waiting_are_applied_when_a_resize_flushes_the_queue() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        queue.set_deferred(true);
        crowd_frame(&mut mesh, &mut builder, 0.0);
        geometry.upload(&device, &queue, &mut arena, &mesh);
        arena.flush(&device, &queue);
        queue.flush_deferred();
        assert!(uploaded(&device, &queue, &geometry) == expected(&mesh));
    }

    #[test]
    fn a_crowd_larger_than_the_arena_starts_is_drawn_in_its_first_frame() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut mesh = EntityMesh::default();
        crate::MobCrowd::with_threads(2).draw(&mut mesh, &mobs(2000, 0.0));
        assert!(mesh.quad_count() * 4 * VERTEX_SIZE > 8 << 20);
        let quads = geometry.upload(&device, &queue, &mut arena, &mesh);
        assert!(quads > 0 && geometry.own.is_none());
        assert!(uploaded(&device, &queue, &geometry) == expected(&mesh));
    }

    #[test]
    fn a_crowd_beyond_the_largest_buffer_is_left_out_without_an_error() {
        let (device, queue) = noop_device_with(wgpu::Limits {
            max_buffer_size: 1 << 20,
            ..Default::default()
        });
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut mesh = EntityMesh::default();
        crate::MobCrowd::with_threads(2).draw(&mut mesh, &mobs(200, 0.0));
        assert!(mesh.quad_count() * 4 * VERTEX_SIZE > 1 << 20);
        assert_eq!(geometry.upload(&device, &queue, &mut arena, &mesh), 0);
        assert!(geometry.is_empty());
    }

    #[test]
    fn a_colour_takes_more_than_full_light_and_white_does_not() {
        let (top, _) = entity_lights(Vec3::Y);
        assert!((top - 1.37).abs() < 0.005, "{top}");
        let colour = tinted([0.5, 0.6, 0.9, 0.5], top);
        assert!((colour[0] - 0.5 * top).abs() < 1e-6, "{colour:?}");
        assert!((colour[1] - 0.6 * top).abs() < 1e-6, "{colour:?}");
        assert_eq!(colour[2..], [1.0, 0.5]);
        assert_eq!(tinted([1.0; 4], top), [1.0; 4]);
    }

    #[test]
    fn a_crowd_that_holds_things_costs_few_draws() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        for every in [1, 2, 12, usize::MAX] {
            let mut crowd = mobs(1000, 0.0);
            for mob in crowd.iter_mut().step_by(every) {
                mob.held = Some((held, crate::mob_model::Grip::Block));
            }
            let mut mesh = EntityMesh::with_box_instances();
            crate::MobCrowd::with_threads(4).draw(&mut mesh, &crowd);
            for _ in 0..30 {
                mesh.player_held(&player(SkinModel::Classic, true), Some(&held));
            }
            let mut geometry = Geometry::default();
            geometry.upload(&device, &queue, &mut arena, &mesh);
            arena.flush(&device, &queue);
            let draws = geometry.draws.len();
            assert!(draws < 200, "one in {every} armed: {draws} draws");
        }
    }

    #[test]
    fn an_empty_frame_after_a_crowd_draws_nothing() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        crowd_frame(&mut mesh, &mut builder, 0.0);
        geometry.upload(&device, &queue, &mut arena, &mesh);
        mesh.clear();
        assert!(mesh.is_empty());
        assert_eq!(geometry.upload(&device, &queue, &mut arena, &mesh), 0);
        assert!(geometry.is_empty());
        let mut unseen = mobs(100, 0.0);
        unseen
            .iter_mut()
            .for_each(|mob| mob.mob.look.invisible = true);
        builder.draw(&mut mesh, &unseen);
        assert!(mesh.is_empty());
        assert_eq!(geometry.upload(&device, &queue, &mut arena, &mesh), 0);
        assert!(geometry.is_empty());
    }
}
