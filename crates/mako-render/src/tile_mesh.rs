use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, IVec3, Mat4, Vec3};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::iter::Peekable;
use std::sync::Mutex;

use crate::frustum::OriginFrustum;
use crate::mob_model;
use crate::player_model::entity_shade;
use crate::tiles::{Cluster, clusters};
use mako_assets::{
    Glyph, Image, SheetRect, TILE_GLYPH_SLOTS, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH, TileSheet,
    UnicodeFont, bold_offset, glyph_advance, glyph_for, tile_banner_rect, tile_glyph_rect,
};
use mako_world::item_data::PLAYER_SKULL;
use mako_world::light::light_tables;
use mako_world::mob_size;
use mako_world::tiles::{
    ENDER_CHEST, STANDING_BANNER, STANDING_SIGN, WALL_BANNER, WALL_SIGN, has_lid,
};
use mako_world::{BlockState, TileData, TileKind, World, tiles::lid_rotation};

pub const MAX_SIGN_WIDTH: f32 = 90.0;
const SIGN_SCALE: f32 = 0.666_666_7;
// One sign pixel is 1/64 of the board scale: measured against the real client, 1/60 drew the text 7 % too big.
const TEXT_SCALE: f32 = 0.015_625 * SIGN_SCALE;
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
const PAGE_INSET: f32 = 0.02;
const PAGE_HEIGHT: f32 = 7.99;
const SIGN_TEXT_COLORS: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];

/// A corner of a block entity face. Four in a row make one face, drawn with a shared index list.
/// Colour and light are fractions of 65,535, which the vertex layout turns back into 0 to 1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TileVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u16; 4],
    pub light: [u16; 2],
}

fn unorm(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 65_535.0 + 0.5) as u16
}

/// A light level from 0 to 15; its fifteenth is an exact fraction of 65,535.
fn unorm_level(level: u8) -> u16 {
    u16::from(level.min(15)) * (u16::MAX / 15)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BannerCloth {
    pub at: [i32; 3],
    pub model: Mat4,
    pub base: u8,
    pub texture: Option<SheetRect>,
    pub light: [u16; 2],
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
    parts: Vec<Part>,
    font: Option<(u32, bool)>,
    /// Chests left out because their lid was moving. The dynamic mesh draws them, also once they
    /// are shut again, until a new static mesh has them.
    open: Vec<[i32; 3]>,
    /// How `opaque` splits into groups, when the maker of the mesh worked that out already.
    pub(crate) clusters: Vec<Cluster>,
}

/// The faces one block entity has in `StaticMesh::opaque`.
#[derive(Debug, Clone, Copy)]
struct Part {
    at: [i32; 3],
    start: u32,
    end: u32,
    /// Says what the faces were made from (`Shape::key`).
    key: u64,
}

/// The faces of the last build, walked in build order next to the new one.
struct Previous<'a> {
    parts: Peekable<std::slice::Iter<'a, Part>>,
    vertices: &'a [TileVertex],
}

impl<'a> Previous<'a> {
    fn new(parts: &'a [Part], vertices: &'a [TileVertex]) -> Self {
        Self {
            parts: parts.iter().peekable(),
            vertices,
        }
    }

    fn take(&mut self, at: [i32; 3], key: u64) -> Option<&'a [TileVertex]> {
        let order = build_order(at);
        while self
            .parts
            .next_if(|part| build_order(part.at) < order)
            .is_some()
        {}
        let part = self
            .parts
            .next_if(|part| part.at == at)
            .filter(|part| part.key == key)?;
        self.vertices.get(part.start as usize..part.end as usize)
    }
}

/// How far the render origin may move from the mesh origin before all faces are built anew. The
/// positions stay below 256 blocks, exact to far less than a pixel.
const ORIGIN_RANGE: i32 = 128;

impl StaticMesh {
    /// Whether the dynamic mesh has anything to draw next to this one.
    pub fn has_moving(&self, world: &World) -> bool {
        !self.banners.is_empty()
            || !self.open.is_empty()
            || world.tiles.animating().next().is_some()
    }

    pub(crate) fn find_clusters(&mut self) {
        self.clusters = clusters(&self.opaque);
    }
}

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

/// Fits a sign line like the game's string trimming: the width of the part that fits the board and its byte end.
fn sign_line_fit(line: &str, widths: &[u8; 256], unicode: Option<&UnicodeFont>) -> (f32, usize) {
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
        let advance = glyph_advance(glyph_for(c, unicode), widths, unicode, style.bold);
        if width + advance > MAX_SIGN_WIDTH + 1.0 {
            return (width, index);
        }
        width += advance;
    }
    (width, line.len())
}

/// Sheet slots of the unicode page glyphs already uploaded for the sign strip. A slot keeps its glyph until the
/// font changes, so a glyph is copied to the GPU once, when a sign that uses it is first meshed.
#[derive(Debug, Default)]
struct SignGlyphs {
    font: u32,
    slots: HashMap<u16, usize>,
}

impl SignGlyphs {
    fn rect(
        &mut self,
        unicode: &UnicodeFont,
        point: u16,
        upload: &mut impl FnMut(SheetRect, &Image) -> bool,
    ) -> Option<SheetRect> {
        if self.font != unicode.id() {
            self.font = unicode.id();
            self.slots.clear();
        }
        if let Some(&slot) = self.slots.get(&point) {
            return tile_glyph_rect(slot);
        }
        let slot = self.slots.len();
        if slot >= TILE_GLYPH_SLOTS {
            return None;
        }
        let rect = tile_glyph_rect(slot)?;
        let image = Image {
            width: rect.width,
            height: rect.height,
            rgba: unicode.cell(point)?.to_vec(),
        };
        if !upload(rect, &image) {
            return None;
        }
        self.slots.insert(point, slot);
        Some(rect)
    }
}

pub fn pattern_file(code: &str) -> Option<&'static str> {
    PATTERN_FILES
        .iter()
        .find(|(short, _)| *short == code)
        .map(|(_, file)| *file)
}

