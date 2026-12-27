use std::f32::consts::{PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use std::sync::Mutex;

use mako_assets::{
    Image, SheetRect, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH, TileSheet, UnicodeFont, tile_banner_rect,
};
use mako_world::item_data::PLAYER_SKULL;
use mako_world::light::light_tables;
use mako_world::tiles::{STANDING_BANNER, STANDING_SIGN, WALL_BANNER, WALL_SIGN};
use mako_world::{BlockState, TileData, TileKind, World, tiles::lid_rotation};

use crate::player_model::entity_shade;
use crate::sign_text::{self, SignFont, SignGlyphs};
use crate::tile_glow::{Beam, Portal};

const SIGN_SCALE: f32 = 0.666_666_7;
// One sign pixel is 1/64 of the board scale: measured against the real client, 1/60 drew the text 7 % too big.
const TEXT_SCALE: f32 = 0.015_625 * SIGN_SCALE;
const BEAM_TOP: i32 = 256;
const PIG: u8 = 90;
const SPAWNER_MOB_SCALE: f32 = 0.4375;
const SPAWNER_LIFT: f32 = 0.4;
const SPAWNER_TILT: f32 = -30.0;
const SWING_PERIOD: f32 = 100.0;
const SWING_REST: f32 = -0.0125;
const SWING_REACH: f32 = 0.01;
const CLOTH_PIVOT: Vec3 = Vec3::new(0.0, -2.0, 0.0);
pub(crate) const SHEET_W: f32 = TILE_SHEET_WIDTH as f32;
pub(crate) const SHEET_H: f32 = TILE_SHEET_HEIGHT as f32;
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TileVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub light: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BannerCloth {
    pub at: [i32; 3],
    pub model: Mat4,
    pub base: u8,
    pub texture: Option<SheetRect>,
    pub light: [f32; 2],
}

#[derive(Debug, Default)]
pub struct StaticMesh {
    /// The integer block the vertices and the matrices in `banners` and
    /// `heads` are relative to. The positions in `books`, `spawners` and
    /// `heads` (`at`) stay absolute block positions.
    pub origin: IVec3,
    pub opaque: Vec<TileVertex>,
    pub beams: Vec<Beam>,
    pub portals: Vec<Portal>,
    pub books: Vec<[i32; 3]>,
    pub spawners: Vec<([i32; 3], u8)>,
    pub banners: Vec<BannerCloth>,
    pub heads: Vec<([i32; 3], Mat4)>,
    pub beacons: usize,
}

impl StaticMesh {
    pub fn clear(&mut self) {
        self.beacons = 0;
        self.opaque.clear();
        self.beams.clear();
        self.portals.clear();
        self.books.clear();
        self.spawners.clear();
        self.banners.clear();
        self.heads.clear();
    }
}

/// Map colours of the dyes, which banners use, not the brighter ones of fireworks.
const DYE_RGB: [u32; 16] = [
    0x191919, 0x993333, 0x667F33, 0x664C33, 0x334CB2, 0x7F3FB2, 0x4C7F99, 0x999999, 0x4C4C4C,
    0xF27FA5, 0x7FCC19, 0xE5E533, 0x6699D8, 0xB24CD8, 0xD87F33, 0xFFFFFF,
];

const GLASS_RGB: [[f32; 3]; 16] = [
    [1.0, 1.0, 1.0],
    [0.85, 0.5, 0.2],
    [0.7, 0.3, 0.85],
    [0.4, 0.6, 0.85],
    [0.9, 0.9, 0.2],
    [0.5, 0.8, 0.1],
    [0.95, 0.5, 0.65],
    [0.3, 0.3, 0.3],
    [0.6, 0.6, 0.6],
    [0.3, 0.5, 0.6],
    [0.5, 0.25, 0.7],
    [0.2, 0.3, 0.7],
    [0.4, 0.3, 0.2],
    [0.4, 0.5, 0.2],
    [0.6, 0.2, 0.2],
    [0.1, 0.1, 0.1],
];

const PATTERN_FILES: [(&str, &str); 39] = [
    ("b", "base"),
    ("bs", "stripe_bottom"),
    ("ts", "stripe_top"),
    ("ls", "stripe_left"),
    ("rs", "stripe_right"),
    ("cs", "stripe_center"),
    ("ms", "stripe_middle"),
    ("drs", "stripe_downright"),
    ("dls", "stripe_downleft"),
    ("ss", "small_stripes"),
    ("cr", "cross"),
    ("sc", "straight_cross"),
    ("bt", "triangle_bottom"),
    ("tt", "triangle_top"),
    ("bts", "triangles_bottom"),
    ("tts", "triangles_top"),
    ("ld", "diagonal_left"),
    ("rd", "diagonal_up_right"),
    ("lud", "diagonal_up_left"),
    ("rud", "diagonal_right"),
    ("mc", "circle"),
    ("mr", "rhombus"),
    ("vh", "half_vertical"),
    ("hh", "half_horizontal"),
    ("vhr", "half_vertical_right"),
    ("hhb", "half_horizontal_bottom"),
    ("bl", "square_bottom_left"),
    ("br", "square_bottom_right"),
    ("tl", "square_top_left"),
    ("tr", "square_top_right"),
    ("bo", "border"),
    ("cbo", "curly_border"),
    ("bri", "bricks"),
    ("gra", "gradient"),
    ("gru", "gradient_up"),
    ("cre", "creeper"),
    ("sku", "skull"),
    ("flo", "flower"),
    ("moj", "mojang"),
];

const MOB_NAMES: [(&str, u8); 32] = [
    ("Creeper", 50),
    ("Skeleton", 51),
    ("Spider", 52),
    ("Giant", 53),
    ("Zombie", 54),
    ("Slime", 55),
    ("Ghast", 56),
    ("PigZombie", 57),
    ("Enderman", 58),
    ("CaveSpider", 59),
    ("Silverfish", 60),
    ("Blaze", 61),
    ("LavaSlime", 62),
    ("EnderDragon", 63),
    ("WitherBoss", 64),
    ("Bat", 65),
    ("Witch", 66),
    ("Endermite", 67),
    ("Guardian", 68),
    ("Pig", 90),
    ("Sheep", 91),
    ("Cow", 92),
    ("Chicken", 93),
    ("Squid", 94),
    ("Wolf", 95),
    ("MushroomCow", 96),
    ("SnowMan", 97),
    ("Ozelot", 98),
    ("VillagerGolem", 99),
    ("EntityHorse", 100),
    ("Rabbit", 101),
    ("Villager", 120),
];

pub fn mob_id(name: &str) -> u8 {
    MOB_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(PIG, |(_, id)| *id)
}

/// How the client hangs a small mob into a spawner, from the middle of the floor of the block.
pub fn spawner_cage(degrees: f32) -> Mat4 {
    Mat4::from_translation(Vec3::Y * SPAWNER_LIFT)
        * Mat4::from_rotation_y(degrees.to_radians())
        * Mat4::from_rotation_x(SPAWNER_TILT.to_radians())
        * Mat4::from_translation(Vec3::NEG_Y * SPAWNER_LIFT)
        * Mat4::from_scale(Vec3::splat(SPAWNER_MOB_SCALE))
}

pub fn spawner_transform(at: [i32; 3], degrees: f32) -> Mat4 {
    let floor = IVec3::from_array(at).as_vec3() + Vec3::new(0.5, 0.0, 0.5);
    Mat4::from_translation(floor) * spawner_cage(degrees)
}

pub fn banner_swing(at: [i32; 3], time: f32) -> f32 {
    let seed = at[0]
        .wrapping_mul(7)
        .wrapping_add(at[1].wrapping_mul(9))
        .wrapping_add(at[2].wrapping_mul(13))
        .rem_euclid(SWING_PERIOD as i32) as f32;
    let phase = (seed + time).rem_euclid(SWING_PERIOD) / SWING_PERIOD;
    (SWING_REST + SWING_REACH * (phase * TAU).cos()) * PI
}

pub fn pattern_file(code: &str) -> Option<&'static str> {
    PATTERN_FILES
        .iter()
        .find(|(short, _)| *short == code)
        .map(|(_, file)| *file)
}

