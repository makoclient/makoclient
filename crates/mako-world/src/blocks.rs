use std::collections::HashMap;
use std::sync::OnceLock;

use crate::BlockState;

pub const BLOCK_COUNT: usize = 198;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RenderKind {
    Air,
    Solid,
    Cutout,
    Translucent,
    Cross,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Face {
    Up,
    Down,
    North,
    South,
    East,
    West,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::Up,
        Face::Down,
        Face::North,
        Face::South,
        Face::East,
        Face::West,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn shade(self) -> f32 {
        match self {
            Face::Up => 1.0,
            Face::North | Face::South => 0.8,
            Face::East | Face::West => 0.6,
            Face::Down => 0.5,
        }
    }

    pub const fn normal(self) -> [i32; 3] {
        match self {
            Face::Up => [0, 1, 0],
            Face::Down => [0, -1, 0],
            Face::North => [0, 0, -1],
            Face::South => [0, 0, 1],
            Face::East => [1, 0, 0],
            Face::West => [-1, 0, 0],
        }
    }
}

pub mod tint {
    pub const NONE: u8 = 0;
    pub const GRASS: u8 = 1;
    pub const FOLIAGE: u8 = 2;
    pub const WATER: u8 = 3;
    pub const SPRUCE: u8 = 4;
    pub const BIRCH: u8 = 5;
    pub const LILY: u8 = 6;
    pub const DYNAMIC: u8 = 7;
    /// Biome colours of the block's own column, where the others are averages with its neighbours.
    pub const OWN_GRASS: u8 = 8;
    pub const OWN_FOLIAGE: u8 = 9;
    pub const COUNT: usize = 16;

    pub const fn blended(kind: u8) -> u8 {
        match kind {
            OWN_GRASS => GRASS,
            OWN_FOLIAGE => FOLIAGE,
            kind => kind,
        }
    }

    pub fn wire_color(power: u8) -> [u8; 3] {
        let f = f32::from(power.min(15)) / 15.0;
        let r = if power == 0 { 0.3 } else { f * 0.6 + 0.4 };
        let g = (f * f * 0.7 - 0.5).clamp(0.0, 1.0);
        let b = (f * f * 0.6 - 0.7).clamp(0.0, 1.0);
        [r, g, b].map(|c| (c * 255.0) as u8)
    }

    pub fn stem_color(age: u8) -> [u8; 3] {
        let age = u32::from(age.min(7));
        [age * 32, 255 - age * 8, age * 4].map(|c| c as u8)
    }

    pub const COLORS: [[u8; 3]; 7] = [
        [0xFF, 0xFF, 0xFF],
        [0x91, 0xBD, 0x59],
        [0x77, 0xAB, 0x2F],
        [0x3F, 0x76, 0xE4],
        [0x61, 0x99, 0x61],
        [0x80, 0xA7, 0x55],
        [0x20, 0x80, 0x30],
    ];

    pub fn color(index: u8) -> [u8; 3] {
        COLORS.get(usize::from(index)).copied().unwrap_or(COLORS[0])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockDef {
    pub name: &'static str,
    pub kind: RenderKind,
    pub occludes: bool,
}

const fn def(name: &'static str, kind: RenderKind, occludes: bool) -> BlockDef {
    BlockDef {
        name,
        kind,
        occludes,
    }
}

const fn solid(name: &'static str) -> BlockDef {
    def(name, RenderKind::Solid, true)
}

const fn cutout(name: &'static str) -> BlockDef {
    def(name, RenderKind::Cutout, false)
}

const fn translucent(name: &'static str) -> BlockDef {
    def(name, RenderKind::Translucent, false)
}

const fn cross(name: &'static str) -> BlockDef {
    def(name, RenderKind::Cross, false)
}

const fn unsupported(name: &'static str) -> BlockDef {
    def(name, RenderKind::Unsupported, false)
}

const UNKNOWN: BlockDef = unsupported("unknown");

static BLOCKS: [BlockDef; BLOCK_COUNT] = [
    def("air", RenderKind::Air, false),
    solid("stone"),
    solid("grass"),
    solid("dirt"),
    solid("cobblestone"),
    solid("planks"),
    cross("sapling"),
    solid("bedrock"),
    translucent("flowing_water"),
    translucent("water"),
    def("flowing_lava", RenderKind::Solid, false),
    def("lava", RenderKind::Solid, false),
    solid("sand"),
    solid("gravel"),
    solid("gold_ore"),
    solid("iron_ore"),
    solid("coal_ore"),
    solid("log"),
    cutout("leaves"),
    solid("sponge"),
    cutout("glass"),
    solid("lapis_ore"),
    solid("lapis_block"),
    solid("dispenser"),
    solid("sandstone"),
    solid("noteblock"),
    unsupported("bed"),
    unsupported("golden_rail"),
    unsupported("detector_rail"),
    unsupported("sticky_piston"),
    cross("web"),
    cross("tallgrass"),
    cross("deadbush"),
    unsupported("piston"),
    unsupported("piston_head"),
    solid("wool"),
    unsupported("piston_extension"),
    cross("yellow_flower"),
    cross("red_flower"),
    cross("brown_mushroom"),
    cross("red_mushroom"),
    solid("gold_block"),
    solid("iron_block"),
    solid("double_stone_slab"),
    unsupported("stone_slab"),
    solid("brick_block"),
    solid("tnt"),
    solid("bookshelf"),
    solid("mossy_cobblestone"),
    solid("obsidian"),
    unsupported("torch"),
    unsupported("fire"),
    cutout("mob_spawner"),
    unsupported("oak_stairs"),
    unsupported("chest"),
    unsupported("redstone_wire"),
    solid("diamond_ore"),
    solid("diamond_block"),
    solid("crafting_table"),
    unsupported("wheat"),
    unsupported("farmland"),
    solid("furnace"),
    solid("lit_furnace"),
    unsupported("standing_sign"),
    unsupported("wooden_door"),
    unsupported("ladder"),
    unsupported("rail"),
    unsupported("stone_stairs"),
    unsupported("wall_sign"),
    unsupported("lever"),
    unsupported("stone_pressure_plate"),
    unsupported("iron_door"),
    unsupported("wooden_pressure_plate"),
    solid("redstone_ore"),
    solid("lit_redstone_ore"),
    unsupported("unlit_redstone_torch"),
    unsupported("redstone_torch"),
    unsupported("stone_button"),
    unsupported("snow_layer"),
    translucent("ice"),
    solid("snow"),
    unsupported("cactus"),
    solid("clay"),
    cross("reeds"),
    solid("jukebox"),
    unsupported("fence"),
    solid("pumpkin"),
    solid("netherrack"),
    solid("soul_sand"),
    solid("glowstone"),
    unsupported("portal"),
    solid("lit_pumpkin"),
    unsupported("cake"),
    unsupported("unpowered_repeater"),
    unsupported("powered_repeater"),
    translucent("stained_glass"),
    unsupported("trapdoor"),
    solid("monster_egg"),
    solid("stonebrick"),
    solid("brown_mushroom_block"),
    solid("red_mushroom_block"),
    unsupported("iron_bars"),
    unsupported("glass_pane"),
    solid("melon_block"),
    unsupported("pumpkin_stem"),
    unsupported("melon_stem"),
    unsupported("vine"),
    unsupported("fence_gate"),
    unsupported("brick_stairs"),
    unsupported("stone_brick_stairs"),
    solid("mycelium"),
    unsupported("waterlily"),
    solid("nether_brick"),
    unsupported("nether_brick_fence"),
    unsupported("nether_brick_stairs"),
    unsupported("nether_wart"),
    unsupported("enchanting_table"),
    unsupported("brewing_stand"),
    unsupported("cauldron"),
    unsupported("end_portal"),
    unsupported("end_portal_frame"),
    solid("end_stone"),
    unsupported("dragon_egg"),
    solid("redstone_lamp"),
    solid("lit_redstone_lamp"),
    solid("double_wooden_slab"),
    unsupported("wooden_slab"),
    unsupported("cocoa"),
    unsupported("sandstone_stairs"),
    solid("emerald_ore"),
    unsupported("ender_chest"),
    unsupported("tripwire_hook"),
    unsupported("tripwire"),
    solid("emerald_block"),
    unsupported("spruce_stairs"),
    unsupported("birch_stairs"),
    unsupported("jungle_stairs"),
    solid("command_block"),
    cutout("beacon"),
    unsupported("cobblestone_wall"),
    unsupported("flower_pot"),
    unsupported("carrots"),
    unsupported("potatoes"),
    unsupported("wooden_button"),
    unsupported("skull"),
    unsupported("anvil"),
    unsupported("trapped_chest"),
    unsupported("light_weighted_pressure_plate"),
    unsupported("heavy_weighted_pressure_plate"),
    unsupported("unpowered_comparator"),
    unsupported("powered_comparator"),
    unsupported("daylight_detector"),
    solid("redstone_block"),
    solid("quartz_ore"),
    unsupported("hopper"),
    solid("quartz_block"),
    unsupported("quartz_stairs"),
    unsupported("activator_rail"),
    solid("dropper"),
    solid("stained_hardened_clay"),
    unsupported("stained_glass_pane"),
    cutout("leaves2"),
    solid("log2"),
    unsupported("acacia_stairs"),
    unsupported("dark_oak_stairs"),
    translucent("slime"),
    def("barrier", RenderKind::Air, false),
    unsupported("iron_trapdoor"),
    solid("prismarine"),
    solid("sea_lantern"),
    solid("hay_block"),
    unsupported("carpet"),
    solid("hardened_clay"),
    solid("coal_block"),
    solid("packed_ice"),
    cross("double_plant"),
    unsupported("standing_banner"),
    unsupported("wall_banner"),
    unsupported("daylight_detector_inverted"),
    solid("red_sandstone"),
    unsupported("red_sandstone_stairs"),
    solid("double_stone_slab2"),
    unsupported("stone_slab2"),
    unsupported("spruce_fence_gate"),
    unsupported("birch_fence_gate"),
    unsupported("jungle_fence_gate"),
    unsupported("dark_oak_fence_gate"),
    unsupported("acacia_fence_gate"),
    unsupported("spruce_fence"),
    unsupported("birch_fence"),
    unsupported("jungle_fence"),
    unsupported("dark_oak_fence"),
    unsupported("acacia_fence"),
    unsupported("spruce_door"),
    unsupported("birch_door"),
    unsupported("jungle_door"),
    unsupported("acacia_door"),
    unsupported("dark_oak_door"),
];

pub fn block_def(id: u16) -> &'static BlockDef {
    BLOCKS.get(usize::from(id)).unwrap_or(&UNKNOWN)
}

pub fn block_id(name: &str) -> Option<u16> {
    let path = name.strip_prefix("minecraft:").unwrap_or(name);
    if let Some(id) = BLOCKS.iter().position(|block| block.name == path) {
        return u16::try_from(id).ok();
    }
    let id = path.parse::<u16>().ok()?;
    (usize::from(id) < BLOCK_COUNT).then_some(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateRender {
    pub kind: RenderKind,
    pub occludes: bool,
    pub liquid: bool,
    pub top_half: bool,
    pub group: u16,
    pub tex: [u16; 6],
    pub particle: u16,
    pub overlay: [u16; 6],
    pub tint: [u8; 6],
}

static UNSUPPORTED_STATE: StateRender = StateRender {
    kind: RenderKind::Unsupported,
    occludes: false,
    liquid: false,
    top_half: false,
    group: 0,
    tex: [0; 6],
    particle: 0,
    overlay: [0; 6],
    tint: [0; 6],
};

#[derive(Debug)]
pub struct RenderTables {
    states: Vec<StateRender>,
    names: Vec<String>,
    double_plant_top: [(u16, u8); 6],
    snowy: StateRender,
}

impl RenderTables {
    pub fn state(&self, state: BlockState) -> &StateRender {
        self.states
            .get(usize::from(state.0))
            .unwrap_or(&UNSUPPORTED_STATE)
    }

    pub fn texture_names(&self) -> &[String] {
        &self.names
    }

    pub fn texture_name(&self, id: u16) -> &str {
        self.names.get(usize::from(id)).map_or("", String::as_str)
    }

    pub fn texture_id(&self, name: &str) -> Option<u16> {
        self.names
            .iter()
            .position(|n| n == name)
            .and_then(|i| u16::try_from(i).ok())
    }

    /// What grass, podzol and mycelium look like under snow.
    pub fn under_snow(&self, state: BlockState, above: BlockState) -> Option<&StateRender> {
        let turns_white = matches!((state.id(), state.meta()), (2 | 110, _) | (3, 2));
        (turns_white && matches!(above.id(), 78 | 80)).then_some(&self.snowy)
    }

    /// The upper half takes its kind from the block below and is a peony without one.
    pub fn double_plant_top(&self, below: BlockState) -> (u16, u8) {
        let kind = match (below.id(), usize::from(below.meta())) {
            (175, 6 | 7) => 0,
            (175, kind) => kind.min(5),
            _ => 5,
        };
        self.double_plant_top[kind]
    }
}

pub fn render_tables() -> &'static RenderTables {
    static TABLES: OnceLock<RenderTables> = OnceLock::new();
    TABLES.get_or_init(build_tables)
}

pub fn face_texture_name(state: BlockState, face: Face) -> &'static str {
    let tables = render_tables();
    tables.texture_name(tables.state(state).tex[face.index()])
}

const UP: usize = 0;
const DOWN: usize = 1;
const NORTH: usize = 2;
const SOUTH: usize = 3;
const EAST: usize = 4;
const WEST: usize = 5;
const SIDES: [usize; 4] = [NORTH, SOUTH, EAST, WEST];

const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "silver",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "big_oak"];
const DOUBLE_PLANTS: [&str; 6] = ["sunflower", "syringa", "grass", "fern", "rose", "paeonia"];

struct Interner {
    names: Vec<String>,
    map: HashMap<String, u16>,
}

impl Interner {
    fn new() -> Self {
        Self {
            names: vec![String::new()],
            map: HashMap::new(),
        }
    }

    fn id(&mut self, name: &str) -> u16 {
        if let Some(id) = self.map.get(name) {
            return *id;
        }
        let id = u16::try_from(self.names.len()).unwrap_or(0);
        self.names.push(name.to_owned());
        self.map.insert(name.to_owned(), id);
        id
    }
}

#[derive(Clone, Copy)]
struct Look {
    tex: [u16; 6],
    particle: u16,
    overlay: [u16; 6],
    tint: [u8; 6],
}

impl Look {
    const NONE: Look = Look {
        tex: [0; 6],
        particle: 0,
        overlay: [0; 6],
        tint: [0; 6],
    };

    fn particle(self) -> u16 {
        if self.particle != 0 {
            self.particle
        } else {
            self.tex
                .iter()
                .copied()
                .max_by_key(|tex| self.tex.iter().filter(|other| *other == tex).count())
                .unwrap_or(0)
        }
    }

    fn with_particle(mut self, tex: u16) -> Self {
        self.particle = tex;
        self
    }

    fn all(tex: u16) -> Self {
        Self {
            tex: [tex; 6],
            ..Self::NONE
        }
    }

    fn column(top: u16, side: u16, bottom: u16) -> Self {
        let mut look = Self::all(side);
        look.tex[UP] = top;
        look.tex[DOWN] = bottom;
        look
    }

    fn axis(axis: u8, end: u16, side: u16) -> Self {
        let mut look = Self::all(side);
        let ends = match axis {
            1 => [EAST, WEST],
            2 => [NORTH, SOUTH],
            _ => [UP, DOWN],
        };
        for f in ends {
            look.tex[f] = end;
        }
        look
    }

    fn tinted(mut self, tint: u8) -> Self {
        self.tint = [tint; 6];
        self
    }
}

fn pick<'a>(names: &[&'a str], meta: usize) -> &'a str {
    names
        .get(meta)
        .or(names.first())
        .copied()
        .unwrap_or("stone")
}