/// The colour of a banner dye, numbered as banners and dye items number them (0 black, 15 white).
/// Measured on the real client: banners take the 16 colours of sheep wool.
pub fn dye_color(index: u8) -> [f32; 3] {
    mob_model::dye_color(15 - (index & 15))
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
    light: [u16; 2],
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
        ]
        .map(unorm);
        let light = self.light;
        self.out
            .extend(std::array::from_fn::<_, 4, _>(|index| TileVertex {
                position: corners[index].to_array(),
                uv: uvs[index],
                color,
                light,
            }));
    }

    fn region(&mut self, corners: [Vec3; 4], (u, v, w, h): (f32, f32, f32, f32), centre: Vec3) {
        let uvs = [
            self.uv(u, v),
            self.uv(u + w, v),
            self.uv(u + w, v + h),
            self.uv(u, v + h),
        ];
        let shade = face_shade(&corners, centre);
        // The pipeline culls nothing, so the winding is free to tell a shader pack which side is out.
        let order = if outward(&corners, centre).dot(turn(&corners)) < 0.0 {
            [0, 3, 2, 1]
        } else {
            [0, 1, 2, 3]
        };
        self.face(order.map(|i| corners[i]), order.map(|i| uvs[i]), shade);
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
        let low = origin.map(|axis| axis - expand);
        let high = [
            origin[0] + dx + expand,
            origin[1] + dy + expand,
            origin[2] + dz + expand,
        ];
        // Corner `i` takes the high side of x, y and z for bits 0, 1 and 2.
        let corners: [Vec3; 8] = std::array::from_fn(|i| {
            let side = |axis: usize| {
                if (i >> axis) & 1 == 1 {
                    high[axis]
                } else {
                    low[axis]
                }
            };
            matrix.transform_point3(Vec3::new(side(0), side(1), side(2)) / 16.0)
        });
        let centre = matrix.transform_point3(
            Vec3::new(
                origin[0] + dx / 2.0,
                origin[1] + dy / 2.0,
                origin[2] + dz / 2.0,
            ) / 16.0,
        );
        let faces = [
            ([4, 0, 2, 6], (tu, tv + dz, dz, dy)),
            ([1, 5, 7, 3], (tu + dz + dx, tv + dz, dz, dy)),
            ([0, 1, 3, 2], (tu + dz, tv + dz, dx, dy)),
            ([5, 4, 6, 7], (tu + dz + dx + dz, tv + dz, dx, dy)),
            ([4, 5, 1, 0], (tu + dz, tv, dx, dz)),
            ([2, 3, 7, 6], (tu + dz + dx, tv, dx, dz)),
        ];
        for (face, rect) in faces {
            self.region(face.map(|i: usize| corners[i]), rect, centre);
        }
    }
}

/// Light factor of a block entity face. The real client lights block entities like entities, not
/// like blocks. The direction is the one away from the box centre `centre` (world space), so it
/// does not depend on the winding or on a mirrored matrix.
fn face_shade(corners: &[Vec3; 4], centre: Vec3) -> f32 {
    entity_shade(outward(corners, centre))
}

/// The side a face turns to, by the order of its corners.
fn turn(corners: &[Vec3; 4]) -> Vec3 {
    (corners[1] - corners[0]).cross(corners[3] - corners[0])
}

/// The normal of a face of a box around `centre`.
fn outward(corners: &[Vec3; 4], centre: Vec3) -> Vec3 {
    let normal = turn(corners);
    let middle = (corners[0] + corners[2]) * 0.5;
    if normal.dot(middle - centre) < 0.0 {
        -normal
    } else {
        normal
    }
}

/// One normal for each vertex of `vertices`, for a shader pack. The shade is 1, as some faces here
/// have none in their color: a pack then only darkens a face further, it never brightens one wrongly.
pub(crate) fn quad_normals(vertices: &[TileVertex]) -> Vec<[f32; 4]> {
    let quads = vertices.as_chunks::<4>().0.iter();
    quads
        .flat_map(|quad| {
            let corners = quad.map(|vertex| Vec3::from_array(vertex.position));
            [turn(&corners).normalize_or(Vec3::Y).extend(1.0).to_array(); 4]
        })
        .collect()
}

fn rotation_y(degrees: f32) -> Mat4 {
    Mat4::from_rotation_y(degrees.to_radians())
}

pub const TILE_RANGE: f32 = 128.0;
/// What an opening double chest or a swinging banner can cover, from its block's lower corner.
const DYNAMIC_MIN: Vec3 = Vec3::splat(-2.0);
const DYNAMIC_MAX: Vec3 = Vec3::splat(3.0);
const REGION_BITS: i32 = 5;

/// Sorts block entities by 32-block regions, so that neighbours in the mesh are neighbours in the
/// world and the renderer can cull them together.
fn build_order(at: [i32; 3]) -> ([i32; 3], [i32; 3]) {
    (at.map(|axis| axis >> REGION_BITS), at)
}

/// `at` relative to `origin`: the block position the geometry is built at.
fn placed(at: [i32; 3], origin: IVec3) -> [i32; 3] {
    (IVec3::from_array(at) - origin).to_array()
}

pub fn in_range(at: [i32; 3], eye: [f32; 3]) -> bool {
    let dx = at[0] as f32 + 0.5 - eye[0];
    let dz = at[2] as f32 + 0.5 - eye[2];
    dx * dx + dz * dz <= TILE_RANGE * TILE_RANGE
}

