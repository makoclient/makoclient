use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{SheetRect, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH, TileSheet, tile_banner_rect};
use mako_world::item_data::PLAYER_SKULL;
use mako_world::light::light_tables;
use mako_world::mob_size;
use mako_world::tiles::{STANDING_BANNER, STANDING_SIGN, WALL_BANNER, WALL_SIGN};
use mako_world::{BlockState, TileData, TileKind, World, tiles::lid_rotation};

pub const MAX_SIGN_WIDTH: f32 = 90.0;
const SIGN_SCALE: f32 = 0.666_666_7;
const TEXT_SCALE: f32 = 0.016_666_668 * SIGN_SCALE;
const BEAM_TOP: i32 = 256;
const PIG: u8 = 90;
const SPAWNER_MOB_SCALE: f32 = 0.4375;
const SPAWNER_SPIN: f32 = 16.6;
const SPAWNER_LIFT: f32 = 0.4;
const SPAWNER_TILT: f32 = -30.0;
const SWING_PERIOD: f32 = 100.0;
const SWING_REST: f32 = -0.0125;
const SWING_REACH: f32 = 0.01;
const CLOTH_PIVOT: Vec3 = Vec3::new(0.0, -2.0, 0.0);
const SHEET_W: f32 = TILE_SHEET_WIDTH as f32;
const SHEET_H: f32 = TILE_SHEET_HEIGHT as f32;
const SIGN_TEXT_COLORS: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];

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
    pub beams: Vec<TileVertex>,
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
        self.books.clear();
        self.spawners.clear();
        self.banners.clear();
        self.heads.clear();
    }
}