fn horizontal_facing(meta: u8) -> usize {
    match meta & 7 {
        3 => SOUTH,
        4 => WEST,
        5 => EAST,
        _ => NORTH,
    }
}

fn dispenser(t: &mut impl FnMut(&str) -> u16, prefix: &str, meta: u8) -> Look {
    let top = t("furnace_top");
    let side = t("furnace_side");
    let mut look = if meta & 7 < 2 {
        Look::all(top)
    } else {
        Look::column(top, side, top)
    };
    let horizontal = t(&format!("{prefix}_front_horizontal"));
    let vertical = t(&format!("{prefix}_front_vertical"));
    match meta & 7 {
        0 => look.tex[DOWN] = vertical,
        1 => look.tex[UP] = vertical,
        _ => {
            look.tex[horizontal_facing(meta)] = horizontal;
            look.particle = horizontal;
        }
    }
    if look.particle == 0 {
        look.particle = top;
    }
    look
}

fn furnace(t: &mut impl FnMut(&str) -> u16, lit: bool, meta: u8) -> Look {
    let top = t("furnace_top");
    let side = t("furnace_side");
    let mut look = Look::column(top, side, top);
    let front = t(if lit {
        "furnace_front_on"
    } else {
        "furnace_front_off"
    });
    look.tex[horizontal_facing(meta)] = front;
    look.with_particle(front)
}

