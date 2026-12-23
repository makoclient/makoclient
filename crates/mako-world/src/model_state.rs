use crate::BlockState;
use crate::blocks::render_tables;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dynamic {
    Static,
    /// One of four quarter turns, picked by the position.
    Turned,
    Stairs,
    Fence,
    Pane,
    Wall,
    Gate,
    Door,
    Vine,
    Wire,
    Tripwire,
    Stem,
    Fire,
    Repeater,
    Hook,
    Pot,
    /// A piston head with its long arm, or with the short one that it only has while it moves.
    PistonHead,
}

pub const STAIRS_STRAIGHT: u8 = 0;
pub const STAIRS_INNER_LEFT: u8 = 1;
pub const STAIRS_INNER_RIGHT: u8 = 2;
pub const STAIRS_OUTER_LEFT: u8 = 3;
pub const STAIRS_OUTER_RIGHT: u8 = 4;
pub const WALL_UP: u8 = 16;
pub const FIRE_UPPER: u8 = 16;
pub const FIRE_ALT: u8 = 64;
pub const FIRE_FLIP: u8 = 128;
pub const WIRE_NONE: u8 = 0;
pub const SHORT_HEAD: u8 = 1;
pub const WIRE_SIDE: u8 = 1;
pub const WIRE_UP: u8 = 2;

const SIDES: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const FACING_EAST_FIRST: [usize; 4] = [1, 3, 2, 0];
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

const STAIRS: [(u16, &str); 13] = [
    (53, "oak_stairs"),
    (67, "stone_stairs"),
    (108, "brick_stairs"),
    (109, "stone_brick_stairs"),
    (114, "nether_brick_stairs"),
    (128, "sandstone_stairs"),
    (134, "spruce_stairs"),
    (135, "birch_stairs"),
    (136, "jungle_stairs"),
    (156, "quartz_stairs"),
    (163, "acacia_stairs"),
    (164, "dark_oak_stairs"),
    (180, "red_sandstone_stairs"),
];

const FENCES: [(u16, &str); 7] = [
    (85, "fence"),
    (113, "nether_brick_fence"),
    (188, "spruce_fence"),
    (189, "birch_fence"),
    (190, "jungle_fence"),
    (191, "dark_oak_fence"),
    (192, "acacia_fence"),
];

const GATES: [(u16, &str); 6] = [
    (107, "fence_gate"),
    (183, "spruce_fence_gate"),
    (184, "birch_fence_gate"),
    (185, "jungle_fence_gate"),
    (186, "dark_oak_fence_gate"),
    (187, "acacia_fence_gate"),
];

const DOORS: [(u16, &str); 7] = [
    (64, "wooden_door"),
    (71, "iron_door"),
    (193, "spruce_door"),
    (194, "birch_door"),
    (195, "jungle_door"),
    (196, "acacia_door"),
    (197, "dark_oak_door"),
];

const SLAB_FILES: [&str; 8] = [
    "stone_slab",
    "sandstone_slab",
    "wood_old_slab",
    "cobblestone_slab",
    "brick_slab",
    "stone_brick_slab",
    "nether_brick_slab",
    "quartz_slab",
];
const WOOD_SLAB_FILES: [&str; 6] = [
    "oak_slab",
    "spruce_slab",
    "birch_slab",
    "jungle_slab",
    "acacia_slab",
    "dark_oak_slab",
];
const RAIL_SHAPES: [&str; 10] = [
    "north_south",
    "east_west",
    "ascending_east",
    "ascending_west",
    "ascending_north",
    "ascending_south",
    "south_east",
    "south_west",
    "north_west",
    "north_east",
];
const LEVER_FACINGS: [&str; 8] = [
    "down_x", "east", "west", "south", "north", "up_z", "up_x", "down_z",
];
const BUTTON_FACINGS: [&str; 6] = ["down", "east", "west", "south", "north", "up"];
const PISTON_FACINGS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const HORIZONTAL: [&str; 4] = ["south", "west", "north", "east"];
const HORIZONTAL_VECTORS: [(i32, i32); 4] = [(0, 1), (-1, 0), (0, -1), (1, 0)];
const SIDE_NAMES: [&str; 4] = ["north", "east", "south", "west"];
const WIRE_NAMES: [&str; 3] = ["none", "side", "up"];
const POT_CONTENTS: [&str; 21] = [
    "rose",
    "blue_orchid",
    "allium",
    "houstonia",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "dandelion",
    "oak_sapling",
    "spruce_sapling",
    "birch_sapling",
    "jungle_sapling",
    "acacia_sapling",
    "dark_oak_sapling",
    "mushroom_red",
    "mushroom_brown",
    "dead_bush",
    "fern",
    "cactus",
];
const TRAPDOOR_FACINGS: [&str; 4] = ["north", "south", "west", "east"];
const DOOR_FACINGS: [&str; 4] = ["east", "south", "west", "north"];
/// Half doors show the last state registered for their metadata: closed, facing east, hinge right.
const LONE_UPPER_DOOR: u8 = 0;
const LONE_LOWER_DOOR: u8 = 1;

