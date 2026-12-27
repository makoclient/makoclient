//! v774 entity pass: mob and player models drawn from a 2048x3072 sheet of
//! 128x128 texture cells. Vertex colors carry directional shading, brightness
//! and the hurt tint, so the shader stays a plain textured-quad pass.

use std::sync::Arc;
pub(crate) mod glow;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{HELD_ATLAS, HeldTexture};
use wgpu::util::DeviceExt;

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, VIEW_UNIFORM_SIZE};
use crate::player_model::entity_shade;
use crate::queue_gate::GatedQueue;

use super::end_crystal::BeamVertex;
use super::glint_sprites::{GlintSprites, SpritePlace};
use super::mob_models::MobQuad;
use super::starfield::{SurfaceVertex, surface};
use crate::daylight::Lighting;

/// Sheet width in texels.
pub const SHEET_SIZE: u32 = 2048;
/// Sheet height in texels: 24 rows of cells, grown from 16 when the zombie villager layers,
/// the extra default skins and the passive mob region no longer fitted.
pub const SHEET_HEIGHT: u32 = 3072;
pub const CELL_SIZE: u32 = 128;
pub const SHEET_SLOTS: u16 = (SHEET_SIZE / CELL_SIZE) as u16 * (SHEET_HEIGHT / CELL_SIZE) as u16;

const VERTEX_SIZE: usize = std::mem::size_of::<EntityVertex>();

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct EntityVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    /// The light on a hurt entity, which its hit colour is dimmed by, and 255; on a flashing TNT
    /// the light and [`WHITE_MARK`]; else all 0.
    pub hurt: [u8; 4],
}

fn cell_origin(slot: u16) -> [u32; 2] {
    let columns = SHEET_SIZE / CELL_SIZE;
    let slot = u32::from(slot) % u32::from(SHEET_SLOTS);
    [slot % columns * CELL_SIZE, slot / columns * CELL_SIZE]
}

pub fn sheet_uv(slot: u16, tex_size: [u32; 2], uv: [f32; 2]) -> [f32; 2] {
    let [ox, oy] = cell_origin(slot);
    [
        (ox as f32 + uv[0] * tex_size[0] as f32) / SHEET_SIZE as f32,
        (oy as f32 + uv[1] * tex_size[1] as f32) / SHEET_HEIGHT as f32,
    ]
}