/// The colour of a banner dye, numbered as banners and dye items number them (0 black, 15 white).
pub fn dye_color(index: u8) -> [f32; 3] {
    let rgb = DYE_RGB[usize::from(index & 15)];
    [
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamSegment {
    pub from: i32,
    pub to: i32,
    pub color: [f32; 3],
}

const BEACON_BASE_BLOCKS: [u16; 4] = [41, 42, 57, 133];
const BEACON_MAX_LEVELS: i32 = 4;
const STAINED_GLASS: u16 = 95;
const STAINED_PANE: u16 = 160;
const BEDROCK: u16 = 7;

pub fn beacon_levels(world: &World, at: [i32; 3]) -> u8 {
    let mut levels = 0;
    for level in 1..=BEACON_MAX_LEVELS {
        let y = at[1] - level;
        if y < 0 {
            break;
        }
        let complete = (at[0] - level..=at[0] + level).all(|x| {
            (at[2] - level..=at[2] + level)
                .all(|z| BEACON_BASE_BLOCKS.contains(&world.block(x, y, z).id()))
        });
        if !complete {
            break;
        }
        levels = level;
    }
    levels as u8
}

/// The first segment starts in the beacon itself. Empty if something blocks the beam.
pub fn beam_segments(world: &World, at: [i32; 3]) -> Vec<BeamSegment> {
    let tables = light_tables();
    let mut segments = vec![BeamSegment {
        from: at[1],
        to: at[1] + 1,
        color: GLASS_RGB[0],
    }];
    let mut tinted = false;
    for y in at[1] + 1..BEAM_TOP {
        let state = world.block(at[0], y, at[2]);
        let id = state.id();
        let last = segments.len() - 1;
        let beam = &mut segments[last];
        if matches!(id, STAINED_GLASS | STAINED_PANE) {
            let glass = GLASS_RGB[usize::from(state.meta() & 15)];
            let color = if tinted {
                std::array::from_fn(|i| (beam.color[i] + glass[i]) / 2.0)
            } else {
                glass
            };
            tinted = true;
            if color != beam.color {
                segments.push(BeamSegment {
                    from: y,
                    to: y + 1,
                    color,
                });
                continue;
            }
        } else if id != BEDROCK && tables.opacity(state) >= 15 {
            return Vec::new();
        }
        beam.to = y + 1;
    }
    segments
}

struct Painter<'a> {
    out: &'a mut Vec<TileVertex>,
    light: [f32; 2],
    tint: [f32; 4],
    sheet: SheetRect,
}

impl Painter<'_> {
    fn uv(&self, u: f32, v: f32) -> [f32; 2] {
        [
            (self.sheet.x as f32 + u) / SHEET_W,
            (self.sheet.y as f32 + v) / SHEET_H,
        ]
    }

    fn face(&mut self, corners: [Vec3; 4], uvs: [[f32; 2]; 4], shade: f32) {
        let color = [
            self.tint[0] * shade,
            self.tint[1] * shade,
            self.tint[2] * shade,
            self.tint[3],
        ];
        for index in [0, 1, 2, 0, 2, 3] {
            self.out.push(TileVertex {
                position: corners[index].to_array(),
                uv: uvs[index],
                color,
                light: self.light,
            });
        }
    }

    fn region(
        &mut self,
        matrix: &Mat4,
        corners: [Vec3; 4],
        rect: (f32, f32, f32, f32),
        centre: Vec3,
    ) {
        let (u, v, w, h) = rect;
        let uvs = [
            self.uv(u, v),
            self.uv(u + w, v),
            self.uv(u + w, v + h),
            self.uv(u, v + h),
        ];
        let world = corners.map(|corner| matrix.transform_point3(corner / 16.0));
        let shade = face_shade(&world, matrix.transform_point3(centre / 16.0));
        self.face(world, uvs, shade);
    }

    fn cuboid(
        &mut self,
        matrix: &Mat4,
        origin: [f32; 3],
        size: [f32; 3],
        offset: (f32, f32),
        expand: f32,
    ) {
        let (tu, tv) = offset;
        let [dx, dy, dz] = size;
        let x0 = origin[0] - expand;
        let y0 = origin[1] - expand;
        let z0 = origin[2] - expand;
        let x1 = origin[0] + dx + expand;
        let y1 = origin[1] + dy + expand;
        let z1 = origin[2] + dz + expand;
        let p = Vec3::new;
        let centre = Vec3::new(
            origin[0] + dx / 2.0,
            origin[1] + dy / 2.0,
            origin[2] + dz / 2.0,
        );
        self.region(
            matrix,
            [p(x0, y0, z1), p(x0, y0, z0), p(x0, y1, z0), p(x0, y1, z1)],
            (tu, tv + dz, dz, dy),
            centre,
        );
        self.region(
            matrix,
            [p(x1, y0, z0), p(x1, y0, z1), p(x1, y1, z1), p(x1, y1, z0)],
            (tu + dz + dx, tv + dz, dz, dy),
            centre,
        );
        self.region(
            matrix,
            [p(x0, y0, z0), p(x1, y0, z0), p(x1, y1, z0), p(x0, y1, z0)],
            (tu + dz, tv + dz, dx, dy),
            centre,
        );
        self.region(
            matrix,
            [p(x1, y0, z1), p(x0, y0, z1), p(x0, y1, z1), p(x1, y1, z1)],
            (tu + dz + dx + dz, tv + dz, dx, dy),
            centre,
        );
        self.region(
            matrix,
            [p(x0, y0, z1), p(x1, y0, z1), p(x1, y0, z0), p(x0, y0, z0)],
            (tu + dz, tv, dx, dz),
            centre,
        );
        self.region(
            matrix,
            [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
            (tu + dz + dx, tv + dz, dx, -dz),
            centre,
        );
    }
}

/// The light of the real client's two lamps on a face that looks away from the box centre `centre` (world
/// space), so it does not depend on the winding or on a mirrored matrix.
fn face_shade(corners: &[Vec3; 4], centre: Vec3) -> f32 {
    let normal = (corners[1] - corners[0]).cross(corners[3] - corners[0]);
    let middle = (corners[0] + corners[2]) * 0.5;
    entity_shade(normal * normal.dot(middle - centre).signum())
}

fn rotation_y(degrees: f32) -> Mat4 {
    Mat4::from_rotation_y(degrees.to_radians())
}

pub const TILE_RANGE: f32 = 128.0;
const BEAM_RANGE: f32 = 256.0;

/// `at` relative to `origin`: the block position the geometry is built at.
fn placed(at: [i32; 3], origin: IVec3) -> [i32; 3] {
    (IVec3::from_array(at) - origin).to_array()
}

pub fn in_range(at: [i32; 3], eye: [f32; 3]) -> bool {
    let dx = at[0] as f32 + 0.5 - eye[0];
    let dz = at[2] as f32 + 0.5 - eye[2];
    dx * dx + dz * dz <= TILE_RANGE * TILE_RANGE
}

/// The beams of beacons are seen from further away than other tile entities.
fn beam_in_range(at: [i32; 3], eye: [f32; 3]) -> bool {
    let away: f32 = (0..3).map(|i| (at[i] as f32 + 0.5 - eye[i]).powi(2)).sum();
    away < BEAM_RANGE * BEAM_RANGE
}

fn light_at(world: &World, at: [i32; 3]) -> [f32; 2] {
    [
        f32::from(world.sky_light_at(at[0], at[1], at[2])) / 15.0,
        f32::from(world.block_light_at(at[0], at[1], at[2])) / 15.0,
    ]
}

fn chest_texture(kind: TileKind, double: bool) -> &'static str {
    match (kind, double) {
        (TileKind::Chest, false) => "chest/normal",
        (TileKind::Chest, true) => "chest/normal_double",
        (TileKind::TrappedChest, false) => "chest/trapped",
        (TileKind::TrappedChest, true) => "chest/trapped_double",
        _ => "chest/ender",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    North,
    South,
    West,
    East,
}

fn side_of(meta: u8) -> Side {
    match meta {
        2 => Side::North,
        4 => Side::West,
        5 => Side::East,
        _ => Side::South,
    }
}

fn chest_matrix(at: [i32; 3], side: Side, double_axis_z: Option<bool>) -> Mat4 {
    let (ax, ay, az) = (at[0] as f32, at[1] as f32, at[2] as f32);
    let (ex, ez) = match double_axis_z {
        None => (1.0, 1.0),
        Some(false) => (2.0, 1.0),
        Some(true) => (1.0, 2.0),
    };
    let (x_axis, z_axis, origin) = match side {
        Side::South => (Vec3::X, Vec3::NEG_Z, Vec3::new(ax, ay + 1.0, az + ez)),
        Side::North => (Vec3::NEG_X, Vec3::Z, Vec3::new(ax + ex, ay + 1.0, az)),
        Side::East => (
            Vec3::NEG_Z,
            Vec3::NEG_X,
            Vec3::new(ax + ex, ay + 1.0, az + ez),
        ),
        Side::West => (Vec3::Z, Vec3::X, Vec3::new(ax, ay + 1.0, az)),
    };
    Mat4::from_cols(
        x_axis.extend(0.0),
        Vec3::NEG_Y.extend(0.0),
        z_axis.extend(0.0),
        origin.extend(1.0),
    )
}

pub struct TileBuilder {
    sheet: TileSheet,
    glyphs: Mutex<SignGlyphs>,
}

impl TileBuilder {
    pub fn new(sheet: TileSheet) -> Self {
        Self {
            sheet,
            glyphs: Mutex::new(SignGlyphs::default()),
        }
    }

    pub fn sheet(&self) -> &TileSheet {
        &self.sheet
    }

    fn painter<'a>(
        &self,
        out: &'a mut Vec<TileVertex>,
        name: &str,
        light: [f32; 2],
        tint: [f32; 4],
    ) -> Option<Painter<'a>> {
        let sheet = self.sheet.rect(name)?;
        Some(painter_on(out, sheet, light, tint))
    }

    /// Builds the tile entities around `eye` with their vertices relative
    /// to `origin` (zero for absolute world positions). Sign text uses
    /// `unicode` for characters outside the `ascii.png` sheet; `glyph_region`
    /// copies a glyph into its sheet slot.
    pub fn build_static(
        &self,
        world: &World,
        mesh: &mut StaticMesh,
        (eye, origin): ([f32; 3], IVec3),
        (unicode, mut glyph_region): (Option<&UnicodeFont>, impl FnMut(SheetRect, &Image) -> bool),
        mut banner_slot: impl FnMut(u8, &[(String, u8)]) -> Option<usize>,
    ) {
        mesh.clear();
        mesh.origin = origin;
        let mut glyphs = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        let mut font = SignFont {
            unicode,
            glyphs: &mut glyphs,
            upload: &mut glyph_region,
        };
        for (&at, tile) in world.tiles.iter() {
            if !in_range(at, eye) && !(tile.kind == TileKind::Beacon && beam_in_range(at, eye)) {
                continue;
            }
            let place = placed(at, origin);
            let light = light_at(world, at);
            match tile.kind {
                TileKind::Chest | TileKind::TrappedChest | TileKind::EnderChest => {
                    if chest_animating(world, at, tile.block) {
                        continue;
                    }
                    self.chest(world, (at, place), tile.block, 0.0, light, &mut mesh.opaque);
                }
                TileKind::Sign => {
                    if let TileData::Sign { lines } = &tile.data {
                        self.sign(place, tile.block, lines, light, &mut mesh.opaque, &mut font);
                    } else {
                        self.sign(
                            place,
                            tile.block,
                            &Default::default(),
                            light,
                            &mut mesh.opaque,
                            &mut font,
                        );
                    }
                }
                TileKind::Skull => {
                    let (kind, rotation, has_owner) = match &tile.data {
                        TileData::Skull {
                            kind,
                            rotation,
                            owner,
                        } => (*kind, *rotation, owner.is_some()),
                        _ => (0, 0, false),
                    };
                    let matrix = skull_matrix(place, tile.block, rotation);
                    if kind == PLAYER_SKULL && has_owner {
                        mesh.heads.push((at, matrix));
                    } else {
                        self.skull(&matrix, kind, light, &mut mesh.opaque);
                    }
                }
                TileKind::Banner => {
                    let (base, patterns) = match &tile.data {
                        TileData::Banner { base, patterns } => (*base, patterns.as_slice()),
                        _ => (0, &[][..]),
                    };
                    let model = banner_model(place, tile.block);
                    let standing = tile.block.id() == STANDING_BANNER;
                    self.banner_stand(&model, standing, light, &mut mesh.opaque);
                    mesh.banners.push(BannerCloth {
                        at,
                        model,
                        base,
                        texture: banner_slot(base, patterns).and_then(tile_banner_rect),
                        light,
                    });
                }
                TileKind::Beacon => {
                    mesh.beacons += 1;
                    if beacon_levels(world, at) > 0 {
                        mesh.beams.push(Beam {
                            at,
                            light,
                            segments: beam_segments(world, at),
                        });
                    }
                }
                TileKind::EnchantingTable => mesh.books.push(at),
                TileKind::EndPortal => mesh.portals.push(Portal { at, light }),
                TileKind::FlowerPot => {}
                TileKind::Spawner => {
                    let id = match &tile.data {
                        TileData::Spawner { mob, .. } => mob_id(mob),
                        _ => PIG,
                    };
                    mesh.spawners.push((at, id));
                }
            }
        }
    }

    pub fn build_dynamic(
        &self,
        world: &World,
        mesh: &StaticMesh,
        partial: f32,
        time: f32,
        eye: [f32; 3],
        out: &mut Vec<TileVertex>,
    ) {
        out.clear();
        for (&at, lid) in world.tiles.animating() {
            if !in_range(at, eye) {
                continue;
            }
            let Some(tile) = world.tiles.get(at) else {
                continue;
            };
            let mut angle = lid.smoothed(partial);
            if let Some(other) = partner(world, at, tile.block)
                && let Some(other_lid) = world.tiles.lid(other)
            {
                angle = angle.max(other_lid.smoothed(partial));
            }
            if is_second_half(world, at, tile.block) {
                continue;
            }
            let light = light_at(world, at);
            let place = placed(at, mesh.origin);
            self.chest(world, (at, place), tile.block, angle, light, out);
        }
        for cloth in mesh.banners.iter().filter(|cloth| in_range(cloth.at, eye)) {
            self.banner_cloth(cloth, time, out);
        }
    }

    fn banner_cloth(&self, cloth: &BannerCloth, time: f32, out: &mut Vec<TileVertex>) {
        let painter = match cloth.texture {
            Some(rect) => Some(painter_on(out, rect, cloth.light, [1.0; 4])),
            None => {
                let [r, g, b] = dye_color(cloth.base);
                self.painter(out, "banner_base", cloth.light, [r, g, b, 1.0])
            }
        };
        let Some(mut painter) = painter else {
            return;
        };
        let swung = cloth.model
            * Mat4::from_translation(CLOTH_PIVOT)
            * Mat4::from_rotation_x(banner_swing(cloth.at, time))
            * Mat4::from_translation(-CLOTH_PIVOT);
        painter.cuboid(
            &swung,
            [-10.0, -32.0, -2.0],
            [20.0, 40.0, 1.0],
            (0.0, 0.0),
            0.0,
        );
    }

    /// `at` is the chest's block, `place` the same block relative to the
    /// mesh origin.
    fn chest(
        &self,
        world: &World,
        (at, place): ([i32; 3], [i32; 3]),
        block: BlockState,
        angle: f32,
        light: [f32; 2],
        out: &mut Vec<TileVertex>,
    ) {
        let Some(kind) = mako_world::tiles::kind_of(block.id()) else {
            return;
        };
        if is_second_half(world, at, block) {
            return;
        }
        let double = if kind == TileKind::EnderChest {
            None
        } else {
            partner(world, at, block).map(|other| other[2] != at[2])
        };
        let side = side_of(block.meta());
        let name = chest_texture(kind, double.is_some());
        let Some(mut painter) = self.painter(out, name, light, [1.0; 4]) else {
            return;
        };
        let matrix = chest_matrix(place, side, double);
        let width = if double.is_some() { 30.0 } else { 14.0 };
        let rotation = lid_rotation(angle);
        painter.cuboid(
            &matrix,
            [1.0, 6.0, 1.0],
            [width, 10.0, 14.0],
            (0.0, 19.0),
            0.0,
        );
        let lid_pivot = Vec3::new(1.0, 7.0, 15.0);
        let lid = matrix
            * Mat4::from_translation(lid_pivot / 16.0)
            * Mat4::from_rotation_x(-rotation)
            * Mat4::from_translation(-lid_pivot / 16.0);
        painter.cuboid(&lid, [1.0, 2.0, 1.0], [width, 5.0, 14.0], (0.0, 0.0), 0.0);
        let knob_x = if double.is_some() { 16.0 } else { 8.0 };
        let knob_pivot = Vec3::new(knob_x, 7.0, 15.0);
        let knob = matrix
            * Mat4::from_translation(knob_pivot / 16.0)
            * Mat4::from_rotation_x(-rotation)
            * Mat4::from_translation(-knob_pivot / 16.0);
        painter.cuboid(
            &knob,
            [knob_x - 1.0, 5.0, 0.0],
            [2.0, 4.0, 1.0],
            (0.0, 0.0),
            0.0,
        );
    }

    fn sign(
        &self,
        at: [i32; 3],
        block: BlockState,
        lines: &[String; 4],
        light: [f32; 2],
        out: &mut Vec<TileVertex>,
        font: &mut SignFont<'_, impl FnMut(SheetRect, &Image) -> bool>,
    ) {
        let standing = block.id() == STANDING_SIGN;
        let base = Mat4::from_translation(Vec3::new(
            at[0] as f32 + 0.5,
            at[1] as f32 + 0.75 * SIGN_SCALE,
            at[2] as f32 + 0.5,
        ));
        let frame = if standing {
            base * rotation_y(-(f32::from(block.meta()) * 360.0 / 16.0))
        } else {
            base * rotation_y(-wall_angle(block.meta()))
                * Mat4::from_translation(Vec3::new(0.0, -0.3125, -0.4375))
        };
        let model = frame * Mat4::from_scale(Vec3::new(SIGN_SCALE, -SIGN_SCALE, -SIGN_SCALE));
        if let Some(mut painter) = self.painter(out, "sign", light, [1.0; 4]) {
            painter.cuboid(
                &model,
                [-12.0, -14.0, -1.0],
                [24.0, 12.0, 2.0],
                (0.0, 0.0),
                0.0,
            );
            if standing {
                painter.cuboid(
                    &model,
                    [-1.0, -2.0, -1.0],
                    [2.0, 14.0, 2.0],
                    (0.0, 14.0),
                    0.0,
                );
            }
        }
        if lines.iter().all(String::is_empty) {
            return;
        }
        let text = frame
            * Mat4::from_translation(Vec3::new(0.0, 0.5 * SIGN_SCALE, 0.07 * SIGN_SCALE))
            * Mat4::from_scale(Vec3::new(TEXT_SCALE, -TEXT_SCALE, TEXT_SCALE));
        sign_text::draw(&self.sheet, &text, lines, light, out, font);
    }

    fn skull(&self, matrix: &Mat4, kind: u8, light: [f32; 2], out: &mut Vec<TileVertex>) {
        let name = match kind {
            1 => "skull/wither",
            2 => "skull/zombie",
            PLAYER_SKULL => "skull/human",
            4 => "skull/creeper",
            _ => "skull/skeleton",
        };
        let Some(mut painter) = self.painter(out, name, light, [1.0; 4]) else {
            return;
        };
        painter.cuboid(matrix, [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], (0.0, 0.0), 0.0);
        if kind == PLAYER_SKULL {
            painter.cuboid(
                matrix,
                [-4.0, -8.0, -4.0],
                [8.0, 8.0, 8.0],
                (32.0, 0.0),
                0.25,
            );
        }
    }

    fn banner_stand(
        &self,
        model: &Mat4,
        standing: bool,
        light: [f32; 2],
        out: &mut Vec<TileVertex>,
    ) {
        let Some(mut painter) = self.painter(out, "banner_base", light, [1.0; 4]) else {
            return;
        };
        if standing {
            painter.cuboid(
                model,
                [-1.0, -30.0, -1.0],
                [2.0, 42.0, 2.0],
                (44.0, 0.0),
                0.0,
            );
        }
        painter.cuboid(
            model,
            [-10.0, -32.0, -1.0],
            [20.0, 2.0, 2.0],
            (0.0, 42.0),
            0.0,
        );
    }
}