fn pumpkin(t: &mut impl FnMut(&str) -> u16, lit: bool, meta: u8) -> Look {
    let top = t("pumpkin_top");
    let side = t("pumpkin_side");
    let mut look = Look::column(top, side, top);
    let front = match meta & 3 {
        0 => SOUTH,
        1 => WEST,
        2 => NORTH,
        _ => EAST,
    };
    let face = t(if lit {
        "pumpkin_face_on"
    } else {
        "pumpkin_face_off"
    });
    look.tex[front] = face;
    look.with_particle(face)
}

fn mushroom_block(t: &mut impl FnMut(&str) -> u16, skin: &str, meta: u8) -> Look {
    let cap = t(skin);
    let inside = t("mushroom_block_inside");
    let stem = t("mushroom_block_skin_stem");
    let mut look = Look::all(inside);
    let caps: &[usize] = match meta {
        1 => &[UP, WEST, NORTH],
        2 => &[UP, NORTH],
        3 => &[UP, NORTH, EAST],
        4 => &[UP, WEST],
        5 => &[UP],
        6 => &[UP, EAST],
        7 => &[UP, SOUTH, WEST],
        8 => &[UP, SOUTH],
        9 => &[UP, SOUTH, EAST],
        14 => &[UP, DOWN, NORTH, SOUTH, EAST, WEST],
        _ => &[],
    };
    for &f in caps {
        look.tex[f] = cap;
    }
    match meta {
        10 => {
            for f in SIDES {
                look.tex[f] = stem;
            }
        }
        15 => look = Look::all(stem),
        _ => {}
    }
    look.with_particle(inside)
}