fn light_at(world: &World, at: [i32; 3]) -> [u16; 2] {
    [
        unorm_level(world.sky_light_at(at[0], at[1], at[2])),
        unorm_level(world.block_light_at(at[0], at[1], at[2])),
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

/// Where the lines of a sign end in the text of the snapshot.
#[derive(Debug, Clone, Copy)]
struct Lines {
    start: u32,
    ends: [u32; 4],
}

impl Lines {
    fn store(lines: &[String; 4], text: &mut String) -> Self {
        let start = text.len() as u32;
        let ends = lines.each_ref().map(|line| {
            text.push_str(line);
            text.len() as u32
        });
        Self { start, ends }
    }

    fn of<'a>(&self, text: &'a str) -> [&'a str; 4] {
        let mut start = self.start as usize;
        self.ends.map(|end| {
            let line = &text[start..end as usize];
            start = end as usize;
            line
        })
    }
}

/// What a block entity at rest is made from, besides its place and light.
#[derive(Debug)]
enum Shape {
    Chest {
        block: BlockState,
        double: Option<bool>,
    },
    Sign {
        block: BlockState,
        lines: Option<Lines>,
    },
    Skull {
        block: BlockState,
        kind: u8,
        rotation: u8,
    },
    Head {
        block: BlockState,
        rotation: u8,
    },
    Banner {
        block: BlockState,
        base: u8,
        texture: Option<SheetRect>,
    },
    Spawner {
        mob: u8,
    },
    Beacon(Vec<BeamSegment>),
    Table,
    Portal,
}

impl Shape {
    /// The same for the same faces. Leaves out what only the entity pass and the moving parts use.
    fn key(&self, light: [u16; 2], text: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        std::mem::discriminant(self).hash(&mut hasher);
        light.hash(&mut hasher);
        match self {
            Self::Chest { block, double } => (block, double).hash(&mut hasher),
            Self::Sign { block, lines } => {
                (block, lines.map(|lines| lines.of(text))).hash(&mut hasher);
            }
            Self::Skull {
                block,
                kind,
                rotation,
            } => (block, kind, rotation).hash(&mut hasher),
            Self::Banner { block, .. } => block.hash(&mut hasher),
            Self::Head { .. }
            | Self::Spawner { .. }
            | Self::Beacon(_)
            | Self::Table
            | Self::Portal => {}
        }
        hasher.finish()
    }
}

#[derive(Debug)]
struct Item {
    at: [i32; 3],
    light: [u16; 2],
    shape: Shape,
}

/// All a static mesh is built from, taken from the world at one moment, so that the building can
/// go on while the world changes.
#[derive(Debug, Default)]
pub(crate) struct TileSnapshot {
    origin: IVec3,
    font: Option<(u32, bool)>,
    items: Vec<Item>,
    text: String,
    open: Vec<[i32; 3]>,
}

impl TileSnapshot {
    pub(crate) fn count(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn take(
        world: &World,
        (eye, origin): ([f32; 3], IVec3),
        unicode: Option<&UnicodeFont>,
        mut banner_slot: impl FnMut(u8, &[(String, u8)]) -> Option<usize>,
    ) -> Self {
        let mut taken = Self {
            origin,
            font: unicode.map(|font| (font.id(), font.forced())),
            ..Self::default()
        };
        for (&at, tile) in world.tiles.iter().filter(|(at, _)| in_range(**at, eye)) {
            let block = tile.block;
            let shape = match tile.kind {
                TileKind::Chest | TileKind::TrappedChest | TileKind::EnderChest => {
                    let other = partner(world, at, block);
                    if chest_animating(world, at, other) {
                        taken.open.push(at);
                        continue;
                    }
                    if is_second_half(at, other) {
                        continue;
                    }
                    Shape::Chest {
                        block,
                        double: double_axis_z(at, other),
                    }
                }
                TileKind::Sign => Shape::Sign {
                    block,
                    lines: match &tile.data {
                        TileData::Sign { lines } => Some(Lines::store(lines, &mut taken.text)),
                        _ => None,
                    },
                },
                TileKind::Skull => {
                    let (kind, rotation, has_owner) = match &tile.data {
                        TileData::Skull {
                            kind,
                            rotation,
                            owner,
                        } => (*kind, *rotation, owner.is_some()),
                        _ => (0, 0, false),
                    };
                    if kind == PLAYER_SKULL && has_owner {
                        Shape::Head { block, rotation }
                    } else {
                        Shape::Skull {
                            block,
                            kind,
                            rotation,
                        }
                    }
                }
                TileKind::Banner => {
                    let (base, patterns) = match &tile.data {
                        TileData::Banner { base, patterns } => (*base, patterns.as_slice()),
                        _ => (0, &[][..]),
                    };
                    Shape::Banner {
                        block,
                        base,
                        texture: banner_slot(base, patterns).and_then(tile_banner_rect),
                    }
                }
                TileKind::Beacon if beacon_levels(world, at) > 0 => {
                    Shape::Beacon(beam_segments(world, at))
                }
                TileKind::Beacon => Shape::Beacon(Vec::new()),
                TileKind::EnchantingTable => Shape::Table,
                TileKind::EndPortal => Shape::Portal,
                TileKind::FlowerPot => continue,
                TileKind::Spawner => Shape::Spawner {
                    mob: match &tile.data {
                        TileData::Spawner { mob } => mob_id(mob),
                        _ => PIG,
                    },
                },
            };
            let light = light_at(world, at);
            taken.items.push(Item { at, light, shape });
        }
        taken
    }
}

struct SignFont<'a, U> {
    unicode: Option<&'a UnicodeFont>,
    glyphs: &'a mut SignGlyphs,
    upload: &'a mut U,
}

pub struct TileBuilder {
    rects: HashMap<String, SheetRect>,
    font_widths: [u8; 256],
    banners: TileSheet,
    glyphs: Mutex<SignGlyphs>,
}

/// A small sheet with only the textures banners are composed from.
fn banner_textures(sheet: &TileSheet) -> TileSheet {
    let wanted: Vec<(&String, SheetRect)> = sheet
        .rects
        .iter()
        .filter(|(name, _)| name.as_str() == "banner_base" || name.starts_with("banner/"))
        .map(|(name, rect)| (name, *rect))
        .collect();
    let width = wanted.iter().map(|(_, rect)| rect.width).max().unwrap_or(0);
    let row = (width as usize * 4).max(1);
    let mut rgba = Vec::new();
    let mut rects = HashMap::new();
    for (name, rect) in wanted {
        let lines: Option<Vec<&[u8]>> = (0..rect.height)
            .map(|y| {
                let start = ((rect.y + y) * sheet.image.width + rect.x) as usize * 4;
                sheet.image.rgba.get(start..start + rect.width as usize * 4)
            })
            .collect();
        let Some(lines) = lines else {
            continue;
        };
        let y = (rgba.len() / row) as u32;
        for line in lines {
            rgba.extend_from_slice(line);
            rgba.resize(rgba.len().next_multiple_of(row), 0);
        }
        rects.insert(name.clone(), SheetRect { x: 0, y, ..rect });
    }
    TileSheet {
        image: Image {
            width,
            height: (rgba.len() / row) as u32,
            rgba,
        },
        rects,
        font_widths: sheet.font_widths,
    }
}

impl TileBuilder {
    pub fn new(sheet: TileSheet) -> Self {
        Self {
            banners: banner_textures(&sheet),
            rects: sheet.rects,
            font_widths: sheet.font_widths,
            glyphs: Mutex::new(SignGlyphs::default()),
        }
    }

    /// The banner textures alone, for composing banners. The picture of the whole sheet is not
    /// kept: the graphics card has it.
    pub fn sheet(&self) -> &TileSheet {
        &self.banners
    }

    fn rect(&self, name: &str) -> Option<SheetRect> {
        self.rects.get(name).copied()
    }

    fn painter<'a>(
        &self,
        out: &'a mut Vec<TileVertex>,
        name: &str,
        light: [u16; 2],
        tint: [f32; 4],
    ) -> Option<Painter<'a>> {
        let sheet = self.rect(name)?;
        Some(painter_on(out, sheet, light, tint))
    }

    /// Builds the tile entities around `eye` with their vertices relative
    /// to `mesh.origin`: `origin`, or a place near it that the last build
    /// of this mesh used, so that what did not change is copied from there.
    /// Always build a mesh with the same builder. Sign text uses
    /// `unicode` for characters outside the `ascii.png` sheet; `glyph_region`
    /// copies a glyph into its sheet slot.
    pub fn build_static(
        &self,
        world: &World,
        mesh: &mut StaticMesh,
        (eye, origin): ([f32; 3], IVec3),
        (unicode, mut glyph_region): (Option<&UnicodeFont>, impl FnMut(SheetRect, &Image) -> bool),
        banner_slot: impl FnMut(u8, &[(String, u8)]) -> Option<usize>,
    ) {
        let snapshot = TileSnapshot::take(world, (eye, origin), unicode, banner_slot);
        let last = std::mem::take(mesh);
        *mesh = self.assemble(snapshot, &last, unicode, &mut glyph_region);
    }

    /// Makes the mesh of a snapshot. Faces that `last` has too are copied from it: they fit the new
    /// mesh, which then keeps the origin of `last`, while the font is the same and the origin of
    /// the snapshot is near.
    pub(crate) fn assemble(
        &self,
        snapshot: TileSnapshot,
        last: &StaticMesh,
        unicode: Option<&UnicodeFont>,
        upload: &mut impl FnMut(SheetRect, &Image) -> bool,
    ) -> StaticMesh {
        let TileSnapshot {
            origin,
            font,
            mut items,
            text,
            open,
        } = snapshot;
        let mut mesh = StaticMesh {
            origin,
            font,
            open,
            ..StaticMesh::default()
        };
        let near = (origin - last.origin).abs().max_element() <= ORIGIN_RANGE;
        let mut previous = Previous::new(&[], &[]);
        if near && last.font == font && !last.parts.is_empty() {
            mesh.origin = last.origin;
            mesh.opaque.reserve_exact(last.opaque.len());
            previous = Previous::new(&last.parts, &last.opaque);
        }
        let mut glyphs = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        let mut sign_font = SignFont {
            unicode,
            glyphs: &mut glyphs,
            upload,
        };
        items.sort_unstable_by_key(|item| build_order(item.at));
        for Item { at, light, shape } in items {
            let place = placed(at, mesh.origin);
            match &shape {
                Shape::Head { block, rotation } => {
                    mesh.heads
                        .push((at, skull_matrix(place, *block, *rotation)));
                    continue;
                }
                Shape::Spawner { mob } => {
                    mesh.spawners.push((at, *mob));
                    continue;
                }
                Shape::Beacon(segments) => {
                    mesh.beacons += 1;
                    self.beam(segments, at, mesh.origin, &mut mesh.beams);
                    continue;
                }
                Shape::Banner {
                    block,
                    base,
                    texture,
                } => mesh.banners.push(BannerCloth {
                    at,
                    model: banner_model(place, *block),
                    base: *base,
                    texture: *texture,
                    light,
                }),
                Shape::Table => mesh.books.push(at),
                Shape::Chest { .. } | Shape::Sign { .. } | Shape::Skull { .. } | Shape::Portal => {}
            }
            let key = shape.key(light, &text);
            let start = mesh.opaque.len() as u32;
            match previous.take(at, key) {
                Some(faces) => mesh.opaque.extend_from_slice(faces),
                None => {
                    let out = &mut mesh.opaque;
                    self.shape(&shape, (at, place), light, &text, out, &mut sign_font);
                }
            }
            mesh.parts.push(Part {
                at,
                start,
                end: mesh.opaque.len() as u32,
                key,
            });
        }
        mesh
    }

    fn shape(
        &self,
        shape: &Shape,
        (at, place): ([i32; 3], [i32; 3]),
        light: [u16; 2],
        text: &str,
        out: &mut Vec<TileVertex>,
        font: &mut SignFont<'_, impl FnMut(SheetRect, &Image) -> bool>,
    ) {
        match *shape {
            Shape::Chest { block, double } => self.chest(place, block, double, 0.0, light, out),
            Shape::Sign { block, lines } => {
                let lines = lines.map(|lines| lines.of(text));
                self.sign(place, block, lines, light, out, font);
            }
            Shape::Skull {
                block,
                kind,
                rotation,
            } => self.skull(&skull_matrix(place, block, rotation), kind, light, out),
            Shape::Banner { block, .. } => {
                let standing = block.id() == STANDING_BANNER;
                self.banner_stand(&banner_model(place, block), standing, light, out);
            }
            Shape::Table => self.table(place, light, out),
            Shape::Portal => self.portal(at, place, out),
            Shape::Head { .. } | Shape::Spawner { .. } | Shape::Beacon(_) => {}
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
        self.build_dynamic_in(world, mesh, (partial, time), (eye, None), out);
    }

    /// `build_dynamic` without what lies outside `view`, for the camera of this frame.
    pub fn build_dynamic_in(
        &self,
        world: &World,
        mesh: &StaticMesh,
        (partial, time): (f32, f32),
        (eye, view): ([f32; 3], Option<&OriginFrustum>),
        out: &mut Vec<TileVertex>,
    ) {
        out.clear();
        let shown = |at: [i32; 3]| {
            in_range(at, eye)
                && view.is_none_or(|view| {
                    let corner = DVec3::from_array(at.map(f64::from));
                    view.intersects_around(corner, DYNAMIC_MIN, DYNAMIC_MAX)
                })
        };
        let shut = |at: &[i32; 3]| world.tiles.lid(*at).is_none_or(|lid| lid.at_rest());
        let moving = world.tiles.animating().map(|(at, _)| *at);
        let left_out = mesh.open.iter().copied().filter(shut);
        for at in moving.chain(left_out).filter(|at| shown(*at)) {
            self.moving_chest(world, at, mesh.origin, partial, out);
        }
        for cloth in mesh.banners.iter().filter(|cloth| shown(cloth.at)) {
            self.banner_cloth(cloth, time, out);
        }
    }

    fn moving_chest(
        &self,
        world: &World,
        at: [i32; 3],
        origin: IVec3,
        partial: f32,
        out: &mut Vec<TileVertex>,
    ) {
        let Some(tile) = world.tiles.get(at).filter(|tile| has_lid(tile.kind)) else {
            return;
        };
        let other = partner(world, at, tile.block);
        if is_second_half(at, other) {
            return;
        }
        let lid = |at: [i32; 3]| {
            let lid = world.tiles.lid(at);
            lid.map_or(0.0, |lid| lid.smoothed(partial))
        };
        let angle = other.map_or(0.0, lid).max(lid(at));
        let double = double_axis_z(at, other);
        let light = light_at(world, at);
        self.chest(placed(at, origin), tile.block, double, angle, light, out);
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

    /// `place` is the chest's block relative to the mesh origin.
    fn chest(
        &self,
        place: [i32; 3],
        block: BlockState,
        double: Option<bool>,
        angle: f32,
        light: [u16; 2],
        out: &mut Vec<TileVertex>,
    ) {
        let Some(kind) = mako_world::tiles::kind_of(block.id()) else {
            return;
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
        lines: Option<[&str; 4]>,
        light: [u16; 2],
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
        let Some(lines) = lines.filter(|lines| lines.iter().any(|line| !line.is_empty())) else {
            return;
        };
        let text = frame
            * Mat4::from_translation(Vec3::new(0.0, 0.5 * SIGN_SCALE, 0.07 * SIGN_SCALE))
            * Mat4::from_scale(Vec3::new(TEXT_SCALE, -TEXT_SCALE, TEXT_SCALE));
        self.text(&text, &lines, light, out, font);
    }

    fn text(
        &self,
        matrix: &Mat4,
        lines: &[&str; 4],
        light: [u16; 2],
        out: &mut Vec<TileVertex>,
        font: &mut SignFont<'_, impl FnMut(SheetRect, &Image) -> bool>,
    ) {
        let Some(ascii) = self.rect("font") else {
            return;
        };
        let cell = ascii.width as f32 / 16.0;
        let widths = &self.font_widths;
        let unicode = font.unicode;
        for (row, line) in lines.iter().enumerate() {
            let (width, end) = sign_line_fit(line, widths, unicode);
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
                let glyph = glyph_for(c, unicode);
                // Source rectangle in the sheet and the quad size in sign pixels, as the GUI font draws it: sheet
                // glyphs are 8 pixels square, unicode page glyphs half of their ink width.
                let drawn = match glyph {
                    Glyph::Sheet(code) => Some((
                        [
                            ascii.x as f32 + f32::from(code % 16) * cell,
                            ascii.y as f32 + f32::from(code / 16) * cell,
                            cell,
                            cell,
                        ],
                        (8.0, 8.0, 0.0),
                    )),
                    Glyph::Page(point) => unicode.and_then(|unicode| {
                        let rect = font.glyphs.rect(unicode, point, &mut *font.upload)?;
                        let sizes = unicode.sizes();
                        let ink = sizes.ink_width(point) as f32 - PAGE_INSET;
                        Some((
                            [
                                rect.x as f32 + sizes.start(point) as f32,
                                rect.y as f32,
                                ink,
                                rect.height as f32 - PAGE_INSET,
                            ],
                            (ink / 2.0, PAGE_HEIGHT, 0.002),
                        ))
                    }),
                    Glyph::Space | Glyph::Empty => None,
                };
                if let Some((src, (w, h, drop))) = drawn {
                    let uv = |u: f32, v: f32| [(src[0] + u) / SHEET_W, (src[1] + v) / SHEET_H];
                    let uvs = [
                        uv(0.0, 0.0),
                        uv(src[2], 0.0),
                        uv(src[2], src[3]),
                        uv(0.0, src[3]),
                    ];
                    let [r, g, b] = style.color.map(unorm);
                    let echo = [0.0, bold_offset(glyph)];
                    let shifts: &[f32] = if style.bold { &echo } else { &echo[..1] };
                    for shift in shifts {
                        let x = pen + shift;
                        let y = top + drop;
                        let corners = [
                            Vec3::new(x, y, 0.0),
                            Vec3::new(x + w, y, 0.0),
                            Vec3::new(x + w, y + h, 0.0),
                            Vec3::new(x, y + h, 0.0),
                        ]
                        .map(|corner| matrix.transform_point3(corner));
                        out.extend([0, 3, 2, 1].map(|index: usize| TileVertex {
                            position: corners[index].to_array(),
                            uv: uvs[index],
                            color: [r, g, b, u16::MAX],
                            light,
                        }));
                    }
                }
                pen += glyph_advance(glyph, widths, unicode, style.bold);
            }
        }
    }

    fn skull(&self, matrix: &Mat4, kind: u8, light: [u16; 2], out: &mut Vec<TileVertex>) {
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
        light: [u16; 2],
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

    fn table(&self, at: [i32; 3], light: [u16; 2], out: &mut Vec<TileVertex>) {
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
        let Some(mut painter) = self.painter(out, "end_sky", [u16::MAX; 2], [0.35, 0.55, 0.5, 1.0])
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
                Vec3::new(x, y, z + 1.0),
                Vec3::new(x + 1.0, y, z + 1.0),
                Vec3::new(x + 1.0, y, z),
            ],
            [uvs[0], uvs[3], uvs[2], uvs[1]],
            1.0,
        );
    }

    fn beam(
        &self,
        segments: &[BeamSegment],
        at: [i32; 3],
        origin: IVec3,
        out: &mut Vec<TileVertex>,
    ) {
        let Some(rect) = self.rect("beam") else {
            return;
        };
        let u0 = rect.x as f32 / SHEET_W;
        let u1 = (rect.x + rect.width) as f32 / SHEET_W;
        // The beam shader reads its strip of the sheet from here: rounded inwards, so that it never
        // reaches the row above or below.
        let v_start = (rect.y as f32 / SHEET_H * 65_535.0).ceil();
        let v_end = ((rect.y + rect.height) as f32 / SHEET_H * 65_535.0).floor();
        let strip = [v_start as u16, (v_end - v_start) as u16];
        let place = placed(at, origin);
        let center = Vec3::new(place[0] as f32 + 0.5, 0.0, place[2] as f32 + 0.5);
        for segment in segments {
            let (y0, y1) = (
                (segment.from - origin.y) as f32,
                (segment.to - origin.y) as f32,
            );
            let height = y1 - y0;
            let layers: [(f32, f32, f32); 2] = [(0.2, 0.0, 0.9), (0.25, FRAC_PI_2 / 2.0, 0.125)];
            for (radius, turn, alpha) in layers {
                let corners: [Vec3; 4] = std::array::from_fn(|i| {
                    let angle = turn + FRAC_PI_2 * i as f32 + FRAC_PI_2 / 2.0;
                    center
                        + Vec3::new(
                            angle.cos() * radius * 1.414,
                            0.0,
                            angle.sin() * radius * 1.414,
                        )
                });
                let [r, g, b] = segment.color.map(unorm);
                let color = [r, g, b, unorm(alpha)];
                for i in 0..4 {
                    let a = corners[i];
                    let b = corners[(i + 1) % 4];
                    let vertex = |p: Vec3, y: f32, u: f32, v: f32| TileVertex {
                        position: [p.x, y, p.z],
                        uv: [u, v],
                        color,
                        light: strip,
                    };
                    out.extend([
                        vertex(a, y0, u0, height),
                        vertex(b, y0, u1, height),
                        vertex(b, y1, u1, 0.0),
                        vertex(a, y1, u0, 0.0),
                    ]);
                }
            }
        }
    }
}