/// The shade of a face under the entity pass's two lamps. In the Nether the second one shines from
/// below: tops are 0.87 to 0.89 of the overworld's there and the sides the same (a pot's lid, a
/// skull, a bed and a shulker box of `1.21.11-dimension-block-entities`, run 52142095607).
fn lamps(normal: Vec3, nether: bool) -> f32 {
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

fn vertex_color(shade: f32, brightness: f32, tint: [f32; 3], alpha: f32) -> [f32; 4] {
    let shade = shade * brightness;
    [shade * tint[0], shade * tint[1], shade * tint[2], alpha]
}

/// How much of an invisible entity's body its own team and spectators see: 0.145 to 0.167 where a
/// zombie's legs stand before a plain floor, next to a visible one (`1.21.11-shots-invisible`,
/// `16_team_names`).
const SEE_THROUGH: f32 = 0.15;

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
const ITEM_GLINT_SCALE: f32 = 8.0;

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

#[derive(Debug, Default)]
pub struct EntityMeshV774 {
    vertices: Vec<EntityVertex>,
    indices: Vec<u32>,
    translucent_vertices: Vec<EntityVertex>,
    translucent_indices: Vec<u32>,
    layer_vertices: Vec<EntityVertex>,
    layer_indices: Vec<u32>,
    see_through_vertices: Vec<EntityVertex>,
    see_through_indices: Vec<u32>,
    worn_vertices: Vec<EntityVertex>,
    worn_indices: Vec<u32>,
    glint_vertices: Vec<EntityVertex>,
    glint_indices: Vec<u32>,
    charge_vertices: Vec<EntityVertex>,
    charge_indices: Vec<u32>,
    mask_vertices: Vec<EntityVertex>,
    mask_indices: Vec<u32>,
    starfield: Vec<SurfaceVertex>,
    glint: Glint,
    sprites: Arc<GlintSprites>,
    origin: IVec3,
    light_tint: Option<[f32; 3]>,
    lighting: Option<Lighting>,
    nether: bool,
    shadows_hidden: bool,
    glow: glow::GlowMesh,
}

impl EntityMeshV774 {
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

    /// The colour of the light the next quads are lit with, on top of their brightness (the warm
    /// tint of block light); `None` is white. Glowing layers ignore it.
    /// Whether the world is lit by the Nether's lamps.
    pub fn set_nether(&mut self, nether: bool) {
        self.nether = nether;
    }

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
        self.vertices.clear();
        self.indices.clear();
        self.translucent_vertices.clear();
        self.translucent_indices.clear();
        self.layer_vertices.clear();
        self.layer_indices.clear();
        self.see_through_vertices.clear();
        self.see_through_indices.clear();
        self.worn_vertices.clear();
        self.worn_indices.clear();
        self.glint_vertices.clear();
        self.glint_indices.clear();
        self.charge_vertices.clear();
        self.charge_indices.clear();
        self.mask_vertices.clear();
        self.mask_indices.clear();
        self.starfield.clear();
        self.glow.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
            && self.translucent_indices.is_empty()
            && self.layer_indices.is_empty()
            && self.see_through_indices.is_empty()
            && self.worn_indices.is_empty()
            && self.glint_indices.is_empty()
            && self.charge_indices.is_empty()
            && self.mask_indices.is_empty()
            && self.glow.indices.is_empty()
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
            let base = self.glint_vertices.len() as u32;
            for (corner, texel) in quad.corners.iter().zip(quad.uvs) {
                self.glint_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: uv(texel),
                    color: [origin[0], origin[1], self.glint.strength, 1.0],
                    hurt: [0; 4],
                });
            }
            self.glint_indices.extend_from_slice(&[
                base,
                base + 3,
                base + 2,
                base,
                base + 2,
                base + 1,
            ]);
        }
    }

    /// The charge around a creeper, half of its texture added onto what is behind it, front and
    /// back faces alike and as bright by night. `shift` moves the texture, in textures.
    /// Measured over a blue wall in `1.21.11-shots-charge/06_charge` (oracle run 52144153204): a
    /// texel of (0, 76, 156) adds (1, 39, 79).
    pub fn push_charge(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], shift: f32) {
        let [ox, oy] = cell_origin(slot);
        let origin_and_size = [
            ox as f32 / SHEET_SIZE as f32,
            oy as f32 / SHEET_HEIGHT as f32,
            tex_size[0] as f32 / SHEET_SIZE as f32,
            tex_size[1] as f32 / SHEET_HEIGHT as f32,
        ];
        for quad in quads {
            if !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let base = self.charge_vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.charge_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: uv.map(|c| c + shift),
                    color: origin_and_size,
                    hurt: [0; 4],
                });
            }
            self.charge_indices
                .extend([0, 3, 2, 0, 2, 1].map(|corner| base + corner));
        }
    }

    /// A face that is never seen but keeps the translucent world behind it from being drawn:
    /// the water inside a boat's hull.
    pub fn push_water_mask(&mut self, corners: [Vec3; 4]) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        let base = self.mask_vertices.len() as u32;
        self.mask_vertices
            .extend(corners.map(|corner| EntityVertex {
                pos: corner.to_array(),
                uv: [0.0; 2],
                color: [0.0; 4],
                hurt: [0; 4],
            }));
        self.mask_indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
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
        [
            &self.indices,
            &self.worn_indices,
            &self.see_through_indices,
            &self.translucent_indices,
            &self.layer_indices,
        ]
        .map(Vec::len)
        .iter()
        .sum::<usize>()
            / 6
    }

    /// Between two calls, what is pushed is something an entity wears or holds. That is drawn after
    /// the see-through bodies, which hide whatever of it is behind (`1.21.11-shots-invisible`,
    /// `39_team_behind`); the other bodies are drawn before and show through.
    pub fn toggle_worn(&mut self) {
        std::mem::swap(&mut self.vertices, &mut self.worn_vertices);
        std::mem::swap(&mut self.indices, &mut self.worn_indices);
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
        let light = self.light_tint.unwrap_or([1.0; 3]);
        let tint = [tint[0] * light[0], tint[1] * light[1], tint[2] * light[2]];
        let hurt = if hurt {
            hurt_mark(brightness, light)
        } else {
            [0; 4]
        };
        for quad in quads {
            if quad.overlay != overlay || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let color = vertex_color(lamps(quad.normal, self.nether), brightness, tint, alpha);
            let (vertices, indices) = if quad.translucent {
                (
                    &mut self.translucent_vertices,
                    &mut self.translucent_indices,
                )
            } else {
                (&mut self.vertices, &mut self.indices)
            };
            let base = vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color,
                    hurt,
                });
            }
            indices.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
        }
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
        let light = self.light_tint.unwrap_or([1.0; 3]);
        for quad in quads {
            if quad.overlay || quad.translucent || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let color = vertex_color(
                lamps(quad.normal, self.nether),
                brightness,
                light,
                SEE_THROUGH,
            );
            let base = self.see_through_vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.see_through_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color,
                    hurt: [0; 4],
                });
            }
            self.see_through_indices
                .extend([0, 3, 2, 0, 2, 1].map(|corner| base + corner));
        }
    }

    /// Quads blended in the given order over what is behind them, seen from both sides. One that is
    /// behind an earlier one does not show there (the passing elder guardian).
    pub fn push_layers(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], alpha: f32) {
        for quad in quads {
            if !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let color = vertex_color(
                lamps(quad.normal, self.nether),
                1.0,
                [1.0; 3],
                LAYER_ALPHA + alpha,
            );
            let base = self.layer_vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.layer_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color,
                    hurt: [0; 4],
                });
            }
            self.layer_indices
                .extend([0, 3, 2, 0, 2, 1].map(|corner| base + corner));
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
        let mark = if white {
            let [r, g, b, _] = hurt_mark(1.0, light);
            [r, g, b, WHITE_MARK]
        } else {
            [0; 4]
        };
        for quad in quads {
            let shade = lamps(quad.normal, self.nether);
            let color = light.map(|c| c * shade);
            self.push_corners(quad, slot, tex_size, [color; 4], mark);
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
        self.push_corners(quad, slot, tex_size, colors, [0; 4]);
    }

    fn push_corners(
        &mut self,
        quad: &MobQuad,
        slot: u16,
        tex_size: [u32; 2],
        colors: [[f32; 3]; 4],
        hurt: [u8; 4],
    ) {
        if !quad.corners.iter().all(|c| c.is_finite()) {
            return;
        }
        let base = self.vertices.len() as u32;
        for ((corner, uv), color) in quad.corners.iter().zip(quad.uvs).zip(colors) {
            let [r, g, b] = color;
            self.vertices.push(EntityVertex {
                pos: corner.to_array(),
                uv: sheet_uv(slot, tex_size, uv),
                color: [r, g, b, 1.0],
                hurt,
            });
        }
        self.indices
            .extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
    }

    /// Quads drawn in one colour without face shading (a beacon beam); an
    /// alpha under one is blended over what is behind them, back faces left out.
    pub fn push_flat(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], color: [f32; 4]) {
        let (vertices, indices) = if color[3] < 1.0 {
            (
                &mut self.translucent_vertices,
                &mut self.translucent_indices,
            )
        } else {
            (&mut self.vertices, &mut self.indices)
        };
        for quad in quads {
            if !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let base = vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color,
                    hurt: [0; 4],
                });
            }
            indices.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
        }
    }

    /// An end crystal's beam: unshaded triangles, each corner with its own brightness.
    pub fn push_beam(&mut self, triangles: &[[BeamVertex; 3]], slot: u16, tex_size: [u32; 2]) {
        self.without_outline(|mesh| {
            for triangle in triangles {
                if !triangle.iter().all(|v| v.pos.is_finite()) {
                    continue;
                }
                let base = mesh.vertices.len() as u32;
                for v in triangle {
                    mesh.vertices.push(EntityVertex {
                        pos: v.pos.to_array(),
                        uv: sheet_uv(slot, tex_size, v.uv),
                        color: [v.shade, v.shade, v.shade, 1.0],
                        hurt: [0; 4],
                    });
                }
                mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
            }
        });
    }

    /// A glowing layer (the eyes of a spider, enderman or phantom): the model's base quads again
    /// with `slot`, at full brightness and without face shading or the hurt flash. They share the
    /// base geometry, which the pass's less-or-equal depth test lets through; the texture is
    /// transparent but for the eyes.
    pub fn push_emissive(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2]) {
        for quad in quads {
            if quad.overlay || quad.translucent || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let base = self.vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color: [1.0; 4],
                    hurt: [0; 4],
                });
            }
            self.indices
                .extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
        }
    }

    /// A glowing layer drawn at `alpha` (the warden's pulsing spots and heart): the model's base
    /// quads again with `slot`, blended over what is behind them, at full brightness.
    pub fn push_glow(&mut self, quads: &[MobQuad], slot: u16, tex_size: [u32; 2], alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        for quad in quads {
            if quad.overlay || quad.translucent || !quad.corners.iter().all(|c| c.is_finite()) {
                continue;
            }
            let base = self.translucent_vertices.len() as u32;
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                self.translucent_vertices.push(EntityVertex {
                    pos: corner.to_array(),
                    uv: sheet_uv(slot, tex_size, uv),
                    color: [1.0, 1.0, 1.0, alpha.min(1.0)],
                    hurt: [0; 4],
                });
            }
            self.translucent_indices.extend_from_slice(&[
                base,
                base + 3,
                base + 2,
                base,
                base + 2,
                base + 1,
            ]);
        }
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

    fn prepare(&mut self, arena: &mut FrameArena, verts: &[EntityVertex], idx: &[u32]) {
        *self = Self::EMPTY;
        if idx.is_empty() {
            return;
        }
        let vertices = arena.reserve((verts.len() * VERTEX_SIZE) as u64);
        let indices = arena.reserve((idx.len() * 4) as u64);
        let (Some(vertices), Some(indices)) = (vertices, indices) else {
            return;
        };
        arena.write(&vertices, 0, bytemuck::cast_slice(verts));
        arena.write(&indices, 0, bytemuck::cast_slice(idx));
        self.vertices = Some(vertices);
        self.indices = Some(indices);
        self.index_count = idx.len() as u32;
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

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    see_through: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    hand: wgpu::RenderPipeline,
    glint: wgpu::RenderPipeline,
    charge: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
}