const DYE_RGB: [u32; 16] = [
    0x1E1B1B, 0xB3312C, 0x3B511A, 0x51301A, 0x253192, 0x7B2FBE, 0x287697, 0xABABAB, 0x434343,
    0xD88198, 0x41CD34, 0xDECF2A, 0x6689D3, 0xC354CD, 0xEB8844, 0xF0F0F0,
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

const PATTERN_FILES: [(&str, &str); 38] = [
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
    ("rd", "diagonal_right"),
    ("lud", "diagonal_up_left"),
    ("rud", "diagonal_up_right"),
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
];

const MOB_NAMES: [(&str, u8); 31] = [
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
    ("Villager", 120),
];

pub fn mob_id(name: &str) -> u8 {
    MOB_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(PIG, |(_, id)| *id)
}

pub fn spawner_transform(at: [i32; 3], id: u8, time: f32) -> Mat4 {
    let (width, height) = mob_size(id).map_or((0.6, 1.8), |s| (s.width, s.height));
    let biggest = width.max(height);
    let scale = if biggest > 1.0 {
        SPAWNER_MOB_SCALE / biggest
    } else {
        SPAWNER_MOB_SCALE
    };
    Mat4::from_translation(Vec3::new(
        at[0] as f32 + 0.5,
        at[1] as f32 + SPAWNER_LIFT,
        at[2] as f32 + 0.5,
    )) * rotation_y(time * SPAWNER_SPIN)
        * Mat4::from_rotation_x(SPAWNER_TILT.to_radians())
        * Mat4::from_scale(Vec3::splat(scale))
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

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct SignStyle {
    color: [f32; 3],
    bold: bool,
}

impl SignStyle {
    fn apply(&mut self, code: char) {
        match code.to_ascii_lowercase() {
            'r' => *self = Self::default(),
            'l' => self.bold = true,
            code => {
                if let Some(index) = code.to_digit(16) {
                    let rgb = SIGN_TEXT_COLORS[index as usize];
                    self.color = [
                        ((rgb >> 16) & 255) as f32 / 255.0,
                        ((rgb >> 8) & 255) as f32 / 255.0,
                        (rgb & 255) as f32 / 255.0,
                    ];
                    self.bold = false;
                }
            }
        }
    }
}

fn glyph_code(c: char) -> u8 {
    if (' '..='~').contains(&c) {
        c as u8
    } else {
        b'?'
    }
}

fn sign_line_fit(line: &str, widths: &[u8; 128]) -> (f32, usize) {
    let mut style = SignStyle::default();
    let mut width = 0.0;
    let mut chars = line.char_indices();
    while let Some((index, c)) = chars.next() {
        if c == '§' {
            if let Some((_, code)) = chars.next() {
                style.apply(code);
            }
            continue;
        }
        let advance = glyph_advance(widths, glyph_code(c), style.bold);
        if width + advance > MAX_SIGN_WIDTH + 1.0 {
            return (width, index);
        }
        width += advance;
    }
    (width, line.len())
}

fn glyph_advance(widths: &[u8; 128], code: u8, bold: bool) -> f32 {
    f32::from(widths[usize::from(code & 127)]) + if bold { 2.0 } else { 1.0 }
}

pub fn pattern_file(code: &str) -> Option<&'static str> {
    PATTERN_FILES
        .iter()
        .find(|(short, _)| *short == code)
        .map(|(_, file)| *file)
}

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

pub fn beam_segments(world: &World, at: [i32; 3]) -> Vec<BeamSegment> {
    let tables = light_tables();
    let mut segments: Vec<BeamSegment> = Vec::new();
    let mut color = [1.0, 1.0, 1.0];
    let mut start = at[1] + 1;
    for y in at[1] + 1..BEAM_TOP {
        let state = world.block(at[0], y, at[2]);
        let id = state.id();
        if id == 95 || id == 160 {
            let glass = GLASS_RGB[usize::from(state.meta() & 15)];
            if y > start {
                segments.push(BeamSegment {
                    from: start,
                    to: y,
                    color,
                });
            }
            color = if segments.is_empty() && y == at[1] + 1 {
                glass
            } else {
                [
                    (color[0] + glass[0]) * 0.5,
                    (color[1] + glass[1]) * 0.5,
                    (color[2] + glass[2]) * 0.5,
                ]
            };
            start = y;
        } else if id != 7 && tables.opacity(state) >= 15 {
            return Vec::new();
        }
    }
    segments.push(BeamSegment {
        from: start,
        to: BEAM_TOP,
        color,
    });
    segments
}

struct Painter<'a> {
    out: &'a mut Vec<TileVertex>,
    light: [f32; 2],
    tint: [f32; 4],
    sheet: SheetRect,
    texture: (f32, f32),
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
        shade_override: Option<f32>,
    ) {
        let (u, v, w, h) = rect;
        let uvs = [
            self.uv(u, v),
            self.uv(u + w, v),
            self.uv(u + w, v + h),
            self.uv(u, v + h),
        ];
        let world = corners.map(|corner| matrix.transform_point3(corner / 16.0));
        let shade = shade_override.unwrap_or_else(|| face_shade(&world));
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
        self.region(
            matrix,
            [p(x0, y0, z1), p(x0, y0, z0), p(x0, y1, z0), p(x0, y1, z1)],
            (tu, tv + dz, dz, dy),
            None,
        );
        self.region(
            matrix,
            [p(x1, y0, z0), p(x1, y0, z1), p(x1, y1, z1), p(x1, y1, z0)],
            (tu + dz + dx, tv + dz, dz, dy),
            None,
        );
        self.region(
            matrix,
            [p(x0, y0, z0), p(x1, y0, z0), p(x1, y1, z0), p(x0, y1, z0)],
            (tu + dz, tv + dz, dx, dy),
            None,
        );
        self.region(
            matrix,
            [p(x1, y0, z1), p(x0, y0, z1), p(x0, y1, z1), p(x1, y1, z1)],
            (tu + dz + dx + dz, tv + dz, dx, dy),
            None,
        );
        self.region(
            matrix,
            [p(x0, y0, z1), p(x1, y0, z1), p(x1, y0, z0), p(x0, y0, z0)],
            (tu + dz, tv, dx, dz),
            None,
        );
        self.region(
            matrix,
            [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
            (tu + dz + dx, tv, dx, dz),
            None,
        );
    }
}