fn sandstone(t: &mut impl FnMut(&str) -> u16, prefix: &str, meta: u8) -> Look {
    let top = t(&format!("{prefix}_top"));
    let bottom = t(&if meta == 0 {
        format!("{prefix}_bottom")
    } else {
        format!("{prefix}_top")
    });
    let side = match meta {
        1 => t(&format!("{prefix}_carved")),
        2 => t(&format!("{prefix}_smooth")),
        _ => t(&format!("{prefix}_normal")),
    };
    Look::column(top, side, bottom)
}

fn quartz(t: &mut impl FnMut(&str) -> u16, meta: u8) -> Look {
    match meta {
        1 => Look::column(
            t("quartz_block_chiseled_top"),
            t("quartz_block_chiseled"),
            t("quartz_block_chiseled_top"),
        ),
        2..=4 => Look::axis(
            meta - 2,
            t("quartz_block_lines_top"),
            t("quartz_block_lines"),
        ),
        _ => Look::column(
            t("quartz_block_top"),
            t("quartz_block_side"),
            t("quartz_block_bottom"),
        ),
    }
}

fn double_slab(t: &mut impl FnMut(&str) -> u16, meta: u8) -> Look {
    match (meta & 7, meta) {
        (0, 8) => Look::all(t("stone_slab_top")),
        (1, 9) => Look::all(t("sandstone_top")),
        (7, 15) => Look::all(t("quartz_block_top")),
        (1, _) => sandstone(t, "sandstone", 0),
        (2, _) => Look::all(t("planks_oak")),
        (3, _) => Look::all(t("cobblestone")),
        (4, _) => Look::all(t("brick")),
        (5, _) => Look::all(t("stonebrick")),
        (6, _) => Look::all(t("nether_brick")),
        (7, _) => quartz(t, 0),
        _ => Look::column(
            t("stone_slab_top"),
            t("stone_slab_side"),
            t("stone_slab_top"),
        ),
    }
}