fn painter_on(
    out: &mut Vec<TileVertex>,
    sheet: SheetRect,
    light: [f32; 2],
    tint: [f32; 4],
) -> Painter<'_> {
    Painter {
        out,
        light,
        tint,
        sheet,
    }
}

fn wall_angle(meta: u8) -> f32 {
    match meta {
        2 => 180.0,
        4 => 90.0,
        5 => -90.0,
        _ => 0.0,
    }
}

pub fn skull_matrix(at: [i32; 3], block: BlockState, rotation: u8) -> Mat4 {
    let (x, y, z) = (at[0] as f32, at[1] as f32, at[2] as f32);
    let (origin, degrees) = match block.meta() & 7 {
        2 => (Vec3::new(x + 0.5, y + 0.25, z + 0.74), 0.0),
        3 => (Vec3::new(x + 0.5, y + 0.25, z + 0.26), 180.0),
        4 => (Vec3::new(x + 0.74, y + 0.25, z + 0.5), 270.0),
        5 => (Vec3::new(x + 0.26, y + 0.25, z + 0.5), 90.0),
        _ => (
            Vec3::new(x + 0.5, y, z + 0.5),
            f32::from(rotation) * 360.0 / 16.0,
        ),
    };
    Mat4::from_translation(origin)
        * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
        * rotation_y(degrees)
}