fn lookup(table: &[(u16, &'static str)], id: u16) -> Option<&'static str> {
    table.iter().find(|(i, _)| *i == id).map(|(_, f)| *f)
}

fn flag(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

pub fn dynamic(id: u16) -> Option<Dynamic> {
    if lookup(&STAIRS, id).is_some() {
        return Some(Dynamic::Stairs);
    }
    if lookup(&FENCES, id).is_some() {
        return Some(Dynamic::Fence);
    }
    if lookup(&GATES, id).is_some() {
        return Some(Dynamic::Gate);
    }
    if lookup(&DOORS, id).is_some() {
        return Some(Dynamic::Door);
    }
    Some(match id {
        101 | 102 | 160 => Dynamic::Pane,
        139 => Dynamic::Wall,
        106 => Dynamic::Vine,
        55 => Dynamic::Wire,
        132 => Dynamic::Tripwire,
        104 | 105 => Dynamic::Stem,
        51 => Dynamic::Fire,
        93 | 94 => Dynamic::Repeater,
        131 => Dynamic::Hook,
        111 => Dynamic::Turned,
        140 => Dynamic::Pot,
        34 => Dynamic::PistonHead,
        26 | 27 | 28 | 29 | 33 | 44 | 50 | 59 | 60 | 65 | 66 | 69 | 70 | 72 | 75 | 76 | 77 | 90
        | 78 | 81 | 92 | 96 | 115 | 116 | 117 | 118 | 120 | 122 | 126 | 127 | 138 | 141 | 142
        | 143 | 145 | 147 | 148 | 149 | 150 | 151 | 154 | 157 | 165 | 167 | 171 | 178 | 182 => {
            Dynamic::Static
        }
        _ => return None,
    })
}

pub fn code_count(kind: Dynamic) -> usize {
    match kind {
        Dynamic::Static => 1,
        Dynamic::Turned => 4,
        Dynamic::Stairs => 5,
        Dynamic::Fence | Dynamic::Pane => 16,
        Dynamic::Wall => 32,
        Dynamic::Gate | Dynamic::Vine | Dynamic::Repeater | Dynamic::Hook | Dynamic::PistonHead => {
            2
        }
        Dynamic::Door => 8,
        Dynamic::Wire | Dynamic::Fire => 256,
        Dynamic::Pot => POT_CONTENTS.len() + 1,
        Dynamic::Tripwire => 16,
        Dynamic::Stem => 5,
    }
}

pub fn model_tint(id: u16) -> u8 {
    match id {
        106 => crate::blocks::tint::OWN_FOLIAGE,
        111 => crate::blocks::tint::LILY,
        55 | 104 | 105 => crate::blocks::tint::DYNAMIC,
        140 => crate::blocks::tint::OWN_GRASS,
        _ => crate::blocks::tint::NONE,
    }
}

pub fn dynamic_tint(state: BlockState) -> Option<[u8; 3]> {
    match state.id() {
        55 => Some(crate::blocks::tint::wire_color(state.meta())),
        104 | 105 => Some(crate::blocks::tint::stem_color(state.meta() & 7)),
        _ => None,
    }
}

fn connect_bits(bits: u8) -> String {
    let on = |side: u8| flag(bits & (1 << side) != 0);
    format!(
        "east={},north={},south={},west={}",
        on(1),
        on(0),
        on(2),
        on(3)
    )
}

pub fn model_state(state: BlockState, code: u8) -> Option<(String, String)> {
    let id = state.id();
    let meta = state.meta();
    let m = usize::from(meta);
    let own = |file: &str, key: String| Some((file.to_string(), key));
    if let Some(file) = lookup(&STAIRS, id) {
        let facing = ["east", "west", "south", "north"][m & 3];
        let half = if meta & 4 != 0 { "top" } else { "bottom" };
        let shape = [
            "straight",
            "inner_left",
            "inner_right",
            "outer_left",
            "outer_right",
        ][usize::from(code.min(4))];
        return own(file, format!("facing={facing},half={half},shape={shape}"));
    }
    if let Some(file) = lookup(&FENCES, id) {
        return own(file, connect_bits(code));
    }
    if let Some(file) = lookup(&GATES, id) {
        let facing = HORIZONTAL[m & 3];
        return own(
            file,
            format!(
                "facing={facing},in_wall={},open={}",
                flag(code & 1 != 0),
                flag(meta & 4 != 0)
            ),
        );
    }
    if let Some(file) = lookup(&DOORS, id) {
        let key = if meta & 8 == 0 {
            format!(
                "facing={},half=lower,hinge={},open={}",
                DOOR_FACINGS[m & 3],
                if code & 1 != 0 { "right" } else { "left" },
                flag(meta & 4 != 0)
            )
        } else {
            format!(
                "facing={},half=upper,hinge={},open={}",
                DOOR_FACINGS[usize::from(code & 3)],
                if meta & 1 != 0 { "right" } else { "left" },
                flag(code & 4 != 0)
            )
        };
        return own(file, key);
    }
    let torch_facing = || match meta {
        1 => Some("east"),
        2 => Some("west"),
        3 => Some("south"),
        4 => Some("north"),
        5 => Some("up"),
        _ => None,
    };
    match id {
        50 => own("torch", format!("facing={}", torch_facing()?)),
        75 => own(
            "unlit_redstone_torch",
            format!("facing={}", torch_facing()?),
        ),
        76 => own("redstone_torch", format!("facing={}", torch_facing()?)),
        44 => own(
            SLAB_FILES[m & 7],
            format!("half={}", if meta & 8 != 0 { "top" } else { "bottom" }),
        ),
        126 => own(
            WOOD_SLAB_FILES.get(m & 7)?,
            format!("half={}", if meta & 8 != 0 { "top" } else { "bottom" }),
        ),
        182 => own(
            "red_sandstone_slab",
            format!("half={}", if meta & 8 != 0 { "top" } else { "bottom" }),
        ),
        101 => own("iron_bars", connect_bits(code)),
        102 => own("glass_pane", connect_bits(code)),
        160 => own(
            &format!("{}_stained_glass_pane", COLORS[m]),
            connect_bits(code),
        ),
        139 => {
            let file = if meta == 1 {
                "mossy_cobblestone_wall"
            } else {
                "cobblestone_wall"
            };
            let on = |side: u8| flag(code & (1 << side) != 0);
            own(
                file,
                format!(
                    "east={},north={},south={},up={},west={}",
                    on(1),
                    on(0),
                    on(2),
                    flag(code & WALL_UP != 0),
                    on(3)
                ),
            )
        }
        106 => {
            let on = |bit: u8| flag(meta & bit != 0);
            own(
                "vine",
                format!(
                    "east={},north={},south={},up={},west={}",
                    on(8),
                    on(4),
                    on(1),
                    flag(code & 1 != 0),
                    on(2)
                ),
            )
        }
        65 => own(
            "ladder",
            format!(
                "facing={}",
                match m {
                    2 => "north",
                    3 => "south",
                    4 => "west",
                    5 => "east",
                    _ => return None,
                }
            ),
        ),
        78 => own("snow_layer", format!("layers={}", (m & 7) + 1)),
        171 => own(&format!("{}_carpet", COLORS[m]), "normal".to_string()),
        70 => own(
            "stone_pressure_plate",
            format!("powered={}", flag(meta & 1 != 0)),
        ),
        72 => own(
            "wooden_pressure_plate",
            format!("powered={}", flag(meta & 1 != 0)),
        ),
        147 => own("light_weighted_pressure_plate", format!("power={meta}")),
        148 => own("heavy_weighted_pressure_plate", format!("power={meta}")),
        77 | 143 => {
            let file = if id == 77 {
                "stone_button"
            } else {
                "wooden_button"
            };
            own(
                file,
                format!(
                    "facing={},powered={}",
                    BUTTON_FACINGS.get(m & 7)?,
                    flag(meta & 8 != 0)
                ),
            )
        }
        69 => own(
            "lever",
            format!(
                "facing={},powered={}",
                LEVER_FACINGS[m & 7],
                flag(meta & 8 != 0)
            ),
        ),
        66 => (m < 10).then(|| ("rail".to_string(), format!("shape={}", RAIL_SHAPES[m]))),
        27 | 28 | 157 => {
            let file = match id {
                27 => "golden_rail",
                28 => "detector_rail",
                _ => "activator_rail",
            };
            (m & 7 < 6).then(|| {
                (
                    file.to_string(),
                    format!(
                        "powered={},shape={}",
                        flag(meta & 8 != 0),
                        RAIL_SHAPES[m & 7]
                    ),
                )
            })
        }
        59 => own("wheat", format!("age={}", m & 7)),
        141 => own("carrots", format!("age={}", m & 7)),
        142 => own("potatoes", format!("age={}", m & 7)),
        115 => own("nether_wart", format!("age={}", m & 3)),
        81 => own("cactus", "normal".to_string()),
        138 => own("beacon", "normal".to_string()),
        165 => own("slime", "normal".to_string()),
        92 => own("cake", format!("bites={}", m.min(6))),
        60 => own("farmland", format!("moisture={}", m & 7)),
        118 => own("cauldron", format!("level={}", m & 3)),
        117 => own(
            "brewing_stand",
            format!(
                "has_bottle_0={},has_bottle_1={},has_bottle_2={}",
                flag(meta & 1 != 0),
                flag(meta & 2 != 0),
                flag(meta & 4 != 0)
            ),
        ),
        116 => own("enchanting_table", "normal".to_string()),
        122 => own("dragon_egg", "normal".to_string()),
        120 => own(
            "end_portal_frame",
            format!("eye={},facing={}", flag(meta & 4 != 0), HORIZONTAL[m & 3]),
        ),
        154 => own(
            "hopper",
            format!(
                "facing={}",
                match m & 7 {
                    0 => "down",
                    2 => "north",
                    3 => "south",
                    4 => "west",
                    5 => "east",
                    _ => return None,
                }
            ),
        ),
        145 => own(
            "anvil",
            format!("damage={},facing={}", (m >> 2).min(2), HORIZONTAL[m & 3]),
        ),
        151 => own("daylight_detector", format!("power={meta}")),
        178 => own("daylight_detector_inverted", format!("power={meta}")),
        93 | 94 => {
            let file = if id == 93 {
                "unpowered_repeater"
            } else {
                "powered_repeater"
            };
            own(
                file,
                format!(
                    "delay={},facing={},locked={}",
                    (m >> 2) + 1,
                    HORIZONTAL[m & 3],
                    flag(code & 1 != 0)
                ),
            )
        }
        149 | 150 => {
            let file = if id == 149 {
                "unpowered_comparator"
            } else {
                "powered_comparator"
            };
            own(
                file,
                format!(
                    "facing={},mode={},powered={}",
                    HORIZONTAL[m & 3],
                    if meta & 4 != 0 { "subtract" } else { "compare" },
                    flag(meta & 8 != 0)
                ),
            )
        }
        26 => own(
            "bed",
            format!(
                "facing={},part={}",
                HORIZONTAL[m & 3],
                if meta & 8 != 0 { "head" } else { "foot" }
            ),
        ),
        29 | 33 => {
            let file = if id == 29 { "sticky_piston" } else { "piston" };
            own(
                file,
                format!(
                    "extended={},facing={}",
                    flag(meta & 8 != 0),
                    PISTON_FACINGS.get(m & 7)?
                ),
            )
        }
        34 => own(
            "piston_head",
            format!(
                "facing={},short={},type={}",
                PISTON_FACINGS.get(m & 7)?,
                flag(code == SHORT_HEAD),
                if meta & 8 != 0 { "sticky" } else { "normal" }
            ),
        ),
        127 => own(
            "cocoa",
            format!("age={},facing={}", (m >> 2).min(2), HORIZONTAL[m & 3]),
        ),
        131 => own(
            "tripwire_hook",
            format!(
                "attached={},facing={},powered={},suspended={}",
                flag(meta & 4 != 0),
                HORIZONTAL[m & 3],
                flag(meta & 8 != 0),
                flag(code & 1 != 0)
            ),
        ),
        111 => own("waterlily", "normal".to_string()),
        140 => own(
            "flower_pot",
            format!(
                "contents={}",
                code.checked_sub(1)
                    .and_then(|i| POT_CONTENTS.get(usize::from(i)))
                    .copied()
                    .unwrap_or("empty")
            ),
        ),
        90 => own(
            "portal",
            format!("axis={}", if meta & 3 == 2 { "z" } else { "x" }),
        ),
        55 => {
            let part = |side: u8| WIRE_NAMES[usize::from((code >> (side * 2)) & 3).min(2)];
            own(
                "redstone_wire",
                format!(
                    "east={},north={},south={},west={}",
                    part(1),
                    part(0),
                    part(2),
                    part(3)
                ),
            )
        }
        132 => {
            let on = |side: u8| flag(code & (1 << side) != 0);
            own(
                "tripwire",
                format!(
                    "attached={},east={},north={},south={},suspended={},west={}",
                    flag(meta & 4 != 0),
                    on(1),
                    on(0),
                    on(2),
                    flag(meta & 2 != 0),
                    on(3)
                ),
            )
        }
        104 | 105 => {
            let file = if id == 104 {
                "pumpkin_stem"
            } else {
                "melon_stem"
            };
            let key = match code {
                1..=4 => format!("facing={}", SIDE_NAMES[usize::from(code) - 1]),
                _ => format!("age={},facing=up", m & 7),
            };
            own(file, key)
        }
        51 => {
            let on = |side: u8| flag(code & (1 << side) != 0);
            let upper = match (code & FIRE_UPPER != 0, code & FIRE_ALT != 0) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            };
            own(
                "fire",
                format!(
                    "alt={},east={},flip={},north={},south={},upper={upper},west={}",
                    flag(code & FIRE_ALT != 0),
                    on(1),
                    flag(code & FIRE_FLIP != 0),
                    on(0),
                    on(2),
                    on(3)
                ),
            )
        }
        96 | 167 => {
            let file = if id == 96 {
                "trapdoor"
            } else {
                "iron_trapdoor"
            };
            own(
                file,
                format!(
                    "facing={},half={},open={}",
                    TRAPDOOR_FACINGS[m & 3],
                    if meta & 8 != 0 { "top" } else { "bottom" },
                    flag(meta & 4 != 0)
                ),
            )
        }
        _ => None,
    }
}

fn is_gourd(id: u16) -> bool {
    matches!(id, 86 | 91 | 103)
}

fn is_gate(id: u16) -> bool {
    lookup(&GATES, id).is_some()
}

fn full_block(state: BlockState) -> bool {
    render_tables().state(state).occludes
}

/// Full cubes of an opaque material, see through or not. The material of TNT is not opaque.
fn firm(state: BlockState) -> bool {
    (full_block(state) && state.id() != 46) || matches!(state.id(), 52 | 120 | 165)
}

/// Full cubes of any material things collide with.
fn cube(state: BlockState) -> bool {
    firm(state) || matches!(state.id(), 18 | 46 | 79 | 161 | 166)
}

/// Whether the block has a solid top that fire and tripwire hooks rest on.
pub fn holds_up(state: BlockState) -> bool {
    let (id, meta) = (state.id(), state.meta());
    match id {
        44 | 126 | 182 => meta & 8 != 0,
        78 => meta & 7 == 6,
        154 | 166 => true,
        _ if lookup(&STAIRS, id).is_some() => meta & 4 != 0,
        _ => firm(state),
    }
}

fn stair_facing(state: BlockState) -> Option<(usize, bool)> {
    lookup(&STAIRS, state.id())?;
    let meta = state.meta();
    Some((FACING_EAST_FIRST[usize::from(meta & 3)], meta & 4 != 0))
}

fn stairs_shape<F: Fn(i32, i32, i32) -> BlockState>(state: BlockState, at: &F) -> u8 {
    let Some((facing, top)) = stair_facing(state) else {
        return STAIRS_STRAIGHT;
    };
    let side = |dir: usize| {
        let (dx, dz) = SIDES[dir];
        at(dx, 0, dz)
    };
    let same_stair = |dir: usize| stair_facing(side(dir)) == Some((facing, top));
    let left = (facing + 3) % 4;
    if let Some((front, front_top)) = stair_facing(side(facing))
        && front_top == top
        && front % 2 != facing % 2
        && !same_stair((front + 2) % 4)
    {
        // Upside down stairs swap the names of the sides.
        return if (front == left) != top {
            STAIRS_OUTER_LEFT
        } else {
            STAIRS_OUTER_RIGHT
        };
    }
    if let Some((back, back_top)) = stair_facing(side((facing + 2) % 4))
        && back_top == top
        && back % 2 != facing % 2
        && !same_stair(back)
    {
        return if (back == left) != top {
            STAIRS_INNER_LEFT
        } else {
            STAIRS_INNER_RIGHT
        };
    }
    STAIRS_STRAIGHT
}

fn connections<F: Fn(i32, i32, i32) -> BlockState>(
    at: &F,
    joins: impl Fn(BlockState) -> bool,
) -> u8 {
    let mut bits = 0;
    for (side, (dx, dz)) in SIDES.iter().enumerate() {
        if joins(at(*dx, 0, *dz)) {
            bits |= 1 << side;
        }
    }
    bits
}

pub fn code<F: Fn(i32, i32, i32) -> BlockState>(kind: Dynamic, state: BlockState, at: F) -> u8 {
    match kind {
        Dynamic::Static | Dynamic::Turned | Dynamic::PistonHead => 0,
        Dynamic::Stairs => stairs_shape(state, &at),
        Dynamic::Fence => {
            let nether = state.id() == 113;
            connections(&at, |n| {
                let id = n.id();
                (lookup(&FENCES, id).is_some() && (id == 113) == nether)
                    || is_gate(id)
                    || (firm(n) && !is_gourd(id))
            })
        }
        Dynamic::Pane => connections(&at, |n| {
            matches!(n.id(), 18 | 20 | 95 | 101 | 102 | 160 | 161) || full_block(n)
        }),
        Dynamic::Wall => {
            let bits = connections(&at, |n| {
                n.id() == 139 || is_gate(n.id()) || (firm(n) && !is_gourd(n.id()))
            });
            let straight = bits == 0b0101 || bits == 0b1010;
            if straight && at(0, 1, 0).is_air() {
                bits
            } else {
                bits | WALL_UP
            }
        }
        Dynamic::Gate => {
            let across = if state.meta() & 1 == 0 {
                [1, 3]
            } else {
                [0, 2]
            };
            let in_wall = across.iter().any(|&side| {
                let (dx, dz) = SIDES[side];
                at(dx, 0, dz).id() == 139
            });
            u8::from(in_wall)
        }
        Dynamic::Door => {
            let lower = state.meta() & 8 == 0;
            let other = at(0, if lower { 1 } else { -1 }, 0);
            let pair = other.id() == state.id() && (other.meta() & 8 == 0) != lower;
            match (lower, pair) {
                (true, true) => other.meta() & 1,
                (true, false) => LONE_LOWER_DOOR,
                (false, true) => other.meta() & 7,
                (false, false) => LONE_UPPER_DOOR,
            }
        }
        Dynamic::Vine => u8::from(cube(at(0, 1, 0))),
        Dynamic::Hook => u8::from(!holds_up(at(0, -1, 0))),
        Dynamic::Wire => wire_connections(&at),
        Dynamic::Tripwire => tripwire_joins(state, &at),
        Dynamic::Stem => {
            let gourd = if state.id() == 104 { 86 } else { 103 };
            SIDES
                .iter()
                .position(|(dx, dz)| at(*dx, 0, *dz).id() == gourd)
                .map_or(0, |side| side as u8 + 1)
        }
        Dynamic::Fire => {
            if !fire_exposed(&at) {
                return 0;
            }
            let bits = connections(&at, |n| flammable(n.id()));
            if flammable(at(0, 1, 0).id()) {
                bits | FIRE_UPPER
            } else {
                bits
            }
        }
        Dynamic::Repeater => u8::from(repeater_locked(state, &at)),
        Dynamic::Pot => 0,
    }
}

pub fn pot_contents(item: u16, data: i32) -> u8 {
    let data = u8::try_from(data).unwrap_or(u8::MAX);
    match (item, data) {
        (38, 0..=8) => data + 1,
        (37, _) => 10,
        (6, 0..=5) => data + 11,
        (40, _) => 17,
        (39, _) => 18,
        (32, _) | (31, 0) => 19,
        (31, 2) => 20,
        (81, _) => 21,
        _ => 0,
    }
}

pub fn fire_variant(x: i32, y: i32, z: i32) -> u8 {
    let alt = (x + y + z).rem_euclid(2) != 0;
    let flip = (x / 2 + y / 2 + z / 2).rem_euclid(2) != 0;
    (u8::from(alt) * FIRE_ALT) | (u8::from(flip) * FIRE_FLIP)
}

pub fn fire_exposed<F: Fn(i32, i32, i32) -> BlockState>(at: &F) -> bool {
    let below = at(0, -1, 0);
    !(holds_up(below) || flammable(below.id()))
}

pub fn flammable(id: u16) -> bool {
    matches!(
        id,
        5 | 17
            | 18
            | 31
            | 32
            | 35
            | 37
            | 38
            | 46
            | 47
            | 53
            | 85
            | 106
            | 107
            | 125
            | 126
            | 134..=136
            | 161
            | 162
            | 170
            | 171
            | 173
            | 175
            | 183..=192
    )
}

fn wire_joins(state: BlockState, side: usize) -> bool {
    match state.id() {
        55 => true,
        93 | 94 => {
            let (fx, fz) = HORIZONTAL_VECTORS[usize::from(state.meta() & 3)];
            let (dx, dz) = SIDES[side];
            fx.abs() == dx.abs() && fz.abs() == dz.abs()
        }
        28 | 69 | 70 | 72 | 75 | 76 | 77 | 131 | 143 | 146 | 147 | 148 | 149 | 150 | 151 | 152
        | 178 => true,
        _ => false,
    }
}

fn wire_connections<F: Fn(i32, i32, i32) -> BlockState>(at: &F) -> u8 {
    let covered = cube(at(0, 1, 0));
    let mut bits = 0;
    for (side, (dx, dz)) in SIDES.iter().enumerate() {
        let near = at(*dx, 0, *dz);
        let part = if wire_joins(near, side) || (!cube(near) && at(*dx, -1, *dz).id() == 55) {
            WIRE_SIDE
        } else if !covered && cube(near) && at(*dx, 1, *dz).id() == 55 {
            WIRE_UP
        } else {
            WIRE_NONE
        };
        bits |= part << (side * 2);
    }
    bits
}

fn tripwire_joins<F: Fn(i32, i32, i32) -> BlockState>(state: BlockState, at: &F) -> u8 {
    let mut bits = 0;
    for (side, (dx, dz)) in SIDES.iter().enumerate() {
        let near = at(*dx, 0, *dz);
        let hook_towards_us =
            near.id() == 131 && HORIZONTAL_VECTORS[usize::from(near.meta() & 3)] == (-dx, -dz);
        let same_height = near.id() == 132 && (near.meta() ^ state.meta()) & 2 == 0;
        if same_height || hook_towards_us {
            bits |= 1 << side;
        }
    }
    bits
}

fn repeater_locked<F: Fn(i32, i32, i32) -> BlockState>(state: BlockState, at: &F) -> bool {
    let (fx, fz) = HORIZONTAL_VECTORS[usize::from(state.meta() & 3)];
    [(fz, fx), (-fz, -fx)].into_iter().any(|(dx, dz)| {
        let near = at(dx, 0, dz);
        // A client never learns a comparator's output, so comparators do not lock for it.
        near.id() == 94 && HORIZONTAL_VECTORS[usize::from(near.meta() & 3)] == (dx, dz)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::block_def;

    const OAK_STAIRS: u16 = 53;
    const FENCE: u16 = 85;
    const STONE: BlockState = BlockState::new(1, 0);

    fn grid(
        blocks: &[((i32, i32, i32), BlockState)],
    ) -> impl Fn(i32, i32, i32) -> BlockState + use<> {
        let blocks = blocks.to_vec();
        move |x, y, z| {
            blocks
                .iter()
                .find(|(p, _)| *p == (x, y, z))
                .map_or(BlockState::AIR, |(_, s)| *s)
        }
    }

    fn key(state: BlockState, code: u8) -> String {
        let (file, key) = model_state(state, code).unwrap();
        format!("{file}:{key}")
    }

    #[test]
    fn mapped_ids_carry_the_registry_names() {
        for (id, name) in STAIRS.iter().chain(&FENCES).chain(&GATES).chain(&DOORS) {
            assert_eq!(block_def(*id).name, *name, "{id}");
        }
        for (id, name) in [
            (50, "torch"),
            (75, "unlit_redstone_torch"),
            (76, "redstone_torch"),
            (44, "stone_slab"),
            (126, "wooden_slab"),
            (182, "stone_slab2"),
            (65, "ladder"),
            (78, "snow_layer"),
            (171, "carpet"),
            (70, "stone_pressure_plate"),
            (72, "wooden_pressure_plate"),
            (147, "light_weighted_pressure_plate"),
            (148, "heavy_weighted_pressure_plate"),
            (77, "stone_button"),
            (143, "wooden_button"),
            (69, "lever"),
            (66, "rail"),
            (27, "golden_rail"),
            (28, "detector_rail"),
            (157, "activator_rail"),
            (139, "cobblestone_wall"),
            (101, "iron_bars"),
            (102, "glass_pane"),
            (160, "stained_glass_pane"),
            (96, "trapdoor"),
            (167, "iron_trapdoor"),
            (106, "vine"),
            (111, "waterlily"),
            (59, "wheat"),
            (141, "carrots"),
            (142, "potatoes"),
            (115, "nether_wart"),
            (81, "cactus"),
            (92, "cake"),
            (60, "farmland"),
            (118, "cauldron"),
            (117, "brewing_stand"),
            (116, "enchanting_table"),
            (122, "dragon_egg"),
            (120, "end_portal_frame"),
            (154, "hopper"),
            (145, "anvil"),
            (151, "daylight_detector"),
            (178, "daylight_detector_inverted"),
            (93, "unpowered_repeater"),
            (94, "powered_repeater"),
            (149, "unpowered_comparator"),
            (150, "powered_comparator"),
            (26, "bed"),
            (29, "sticky_piston"),
            (33, "piston"),
            (34, "piston_head"),
            (127, "cocoa"),
            (131, "tripwire_hook"),
        ] {
            assert_eq!(block_def(id).name, name, "{id}");
        }
    }

    #[test]
    fn every_block_with_a_model_names_a_variant() {
        for id in 0..=255u16 {
            let Some(kind) = dynamic(id) else { continue };
            let any = (0..16).any(|meta| {
                (0..code_count(kind))
                    .any(|code| model_state(BlockState::new(id, meta), code as u8).is_some())
            });
            assert!(any, "{id}");
        }
    }

    #[test]
    fn torch_and_slab_variants_follow_the_data_values() {
        assert_eq!(key(BlockState::new(50, 5), 0), "torch:facing=up");
        assert_eq!(key(BlockState::new(50, 1), 0), "torch:facing=east");
        assert_eq!(
            key(BlockState::new(76, 4), 0),
            "redstone_torch:facing=north"
        );
        assert!(model_state(BlockState::new(50, 0), 0).is_none());
        assert_eq!(
            key(BlockState::new(44, 3), 0),
            "cobblestone_slab:half=bottom"
        );
        assert_eq!(key(BlockState::new(44, 12), 0), "brick_slab:half=top");
        assert_eq!(key(BlockState::new(126, 4), 0), "acacia_slab:half=bottom");
        assert_eq!(
            key(BlockState::new(182, 8), 0),
            "red_sandstone_slab:half=top"
        );
    }

    #[test]
    fn simple_state_properties_map_from_metadata() {
        assert_eq!(key(BlockState::new(65, 4), 0), "ladder:facing=west");
        assert!(model_state(BlockState::new(65, 0), 0).is_none());
        assert_eq!(key(BlockState::new(78, 2), 0), "snow_layer:layers=3");
        assert_eq!(key(BlockState::new(171, 14), 0), "red_carpet:normal");
        assert_eq!(
            key(BlockState::new(69, 13), 0),
            "lever:facing=up_z,powered=true"
        );
        assert_eq!(
            key(BlockState::new(77, 9), 0),
            "stone_button:facing=east,powered=true"
        );
        assert_eq!(key(BlockState::new(66, 9), 0), "rail:shape=north_east");
        assert!(model_state(BlockState::new(66, 12), 0).is_none());
        assert_eq!(
            key(BlockState::new(27, 9), 0),
            "golden_rail:powered=true,shape=east_west"
        );
        assert_eq!(
            key(BlockState::new(96, 13), 0),
            "trapdoor:facing=south,half=top,open=true"
        );
        assert_eq!(
            key(BlockState::new(160, 3), 0b0101),
            "light_blue_stained_glass_pane:east=false,north=true,south=true,west=false"
        );
        assert_eq!(key(BlockState::new(59, 7), 0), "wheat:age=7");
        assert_eq!(
            key(BlockState::new(145, 6), 0),
            "anvil:damage=1,facing=north"
        );
    }

    #[test]
    fn doors_combine_both_halves() {
        let lower = BlockState::new(64, 0b0110);
        assert_eq!(
            key(lower, 0),
            "wooden_door:facing=west,half=lower,hinge=left,open=true"
        );
        assert_eq!(
            key(lower, 1),
            "wooden_door:facing=west,half=lower,hinge=right,open=true"
        );
        let upper = BlockState::new(64, 0b1001);
        assert_eq!(
            key(upper, 0b110),
            "wooden_door:facing=west,half=upper,hinge=right,open=true"
        );
        let at_lower = grid(&[((0, 1, 0), upper)]);
        assert_eq!(code(Dynamic::Door, lower, at_lower), 1);
        let at_upper = grid(&[((0, -1, 0), lower)]);
        assert_eq!(code(Dynamic::Door, upper, at_upper), 0b110);
    }

    #[test]
    fn fences_join_fences_gates_and_solid_blocks_but_not_pumpkins() {
        let fence = BlockState::new(FENCE, 0);
        let at = grid(&[
            ((0, 0, -1), BlockState::new(FENCE, 0)),
            ((1, 0, 0), STONE),
            ((0, 0, 1), BlockState::new(107, 0)),
            ((-1, 0, 0), BlockState::new(86, 0)),
        ]);
        assert_eq!(code(Dynamic::Fence, fence, at), 0b0111);
        assert_eq!(
            key(fence, 0b0111),
            "fence:east=true,north=true,south=true,west=false"
        );
        let nether = BlockState::new(113, 0);
        let mixed = grid(&[((0, 0, -1), fence), ((1, 0, 0), BlockState::new(113, 0))]);
        assert_eq!(code(Dynamic::Fence, nether, mixed), 0b0010);
    }

    #[test]
    fn panes_join_glass_and_solids() {
        let pane = BlockState::new(102, 0);
        let at = grid(&[
            ((0, 0, -1), BlockState::new(20, 0)),
            ((-1, 0, 0), BlockState::new(160, 4)),
            ((0, 0, 1), BlockState::new(FENCE, 0)),
        ]);
        assert_eq!(code(Dynamic::Pane, pane, at), 0b1001);
    }

    #[test]
    fn walls_drop_the_post_on_open_straight_runs() {
        let wall = BlockState::new(139, 0);
        let line = grid(&[((0, 0, -1), wall), ((0, 0, 1), wall)]);
        assert_eq!(code(Dynamic::Wall, wall, line), 0b0101);
        let capped = grid(&[((0, 0, -1), wall), ((0, 0, 1), wall), ((0, 1, 0), STONE)]);
        assert_eq!(code(Dynamic::Wall, wall, capped), 0b0101 | WALL_UP);
        let corner = grid(&[((0, 0, -1), wall), ((1, 0, 0), wall)]);
        assert_eq!(code(Dynamic::Wall, wall, corner), 0b0011 | WALL_UP);
        assert_eq!(
            key(wall, 0b0011 | WALL_UP),
            "cobblestone_wall:east=true,north=true,south=false,up=true,west=false"
        );
    }

    #[test]
    fn gates_lower_beside_walls() {
        let facing_south = BlockState::new(107, 0);
        let beside = grid(&[((1, 0, 0), BlockState::new(139, 0))]);
        assert_eq!(code(Dynamic::Gate, facing_south, beside), 1);
        let behind = grid(&[((0, 0, 1), BlockState::new(139, 0))]);
        assert_eq!(code(Dynamic::Gate, facing_south, behind), 0);
        let facing_east = BlockState::new(107, 3);
        let across = grid(&[((0, 0, -1), BlockState::new(139, 0))]);
        assert_eq!(code(Dynamic::Gate, facing_east, across), 1);
    }

    #[test]
    fn vines_know_the_block_above() {
        let vine = BlockState::new(106, 0b0101);
        let roof = grid(&[((0, 1, 0), STONE)]);
        assert_eq!(code(Dynamic::Vine, vine, roof), 1);
        assert_eq!(
            key(vine, 1),
            "vine:east=false,north=true,south=true,up=true,west=false"
        );
    }

    const WIRE: BlockState = BlockState::new(55, 5);

    #[test]
    fn registry_names_of_the_dynamic_blocks() {
        for (id, name) in [
            (55, "redstone_wire"),
            (132, "tripwire"),
            (104, "pumpkin_stem"),
            (105, "melon_stem"),
            (51, "fire"),
            (90, "portal"),
            (86, "pumpkin"),
            (103, "melon_block"),
        ] {
            assert_eq!(block_def(id).name, name, "{id}");
        }
    }

    #[test]
    fn lone_wire_is_a_dot_and_a_single_neighbour_makes_a_line() {
        let lone = code(Dynamic::Wire, WIRE, grid(&[]));
        assert_eq!(lone, 0);
        assert_eq!(
            key(WIRE, lone),
            "redstone_wire:east=none,north=none,south=none,west=none"
        );
        let east = grid(&[((1, 0, 0), WIRE)]);
        let bits = code(Dynamic::Wire, WIRE, east);
        assert_eq!(bits, WIRE_SIDE << 2);
        assert_eq!(
            key(WIRE, bits),
            "redstone_wire:east=side,north=none,south=none,west=none"
        );
    }

    #[test]
    fn wire_steps_down_and_climbs_solid_blocks() {
        let below = grid(&[((0, 0, -1), BlockState::AIR), ((0, -1, -1), WIRE)]);
        assert_eq!(code(Dynamic::Wire, WIRE, below), WIRE_SIDE);
        let climb = grid(&[((-1, 0, 0), STONE), ((-1, 1, 0), WIRE)]);
        assert_eq!(code(Dynamic::Wire, WIRE, climb), WIRE_UP << 6);
        let capped = grid(&[((-1, 0, 0), STONE), ((-1, 1, 0), WIRE), ((0, 1, 0), STONE)]);
        assert_eq!(code(Dynamic::Wire, WIRE, capped), 0);
        assert_eq!(
            key(WIRE, WIRE_UP << 6),
            "redstone_wire:east=none,north=none,south=none,west=up"
        );
    }

    #[test]
    fn wire_joins_power_blocks_and_repeaters_along_their_axis() {
        let lever = grid(&[((0, 0, 1), BlockState::new(69, 0))]);
        assert_eq!(code(Dynamic::Wire, WIRE, lever), WIRE_SIDE << 4);
        let along = grid(&[((0, 0, 1), BlockState::new(93, 0))]);
        assert_eq!(code(Dynamic::Wire, WIRE, along), WIRE_SIDE << 4);
        let across = grid(&[((0, 0, 1), BlockState::new(93, 1))]);
        assert_eq!(code(Dynamic::Wire, WIRE, across), 0);
    }

    #[test]
    fn wire_and_stem_tints_follow_the_vanilla_ramps() {
        assert_eq!(crate::blocks::tint::wire_color(0), [76, 0, 0]);
        assert_eq!(crate::blocks::tint::wire_color(15), [255, 50, 0]);
        let mid = crate::blocks::tint::wire_color(8);
        assert!(mid[0] > 150 && mid[1] == 0);
        assert_eq!(crate::blocks::tint::stem_color(0), [0, 255, 0]);
        assert_eq!(crate::blocks::tint::stem_color(7), [224, 199, 28]);
        assert_eq!(dynamic_tint(STONE), None);
        assert_eq!(dynamic_tint(WIRE), Some(crate::blocks::tint::wire_color(5)));
    }

    #[test]
    fn tripwire_connects_to_wire_and_hooks_facing_it() {
        let wire = BlockState::new(132, 4);
        let at = grid(&[
            ((0, 0, -1), BlockState::new(132, 0)),
            ((1, 0, 0), BlockState::new(131, 2)),
            ((-1, 0, 0), BlockState::new(131, 0)),
        ]);
        assert_eq!(code(Dynamic::Tripwire, wire, at), 0b0001);
        let hook_west = grid(&[((-1, 0, 0), BlockState::new(131, 3))]);
        assert_eq!(code(Dynamic::Tripwire, wire, hook_west), 0b1000);
        assert_eq!(
            key(BlockState::new(132, 4 | 2), 0b0110),
            "tripwire:attached=true,east=true,north=false,south=true,suspended=true,west=false"
        );
    }

    #[test]
    fn stems_bend_towards_a_grown_gourd() {
        let stem = BlockState::new(104, 7);
        assert_eq!(code(Dynamic::Stem, stem, grid(&[])), 0);
        assert_eq!(key(stem, 0), "pumpkin_stem:age=7,facing=up");
        let beside = grid(&[((1, 0, 0), BlockState::new(86, 0))]);
        assert_eq!(code(Dynamic::Stem, stem, beside), 2);
        assert_eq!(key(stem, 2), "pumpkin_stem:facing=east");
        let melon = BlockState::new(105, 3);
        let wrong = grid(&[((1, 0, 0), BlockState::new(86, 0))]);
        assert_eq!(code(Dynamic::Stem, melon, wrong), 0);
        let right = grid(&[((0, 0, 1), BlockState::new(103, 0))]);
        assert_eq!(code(Dynamic::Stem, melon, right), 3);
        assert_eq!(key(melon, 0), "melon_stem:age=3,facing=up");
    }

    #[test]
    fn fire_uses_the_floor_unless_nothing_holds_it_up() {
        let fire = BlockState::new(51, 0);
        let floor = grid(&[((0, -1, 0), STONE), ((1, 0, 0), BlockState::new(5, 0))]);
        assert_eq!(code(Dynamic::Fire, fire, floor), 0);
        let hanging = grid(&[
            ((1, 0, 0), BlockState::new(5, 0)),
            ((0, 1, 0), BlockState::new(18, 0)),
        ]);
        assert_eq!(code(Dynamic::Fire, fire, hanging), 0b0010 | FIRE_UPPER);
        let bare = grid(&[((1, 0, 0), STONE)]);
        assert_eq!(code(Dynamic::Fire, fire, bare), 0);
        assert_eq!(
            key(fire, 0b0010 | FIRE_UPPER),
            "fire:alt=false,east=true,flip=false,north=false,south=false,upper=2,west=false"
        );
        assert_eq!(
            key(fire, 0b0001 | FIRE_UPPER | FIRE_ALT),
            "fire:alt=true,east=false,flip=false,north=true,south=false,upper=1,west=false"
        );
    }

    #[test]
    fn fire_variants_alternate_with_the_position() {
        assert_eq!(fire_variant(0, 0, 0), 0);
        assert_eq!(fire_variant(1, 0, 0), FIRE_ALT);
        assert_eq!(fire_variant(2, 0, 0), FIRE_FLIP);
        assert_eq!(fire_variant(3, 0, 0), FIRE_ALT | FIRE_FLIP);
        assert_eq!(fire_variant(-1, 0, 0), FIRE_ALT);
    }

    #[test]
    fn repeaters_lock_when_a_powered_diode_points_into_the_side() {
        let repeater = BlockState::new(93, 0);
        let locked = grid(&[((1, 0, 0), BlockState::new(94, 3))]);
        assert_eq!(code(Dynamic::Repeater, repeater, locked), 1);
        assert_eq!(
            key(repeater, 1),
            "unpowered_repeater:delay=1,facing=south,locked=true"
        );
        let other_way = grid(&[((1, 0, 0), BlockState::new(94, 1))]);
        assert_eq!(code(Dynamic::Repeater, repeater, other_way), 0);
        let unpowered = grid(&[((1, 0, 0), BlockState::new(93, 3))]);
        assert_eq!(code(Dynamic::Repeater, repeater, unpowered), 0);
        let behind = grid(&[((0, 0, 1), BlockState::new(94, 2))]);
        assert_eq!(code(Dynamic::Repeater, repeater, behind), 0);
        let comparator = grid(&[((-1, 0, 0), BlockState::new(150, 1))]);
        assert_eq!(code(Dynamic::Repeater, repeater, comparator), 0);
    }

    #[test]
    fn flower_pot_contents_resolve_from_the_item_and_its_data() {
        assert_eq!(pot_contents(38, 0), 1);
        assert_eq!(pot_contents(38, 8), 9);
        assert_eq!(pot_contents(38, 9), 0);
        assert_eq!(pot_contents(37, 0), 10);
        assert_eq!(pot_contents(6, 5), 16);
        assert_eq!(pot_contents(6, 6), 0);
        assert_eq!(pot_contents(31, 2), 20);
        assert_eq!(pot_contents(31, 1), 0);
        assert_eq!(pot_contents(31, 0), 19);
        assert_eq!(pot_contents(81, 0), 21);
        assert_eq!(pot_contents(1, 0), 0);
        let pot = BlockState::new(140, 0);
        assert_eq!(key(pot, 0), "flower_pot:contents=empty");
        assert_eq!(key(pot, 1), "flower_pot:contents=rose");
        assert_eq!(key(pot, 20), "flower_pot:contents=fern");
        assert_eq!(key(pot, 21), "flower_pot:contents=cactus");
        for contents in 0..code_count(Dynamic::Pot) {
            assert!(model_state(pot, contents as u8).is_some());
        }
    }

    #[test]
    fn portals_take_their_axis_from_the_metadata() {
        assert_eq!(key(BlockState::new(90, 1), 0), "portal:axis=x");
        assert_eq!(key(BlockState::new(90, 2), 0), "portal:axis=z");
    }

    fn stairs(meta: u8) -> BlockState {
        BlockState::new(OAK_STAIRS, meta)
    }

    #[test]
    fn lone_stairs_are_straight() {
        let none = grid(&[]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), none), STAIRS_STRAIGHT);
        assert_eq!(
            key(stairs(2), STAIRS_STRAIGHT),
            "oak_stairs:facing=south,half=bottom,shape=straight"
        );
        assert_eq!(
            key(stairs(7), STAIRS_OUTER_LEFT),
            "oak_stairs:facing=north,half=top,shape=outer_left"
        );
    }

    #[test]
    fn stairs_turn_into_outer_corners_when_the_front_neighbour_is_sideways() {
        let at = grid(&[((1, 0, 0), stairs(3))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), at), STAIRS_OUTER_LEFT);
        let at = grid(&[((1, 0, 0), stairs(2))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), at), STAIRS_OUTER_RIGHT);
        let at = grid(&[((1, 0, 0), stairs(2 | 4))]);
        assert_eq!(code(Dynamic::Stairs, stairs(4), at), STAIRS_OUTER_LEFT);
        let continued = grid(&[((1, 0, 0), stairs(3)), ((0, 0, 1), stairs(0))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), continued), STAIRS_STRAIGHT);
        let other_half = grid(&[((1, 0, 0), stairs(3 | 4))]);
        assert_eq!(
            code(Dynamic::Stairs, stairs(0), other_half),
            STAIRS_STRAIGHT
        );
    }

    #[test]
    fn stairs_turn_into_inner_corners_when_the_back_neighbour_is_sideways() {
        let at = grid(&[((-1, 0, 0), stairs(3))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), at), STAIRS_INNER_LEFT);
        let at = grid(&[((-1, 0, 0), stairs(2))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), at), STAIRS_INNER_RIGHT);
        let continued = grid(&[((-1, 0, 0), stairs(3)), ((0, 0, -1), stairs(0))]);
        assert_eq!(code(Dynamic::Stairs, stairs(0), continued), STAIRS_STRAIGHT);
    }
}