fn look(b: &mut Interner, id: u16, meta: u8) -> Look {
    let mut t = |name: &str| b.id(name);
    let m = usize::from(meta);
    match id {
        1 => Look::all(t(pick(
            &[
                "stone",
                "stone_granite",
                "stone_granite_smooth",
                "stone_diorite",
                "stone_diorite_smooth",
                "stone_andesite",
                "stone_andesite_smooth",
            ],
            m,
        ))),
        2 => {
            let mut look = Look::column(t("grass_top"), t("grass_side"), t("dirt"));
            let overlay = t("grass_side_overlay");
            look.particle = t("dirt");
            look.tint[UP] = tint::GRASS;
            for f in SIDES {
                look.overlay[f] = overlay;
                look.tint[f] = tint::GRASS;
            }
            look
        }
        3 => match meta {
            1 => Look::all(t("coarse_dirt")),
            2 => Look::column(t("dirt_podzol_top"), t("dirt_podzol_side"), t("dirt")),
            _ => Look::all(t("dirt")),
        },
        4 => Look::all(t("cobblestone")),
        5 => Look::all(t(&format!("planks_{}", pick(&WOODS, m)))),
        6 => {
            let names = [
                "sapling_oak",
                "sapling_spruce",
                "sapling_birch",
                "sapling_jungle",
                "sapling_acacia",
                "sapling_roofed_oak",
            ];
            Look::all(t(pick(&names, m & 7)))
        }
        7 => Look::all(t("bedrock")),
        8 | 9 => {
            Look::column(t("water_still"), t("water_flow"), t("water_still")).tinted(tint::WATER)
        }
        10 | 11 => Look::column(t("lava_still"), t("lava_flow"), t("lava_still")),
        12 => Look::all(t(if meta == 1 { "red_sand" } else { "sand" })),
        13 => Look::all(t("gravel")),
        14 => Look::all(t("gold_ore")),
        15 => Look::all(t("iron_ore")),
        16 => Look::all(t("coal_ore")),
        17 | 162 => {
            let wood = if id == 17 {
                pick(&WOODS, m & 3)
            } else {
                pick(&WOODS[4..], m & 1)
            };
            let bark = t(&format!("log_{wood}"));
            match (meta >> 2) & 3 {
                3 => Look::all(bark),
                axis => Look::axis(axis, t(&format!("log_{wood}_top")), bark),
            }
        }
        18 | 161 => {
            let (wood, tint) = if id == 18 {
                let tint = match meta & 3 {
                    1 => tint::SPRUCE,
                    2 => tint::BIRCH,
                    _ => tint::FOLIAGE,
                };
                (pick(&WOODS, m & 3), tint)
            } else {
                (pick(&WOODS[4..], m & 1), tint::FOLIAGE)
            };
            Look::all(t(&format!("leaves_{wood}"))).tinted(tint)
        }
        19 => Look::all(t(if meta == 1 { "sponge_wet" } else { "sponge" })),
        20 => Look::all(t("glass")),
        21 => Look::all(t("lapis_ore")),
        22 => Look::all(t("lapis_block")),
        23 => dispenser(&mut t, "dispenser", meta),
        24 => sandstone(&mut t, "sandstone", meta),
        25 => Look::all(t("noteblock")),
        30 => Look::all(t("web")),
        31 => match meta {
            1 => Look::all(t("tallgrass")).tinted(tint::OWN_GRASS),
            2 => Look::all(t("fern")).tinted(tint::OWN_GRASS),
            _ => Look::all(t("deadbush")),
        },
        32 => Look::all(t("deadbush")),
        35 => Look::all(t(&format!("wool_colored_{}", COLORS[m]))),
        37 => Look::all(t("flower_dandelion")),
        38 => {
            let names = [
                "flower_rose",
                "flower_blue_orchid",
                "flower_allium",
                "flower_houstonia",
                "flower_tulip_red",
                "flower_tulip_orange",
                "flower_tulip_white",
                "flower_tulip_pink",
                "flower_oxeye_daisy",
            ];
            Look::all(t(pick(&names, m)))
        }
        39 => Look::all(t("mushroom_brown")),
        40 => Look::all(t("mushroom_red")),
        41 => Look::all(t("gold_block")),
        42 => Look::all(t("iron_block")),
        43 => double_slab(&mut t, meta),
        45 => Look::all(t("brick")),
        46 => Look::column(t("tnt_top"), t("tnt_side"), t("tnt_bottom")),
        47 => {
            let planks = t("planks_oak");
            Look::column(planks, t("bookshelf"), planks)
        }
        48 => Look::all(t("cobblestone_mossy")),
        49 => Look::all(t("obsidian")),
        52 => Look::all(t("mob_spawner")),
        56 => Look::all(t("diamond_ore")),
        57 => Look::all(t("diamond_block")),
        58 => {
            let mut look = Look::column(
                t("crafting_table_top"),
                t("crafting_table_side"),
                t("planks_oak"),
            );
            let front = t("crafting_table_front");
            look.tex[NORTH] = front;
            look.tex[WEST] = front;
            look
        }
        61 => furnace(&mut t, false, meta),
        62 => furnace(&mut t, true, meta),
        73 | 74 => Look::all(t("redstone_ore")),
        79 => Look::all(t("ice")),
        80 => Look::all(t("snow")),
        82 => Look::all(t("clay")),
        83 => Look::all(t("reeds")).tinted(tint::OWN_GRASS),
        84 => {
            let side = t("jukebox_side");
            Look::column(t("jukebox_top"), side, side)
        }
        86 => pumpkin(&mut t, false, meta),
        87 => Look::all(t("netherrack")),
        88 => Look::all(t("soul_sand")),
        89 => Look::all(t("glowstone")),
        91 => pumpkin(&mut t, true, meta),
        95 => Look::all(t(&format!("glass_{}", COLORS[m]))),
        97 => {
            let names = [
                "stone",
                "cobblestone",
                "stonebrick",
                "stonebrick_mossy",
                "stonebrick_cracked",
                "stonebrick_carved",
            ];
            Look::all(t(pick(&names, m)))
        }
        98 => {
            let names = [
                "stonebrick",
                "stonebrick_mossy",
                "stonebrick_cracked",
                "stonebrick_carved",
            ];
            Look::all(t(pick(&names, m)))
        }
        99 => mushroom_block(&mut t, "mushroom_block_skin_brown", meta),
        100 => mushroom_block(&mut t, "mushroom_block_skin_red", meta),
        103 => {
            let top = t("melon_top");
            Look::column(top, t("melon_side"), top)
        }
        110 => Look::column(t("mycelium_top"), t("mycelium_side"), t("dirt")),
        112 => Look::all(t("nether_brick")),
        121 => Look::all(t("end_stone")),
        123 => Look::all(t("redstone_lamp_off")),
        124 => Look::all(t("redstone_lamp_on")),
        125 => Look::all(t(&format!("planks_{}", pick(&WOODS, m)))),
        129 => Look::all(t("emerald_ore")),
        133 => Look::all(t("emerald_block")),
        137 => Look::all(t("command_block")),
        138 => Look::all(t("beacon")).with_particle(t("glass")),
        152 => Look::all(t("redstone_block")),
        153 => Look::all(t("quartz_ore")),
        155 => quartz(&mut t, meta),
        158 => dispenser(&mut t, "dropper", meta),
        159 => Look::all(t(&format!("hardened_clay_stained_{}", COLORS[m]))),
        165 => Look::all(t("slime")),
        168 => Look::all(t(match meta {
            1 => "prismarine_bricks",
            2 => "prismarine_dark",
            _ => "prismarine_rough",
        })),
        169 => Look::all(t("sea_lantern")),
        170 => Look::axis((meta >> 2) & 3, t("hay_block_top"), t("hay_block_side")),
        172 => Look::all(t("hardened_clay")),
        173 => Look::all(t("coal_block")),
        174 => Look::all(t("ice_packed")),
        175 => {
            let kind = pick(&DOUBLE_PLANTS, m & 7);
            let half = if meta & 8 != 0 { "top" } else { "bottom" };
            let tint = if matches!(m & 7, 2 | 3) {
                tint::GRASS
            } else {
                tint::NONE
            };
            Look::all(t(&format!("double_plant_{kind}_{half}"))).tinted(tint)
        }
        179 => sandstone(&mut t, "red_sandstone", meta),
        181 => match meta {
            8 => Look::all(t("red_sandstone_top")),
            _ => sandstone(&mut t, "red_sandstone", 0),
        },
        _ => Look::NONE,
    }
}