pub fn banner_model(at: [i32; 3], block: BlockState) -> Mat4 {
    let (x, y, z) = (at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5);
    let frame = if block.id() == WALL_BANNER {
        Mat4::from_translation(Vec3::new(x, y - 0.25 * SIGN_SCALE, z))
            * rotation_y(-wall_angle(block.meta()))
            * Mat4::from_translation(Vec3::new(0.0, -0.3125, -0.4375))
    } else {
        Mat4::from_translation(Vec3::new(x, y + 0.75 * SIGN_SCALE, z))
            * rotation_y(-(f32::from(block.meta()) * 360.0 / 16.0))
    };
    frame * Mat4::from_scale(Vec3::new(SIGN_SCALE, -SIGN_SCALE, -SIGN_SCALE))
}

fn partner(world: &World, at: [i32; 3], block: BlockState) -> Option<[i32; 3]> {
    let steps: &[[i32; 2]] = match side_of(block.meta()) {
        Side::North | Side::South => &[[1, 0], [-1, 0]],
        Side::East | Side::West => &[[0, 1], [0, -1]],
    };
    steps.iter().find_map(|d| {
        let other = [at[0] + d[0], at[1], at[2] + d[1]];
        let tile = world.tiles.get(other)?;
        (tile.block.id() == block.id() && tile.block.meta() == block.meta()).then_some(other)
    })
}