fn painter_on(
    out: &mut Vec<TileVertex>,
    sheet: SheetRect,
    light: [u16; 2],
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

/// The other half of a double chest. Ender chests side by side stay two chests.
fn partner(world: &World, at: [i32; 3], block: BlockState) -> Option<[i32; 3]> {
    if block.id() == ENDER_CHEST {
        return None;
    }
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

/// The half that draws nothing: the other one draws both.
fn is_second_half(at: [i32; 3], other: Option<[i32; 3]>) -> bool {
    other.is_some_and(|other| other[0] < at[0] || other[2] < at[2])
}

/// For a double chest, whether its halves lie along the z axis.
fn double_axis_z(at: [i32; 3], other: Option<[i32; 3]>) -> Option<bool> {
    other.map(|other| other[2] != at[2])
}

fn chest_animating(world: &World, at: [i32; 3], other: Option<[i32; 3]>) -> bool {
    let live = |pos: [i32; 3]| world.tiles.lid(pos).is_some_and(|lid| !lid.at_rest());
    live(at) || other.is_some_and(live)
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
        assert_eq!(dye_color(0), [0.1; 3]);
        assert_eq!(dye_color(1), [0.6, 0.2, 0.2]);
        assert_eq!(dye_color(14), [0.85, 0.5, 0.2]);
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
            font_widths: [5; 256],
        }
    }

    #[test]
    fn only_the_banner_textures_stay_in_memory() {
        let solid = |width: u32, height: u32, value: u8| Image {
            width,
            height,
            rgba: vec![value; (width * height * 4) as usize],
        };
        let full = mako_assets::pack_sheet(vec![
            ("banner_base".into(), solid(64, 64, 10)),
            ("banner/cross".into(), solid(32, 16, 20)),
            ("sign".into(), solid(64, 32, 30)),
        ])
        .unwrap();
        let builder = TileBuilder::new(full);
        let kept = builder.sheet();
        assert!(kept.rect("sign").is_none());
        assert!(builder.rect("sign").is_some());
        assert_eq!(kept.image.rgba.len(), 64 * (64 + 16) * 4);
        assert_eq!((kept.image.width, kept.image.height), (64, 80));
        for (name, value, size) in [
            ("banner_base", 10, (64, 64)),
            ("banner/cross", 20, (32, 16)),
        ] {
            let rect = kept.rect(name).unwrap();
            assert_eq!((rect.width, rect.height), size);
            for y in rect.y..rect.y + rect.height {
                let start = ((y * kept.image.width + rect.x) * 4) as usize;
                let line = &kept.image.rgba[start..start + rect.width as usize * 4];
                assert!(line.iter().all(|&byte| byte == value), "{name}");
            }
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
        assert_eq!(out.len(), 24);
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
        assert_eq!(mesh.opaque.len(), 24 * 3);
        let standing = mesh.banners.iter().find(|c| c.at == [2, 5, 2]).unwrap();
        assert_eq!(standing.texture, tile_banner_rect(7));
        let wall = mesh.banners.iter().find(|c| c.at == [3, 5, 2]).unwrap();
        assert_eq!(wall.texture, None);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, [2.0, 5.0, 2.0], &mut a);
        builder.build_dynamic(&world, &mesh, 0.0, 25.0, [2.0, 5.0, 2.0], &mut b);
        assert_eq!(a.len(), 48);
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
        let widths = [5u8; 256];
        assert_eq!(sign_line_fit("ab", &widths, None), (12.0, 2));
        assert_eq!(
            sign_line_fit("§ca§lb", &widths, None),
            (13.0, "§ca§lb".len())
        );
        let long = "x".repeat(40);
        let (width, end) = sign_line_fit(&long, &widths, None);
        assert_eq!(end, 15);
        assert!(width <= MAX_SIGN_WIDTH + 1.0);
        assert_eq!(sign_line_fit("§", &widths, None), (0.0, "§".len()));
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
    fn sign_lines_measure_extended_and_unicode_glyphs_like_the_gui_font() {
        let widths = [5u8; 256];
        let font = unicode_font(&SAMPLE_SIZES);
        let fit = |line: &str| sign_line_fit(line, &widths, Some(&font)).0;
        // A with acute is on the ascii sheet: 5 + 1.
        assert_eq!(fit("Á"), 6.0);
        // S with caron: ink 16 at half size, plus the gap.
        assert_eq!(fit("Š"), 9.0);
        assert_eq!(fit("ř"), 5.0);
        assert_eq!(fit("Ж"), 7.5);
        // An emoji is two blank UTF-16 halves: no advance at all.
        assert_eq!(fit("a😀b"), 12.0);
        // Colour codes cost nothing, bold adds half a pixel to a page glyph and a pixel to a sheet one.
        assert_eq!(fit("§cŠ§lŠá"), 9.0 + 9.5 + 7.0);
        // Without the unicode font the game falls back to a question mark.
        assert_eq!(sign_line_fit("Š", &widths, None).0, 6.0);
    }

    #[test]
    fn the_forced_unicode_option_moves_sheet_characters_to_the_pages() {
        let widths = [5u8; 256];
        let font = unicode_font(&[(0x00c1, 0x0f)]);
        assert_eq!(sign_line_fit("Á", &widths, Some(&font)).0, 6.0);
        font.set_forced(true);
        assert_eq!(sign_line_fit("Á", &widths, Some(&font)).0, 9.0);
    }

    #[test]
    fn long_unicode_lines_stop_at_the_board_width() {
        let widths = [5u8; 256];
        let font = unicode_font(&SAMPLE_SIZES);
        let line = "Š".repeat(30);
        let (width, end) = sign_line_fit(&line, &widths, Some(&font));
        assert_eq!(end, 10 * "Š".len());
        assert_eq!(width, 90.0);
    }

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
            assert_eq!(mesh.opaque.len(), 4 * 5);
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
        assert_eq!(from_strip, 4 * 3);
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
        builder.build_static(
            &world,
            &mut mesh,
            ([1.0, 5.0, 1.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.opaque.len(), 4 * 4);
        let colors: Vec<[u16; 4]> = mesh.opaque.chunks(4).map(|q| q[0].color).collect();
        assert_eq!(colors[0], [0, 0, 0, u16::MAX]);
        assert_eq!(colors[1], [170 * 257, 0, 0, u16::MAX]);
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
        assert_eq!(mesh.opaque.len(), 48);
    }

    fn sign_world() -> World {
        let mut world = world_with_column();
        for x in 0..6 {
            let at = [x * 2, 5, 3];
            world.set_block(at[0], at[1], at[2], BlockState::new(STANDING_SIGN, x as u8));
            let lines = [format!("n{x}"), "ok".into(), String::new(), String::new()];
            world.tiles.set_data(at, TileData::Sign { lines });
        }
        world.set_block(1, 5, 8, BlockState::new(54, 2));
        world.set_block(2, 5, 8, BlockState::new(54, 2));
        world.set_block(4, 5, 8, BlockState::new(116, 0));
        world.set_block(6, 5, 8, BlockState::new(STANDING_BANNER, 3));
        world.set_block(8, 5, 8, BlockState::new(144, 1));
        world
    }

    fn sign_builder() -> TileBuilder {
        let mut sheet = sheet_with(&[
            "font",
            "sign",
            "chest/normal_double",
            "chest/normal",
            "banner_base",
            "skull/skeleton",
            "block/enchanting_table_top",
        ]);
        sheet.rects.get_mut("font").unwrap().width = 128;
        TileBuilder::new(sheet)
    }

    fn rebuild(builder: &TileBuilder, world: &World, mesh: &mut StaticMesh, origin: IVec3) {
        let eye = [4.0, 5.0, 4.0];
        builder.build_static(world, mesh, (eye, origin), no_font(), no_slots);
    }

    fn fresh(builder: &TileBuilder, world: &World, origin: IVec3) -> StaticMesh {
        let mut mesh = StaticMesh::default();
        rebuild(builder, world, &mut mesh, origin);
        mesh
    }

    #[test]
    fn a_rebuild_that_copies_equals_a_fresh_build() {
        let mut world = sign_world();
        let builder = sign_builder();
        let mut mesh = fresh(&builder, &world, IVec3::ZERO);
        assert!(!mesh.opaque.is_empty());
        let check = |mesh: &mut StaticMesh, world: &World, step: &str| {
            rebuild(&builder, world, mesh, IVec3::ZERO);
            let fresh = fresh(&builder, world, IVec3::ZERO);
            assert_eq!(mesh.opaque, fresh.opaque, "{step}");
            assert_eq!(mesh.banners, fresh.banners, "{step}");
            assert_eq!(mesh.books, fresh.books, "{step}");
        };
        check(&mut mesh, &world, "nothing changed");
        let lines = ["new".into(), String::new(), String::new(), String::new()];
        world.tiles.set_data([4, 5, 3], TileData::Sign { lines });
        check(&mut mesh, &world, "one text changed");
        world.set_block(6, 5, 3, BlockState::AIR);
        check(&mut mesh, &world, "one removed");
        world.set_block(3, 5, 6, BlockState::new(116, 0));
        check(&mut mesh, &world, "one added");
        world.set_block(2, 5, 8, BlockState::AIR);
        check(&mut mesh, &world, "half a chest removed");
        world.tiles.open_lid([1, 5, 8], 1);
        check(&mut mesh, &world, "a chest opened");
    }

    #[test]
    fn unchanged_faces_are_copied_not_built() {
        let mut world = sign_world();
        let builder = sign_builder();
        let mut mesh = fresh(&builder, &world, IVec3::ZERO);
        mesh.opaque.iter_mut().for_each(|v| v.uv = [9.0; 2]);
        let lines = ["new".into(), String::new(), String::new(), String::new()];
        world.tiles.set_data([4, 5, 3], TileData::Sign { lines });
        rebuild(&builder, &world, &mut mesh, IVec3::ZERO);
        for part in &mesh.parts {
            let faces = &mesh.opaque[part.start as usize..part.end as usize];
            let copied = faces.iter().all(|v| v.uv == [9.0; 2]);
            assert_eq!(copied, part.at != [4, 5, 3], "{:?}", part.at);
        }
    }

    #[test]
    fn the_mesh_keeps_its_origin_until_the_camera_is_far_from_it() {
        let world = sign_world();
        let builder = sign_builder();
        let mut mesh = fresh(&builder, &world, IVec3::new(4, 5, 4));
        let near = IVec3::new(-30, 5, 4);
        rebuild(&builder, &world, &mut mesh, near);
        assert_eq!(mesh.origin, IVec3::new(4, 5, 4));
        let far = IVec3::new(4 + ORIGIN_RANGE + 1, 5, 4);
        rebuild(&builder, &world, &mut mesh, far);
        assert_eq!(mesh.origin, far);
        assert_eq!(mesh.opaque, fresh(&builder, &world, far).opaque);
    }

    #[test]
    fn an_ender_chest_next_to_an_open_one_stays() {
        let mut world = world_with_column();
        world.set_block(1, 5, 1, BlockState::new(ENDER_CHEST, 2));
        world.set_block(2, 5, 1, BlockState::new(ENDER_CHEST, 2));
        let builder = TileBuilder::new(sheet_with(&["chest/ender"]));
        let closed = fresh(&builder, &world, IVec3::ZERO).opaque.len();
        assert_eq!(closed, 2 * 3 * 24);
        world.tiles.open_lid([1, 5, 1], 1);
        assert_eq!(
            fresh(&builder, &world, IVec3::ZERO).opaque.len(),
            closed / 2
        );
    }

    #[test]
    fn a_chest_that_shuts_is_drawn_until_the_static_mesh_has_it() {
        let mut world = sign_world();
        let builder = sign_builder();
        let eye = [4.0, 5.0, 4.0];
        let moving = |world: &World, mesh: &StaticMesh| {
            let mut out = Vec::new();
            builder.build_dynamic(world, mesh, 0.0, 0.0, eye, &mut out);
            out.len() - 24 * mesh.banners.len()
        };
        let closed = fresh(&builder, &world, IVec3::ZERO);
        assert_eq!(moving(&world, &closed), 0);
        // Only the second half gets the message: the double chest opens as one all the same.
        world.tiles.open_lid([2, 5, 8], 1);
        let opened = fresh(&builder, &world, IVec3::ZERO);
        assert_eq!(opened.opaque.len(), closed.opaque.len() - 72);
        assert_eq!(moving(&world, &opened), 72);
        world.tiles.open_lid([2, 5, 8], 0);
        assert!(opened.has_moving(&world));
        assert_eq!(moving(&world, &opened), 72);
        world.set_block(1, 5, 8, BlockState::AIR);
        assert_eq!(moving(&world, &opened), 72, "the half that is left");
        world.set_block(2, 5, 8, BlockState::AIR);
        assert_eq!(moving(&world, &opened), 0);
    }

    #[test]
    fn banners_and_open_chests_outside_the_view_are_not_built() {
        let mut world = world_with_column();
        world.set_block(8, 5, 2, BlockState::new(STANDING_BANNER, 0));
        world.set_block(8, 5, 14, BlockState::new(STANDING_BANNER, 0));
        world.set_block(6, 5, 14, BlockState::new(54, 2));
        world.tiles.open_lid([6, 5, 14], 1);
        let builder = sign_builder();
        let mesh = fresh(&builder, &world, IVec3::ZERO);
        let eye = Vec3::new(8.5, 6.0, 8.5);
        let view = crate::Camera::new(eye, 0.0, 0.0).origin_frustum(1.0, Mat4::IDENTITY);
        let mut out = Vec::new();
        let eye = eye.to_array();
        builder.build_dynamic(&world, &mesh, 0.0, 0.0, eye, &mut out);
        assert_eq!(out.len(), 24 + 24 + 72);
        builder.build_dynamic_in(&world, &mesh, (0.0, 0.0), (eye, Some(&view)), &mut out);
        assert_eq!(out.len(), 24);
        assert!(out.iter().all(|v| v.position[2] < 8.0));
    }

    #[test]
    fn a_cuboid_has_its_six_faces_where_the_texture_layout_puts_them() {
        let mut out = Vec::new();
        let sheet = SheetRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        };
        painter_on(&mut out, sheet, [0; 2], [1.0; 4]).cuboid(
            &Mat4::IDENTITY,
            [16.0, 32.0, 48.0],
            [4.0, 8.0, 2.0],
            (10.0, 20.0),
            0.0,
        );
        assert_eq!(out.len(), 24);
        // Axis and side of each face, and the texel of its first and third corner.
        let faces = [
            (0, 1.0, [10.0, 22.0], [12.0, 30.0]),
            (0, 1.25, [16.0, 22.0], [18.0, 30.0]),
            (2, 3.0, [12.0, 22.0], [16.0, 30.0]),
            (2, 3.125, [18.0, 22.0], [22.0, 30.0]),
            (1, 2.0, [12.0, 20.0], [16.0, 22.0]),
            (1, 2.5, [16.0, 20.0], [20.0, 22.0]),
        ];
        for (quad, (axis, side, first, third)) in out.chunks(4).zip(faces) {
            assert!(
                quad.iter().all(|v| v.position[axis] == side),
                "{axis} {side}"
            );
            let texel = |v: &TileVertex| [v.uv[0] * SHEET_W, v.uv[1] * SHEET_H].map(f32::round);
            assert_eq!((texel(&quad[0]), texel(&quad[2])), (first, third));
            assert_ne!(quad[0].position, quad[2].position);
        }
    }

    #[test]
    fn packed_light_and_colour_keep_their_value() {
        for level in 0..=15u8 {
            let unpacked = f32::from(unorm_level(level)) / 65_535.0;
            assert_eq!(unpacked, f32::from(level) / 15.0, "{level}");
        }
        for byte in 0..=255u16 {
            assert_eq!(unorm(f32::from(byte) / 255.0), byte * 257);
        }
        assert_eq!((unorm(-1.0), unorm(2.0)), (0, u16::MAX));
        assert_eq!(std::mem::size_of::<TileVertex>(), 32);
    }

    #[test]
    fn beams_stay_inside_their_strip_of_the_sheet() {
        let mut world = world_with_column();
        world.set_block(1, 10, 1, BlockState::new(138, 0));
        pyramid(&mut world, [1, 10, 1], 1, 42);
        let mut sheet = sheet_with(&["font", "beam"]);
        sheet.rects.insert(
            "beam".into(),
            SheetRect {
                x: 0,
                y: 195,
                width: 16,
                height: 16,
            },
        );
        let builder = TileBuilder::new(sheet);
        let mut mesh = StaticMesh::default();
        builder.build_static(
            &world,
            &mut mesh,
            ([1.0, 10.0, 1.0], IVec3::ZERO),
            no_font(),
            no_slots,
        );
        assert_eq!(mesh.beams.len(), 4 * 8);
        for vertex in &mesh.beams {
            let [start, size] = vertex.light.map(|v| f32::from(v) / 65_535.0 * SHEET_H);
            assert!((195.0..195.05).contains(&start), "{start}");
            assert!((210.95..=211.0).contains(&(start + size)), "{size}");
        }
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
    fn block_entity_faces_are_lit_like_entities() {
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