pub struct EntitiesV774 {
    pipelines: Deferred<Pipelines>,
    mask: Batch,
    sheet: wgpu::Texture,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    hand_bind_group: wgpu::BindGroup,
    gui_bind_group: wgpu::BindGroup,
    fog: wgpu::Buffer,
    world: Batch,
    see_through: Batch,
    worn: Batch,
    translucent: Batch,
    layers: Batch,
    glint: Batch,
    charge: Batch,
    hand_glint: Batch,
    hand: Batch,
    gui: Batch,
    glowing: Batch,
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
        let gui_bind_group = bind(Slot::GuiV774, &hand_fog);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("v774 entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("entities.wgsl"));
                let pipeline = |cull_mode: Option<wgpu::Face>,
                                depth_write: bool,
                                fragment: &'static str,
                                blend: wgpu::BlendState,
                                write_mask: wgpu::ColorWrites| {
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
                                    0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Unorm8x4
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
                    opaque: pipeline(None, true, "fs_main", alpha, all),
                    see_through: pipeline(Some(wgpu::Face::Back), true, "fs_main", alpha, all),
                    translucent: pipeline(Some(wgpu::Face::Back), false, "fs_main", alpha, all),
                    hand: pipeline(None, true, "fs_main", alpha, all),
                    glint: pipeline(None, false, "fs_glint", adding, all),
                    charge: pipeline(None, false, "fs_charge", adding, all),
                    mask: pipeline(None, true, "fs_mask", alpha, wgpu::ColorWrites::empty()),
                }
            })
        };
        Self {
            pipelines,
            mask: Batch::EMPTY,
            glint: Batch::EMPTY,
            charge: Batch::EMPTY,
            hand_glint: Batch::EMPTY,
            sheet,
            layout,
            bind_group,
            hand_bind_group,
            gui_bind_group,
            fog,
            world: Batch::EMPTY,
            see_through: Batch::EMPTY,
            worn: Batch::EMPTY,
            translucent: Batch::EMPTY,
            layers: Batch::EMPTY,
            hand: Batch::EMPTY,
            gui: Batch::EMPTY,
            glowing: Batch::EMPTY,
        }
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
        self.see_through = Batch::EMPTY;
        self.worn = Batch::EMPTY;
        self.translucent = Batch::EMPTY;
        self.layers = Batch::EMPTY;
        self.glint = Batch::EMPTY;
        self.charge = Batch::EMPTY;
        self.mask = Batch::EMPTY;
        self.glowing = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(
            Slot::EntitiesV774,
            view_proj,
            uniforms.offset(mesh.origin()),
        );
        self.world.prepare(arena, &mesh.vertices, &mesh.indices);
        self.glowing = mesh.glow.batch(arena);
        self.see_through
            .prepare(arena, &mesh.see_through_vertices, &mesh.see_through_indices);
        self.worn
            .prepare(arena, &mesh.worn_vertices, &mesh.worn_indices);
        self.translucent
            .prepare(arena, &mesh.translucent_vertices, &mesh.translucent_indices);
        self.layers
            .prepare(arena, &mesh.layer_vertices, &mesh.layer_indices);
        self.glint
            .prepare(arena, &mesh.glint_vertices, &mesh.glint_indices);
        self.charge
            .prepare(arena, &mesh.charge_vertices, &mesh.charge_indices);
        self.mask
            .prepare(arena, &mesh.mask_vertices, &mesh.mask_indices);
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
        self.hand_glint = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(Slot::HandV774, projection, Vec3::ZERO);
        self.hand.prepare(arena, &mesh.vertices, &mesh.indices);
        self.hand_glint
            .prepare(arena, &mesh.glint_vertices, &mesh.glint_indices);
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
        self.gui = Batch::EMPTY;
        if mesh.is_empty() {
            return;
        }
        uniforms.set_view(Slot::GuiV774, view_proj, Vec3::ZERO);
        self.gui.prepare(arena, &mesh.vertices, &mesh.indices);
    }

    pub fn has_gui(&self) -> bool {
        self.gui.index_count > 0
    }

    pub fn draw_gui(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.gui.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipelines.hand);
        pass.set_bind_group(0, &self.gui_bind_group, &[]);
        self.gui.draw(pass);
    }

    pub fn has_hand(&self) -> bool {
        self.hand.index_count > 0
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.world.index_count == 0
            && self.see_through.index_count == 0
            && self.worn.index_count == 0
            && self.translucent.index_count == 0
            && self.layers.index_count == 0
            && self.glint.index_count == 0
            && self.charge.index_count == 0
        {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        if self.world.index_count > 0 {
            pass.set_pipeline(&self.pipelines.opaque);
            self.world.draw(pass);
        }
        if self.see_through.index_count > 0 {
            pass.set_pipeline(&self.pipelines.see_through);
            self.see_through.draw(pass);
        }
        if self.worn.index_count > 0 {
            pass.set_pipeline(&self.pipelines.opaque);
            self.worn.draw(pass);
        }
        if self.translucent.index_count > 0 {
            pass.set_pipeline(&self.pipelines.translucent);
            self.translucent.draw(pass);
        }
        if self.glint.index_count > 0 {
            pass.set_pipeline(&self.pipelines.glint);
            self.glint.draw(pass);
        }
        if self.charge.index_count > 0 {
            pass.set_pipeline(&self.pipelines.charge);
            self.charge.draw(pass);
        }
        // After the glints: they lie on the depth of their models, which these would cover.
        if self.layers.index_count > 0 {
            pass.set_pipeline(&self.pipelines.opaque);
            self.layers.draw(pass);
        }
    }

    /// Lays the hull masks into the depth buffer. After everything opaque and before the
    /// translucent world, so only that is held back.
    pub fn draw_water_masks(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.mask.index_count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_pipeline(&self.pipelines.mask);
        self.mask.draw(pass);
    }

    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.hand.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipelines.hand);
        pass.set_bind_group(0, &self.hand_bind_group, &[]);
        self.hand.draw(pass);
        if self.hand_glint.index_count > 0 {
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

    /// The clock, the speed option and the translation of the real client's glint matrix.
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
        assert_eq!(mesh.glint_indices.len(), 6);
        mesh.clear();
        mesh.set_glint(GlintClock::new(1.0, 0.5), 0.0);
        mesh.push_item_glint(&[quad(0.0)], &[], 7);
        assert!(mesh.is_empty());
    }

    /// Quad coordinates run 0 to 1 over their texture: a 16 texel item covers 16 atlas texels of
    /// glint, and an armour layer 0.16 of a tile.
    #[test]
    fn a_charge_repeats_its_texture_and_stays_out_of_the_other_batches() {
        let mut mesh = EntityMeshV774::default();
        assert!(mesh.is_empty());
        let mut bad = quad(0.0);
        bad.corners[0].x = f32::NAN;
        mesh.push_charge(&[quad(0.0), bad], 17, [64, 32], 0.9);
        assert_eq!(
            (mesh.charge_vertices.len(), mesh.charge_indices.len()),
            (4, 6)
        );
        assert!(!mesh.is_empty() && mesh.quad_count() == 0);
        let [x, y] = sheet_uv(17, [64, 32], [0.0, 0.0]);
        let vertex = mesh.charge_vertices[0];
        assert_eq!(vertex.color[..2], [x, y]);
        assert_eq!(vertex.uv, quad(0.0).uvs[0].map(|c| c + 0.9));
        mesh.clear();
        assert!(mesh.is_empty());
    }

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
        assert!(pass.world.index_count > 0);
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
    fn a_tint_multiplies_each_channel() {
        let plain = vertex_color(1.0, 1.0, [1.0; 3], 1.0);
        let dyed = vertex_color(1.0, 1.0, [0.5, 0.25, 1.0], 1.0);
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
        assert_eq!(mesh.quad_count(), 30);
        assert_eq!(mesh.vertices().len(), 24 * 4);
    }
}