fn is_second_half(world: &World, at: [i32; 3], block: BlockState) -> bool {
    if block.id() == 130 {
        return false;
    }
    partner(world, at, block).is_some_and(|other| other[0] < at[0] || other[2] < at[2])
}

fn chest_animating(world: &World, at: [i32; 3], block: BlockState) -> bool {
    let live = |pos: [i32; 3]| world.tiles.lid(pos).is_some_and(|lid| !lid.at_rest());
    live(at) || partner(world, at, block).is_some_and(live)
}

pub fn is_wall_block(id: u16) -> bool {
    matches!(id, WALL_SIGN | WALL_BANNER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::{Column, ColumnPos, Section};

    #[test]
    fn pattern_codes_map_to_files() {
        assert_eq!(pattern_file("bs"), Some("stripe_bottom"));
        assert_eq!(pattern_file("cbo"), Some("curly_border"));
        assert_eq!(pattern_file("zzz"), None);
        for (_, file) in PATTERN_FILES {
            assert!(mako_assets::BANNER_PATTERNS.contains(&file), "{file}");
        }
    }

    #[test]
    fn dye_colors_follow_dye_order() {
        assert_eq!(dye_color(15), [1.0; 3]);
        assert_eq!(dye_color(31), dye_color(15));
        for (index, rgb) in [(0, [0.1; 3]), (1, [0.6, 0.2, 0.2]), (14, [0.85, 0.5, 0.2])] {
            let color = dye_color(index);
            assert!(
                (0..3).all(|i| (color[i] - rgb[i]).abs() < 0.005),
                "{color:?}"
            );
        }
    }

    fn world_with_column() -> World {
        let mut world = World::new();
        let mut column = Column::empty();
        for section in &mut column.sections {
            *section = Some(Section::empty());
        }
        world.insert_column(ColumnPos { x: 0, z: 0 }, column);
        world
    }

    #[test]
    fn beam_runs_to_the_sky_and_stops_at_solid_blocks() {
        let mut world = world_with_column();
        world.set_block(1, 10, 1, BlockState::new(138, 0));
        let open = beam_segments(&world, [1, 10, 1]);
        assert_eq!(open.len(), 1);
        assert_eq!((open[0].from, open[0].to), (10, BEAM_TOP));
        world.set_block(1, 40, 1, BlockState::new(1, 0));
        assert!(beam_segments(&world, [1, 10, 1]).is_empty());
    }

    fn pyramid(world: &mut World, at: [i32; 3], layers: i32, block: u16) {
        for level in 1..=layers {
            for x in at[0] - level..=at[0] + level {
                for z in at[2] - level..=at[2] + level {
                    world.set_block(x, at[1] - level, z, BlockState::new(block, 0));
                }
            }
        }
    }

    #[test]
    fn the_levels_come_from_the_pyramid_in_the_world() {
        let mut world = world_with_column();
        let at = [8, 10, 8];
        world.set_block(at[0], at[1], at[2], BlockState::new(138, 0));
        assert_eq!(beacon_levels(&world, at), 0);
        pyramid(&mut world, at, 1, 42);
        assert_eq!(beacon_levels(&world, at), 1);
        pyramid(&mut world, at, 3, 57);
        assert_eq!(beacon_levels(&world, at), 3);
        pyramid(&mut world, at, 4, 133);
        assert_eq!(beacon_levels(&world, at), 4);
        world.set_block(at[0] + 4, at[1] - 4, at[2] - 4, BlockState::new(1, 0));
        assert_eq!(beacon_levels(&world, at), 3);
        world.set_block(at[0], at[1] - 2, at[2], BlockState::new(41, 0));
        world.set_block(at[0] + 1, at[1] - 2, at[2], BlockState::new(20, 0));
        assert_eq!(beacon_levels(&world, at), 1);
    }

    #[test]
    fn a_pyramid_near_the_bottom_of_the_world_stops_at_y_zero() {
        let mut world = world_with_column();
        let at = [8, 2, 8];
        pyramid(&mut world, at, 2, 41);
        assert_eq!(beacon_levels(&world, at), 2);
        assert_eq!(beacon_levels(&world, [8, 1, 8]), 1);
        assert_eq!(beacon_levels(&world, [8, 0, 8]), 0);
    }

    #[test]
    fn stained_glass_tints_and_splits_the_beam() {
        let mut world = world_with_column();
        world.set_block(1, 10, 1, BlockState::new(138, 0));
        world.set_block(1, 11, 1, BlockState::new(95, 14));
        let segments = beam_segments(&world, [1, 10, 1]);
        assert_eq!(segments.len(), 2);
        assert_eq!((segments[0].from, segments[0].to), (10, 11));
        assert_eq!(segments[1].color, GLASS_RGB[14]);
        world.set_block(1, 20, 1, BlockState::new(95, 3));
        let split = beam_segments(&world, [1, 10, 1]);
        assert_eq!(split.len(), 3);
        assert_ne!(split[2].color, split[1].color);
    }

    #[test]
    fn spawner_names_map_to_mob_ids() {
        assert_eq!(mob_id("Zombie"), 54);
        assert_eq!(mob_id("Creeper"), 50);
        assert_eq!(mob_id(""), PIG);
        assert_eq!(mob_id("NotAMob"), PIG);
    }

    fn sheet_with(names: &[&str]) -> mako_assets::TileSheet {
        let rects = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                (
                    (*name).to_string(),
                    SheetRect {
                        x: i as u32 * 64,
                        y: 0,
                        width: 64,
                        height: 64,
                    },
                )
            })
            .collect();
        mako_assets::TileSheet {
            image: mako_assets::Image {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            },
            rects,
            font_widths: [5; 256],
        }
    }

    fn no_slots(_: u8, _: &[(String, u8)]) -> Option<usize> {
        None
    }

    fn no_font() -> (
        Option<&'static UnicodeFont>,
        impl FnMut(SheetRect, &Image) -> bool,
    ) {
        (None, |_, _| true)
    }

    #[test]
    fn spawners_and_tables_are_listed_for_the_entity_pass() {
        let mut world = world_with_column();
        world.set_block(4, 5, 4, BlockState::new(52, 0));
        world.tiles.set_data(
            [4, 5, 4],
            TileData::Spawner {
                mob: "Spider".into(),
                delay: 0,
            },
        );
        world.set_block(6, 5, 6, BlockState::new(116, 0));
        let builder = TileBuilder::new(sheet_with(&[]));
        let mut mesh = StaticMesh::default();
        builder.build_static(
            &world,
            &mut mesh,
            ([4.0, 5.0, 4.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.spawners, vec![([4, 5, 4], 52)]);
        assert_eq!(mesh.books, vec![[6, 5, 6]]);
        let mut out = Vec::new();
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, [4.0, 5.0, 4.0], &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn spawner_mobs_turn_around_the_middle_of_the_cage() {
        let hub = Vec3::Y * SPAWNER_LIFT / SPAWNER_MOB_SCALE;
        let [a, b] = [0.0, 90.0].map(|degrees| spawner_transform([3, 4, 5], degrees));
        assert_ne!(a.transform_point3(Vec3::X), b.transform_point3(Vec3::X));
        for m in [a, b] {
            let middle = m.transform_point3(hub);
            assert!(
                (middle - Vec3::new(3.5, 4.4, 5.5)).length() < 1e-4,
                "{middle}"
            );
        }
    }

    #[test]
    fn far_tiles_are_not_built_or_animated() {
        let mut world = world_with_column();
        world.set_block(4, 5, 4, BlockState::new(STANDING_BANNER, 0));
        world.set_block(5, 5, 5, BlockState::new(116, 0));
        let builder = TileBuilder::new(sheet_with(&["banner_base"]));
        let far = [4.0 + TILE_RANGE + 10.0, 5.0, 4.0];
        let mut mesh = StaticMesh::default();
        builder.build_static(&world, &mut mesh, (far, IVec3::ZERO), no_font(), no_slots);
        assert!(mesh.banners.is_empty() && mesh.books.is_empty());
        builder.build_static(
            &world,
            &mut mesh,
            ([4.0, 5.0, 4.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.banners.len(), 1);
        assert_eq!(mesh.books.len(), 1);
        let mut out = Vec::new();
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, far, &mut out);
        assert!(out.is_empty());
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, [4.0, 5.0, 4.0], &mut out);
        assert_eq!(out.len(), 36);
    }

    #[test]
    fn banners_get_a_pole_a_bar_and_a_composed_cloth_slot() {
        let mut world = world_with_column();
        world.set_block(2, 5, 2, BlockState::new(STANDING_BANNER, 4));
        world.set_block(3, 5, 2, BlockState::new(WALL_BANNER, 2));
        world.tiles.set_data(
            [2, 5, 2],
            TileData::Banner {
                base: 1,
                patterns: vec![("bs".into(), 15)],
            },
        );
        let builder = TileBuilder::new(sheet_with(&["banner_base"]));
        let mut mesh = StaticMesh::default();
        let mut asked = Vec::new();
        builder.build_static(
            &world,
            &mut mesh,
            ([2.0, 5.0, 2.0], IVec3::ZERO),
            no_font(),
            |base, patterns| {
                asked.push((base, patterns.len()));
                (base == 1).then_some(7)
            },
        );
        asked.sort_unstable();
        assert_eq!(asked, vec![(0, 0), (1, 1)]);
        assert_eq!(mesh.opaque.len(), 36 * 3);
        let standing = mesh.banners.iter().find(|c| c.at == [2, 5, 2]).unwrap();
        assert_eq!(standing.texture, tile_banner_rect(7));
        let wall = mesh.banners.iter().find(|c| c.at == [3, 5, 2]).unwrap();
        assert_eq!(wall.texture, None);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, [2.0, 5.0, 2.0], &mut a);
        builder.build_dynamic(&world, &mesh, 0.0, 25.0, [2.0, 5.0, 2.0], &mut b);
        assert_eq!(a.len(), 72);
        assert_ne!(a[0].position, b[0].position);
        let slot = tile_banner_rect(7).unwrap();
        let u = |v: &TileVertex| v.uv[0] * SHEET_W;
        assert!(a.iter().any(|v| u(v) >= slot.x as f32));
        assert!(a.iter().any(|v| u(v) < 64.0));
    }

    #[test]
    fn a_standing_banner_stands_on_its_block_and_a_wall_banner_hangs_below_its_top() {
        let top_of = |model: Mat4| model.transform_point3(Vec3::new(0.0, -32.0, 0.0) / 16.0).y;
        let foot_of = |model: Mat4| model.transform_point3(Vec3::new(0.0, 12.0, 0.0) / 16.0).y;
        let standing = banner_model([0, 10, 0], BlockState::new(STANDING_BANNER, 0));
        assert!((foot_of(standing) - 10.0).abs() < 1e-4);
        let wall = banner_model([0, 10, 0], BlockState::new(WALL_BANNER, 3));
        let top = top_of(wall);
        assert!(top > 10.5 && top < 11.0, "{top}");
        let cloth_bottom = wall.transform_point3(Vec3::new(0.0, 8.0, 0.0) / 16.0).y;
        assert!(cloth_bottom < 10.0 && cloth_bottom > 9.0, "{cloth_bottom}");
    }

    #[test]
    fn banner_swing_stays_small_repeats_and_differs_by_position() {
        for i in 0..200 {
            let angle = banner_swing([3, 70, -9], i as f32 * 0.7);
            assert!((-0.0225 * PI - 1e-6..=-0.0025 * PI + 1e-6).contains(&angle));
        }
        let a = banner_swing([1, 64, 1], 12.5);
        assert!((a - banner_swing([1, 64, 1], 112.5)).abs() < 1e-5);
        assert_ne!(a, banner_swing([2, 64, 1], 12.5));
    }

    fn unicode_font(entries: &[(u16, u8)]) -> UnicodeFont {
        let mut bytes = vec![0u8; mako_assets::GLYPH_COUNT];
        for &(point, value) in entries {
            bytes[usize::from(point)] = value;
        }
        UnicodeFont::new(mako_assets::GlyphSizes::parse(&bytes).unwrap(), |_| {
            Some(Image {
                width: 256,
                height: 256,
                rgba: vec![255; 256 * 256 * 4],
            })
        })
    }

    const SAMPLE_SIZES: [(u16, u8); 3] = [(0x0160, 0x0f), (0x0159, 0x07), (0x0416, 0x1d)];

    #[test]
    fn unicode_sign_glyphs_are_uploaded_once_and_drawn_from_the_glyph_strip() {
        let mut world = world_with_column();
        world.set_block(1, 5, 1, BlockState::new(STANDING_SIGN, 0));
        world.tiles.set_data(
            [1, 5, 1],
            TileData::Sign {
                lines: ["ŠŠa😀Ж".into(), "Á".into(), String::new(), String::new()],
            },
        );
        let mut sheet = sheet_with(&["font"]);
        sheet.rects.get_mut("font").unwrap().width = 128;
        let builder = TileBuilder::new(sheet);
        let font = unicode_font(&SAMPLE_SIZES);
        let mut uploads = Vec::new();
        let mut mesh = StaticMesh::default();
        for _ in 0..2 {
            builder.build_static(
                &world,
                &mut mesh,
                ([1.0, 5.0, 1.0], IVec3::ZERO),
                (Some(&font), |rect: SheetRect, image: &Image| {
                    uploads.push(rect);
                    image.rgba.len() == 16 * 16 * 4
                }),
                no_slots,
            );
            // Two S with caron, a, the zhe and the sheet A: the emoji draws nothing.
            assert_eq!(mesh.opaque.len(), 6 * 5);
        }
        assert_eq!(
            uploads.len(),
            2,
            "one upload per distinct glyph, none on a rebuild"
        );
        let strip = mako_assets::tile_glyph_rect(0).unwrap().y as f32 / SHEET_H;
        let from_strip = mesh
            .opaque
            .iter()
            .filter(|v| v.uv[1] >= strip - 1e-6)
            .count();
        assert_eq!(from_strip, 6 * 3);
    }

    #[test]
    fn glyphs_without_a_page_or_a_free_slot_are_skipped_not_fatal() {
        let mut world = world_with_column();
        world.set_block(1, 5, 1, BlockState::new(STANDING_SIGN, 0));
        world.tiles.set_data(
            [1, 5, 1],
            TileData::Sign {
                lines: ["Š".into(), String::new(), String::new(), String::new()],
            },
        );
        let mut sheet = sheet_with(&["font"]);
        sheet.rects.get_mut("font").unwrap().width = 128;
        let builder = TileBuilder::new(sheet);
        let font = unicode_font(&SAMPLE_SIZES);
        let mut mesh = StaticMesh::default();
        builder.build_static(
            &world,
            &mut mesh,
            ([1.0, 5.0, 1.0], IVec3::ZERO),
            (Some(&font), |_: SheetRect, _: &Image| false),
            no_slots,
        );
        assert!(mesh.opaque.is_empty());
    }

    #[test]
    fn coloured_sign_text_is_tinted_per_glyph() {
        let mut world = world_with_column();
        world.set_block(1, 5, 1, BlockState::new(STANDING_SIGN, 0));
        world.tiles.set_data(
            [1, 5, 1],
            TileData::Sign {
                lines: ["a§4b".into(), "§lc".into(), String::new(), String::new()],
            },
        );
        let mut sheet = sheet_with(&["font"]);
        sheet.rects.get_mut("font").unwrap().width = 128;
        let builder = TileBuilder::new(sheet);
        let mut mesh = StaticMesh::default();
        builder.build_static(
            &world,
            &mut mesh,
            ([1.0, 5.0, 1.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.opaque.len(), 6 * 4);
        let colors: Vec<[f32; 4]> = mesh.opaque.chunks(6).map(|q| q[0].color).collect();
        assert_eq!(colors[0], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(colors[1], [0.4 * (170.0 / 255.0), 0.0, 0.0, 1.0]);
        assert_eq!(colors[2], colors[3]);
    }

    #[test]
    fn textured_player_skulls_are_left_to_the_entity_pass() {
        let mut world = world_with_column();
        world.set_block(1, 5, 1, BlockState::new(144, 1));
        world.set_block(2, 5, 1, BlockState::new(144, 1));
        world.tiles.set_data(
            [1, 5, 1],
            TileData::Skull {
                kind: PLAYER_SKULL,
                rotation: 4,
                owner: Some(mako_world::SkullOwner::Name("head".into())),
            },
        );
        world.tiles.set_data(
            [2, 5, 1],
            TileData::Skull {
                kind: PLAYER_SKULL,
                rotation: 4,
                owner: None,
            },
        );
        let builder = TileBuilder::new(sheet_with(&["skull/human"]));
        let mut mesh = StaticMesh::default();
        builder.build_static(
            &world,
            &mut mesh,
            ([1.0, 5.0, 1.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.heads.len(), 1);
        assert_eq!(mesh.heads[0].0, [1, 5, 1]);
        assert_eq!(mesh.opaque.len(), 72);
    }
    #[test]
    fn walls_and_signs_are_recognised() {
        assert!(is_wall_block(68));
        assert!(is_wall_block(177));
        assert!(!is_wall_block(63));
    }

    #[test]
    fn chest_sides_follow_the_block_meta() {
        assert_eq!(side_of(2), Side::North);
        assert_eq!(side_of(3), Side::South);
        assert_eq!(side_of(4), Side::West);
        assert_eq!(side_of(5), Side::East);
    }

    #[test]
    fn faces_are_lit_by_the_side_they_look_to() {
        let up = [Vec3::ZERO, Vec3::Z, Vec3::new(1.0, 0.0, 1.0), Vec3::X];
        let below = Vec3::new(0.5, -0.5, 0.5);
        assert_eq!(face_shade(&up, below), 1.0);
        let down = [up[0], up[3], up[2], up[1]];
        assert_eq!(face_shade(&down, below), 1.0);
        let bottom = face_shade(&down, Vec3::new(0.5, 0.5, 0.5));
        assert!((bottom - 0.4).abs() < 1e-6, "{bottom}");
        let north = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let east = [
            Vec3::X,
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::ONE,
            Vec3::new(1.0, 1.0, 0.0),
        ];
        let centre = Vec3::splat(0.5);
        assert!((face_shade(&north, centre) - 0.74).abs() < 0.005);
        assert!((face_shade(&east, centre) - 0.497).abs() < 0.005);
    }

    #[test]
    fn a_skull_faces_north_at_rotation_zero_and_turns_clockwise() {
        let floor = BlockState::new(144, 1);
        let face = |block, rotation| {
            skull_matrix([0, 0, 0], block, rotation)
                .transform_vector3(Vec3::NEG_Z)
                .round()
        };
        assert_eq!(face(floor, 0), Vec3::NEG_Z);
        assert_eq!(face(floor, 4), Vec3::X);
        assert_eq!(face(floor, 8), Vec3::Z);
        assert_eq!(face(floor, 12), Vec3::NEG_X);
        for (meta, away) in [
            (2, Vec3::NEG_Z),
            (3, Vec3::Z),
            (4, Vec3::NEG_X),
            (5, Vec3::X),
        ] {
            assert_eq!(face(BlockState::new(144, meta), 0), away, "wall {meta}");
        }
    }
}
