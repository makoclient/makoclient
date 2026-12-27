use mako_world::BlockState;
use mako_world::model_state::{self, FIRE_UPPER, WALL_UP};

pub type Property = (&'static str, String);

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
const HORIZONTAL: [&str; 4] = ["south", "west", "north", "east"];
const DOOR_FACINGS: [&str; 4] = ["east", "south", "west", "north"];
const STAIR_FACINGS: [&str; 4] = ["east", "west", "south", "north"];
const TRAPDOOR_FACINGS: [&str; 4] = ["north", "south", "west", "east"];
const DIRECTIONAL: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const BUTTON_FACINGS: [&str; 6] = ["down", "east", "west", "south", "north", "up"];
const LEVER_FACINGS: [&str; 8] = [
    "down_x", "east", "west", "south", "north", "up_z", "up_x", "down_z",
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
const SIDE_BITS: [&str; 4] = ["north", "east", "south", "west"];
const WIRE_NAMES: [&str; 3] = ["none", "side", "up"];
const SLAB_VARIANTS: [&str; 8] = [
    "stone",
    "sandstone",
    "wood_old",
    "cobblestone",
    "brick",
    "stone_brick",
    "nether_brick",
    "quartz",
];
const WOOD_VARIANTS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
const STONE_VARIANTS: [&str; 7] = [
    "stone",
    "granite",
    "smooth_granite",
    "diorite",
    "smooth_diorite",
    "andesite",
    "smooth_andesite",
];
const FLOWER_TYPES: [&str; 9] = [
    "poppy",
    "blue_orchid",
    "allium",
    "houstonia",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
];
const MUSHROOM_VARIANTS: [(u8, &str); 13] = [
    (0, "all_inside"),
    (1, "north_west"),
    (2, "north"),
    (3, "north_east"),
    (4, "west"),
    (5, "center"),
    (6, "east"),
    (7, "south_west"),
    (8, "south"),
    (9, "south_east"),
    (10, "stem"),
    (14, "all_outside"),
    (15, "all_stem"),
];
const POT_CONTENTS: [&str; 21] = [
    "poppy",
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

fn flag(value: bool) -> String {
    value.to_string()
}

fn name(names: &[&str], index: usize) -> String {
    names
        .get(index)
        .or(names.first())
        .copied()
        .unwrap_or("")
        .to_string()
}

fn axis(meta: u8) -> String {
    match meta & 12 {
        4 => "x",
        8 => "z",
        _ => "y",
    }
    .to_string()
}

fn front(meta: u8) -> String {
    match meta {
        3 => "south",
        4 => "west",
        5 => "east",
        _ => "north",
    }
    .to_string()
}

fn log_axis(meta: u8) -> String {
    match meta & 12 {
        4 => "x",
        8 => "z",
        12 => "none",
        _ => "y",
    }
    .to_string()
}

pub fn properties<F: Fn(i32, i32, i32) -> BlockState>(
    state: BlockState,
    pos: [i32; 3],
    at: F,
) -> Vec<Property> {
    let id = state.id();
    let meta = state.meta();
    let m = usize::from(meta);
    let mut out: Vec<Property> = Vec::new();
    let mut push = |key: &'static str, value: String| out.push((key, value));
    let sides = |bits: u8, push: &mut dyn FnMut(&'static str, String)| {
        for (side, key) in SIDE_BITS.iter().enumerate() {
            push(key, flag(bits & (1 << side) != 0));
        }
    };
    let kind = model_state::dynamic(id);
    let shape = kind.map_or(0, |kind| model_state::code(kind, state, &at));
    match id {
        1 => push("variant", name(&STONE_VARIANTS, m)),
        2 => push("snowy", flag(matches!(at(0, 1, 0).id(), 78 | 80))),
        3 => {
            let podzol = meta == 2;
            push("snowy", flag(podzol && matches!(at(0, 1, 0).id(), 78 | 80)));
            push("variant", name(&["dirt", "coarse_dirt", "podzol"], m));
        }
        5 => push("variant", name(&WOOD_VARIANTS, m)),
        6 => {
            push("stage", (m >> 3 & 1).to_string());
            push("type", name(&WOOD_VARIANTS, m & 7));
        }
        8..=11 => push("level", meta.to_string()),
        12 => push("variant", name(&["sand", "red_sand"], m)),
        17 => {
            push("axis", log_axis(meta));
            push("variant", name(&WOOD_VARIANTS, m & 3));
        }
        162 => {
            push("axis", log_axis(meta));
            push("variant", name(&WOOD_VARIANTS[4..], m & 3));
        }
        18 => {
            push("check_decay", flag(meta & 8 != 0));
            push("decayable", flag(meta & 4 == 0));
            push("variant", name(&WOOD_VARIANTS, m & 3));
        }
        161 => {
            push("check_decay", flag(meta & 8 != 0));
            push("decayable", flag(meta & 4 == 0));
            push("variant", name(&WOOD_VARIANTS[4..], m & 3));
        }
        19 => push("wet", flag(meta & 1 != 0)),
        23 | 158 => {
            push("facing", name(&DIRECTIONAL, m & 7));
            push("triggered", flag(meta & 8 != 0));
        }
        24 => push(
            "type",
            name(&["sandstone", "chiseled_sandstone", "smooth_sandstone"], m),
        ),
        179 => push(
            "type",
            name(
                &[
                    "red_sandstone",
                    "chiseled_red_sandstone",
                    "smooth_red_sandstone",
                ],
                m,
            ),
        ),
        26 => {
            push("facing", name(&HORIZONTAL, m & 3));
            push("occupied", flag(meta & 4 != 0));
            push("part", name(&["foot", "head"], m >> 3 & 1));
        }
        27 | 28 | 157 => {
            push("powered", flag(meta & 8 != 0));
            push("shape", name(&RAIL_SHAPES, m & 7));
        }
        66 => push("shape", name(&RAIL_SHAPES, m)),
        29 | 33 => {
            push("extended", flag(meta & 8 != 0));
            push("facing", name(&DIRECTIONAL, m & 7));
        }
        34 => {
            push("facing", name(&DIRECTIONAL, m & 7));
            push("short", flag(false));
            push("type", name(&["normal", "sticky"], m >> 3 & 1));
        }
        36 => {
            push("facing", name(&DIRECTIONAL, m & 7));
            push("type", name(&["normal", "sticky"], m >> 3 & 1));
        }
        31 => push("type", name(&["dead_bush", "tall_grass", "fern"], m)),
        35 | 95 | 159 | 171 => push("color", name(&COLORS, m)),
        160 => {
            push("color", name(&COLORS, m));
            sides(shape, &mut push);
        }
        37 => push("type", "dandelion".to_string()),
        38 => push("type", name(&FLOWER_TYPES, m)),
        43 => {
            push("seamless", flag(meta & 8 != 0));
            push("variant", name(&SLAB_VARIANTS, m & 7));
        }
        44 => {
            push("half", name(&["bottom", "top"], m >> 3 & 1));
            push("variant", name(&SLAB_VARIANTS, m & 7));
        }
        125 => push("variant", name(&WOOD_VARIANTS, m & 7)),
        126 => {
            push("half", name(&["bottom", "top"], m >> 3 & 1));
            push("variant", name(&WOOD_VARIANTS, m & 7));
        }
        181 => {
            push("seamless", flag(meta & 8 != 0));
            push("variant", "red_sandstone".to_string());
        }
        182 => {
            push("half", name(&["bottom", "top"], m >> 3 & 1));
            push("variant", "red_sandstone".to_string());
        }
        46 => push("explode", flag(meta & 1 != 0)),
        50 | 75 | 76 => push(
            "facing",
            match meta {
                1 => "east",
                2 => "west",
                3 => "south",
                4 => "north",
                _ => "up",
            }
            .to_string(),
        ),
        51 => {
            let exposed = model_state::fire_exposed(&at);
            let [x, y, z] = pos;
            let alt = exposed && (x + y + z) & 1 == 1;
            let flip = exposed && (x / 2 + y / 2 + z / 2) & 1 == 1;
            let upper = match (exposed && shape & FIRE_UPPER != 0, alt) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            };
            push("age", meta.to_string());
            push("alt", flag(alt));
            push("flip", flag(flip));
            push("upper", upper.to_string());
            for (side, key) in SIDE_BITS.iter().enumerate() {
                push(key, flag(exposed && shape & (1 << side) != 0));
            }
        }
        53 | 67 | 108 | 109 | 114 | 128 | 134..=136 | 156 | 163 | 164 | 180 => {
            push("facing", name(&STAIR_FACINGS, m & 3));
            push("half", name(&["bottom", "top"], m >> 2 & 1));
            push(
                "shape",
                name(
                    &[
                        "straight",
                        "inner_left",
                        "inner_right",
                        "outer_left",
                        "outer_right",
                    ],
                    usize::from(shape.min(4)),
                ),
            );
        }
        54 | 130 | 146 | 61 | 62 | 65 | 68 | 177 => push("facing", front(meta)),
        55 => {
            push("east", name(&WIRE_NAMES, wire_part(shape, 1)));
            push("north", name(&WIRE_NAMES, wire_part(shape, 0)));
            push("power", meta.to_string());
            push("south", name(&WIRE_NAMES, wire_part(shape, 2)));
            push("west", name(&WIRE_NAMES, wire_part(shape, 3)));
        }
        59 | 141 | 142 | 83 | 81 => push("age", meta.to_string()),
        60 => push("moisture", meta.to_string()),
        63 | 176 => push("rotation", meta.to_string()),
        64 | 71 | 193..=197 => {
            let lower = meta & 8 == 0;
            let (low, high) = if lower {
                (state, at(0, 1, 0))
            } else {
                (at(0, -1, 0), state)
            };
            push("facing", name(&DOOR_FACINGS, usize::from(low.meta() & 3)));
            push("half", name(&["upper", "lower"], usize::from(lower)));
            push(
                "hinge",
                name(&["left", "right"], usize::from(high.meta() & 1)),
            );
            push("open", flag(low.meta() & 4 != 0));
            push("powered", flag(high.meta() & 2 != 0));
        }
        69 => {
            push("facing", name(&LEVER_FACINGS, m & 7));
            push("powered", flag(meta & 8 != 0));
        }
        70 | 72 => push("powered", flag(meta & 1 != 0)),
        77 | 143 => {
            push("facing", name(&BUTTON_FACINGS, m & 7));
            push("powered", flag(meta & 8 != 0));
        }
        78 => push("layers", ((m & 7) + 1).to_string()),
        84 => push("has_record", flag(meta > 0)),
        85 | 113 | 188..=192 | 101 | 102 => sides(shape, &mut push),
        86 | 91 => push("facing", name(&HORIZONTAL, m & 3)),
        90 => push("axis", name(&["x", "z"], usize::from(meta & 3 == 2))),
        92 => push("bites", meta.to_string()),
        93 | 94 => {
            push("delay", ((m >> 2 & 3) + 1).to_string());
            push("facing", name(&HORIZONTAL, m & 3));
            push("locked", flag(shape & 1 != 0));
        }
        96 | 167 => {
            push("facing", name(&TRAPDOOR_FACINGS, m & 3));
            push("half", name(&["bottom", "top"], m >> 3 & 1));
            push("open", flag(meta & 4 != 0));
        }
        97 => push(
            "variant",
            name(
                &[
                    "stone",
                    "cobblestone",
                    "stone_brick",
                    "mossy_brick",
                    "cracked_brick",
                    "chiseled_brick",
                ],
                m,
            ),
        ),
        98 => push(
            "variant",
            name(
                &[
                    "stonebrick",
                    "mossy_stonebrick",
                    "cracked_stonebrick",
                    "chiseled_stonebrick",
                ],
                m,
            ),
        ),
        99 | 100 => push(
            "variant",
            MUSHROOM_VARIANTS
                .iter()
                .find(|(key, _)| *key == meta)
                .map_or("all_outside", |(_, variant)| variant)
                .to_string(),
        ),
        104 | 105 => {
            push("age", (m & 7).to_string());
            push(
                "facing",
                match shape {
                    1..=4 => SIDE_BITS[usize::from(shape) - 1],
                    _ => "up",
                }
                .to_string(),
            );
        }
        106 => {
            push("east", flag(meta & 8 != 0));
            push("north", flag(meta & 4 != 0));
            push("south", flag(meta & 1 != 0));
            push("up", flag(shape & 1 != 0));
            push("west", flag(meta & 2 != 0));
        }
        107 | 183..=187 => {
            push("facing", name(&HORIZONTAL, m & 3));
            push("in_wall", flag(shape & 1 != 0));
            push("open", flag(meta & 4 != 0));
            push("powered", flag(meta & 8 != 0));
        }
        110 => push("snowy", flag(matches!(at(0, 1, 0).id(), 78 | 80))),
        115 => push("age", (m & 3).to_string()),
        117 => {
            push("has_bottle_0", flag(meta & 1 != 0));
            push("has_bottle_1", flag(meta & 2 != 0));
            push("has_bottle_2", flag(meta & 4 != 0));
        }
        118 => push("level", (m & 3).to_string()),
        120 => {
            push("eye", flag(meta & 4 != 0));
            push("facing", name(&HORIZONTAL, m & 3));
        }
        127 => {
            push("age", (m >> 2 & 3).to_string());
            push("facing", name(&HORIZONTAL, m & 3));
        }
        131 => {
            push("attached", flag(meta & 4 != 0));
            push("facing", name(&HORIZONTAL, m & 3));
            push("powered", flag(meta & 8 != 0));
            push("suspended", flag(!model_state::holds_up(at(0, -1, 0))));
        }
        132 => {
            push("attached", flag(meta & 4 != 0));
            push("disarmed", flag(meta & 8 != 0));
            push("east", flag(shape & (1 << 1) != 0));
            push("north", flag(shape & 1 != 0));
            push("powered", flag(meta & 1 != 0));
            push("south", flag(shape & (1 << 2) != 0));
            push("suspended", flag(meta & 2 != 0));
            push("west", flag(shape & (1 << 3) != 0));
        }
        137 => push("triggered", flag(meta & 1 != 0)),
        139 => {
            push("east", flag(shape & (1 << 1) != 0));
            push("north", flag(shape & 1 != 0));
            push("south", flag(shape & (1 << 2) != 0));
            push("up", flag(shape & WALL_UP != 0));
            push(
                "variant",
                name(&["cobblestone", "mossy_cobblestone"], m.min(1)),
            );
            push("west", flag(shape & (1 << 3) != 0));
        }
        140 => {
            push("contents", pot_contents(shape));
            push("legacy_data", meta.to_string());
        }
        144 => {
            push("facing", name(&DIRECTIONAL, m & 7));
            push("nodrop", flag(meta & 8 != 0));
        }
        145 => {
            push("damage", (m >> 2 & 3).min(2).to_string());
            push("facing", name(&HORIZONTAL, m & 3));
        }
        147 | 148 | 151 | 178 => push("power", meta.to_string()),
        149 | 150 => {
            push("facing", name(&HORIZONTAL, m & 3));
            push("mode", name(&["compare", "subtract"], m >> 2 & 1));
            push("powered", flag(id == 150 || meta & 8 != 0));
        }
        154 => {
            push("enabled", flag(meta & 8 == 0));
            push(
                "facing",
                if m & 7 == 1 {
                    "down".to_string()
                } else {
                    name(&DIRECTIONAL, m & 7)
                },
            );
        }
        155 => push(
            "variant",
            name(&["default", "chiseled", "lines_y", "lines_x", "lines_z"], m),
        ),
        168 => push(
            "variant",
            name(&["prismarine", "prismarine_bricks", "dark_prismarine"], m),
        ),
        170 => push("axis", axis(meta)),
        175 => {
            let upper = meta & 8 != 0;
            let variant = if upper {
                at(0, -1, 0).meta() & 7
            } else {
                meta & 7
            };
            push("facing", "north".to_string());
            push("half", name(&["lower", "upper"], usize::from(upper)));
            push(
                "variant",
                name(
                    &[
                        "sunflower",
                        "syringa",
                        "double_grass",
                        "double_fern",
                        "double_rose",
                        "double_peony",
                    ],
                    usize::from(variant),
                ),
            );
        }
        _ => {}
    }
    out.sort_by_key(|(key, _)| *key);
    out
}

fn wire_part(code: u8, side: u8) -> usize {
    usize::from((code >> (side * 2)) & 3).min(2)
}

fn pot_contents(code: u8) -> String {
    code.checked_sub(1)
        .and_then(|i| POT_CONTENTS.get(usize::from(i)))
        .copied()
        .unwrap_or("empty")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn air(_: i32, _: i32, _: i32) -> BlockState {
        BlockState::new(0, 0)
    }

    fn text(state: BlockState) -> String {
        properties(state, [0, 64, 0], air)
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn blocks_without_properties_list_none() {
        assert_eq!(text(BlockState::new(4, 0)), "");
        assert_eq!(text(BlockState::new(7, 0)), "");
    }

    #[test]
    fn variants_follow_the_metadata() {
        assert_eq!(text(BlockState::new(1, 5)), "variant=andesite");
        assert_eq!(text(BlockState::new(35, 14)), "color=red");
        assert_eq!(text(BlockState::new(5, 4)), "variant=acacia");
        assert_eq!(text(BlockState::new(98, 3)), "variant=chiseled_stonebrick");
    }

    #[test]
    fn properties_are_sorted_by_name_like_vanilla() {
        assert_eq!(text(BlockState::new(17, 4 | 1)), "axis=x,variant=spruce");
        assert_eq!(
            text(BlockState::new(18, 8 | 2)),
            "check_decay=true,decayable=true,variant=birch"
        );
        assert_eq!(
            text(BlockState::new(53, 4 | 2)),
            "facing=south,half=top,shape=straight"
        );
    }

    #[test]
    fn slabs_split_half_and_variant() {
        assert_eq!(
            text(BlockState::new(44, 8 | 3)),
            "half=top,variant=cobblestone"
        );
        assert_eq!(
            text(BlockState::new(43, 8 | 7)),
            "seamless=true,variant=quartz"
        );
    }

    #[test]
    fn redstone_and_machines_decode_power_and_facing() {
        assert_eq!(
            text(BlockState::new(55, 9)),
            "east=none,north=none,power=9,south=none,west=none"
        );
        assert_eq!(
            text(BlockState::new(23, 8 | 3)),
            "facing=south,triggered=true"
        );
        assert_eq!(text(BlockState::new(69, 8 | 5)), "facing=up_z,powered=true");
        assert_eq!(
            text(BlockState::new(93, 3 << 2 | 2)),
            "delay=4,facing=north,locked=false"
        );
    }

    #[test]
    fn doors_combine_both_halves() {
        let lower = BlockState::new(64, 1 | 4);
        let upper = BlockState::new(64, 8 | 1 | 2);
        let at = |dx: i32, dy: i32, dz: i32| match (dx, dy, dz) {
            (0, 1, 0) => upper,
            _ => BlockState::new(0, 0),
        };
        let lower_props: Vec<_> = properties(lower, [0, 0, 0], at)
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        assert_eq!(
            lower_props,
            [
                "facing=south",
                "half=lower",
                "hinge=right",
                "open=true",
                "powered=true"
            ]
        );
        let at = |dx: i32, dy: i32, dz: i32| match (dx, dy, dz) {
            (0, -1, 0) => lower,
            _ => BlockState::new(0, 0),
        };
        let upper_props: Vec<_> = properties(upper, [0, 1, 0], at)
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        assert_eq!(upper_props[0], "facing=south");
        assert_eq!(upper_props[1], "half=upper");
        assert_eq!(upper_props[3], "open=true");
    }

    #[test]
    fn fences_show_their_connections() {
        let at = |dx: i32, dy: i32, dz: i32| match (dx, dy, dz) {
            (1, 0, 0) | (0, 0, -1) => BlockState::new(1, 0),
            _ => BlockState::new(0, 0),
        };
        let props = properties(BlockState::new(85, 0), [0, 0, 0], at);
        assert_eq!(
            props,
            [
                ("east", "true".to_string()),
                ("north", "true".to_string()),
                ("south", "false".to_string()),
                ("west", "false".to_string())
            ]
        );
    }

    #[test]
    fn grass_is_snowy_under_snow() {
        let snow = |dx: i32, dy: i32, dz: i32| {
            if (dx, dy, dz) == (0, 1, 0) {
                BlockState::new(78, 0)
            } else {
                BlockState::new(0, 0)
            }
        };
        assert_eq!(
            properties(BlockState::new(2, 0), [0, 0, 0], snow),
            [("snowy", "true".to_string())]
        );
        assert_eq!(text(BlockState::new(2, 0)), "snowy=false");
    }

    #[test]
    fn fire_flags_follow_the_position_when_nothing_holds_it() {
        let props = properties(BlockState::new(51, 3), [1, 0, 0], air);
        let value = |key: &str| {
            props
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value("age"), Some("3"));
        assert_eq!(value("alt"), Some("true"));
        assert_eq!(value("flip"), Some("false"));
        assert_eq!(value("upper"), Some("0"));
    }

    #[test]
    fn every_listed_block_id_produces_sorted_unique_names() {
        for id in 0..=197u16 {
            for meta in 0..16u8 {
                let props = properties(BlockState::new(id, meta), [0, 64, 0], air);
                let names: Vec<_> = props.iter().map(|(key, _)| *key).collect();
                let mut sorted = names.clone();
                sorted.sort_unstable();
                sorted.dedup();
                assert_eq!(names, sorted, "{id}:{meta}");
            }
        }
    }
}