fn face_shade(corners: &[Vec3; 4]) -> f32 {
    let normal = (corners[1] - corners[0]).cross(corners[3] - corners[0]);
    let abs = normal.abs();
    if abs.y >= abs.x && abs.y >= abs.z {
        if normal.y >= 0.0 { 1.0 } else { 0.5 }
    } else if abs.z >= abs.x {
        0.8
    } else {
        0.6
    }
}

fn rotation_y(degrees: f32) -> Mat4 {
    Mat4::from_rotation_y(degrees.to_radians())
}

pub const TILE_RANGE: f32 = 128.0;

/// `at` relative to `origin`: the block position the geometry is built at.
fn placed(at: [i32; 3], origin: IVec3) -> [i32; 3] {
    (IVec3::from_array(at) - origin).to_array()
}

pub fn in_range(at: [i32; 3], eye: [f32; 3]) -> bool {
    let dx = at[0] as f32 + 0.5 - eye[0];
    let dz = at[2] as f32 + 0.5 - eye[2];
    dx * dx + dz * dz <= TILE_RANGE * TILE_RANGE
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
}

impl TileBuilder {
    pub fn new(sheet: TileSheet) -> Self {
        Self { sheet }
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
    /// to `origin` (zero for absolute world positions).
    pub fn build_static(
        &self,
        world: &World,
        mesh: &mut StaticMesh,
        (eye, origin): ([f32; 3], IVec3),
        mut banner_slot: impl FnMut(u8, &[(String, u8)]) -> Option<usize>,
    ) {
        mesh.clear();
        mesh.origin = origin;
        for (&at, tile) in world.tiles.iter() {
            if !in_range(at, eye) {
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
                        self.sign(place, tile.block, lines, light, &mut mesh.opaque);
                    } else {
                        self.sign(
                            place,
                            tile.block,
                            &Default::default(),
                            light,
                            &mut mesh.opaque,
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
                        self.beam(world, at, origin, &mut mesh.beams);
                    }
                }
                TileKind::EnchantingTable => {
                    self.table(place, light, &mut mesh.opaque);
                    mesh.books.push(at);
                }
                TileKind::EndPortal => self.portal(at, place, &mut mesh.opaque),
                TileKind::FlowerPot => {}
                TileKind::Spawner => {
                    let id = match &tile.data {
                        TileData::Spawner { mob } => mob_id(mob),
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
        let knob_x = if double.is_some() { 15.0 } else { 8.0 };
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
        self.text(&text, lines, light, out);
    }

    fn text(&self, matrix: &Mat4, lines: &[String; 4], light: [f32; 2], out: &mut Vec<TileVertex>) {
        let Some(font) = self.sheet.rect("font") else {
            return;
        };
        let cell = font.width as f32 / 16.0;
        let widths = &self.sheet.font_widths;
        for (row, line) in lines.iter().enumerate() {
            let (width, end) = sign_line_fit(line, widths);
            let mut pen = -(width - 1.0).max(0.0) / 2.0;
            let top = row as f32 * 10.0 - 20.0;
            let mut style = SignStyle::default();
            let mut chars = line.get(..end).unwrap_or_default().chars();
            while let Some(c) = chars.next() {
                if c == '§' {
                    if let Some(code) = chars.next() {
                        style.apply(code);
                    }
                    continue;
                }
                let code = glyph_code(c);
                if code != b' ' {
                    let gx = f32::from(code % 16) * cell;
                    let gy = f32::from(code / 16) * cell;
                    let uv = |u: f32, v: f32| {
                        [
                            (font.x as f32 + gx + u) / SHEET_W,
                            (font.y as f32 + gy + v) / SHEET_H,
                        ]
                    };
                    let uvs = [uv(0.0, 0.0), uv(cell, 0.0), uv(cell, cell), uv(0.0, cell)];
                    let [r, g, b] = style.color;
                    let shifts: &[f32] = if style.bold { &[0.0, 1.0] } else { &[0.0] };
                    for shift in shifts {
                        let x = pen + shift;
                        let corners = [
                            Vec3::new(x, top, 0.0),
                            Vec3::new(x + 8.0, top, 0.0),
                            Vec3::new(x + 8.0, top + 8.0, 0.0),
                            Vec3::new(x, top + 8.0, 0.0),
                        ]
                        .map(|corner| matrix.transform_point3(corner));
                        for index in [0, 1, 2, 0, 2, 3] {
                            out.push(TileVertex {
                                position: corners[index].to_array(),
                                uv: uvs[index],
                                color: [r, g, b, 1.0],
                                light,
                            });
                        }
                    }
                }
                pen += glyph_advance(widths, code, style.bold);
            }
        }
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

    fn table(&self, at: [i32; 3], light: [f32; 2], out: &mut Vec<TileVertex>) {
        let (x, y, z) = (at[0] as f32, at[1] as f32, at[2] as f32);
        let top = 0.75;
        let faces: [(&str, [Vec3; 4], f32); 6] = [
            (
                "block/enchanting_table_top",
                [
                    Vec3::new(x, y + top, z),
                    Vec3::new(x + 1.0, y + top, z),
                    Vec3::new(x + 1.0, y + top, z + 1.0),
                    Vec3::new(x, y + top, z + 1.0),
                ],
                1.0,
            ),
            (
                "block/enchanting_table_bottom",
                [
                    Vec3::new(x, y, z + 1.0),
                    Vec3::new(x + 1.0, y, z + 1.0),
                    Vec3::new(x + 1.0, y, z),
                    Vec3::new(x, y, z),
                ],
                0.5,
            ),
            (
                "block/enchanting_table_side",
                [
                    Vec3::new(x, y + top, z),
                    Vec3::new(x + 1.0, y + top, z),
                    Vec3::new(x + 1.0, y, z),
                    Vec3::new(x, y, z),
                ],
                0.8,
            ),
            (
                "block/enchanting_table_side",
                [
                    Vec3::new(x + 1.0, y + top, z + 1.0),
                    Vec3::new(x, y + top, z + 1.0),
                    Vec3::new(x, y, z + 1.0),
                    Vec3::new(x + 1.0, y, z + 1.0),
                ],
                0.8,
            ),
            (
                "block/enchanting_table_side",
                [
                    Vec3::new(x, y + top, z + 1.0),
                    Vec3::new(x, y + top, z),
                    Vec3::new(x, y, z),
                    Vec3::new(x, y, z + 1.0),
                ],
                0.6,
            ),
            (
                "block/enchanting_table_side",
                [
                    Vec3::new(x + 1.0, y + top, z),
                    Vec3::new(x + 1.0, y + top, z + 1.0),
                    Vec3::new(x + 1.0, y, z + 1.0),
                    Vec3::new(x + 1.0, y, z),
                ],
                0.6,
            ),
        ];
        for (name, corners, shade) in faces {
            let Some(mut painter) = self.painter(out, name, light, [1.0; 4]) else {
                continue;
            };
            let (w, h) = painter.texture;
            let side = name.ends_with("side");
            let v1 = if side { h * top } else { h };
            let uvs = [
                painter.uv(0.0, 0.0),
                painter.uv(w, 0.0),
                painter.uv(w, v1),
                painter.uv(0.0, v1),
            ];
            let uvs = if side {
                uvs
            } else {
                [
                    uvs[0],
                    uvs[1],
                    [uvs[1][0], uvs[2][1]],
                    [uvs[0][0], uvs[3][1]],
                ]
            };
            painter.face(corners, uvs, shade);
        }
    }

    fn portal(&self, at: [i32; 3], place: [i32; 3], out: &mut Vec<TileVertex>) {
        let Some(mut painter) = self.painter(out, "end_sky", [1.0, 1.0], [0.35, 0.55, 0.5, 1.0])
        else {
            return;
        };
        let (x, y, z) = (place[0] as f32, place[1] as f32 + 0.75, place[2] as f32);
        let (w, h) = painter.texture;
        let window = |n: i32| (n.rem_euclid(4) as f32) / 4.0;
        let (u0, v0) = (window(at[0]) * w, window(at[2]) * h);
        let (u1, v1) = (u0 + w / 4.0, v0 + h / 4.0);
        let uvs = [
            painter.uv(u0, v0),
            painter.uv(u1, v0),
            painter.uv(u1, v1),
            painter.uv(u0, v1),
        ];
        painter.face(
            [
                Vec3::new(x, y, z),
                Vec3::new(x + 1.0, y, z),
                Vec3::new(x + 1.0, y, z + 1.0),
                Vec3::new(x, y, z + 1.0),
            ],
            uvs,
            1.0,
        );
    }

    fn beam(&self, world: &World, at: [i32; 3], origin: IVec3, out: &mut Vec<TileVertex>) {
        let Some(rect) = self.sheet.rect("beam") else {
            return;
        };
        let u0 = rect.x as f32 / SHEET_W;
        let u1 = (rect.x + rect.width) as f32 / SHEET_W;
        let v_origin = rect.y as f32 / SHEET_H;
        let v_size = rect.height as f32 / SHEET_H;
        let place = placed(at, origin);
        let center = Vec3::new(place[0] as f32 + 0.5, 0.0, place[2] as f32 + 0.5);
        for segment in beam_segments(world, at) {
            let (y0, y1) = (
                (segment.from - origin.y) as f32,
                (segment.to - origin.y) as f32,
            );
            let height = y1 - y0;
            let layers: [(f32, f32, f32); 2] = [(0.2, 0.0, 0.9), (0.25, FRAC_PI_2 / 2.0, 0.125)];
            for (radius, turn, alpha) in layers {
                let corners: Vec<Vec3> = (0..4)
                    .map(|i| {
                        let angle = turn + FRAC_PI_2 * i as f32 + FRAC_PI_2 / 2.0;
                        center
                            + Vec3::new(
                                angle.cos() * radius * 1.414,
                                0.0,
                                angle.sin() * radius * 1.414,
                            )
                    })
                    .collect();
                for i in 0..4 {
                    let a = corners[i];
                    let b = corners[(i + 1) % 4];
                    let vertex = |p: Vec3, y: f32, u: f32, v: f32| TileVertex {
                        position: [p.x, y, p.z],
                        uv: [u, v],
                        color: [segment.color[0], segment.color[1], segment.color[2], alpha],
                        light: [v_origin, v_size],
                    };
                    let quad = [
                        vertex(a, y0, u0, height),
                        vertex(b, y0, u1, height),
                        vertex(b, y1, u1, 0.0),
                        vertex(a, y1, u0, 0.0),
                    ];
                    for index in [0, 1, 2, 0, 2, 3] {
                        out.push(quad[index]);
                    }
                }
            }
        }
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
        texture: (sheet.width as f32, sheet.height as f32),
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
        * rotation_y(degrees + 180.0)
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
        assert_eq!(dye_color(15), [240.0 / 255.0; 3]);
        assert_eq!(dye_color(31), dye_color(15));
        assert!(dye_color(0)[0] < 0.2);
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
        assert_eq!((open[0].from, open[0].to), (11, BEAM_TOP));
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
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].color, GLASS_RGB[14]);
        world.set_block(1, 20, 1, BlockState::new(95, 3));
        let split = beam_segments(&world, [1, 10, 1]);
        assert_eq!(split.len(), 2);
        assert_ne!(split[1].color, split[0].color);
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
            font_widths: [5; 128],
        }
    }

    fn no_slots(_: u8, _: &[(String, u8)]) -> Option<usize> {
        None
    }

    #[test]
    fn spawners_and_tables_are_listed_for_the_entity_pass() {
        let mut world = world_with_column();
        world.set_block(4, 5, 4, BlockState::new(52, 0));
        world.tiles.set_data(
            [4, 5, 4],
            TileData::Spawner {
                mob: "Spider".into(),
            },
        );
        world.set_block(6, 5, 6, BlockState::new(116, 0));
        let builder = TileBuilder::new(sheet_with(&[]));
        let mut mesh = StaticMesh::default();
        builder.build_static(&world, &mut mesh, ([4.0, 5.0, 4.0], IVec3::ZERO), no_slots);
        assert_eq!(mesh.spawners, vec![([4, 5, 4], 52)]);
        assert_eq!(mesh.books, vec![[6, 5, 6]]);
        let mut out = Vec::new();
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, [4.0, 5.0, 4.0], &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn spawner_mobs_fit_the_cage_and_spin() {
        let height = |id: u8| {
            let m = spawner_transform([0, 0, 0], id, 0.0);
            let size = mob_size(id).unwrap();
            (m.transform_point3(Vec3::new(0.0, size.height, 0.0)) - m.transform_point3(Vec3::ZERO))
                .length()
        };
        assert!(height(54) <= SPAWNER_MOB_SCALE + 1e-4);
        assert!(height(93) < height(54));
        let a = spawner_transform([3, 4, 5], 90, 0.0).transform_point3(Vec3::X);
        let b = spawner_transform([3, 4, 5], 90, 3.0).transform_point3(Vec3::X);
        assert_ne!(a, b);
        let centre = spawner_transform([3, 4, 5], 90, 7.0).transform_point3(Vec3::ZERO);
        assert!((centre - Vec3::new(3.5, 4.4, 5.5)).length() < 1e-4);
    }

    #[test]
    fn far_tiles_are_not_built_or_animated() {
        let mut world = world_with_column();
        world.set_block(4, 5, 4, BlockState::new(STANDING_BANNER, 0));
        world.set_block(5, 5, 5, BlockState::new(116, 0));
        let builder = TileBuilder::new(sheet_with(&["banner_base"]));
        let far = [4.0 + TILE_RANGE + 10.0, 5.0, 4.0];
        let mut mesh = StaticMesh::default();
        builder.build_static(&world, &mut mesh, (far, IVec3::ZERO), no_slots);
        assert!(mesh.banners.is_empty() && mesh.books.is_empty());
        builder.build_static(&world, &mut mesh, ([4.0, 5.0, 4.0], IVec3::ZERO), no_slots);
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

    #[test]
    fn sign_lines_skip_colour_codes_and_stop_at_the_board_width() {
        let widths = [5u8; 128];
        assert_eq!(sign_line_fit("ab", &widths), (12.0, 2));
        assert_eq!(sign_line_fit("§ca§lb", &widths), (13.0, "§ca§lb".len()));
        let long = "x".repeat(40);
        let (width, end) = sign_line_fit(&long, &widths);
        assert_eq!(end, 15);
        assert!(width <= MAX_SIGN_WIDTH + 1.0);
        assert_eq!(sign_line_fit("§", &widths), (0.0, "§".len()));
    }

    #[test]
    fn sign_styles_follow_legacy_codes() {
        let mut style = SignStyle::default();
        style.apply('c');
        assert_eq!(style.color, [1.0, 85.0 / 255.0, 85.0 / 255.0]);
        style.apply('L');
        assert!(style.bold);
        style.apply('a');
        assert!(!style.bold);
        style.apply('z');
        assert_eq!(style.color, [85.0 / 255.0, 1.0, 85.0 / 255.0]);
        style.apply('r');
        assert_eq!(style, SignStyle::default());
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
        builder.build_static(&world, &mut mesh, ([1.0, 5.0, 1.0], IVec3::ZERO), no_slots);
        assert_eq!(mesh.opaque.len(), 6 * 4);
        let colors: Vec<[f32; 4]> = mesh.opaque.chunks(6).map(|q| q[0].color).collect();
        assert_eq!(colors[0], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(colors[1], [170.0 / 255.0, 0.0, 0.0, 1.0]);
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
        builder.build_static(&world, &mut mesh, ([1.0, 5.0, 1.0], IVec3::ZERO), no_slots);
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
    fn face_shade_matches_block_faces() {
        let up = [Vec3::ZERO, Vec3::Z, Vec3::new(1.0, 0.0, 1.0), Vec3::X];
        assert_eq!(face_shade(&up), 1.0);
        let down = [up[0], up[3], up[2], up[1]];
        assert_eq!(face_shade(&down), 0.5);
    }
}