fn group_of(id: u16, meta: u8) -> u16 {
    match id {
        20 => 1,
        79 => 2,
        8 | 9 => 3,
        10 | 11 => 4,
        165 => 5,
        95 => 0x100 + u16::from(meta),
        _ => 0,
    }
}

fn unrendered_particle(id: u16) -> Option<&'static str> {
    match id {
        54 | 63 | 68 | 146 | 176 | 177 => Some("planks_oak"),
        130 => Some("obsidian"),
        144 => Some("soul_sand"),
        _ => None,
    }
}

fn build_tables() -> RenderTables {
    let mut interner = Interner::new();
    let mut states = Vec::with_capacity(BLOCK_COUNT * 16);
    for (id, block) in BLOCKS.iter().enumerate() {
        let id = id as u16;
        for meta in 0..16u8 {
            let rendered = !matches!(block.kind, RenderKind::Air | RenderKind::Unsupported);
            let look = if rendered {
                look(&mut interner, id, meta)
            } else {
                Look::NONE
            };
            let particle = match unrendered_particle(id) {
                Some(name) if !rendered => interner.id(name),
                _ => look.particle(),
            };
            states.push(StateRender {
                kind: block.kind,
                occludes: block.occludes,
                liquid: matches!(id, 8..=11),
                top_half: id == 175 && meta & 8 != 0,
                group: group_of(id, meta),
                tex: look.tex,
                particle,
                overlay: look.overlay,
                tint: look.tint,
            });
        }
    }
    let mut double_plant_top = [(0u16, 0u8); 6];
    for (i, kind) in DOUBLE_PLANTS.iter().enumerate() {
        let tint = if matches!(i, 2 | 3) {
            tint::GRASS
        } else {
            tint::NONE
        };
        double_plant_top[i] = (interner.id(&format!("double_plant_{kind}_top")), tint);
    }
    let side = interner.id("grass_side_snowed");
    let [top, bottom] = ["grass_top", "dirt"].map(|name| interner.id(name));
    let snowy = StateRender {
        tex: [top, bottom, side, side, side, side],
        overlay: [0; 6],
        tint: [tint::NONE; 6],
        ..states[2 * 16]
    };
    RenderTables {
        states,
        snowy,
        names: interner.names,
        double_plant_top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(id: u16, meta: u8, face: Face) -> &'static str {
        face_texture_name(BlockState::new(id, meta), face)
    }

    #[test]
    fn table_covers_ids_zero_to_197() {
        assert_eq!(BLOCKS.len(), 198);
        assert_eq!(block_def(0).name, "air");
        assert_eq!(block_def(1).name, "stone");
        assert_eq!(block_def(35).name, "wool");
        assert_eq!(block_def(95).name, "stained_glass");
        assert_eq!(block_def(175).name, "double_plant");
        assert_eq!(block_def(197).name, "dark_oak_door");
        assert_eq!(block_def(198).kind, RenderKind::Unsupported);
        assert_eq!(block_def(4095).kind, RenderKind::Unsupported);
    }

    #[test]
    fn grass_faces() {
        assert_eq!(name(2, 0, Face::Up), "grass_top");
        assert_eq!(name(2, 0, Face::Down), "dirt");
        assert_eq!(name(2, 0, Face::North), "grass_side");
        let t = render_tables();
        let s = t.state(BlockState::new(2, 0));
        assert_eq!(
            t.texture_name(s.overlay[Face::East.index()]),
            "grass_side_overlay"
        );
        assert_eq!(s.overlay[Face::Up.index()], 0);
        assert_eq!(s.tint[Face::Up.index()], tint::GRASS);
        assert_eq!(s.tint[Face::Down.index()], tint::NONE);
        assert_eq!(s.tint[Face::West.index()], tint::GRASS);
    }

    #[test]
    fn log_axis_follows_meta() {
        assert_eq!(name(17, 0, Face::Up), "log_oak_top");
        assert_eq!(name(17, 0, Face::North), "log_oak");
        assert_eq!(name(17, 4, Face::East), "log_oak_top");
        assert_eq!(name(17, 4, Face::Up), "log_oak");
        assert_eq!(name(17, 8, Face::South), "log_oak_top");
        assert_eq!(name(17, 8, Face::East), "log_oak");
        assert_eq!(name(17, 12, Face::Up), "log_oak");
        assert_eq!(name(17, 2, Face::Up), "log_birch_top");
        assert_eq!(name(162, 1, Face::Down), "log_big_oak_top");
        assert_eq!(name(162, 0, Face::Down), "log_acacia_top");
    }

    #[test]
    fn colour_meta_selects_texture() {
        assert_eq!(name(35, 0, Face::Up), "wool_colored_white");
        assert_eq!(name(35, 14, Face::North), "wool_colored_red");
        assert_eq!(name(35, 15, Face::Down), "wool_colored_black");
        assert_eq!(name(95, 11, Face::East), "glass_blue");
        assert_eq!(name(159, 5, Face::West), "hardened_clay_stained_lime");
    }

    #[test]
    fn variants_and_facing() {
        assert_eq!(name(1, 3, Face::Up), "stone_diorite");
        assert_eq!(name(5, 2, Face::Up), "planks_birch");
        assert_eq!(name(24, 0, Face::Up), "sandstone_top");
        assert_eq!(name(24, 0, Face::East), "sandstone_normal");
        assert_eq!(name(24, 0, Face::Down), "sandstone_bottom");
        assert_eq!(name(24, 1, Face::East), "sandstone_carved");
        assert_eq!(name(155, 0, Face::East), "quartz_block_side");
        assert_eq!(name(155, 2, Face::Up), "quartz_block_lines_top");
        assert_eq!(name(61, 2, Face::North), "furnace_front_off");
        assert_eq!(name(61, 2, Face::South), "furnace_side");
        assert_eq!(name(62, 5, Face::East), "furnace_front_on");
        assert_eq!(name(86, 0, Face::South), "pumpkin_face_off");
        assert_eq!(name(86, 0, Face::North), "pumpkin_side");
        assert_eq!(name(91, 2, Face::North), "pumpkin_face_on");
        assert_eq!(name(23, 3, Face::South), "dispenser_front_horizontal");
        assert_eq!(name(158, 1, Face::Up), "dropper_front_vertical");
        assert_eq!(name(46, 0, Face::Down), "tnt_bottom");
    }

    #[test]
    fn tints() {
        let t = render_tables();
        let leaf = |meta| t.state(BlockState::new(18, meta)).tint[0];
        assert_eq!(leaf(0), tint::FOLIAGE);
        assert_eq!(leaf(1), tint::SPRUCE);
        assert_eq!(leaf(2), tint::BIRCH);
        assert_eq!(t.state(BlockState::new(9, 0)).tint[0], tint::WATER);
        assert_eq!(t.state(BlockState::new(31, 1)).tint[0], tint::OWN_GRASS);
        assert_eq!(t.state(BlockState::new(1, 0)).tint[0], tint::NONE);
        assert_eq!(tint::color(tint::GRASS), [0x91, 0xBD, 0x59]);
        assert_eq!(tint::color(tint::FOLIAGE), [0x77, 0xAB, 0x2F]);
        assert_eq!(tint::color(tint::WATER), [0x3F, 0x76, 0xE4]);
    }

    #[test]
    fn kinds_and_occlusion() {
        let t = render_tables();
        let k = |id| t.state(BlockState::new(id, 0));
        assert_eq!(k(0).kind, RenderKind::Air);
        assert_eq!(k(1).kind, RenderKind::Solid);
        assert!(k(1).occludes);
        assert_eq!(k(18).kind, RenderKind::Cutout);
        assert!(!k(18).occludes);
        assert_eq!(k(20).kind, RenderKind::Cutout);
        assert_eq!(k(9).kind, RenderKind::Translucent);
        assert!(!k(9).occludes);
        assert_eq!(k(37).kind, RenderKind::Cross);
        assert_eq!(k(53).kind, RenderKind::Unsupported);
        assert_eq!(k(300).kind, RenderKind::Unsupported);
        assert_eq!(
            t.state(BlockState::new(300, 5)).kind,
            RenderKind::Unsupported
        );
        assert_ne!(k(8).group, 0);
        assert_eq!(k(8).group, k(9).group);
        assert_ne!(
            t.state(BlockState::new(95, 1)).group,
            t.state(BlockState::new(95, 2)).group
        );
        assert_eq!(k(18).group, 0);
    }

    #[test]
    fn rendered_states_have_textures() {
        let t = render_tables();
        for id in 0..BLOCK_COUNT as u16 {
            for meta in 0..16 {
                let s = t.state(BlockState::new(id, meta));
                let rendered = !matches!(s.kind, RenderKind::Air | RenderKind::Unsupported);
                if rendered {
                    assert!(
                        s.tex.iter().all(|&tex| tex != 0),
                        "{} meta {meta}",
                        block_def(id).name
                    );
                } else {
                    assert!(s.tex.iter().all(|&tex| tex == 0));
                }
            }
        }
    }

    fn particle(id: u16, meta: u8) -> &'static str {
        let tables = render_tables();
        tables.texture_name(tables.state(BlockState::new(id, meta)).particle)
    }

    #[test]
    fn particle_textures_follow_the_vanilla_models() {
        assert_eq!(particle(1, 0), "stone");
        assert_eq!(particle(1, 1), "stone_granite");
        assert_eq!(particle(2, 0), "dirt");
        assert_eq!(particle(3, 0), "dirt");
        assert_eq!(particle(3, 1), "coarse_dirt");
        assert_eq!(particle(12, 0), "sand");
        assert_eq!(particle(12, 1), "red_sand");
        assert_eq!(particle(13, 0), "gravel");
        assert_eq!(particle(17, 0), "log_oak");
        assert_eq!(particle(17, 4), "log_oak");
        assert_eq!(particle(17, 9), "log_spruce");
        assert_eq!(particle(18, 0), "leaves_oak");
        assert_eq!(particle(18, 1), "leaves_spruce");
        assert_eq!(particle(20, 0), "glass");
        for (id, ore) in [
            (14, "gold_ore"),
            (15, "iron_ore"),
            (16, "coal_ore"),
            (56, "diamond_ore"),
        ] {
            assert_eq!(particle(id, 0), ore);
        }
        assert_eq!(particle(24, 0), "sandstone_normal");
        assert_eq!(particle(46, 0), "tnt_side");
        assert_eq!(particle(58, 0), "crafting_table_front");
        assert_eq!(particle(54, 2), "planks_oak");
        assert_eq!(particle(130, 4), "obsidian");
    }

    #[test]
    fn oriented_blocks_use_their_front_as_the_particle_texture() {
        for facing in 2..=5 {
            assert_eq!(particle(61, facing), "furnace_front_off");
            assert_eq!(particle(62, facing), "furnace_front_on");
            assert_eq!(particle(23, facing), "dispenser_front_horizontal");
            assert_eq!(particle(158, facing), "dropper_front_horizontal");
        }
        assert_eq!(particle(23, 0), "furnace_top");
        assert_eq!(particle(86, 0), "pumpkin_face_off");
        assert_eq!(particle(91, 2), "pumpkin_face_on");
        assert_eq!(particle(99, 14), "mushroom_block_inside");
    }

    #[test]
    fn every_rendered_state_has_a_particle_texture() {
        let t = render_tables();
        for id in 0..BLOCK_COUNT as u16 {
            for meta in 0..16 {
                let s = t.state(BlockState::new(id, meta));
                if !matches!(s.kind, RenderKind::Air | RenderKind::Unsupported) {
                    assert_ne!(s.particle, 0, "{} meta {meta}", block_def(id).name);
                }
            }
        }
    }

    #[test]
    fn texture_ids_fit_the_vertex_format() {
        let t = render_tables();
        assert!(t.texture_names().len() < 1024);
        assert_eq!(t.texture_name(0), "");
        assert_eq!(t.texture_id("stone"), t.texture_id("stone"));
        assert!(t.texture_id("wool_colored_red").is_some());
        assert!(t.texture_id("not_a_texture").is_none());
    }

    #[test]
    fn double_plant_halves() {
        let t = render_tables();
        assert_eq!(name(175, 2, Face::North), "double_plant_grass_bottom");
        assert!(t.state(BlockState::new(175, 8)).top_half);
        assert!(!t.state(BlockState::new(175, 2)).top_half);
        let (tex, tint) = t.double_plant_top(BlockState::new(175, 2));
        assert_eq!(t.texture_name(tex), "double_plant_grass_top");
        assert_eq!(tint, tint::GRASS);
        let (tex, tint) = t.double_plant_top(BlockState::new(175, 0));
        assert_eq!(t.texture_name(tex), "double_plant_sunflower_top");
        assert_eq!(tint, tint::NONE);
    }

    #[test]
    fn face_shades_match_vanilla() {
        assert_eq!(Face::Up.shade(), 1.0);
        assert_eq!(Face::North.shade(), 0.8);
        assert_eq!(Face::South.shade(), 0.8);
        assert_eq!(Face::East.shade(), 0.6);
        assert_eq!(Face::West.shade(), 0.6);
        assert_eq!(Face::Down.shade(), 0.5);
    }

    #[test]
    fn block_ids_by_registry_name() {
        assert_eq!(block_id("minecraft:stone"), Some(1));
        assert_eq!(block_id("stone"), Some(1));
        assert_eq!(block_id("minecraft:redstone_wire"), Some(55));
        assert_eq!(block_id("dark_oak_door"), Some(197));
        assert_eq!(block_id("1"), Some(1));
        assert_eq!(block_id("198"), None);
        assert_eq!(block_id("minecraft:unknown_block"), None);
        assert_eq!(block_id("other:stone"), None);
    }
}
