pub const ITEM_SKULL: u16 = 397;
pub const PLAYER_SKULL: u8 = 3;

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

fn color_variant(kind: &str, damage: i16) -> Option<&'static str> {
    let color = *COLORS.get(usize::try_from(damage).ok()?)?;
    COLORED_NAMES
        .iter()
        .find(|(k, c, _)| *k == kind && *c == color)
        .map(|(_, _, name)| *name)
}

macro_rules! colored_names {
    ($($kind:literal => [$($color:literal),*]),* $(,)?) => {
        &[$($(($kind, $color, concat!($color, "_", $kind))),*),*]
    };
}

const COLORED_NAMES: &[(&str, &str, &str)] = colored_names!(
    "wool" => ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"],
    "stained_glass" => ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"],
    "stained_glass_pane" => ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"],
    "stained_hardened_clay" => ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"],
    "carpet" => ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"],
);

fn variant(names: &[&'static str], damage: i16) -> Option<&'static str> {
    names.get(usize::try_from(damage).ok()?).copied()
}

pub fn max_damage(id: u16) -> u16 {
    match id {
        268..=271 | 290 => 59,
        272..=275 | 291 => 131,
        256..=258 | 267 | 292 => 250,
        276..=279 | 293 => 1561,
        283..=286 | 294 => 32,
        259 | 346 => 64,
        261 => 384,
        359 => 238,
        398 => 25,
        298 => 55,
        299 => 80,
        300 => 75,
        301 => 65,
        302 | 306 => 165,
        303 | 307 => 240,
        304 | 308 => 225,
        305 | 309 => 195,
        310 => 363,
        311 => 528,
        312 => 495,
        313 => 429,
        314 => 77,
        315 => 112,
        316 => 105,
        317 => 91,
        _ => 0,
    }
}

pub const ITEM_BOW: u16 = 261;
const FIRST_ARMOUR: u16 = 298;
const ARMOUR_ITEMS: u16 = 20;

pub fn armour_material(item: u16, equipment_slot: usize) -> Option<u8> {
    let piece = match equipment_slot {
        4 => 0,
        3 => 1,
        2 => 2,
        1 => 3,
        _ => return None,
    };
    let index = item.checked_sub(FIRST_ARMOUR)?;
    (index < ARMOUR_ITEMS && index % 4 == piece).then_some((index / 4) as u8)
}

pub fn always_glints(item: u16, damage: i16) -> bool {
    match item {
        322 => damage > 0,
        373 => damage & 15 != 0,
        384 | 387 | 399 | 403 => true,
        _ => false,
    }
}

pub fn is_sword(id: u16) -> bool {
    matches!(id, 267 | 268 | 272 | 276 | 283)
}

pub fn durability(id: u16, damage: i16) -> Option<f64> {
    let max = max_damage(id);
    (max > 0 && damage > 0).then(|| f64::from(damage) / f64::from(max))
}

pub fn item_model(id: u16, damage: i16) -> Option<&'static str> {
    if max_damage(id) > 0 {
        return simple_name(id);
    }
    match id {
        1 => variant(
            &[
                "stone",
                "granite",
                "granite_smooth",
                "diorite",
                "diorite_smooth",
                "andesite",
                "andesite_smooth",
            ],
            damage,
        ),
        3 => variant(&["dirt", "coarse_dirt", "podzol"], damage),
        5 => variant(
            &[
                "oak_planks",
                "spruce_planks",
                "birch_planks",
                "jungle_planks",
                "acacia_planks",
                "dark_oak_planks",
            ],
            damage,
        ),
        6 => variant(
            &[
                "oak_sapling",
                "spruce_sapling",
                "birch_sapling",
                "jungle_sapling",
                "acacia_sapling",
                "dark_oak_sapling",
            ],
            damage,
        ),
        12 => variant(&["sand", "red_sand"], damage),
        17 => variant(
            &["oak_log", "spruce_log", "birch_log", "jungle_log"],
            damage,
        ),
        18 => variant(
            &[
                "oak_leaves",
                "spruce_leaves",
                "birch_leaves",
                "jungle_leaves",
            ],
            damage,
        ),
        19 => variant(&["sponge", "sponge_wet"], damage),
        24 => variant(
            &["sandstone", "chiseled_sandstone", "smooth_sandstone"],
            damage,
        ),
        31 => variant(&["dead_bush", "tall_grass", "fern"], damage),
        35 => color_variant("wool", damage),
        38 => variant(
            &[
                "poppy",
                "blue_orchid",
                "allium",
                "houstonia",
                "red_tulip",
                "orange_tulip",
                "white_tulip",
                "pink_tulip",
                "oxeye_daisy",
            ],
            damage,
        ),
        44 => variant(
            &[
                "stone_slab",
                "sandstone_slab",
                "wood_old_slab",
                "cobblestone_slab",
                "brick_slab",
                "stone_brick_slab",
                "nether_brick_slab",
                "quartz_slab",
            ],
            damage,
        ),
        95 => color_variant("stained_glass", damage),
        97 => variant(
            &[
                "stone_monster_egg",
                "cobblestone_monster_egg",
                "stone_brick_monster_egg",
                "mossy_brick_monster_egg",
                "cracked_brick_monster_egg",
                "chiseled_brick_monster_egg",
            ],
            damage,
        ),
        98 => variant(
            &[
                "stonebrick",
                "mossy_stonebrick",
                "cracked_stonebrick",
                "chiseled_stonebrick",
            ],
            damage,
        ),
        126 => variant(
            &[
                "oak_slab",
                "spruce_slab",
                "birch_slab",
                "jungle_slab",
                "acacia_slab",
                "dark_oak_slab",
            ],
            damage,
        ),
        139 => variant(&["cobblestone_wall", "mossy_cobblestone_wall"], damage),
        145 => variant(
            &[
                "anvil_intact",
                "anvil_slightly_damaged",
                "anvil_very_damaged",
            ],
            damage,
        ),
        155 => variant(
            &["quartz_block", "chiseled_quartz_block", "quartz_column"],
            damage,
        ),
        159 => color_variant("stained_hardened_clay", damage),
        160 => color_variant("stained_glass_pane", damage),
        161 => variant(&["acacia_leaves", "dark_oak_leaves"], damage),
        162 => variant(&["acacia_log", "dark_oak_log"], damage),
        168 => variant(
            &["prismarine", "prismarine_bricks", "dark_prismarine"],
            damage,
        ),
        171 => color_variant("carpet", damage),
        175 => variant(
            &[
                "sunflower",
                "syringa",
                "double_grass",
                "double_fern",
                "double_rose",
                "paeonia",
            ],
            damage,
        ),
        179 => variant(
            &[
                "red_sandstone",
                "chiseled_red_sandstone",
                "smooth_red_sandstone",
            ],
            damage,
        ),
        263 => variant(&["coal", "charcoal"], damage),
        349 => variant(&["cod", "salmon", "clownfish", "pufferfish"], damage),
        350 => variant(&["cooked_cod", "cooked_salmon"], damage),
        351 => variant(
            &[
                "dye_black",
                "dye_red",
                "dye_green",
                "dye_brown",
                "dye_blue",
                "dye_purple",
                "dye_cyan",
                "dye_silver",
                "dye_gray",
                "dye_pink",
                "dye_lime",
                "dye_yellow",
                "dye_light_blue",
                "dye_magenta",
                "dye_orange",
                "dye_white",
            ],
            damage,
        ),
        373 => Some(if damage & 0x4000 != 0 {
            "bottle_splash"
        } else {
            "bottle_drinkable"
        }),
        397 => variant(
            &[
                "skull_skeleton",
                "skull_wither",
                "skull_zombie",
                "skull_char",
                "skull_creeper",
            ],
            damage,
        ),
        _ => simple_name(id),
    }
}

fn simple_name(id: u16) -> Option<&'static str> {
    let index = match id {
        0..=197 => usize::from(id),
        256..=431 => usize::from(id) - 256 + 198,
        2256..=2267 => usize::from(id) - 2256 + 198 + 176,
        _ => return None,
    };
    SIMPLE.get(index).copied().filter(|name| !name.is_empty())
}

const SIMPLE: [&str; 198 + 176 + 12] = [
    "",
    "stone",
    "grass",
    "dirt",
    "cobblestone",
    "oak_planks",
    "oak_sapling",
    "bedrock",
    "",
    "",
    "",
    "",
    "sand",
    "gravel",
    "gold_ore",
    "iron_ore",
    "coal_ore",
    "oak_log",
    "oak_leaves",
    "sponge",
    "glass",
    "lapis_ore",
    "lapis_block",
    "dispenser",
    "sandstone",
    "noteblock",
    "",
    "golden_rail",
    "detector_rail",
    "sticky_piston",
    "web",
    "tall_grass",
    "dead_bush",
    "piston",
    "",
    "white_wool",
    "",
    "dandelion",
    "poppy",
    "brown_mushroom",
    "red_mushroom",
    "gold_block",
    "iron_block",
    "",
    "stone_slab",
    "brick_block",
    "tnt",
    "bookshelf",
    "mossy_cobblestone",
    "obsidian",
    "torch",
    "",
    "mob_spawner",
    "oak_stairs",
    "chest",
    "",
    "diamond_ore",
    "diamond_block",
    "crafting_table",
    "",
    "farmland",
    "furnace",
    "lit_furnace",
    "",
    "",
    "ladder",
    "rail",
    "stone_stairs",
    "",
    "lever",
    "stone_pressure_plate",
    "",
    "wooden_pressure_plate",
    "redstone_ore",
    "",
    "",
    "redstone_torch",
    "stone_button",
    "snow_layer",
    "ice",
    "snow",
    "cactus",
    "clay",
    "",
    "jukebox",
    "oak_fence",
    "pumpkin",
    "netherrack",
    "soul_sand",
    "glowstone",
    "",
    "lit_pumpkin",
    "",
    "",
    "",
    "white_stained_glass",
    "trapdoor",
    "stone_monster_egg",
    "stonebrick",
    "brown_mushroom_block",
    "red_mushroom_block",
    "iron_bars",
    "glass_pane",
    "melon_block",
    "",
    "",
    "vine",
    "oak_fence_gate",
    "brick_stairs",
    "stone_brick_stairs",
    "mycelium",
    "waterlily",
    "nether_brick",
    "nether_brick_fence",
    "nether_brick_stairs",
    "",
    "enchanting_table",
    "",
    "",
    "",
    "end_portal_frame",
    "end_stone",
    "dragon_egg",
    "redstone_lamp",
    "",
    "",
    "oak_slab",
    "",
    "sandstone_stairs",
    "emerald_ore",
    "ender_chest",
    "tripwire_hook",
    "",
    "emerald_block",
    "spruce_stairs",
    "birch_stairs",
    "jungle_stairs",
    "command_block",
    "beacon",
    "cobblestone_wall",
    "",
    "",
    "",
    "wooden_button",
    "",
    "anvil_intact",
    "trapped_chest",
    "light_weighted_pressure_plate",
    "heavy_weighted_pressure_plate",
    "",
    "",
    "daylight_detector",
    "redstone_block",
    "quartz_ore",
    "hopper",
    "quartz_block",
    "quartz_stairs",
    "activator_rail",
    "dropper",
    "white_stained_hardened_clay",
    "white_stained_glass_pane",
    "acacia_leaves",
    "acacia_log",
    "acacia_stairs",
    "dark_oak_stairs",
    "slime",
    "barrier",
    "iron_trapdoor",
    "prismarine",
    "sea_lantern",
    "hay_block",
    "white_carpet",
    "hardened_clay",
    "coal_block",
    "packed_ice",
    "sunflower",
    "",
    "",
    "",
    "red_sandstone",
    "red_sandstone_stairs",
    "",
    "red_sandstone_slab",
    "spruce_fence_gate",
    "birch_fence_gate",
    "jungle_fence_gate",
    "dark_oak_fence_gate",
    "acacia_fence_gate",
    "spruce_fence",
    "birch_fence",
    "jungle_fence",
    "dark_oak_fence",
    "acacia_fence",
    "",
    "",
    "",
    "",
    "",
    "iron_shovel",
    "iron_pickaxe",
    "iron_axe",
    "flint_and_steel",
    "apple",
    "bow",
    "arrow",
    "coal",
    "diamond",
    "iron_ingot",
    "gold_ingot",
    "iron_sword",
    "wooden_sword",
    "wooden_shovel",
    "wooden_pickaxe",
    "wooden_axe",
    "stone_sword",
    "stone_shovel",
    "stone_pickaxe",
    "stone_axe",
    "diamond_sword",
    "diamond_shovel",
    "diamond_pickaxe",
    "diamond_axe",
    "stick",
    "bowl",
    "mushroom_stew",
    "golden_sword",
    "golden_shovel",
    "golden_pickaxe",
    "golden_axe",
    "string",
    "feather",
    "gunpowder",
    "wooden_hoe",
    "stone_hoe",
    "iron_hoe",
    "diamond_hoe",
    "golden_hoe",
    "wheat_seeds",
    "wheat",
    "bread",
    "leather_helmet",
    "leather_chestplate",
    "leather_leggings",
    "leather_boots",
    "chainmail_helmet",
    "chainmail_chestplate",
    "chainmail_leggings",
    "chainmail_boots",
    "iron_helmet",
    "iron_chestplate",
    "iron_leggings",
    "iron_boots",
    "diamond_helmet",
    "diamond_chestplate",
    "diamond_leggings",
    "diamond_boots",
    "golden_helmet",
    "golden_chestplate",
    "golden_leggings",
    "golden_boots",
    "flint",
    "porkchop",
    "cooked_porkchop",
    "painting",
    "golden_apple",
    "sign",
    "oak_door",
    "bucket",
    "water_bucket",
    "lava_bucket",
    "minecart",
    "saddle",
    "iron_door",
    "redstone",
    "snowball",
    "boat",
    "leather",
    "milk_bucket",
    "brick",
    "clay_ball",
    "reeds",
    "paper",
    "book",
    "slime_ball",
    "chest_minecart",
    "furnace_minecart",
    "egg",
    "compass",
    "fishing_rod",
    "clock",
    "glowstone_dust",
    "cod",
    "cooked_cod",
    "dye_black",
    "bone",
    "sugar",
    "cake",
    "bed",
    "repeater",
    "cookie",
    "filled_map",
    "shears",
    "melon",
    "pumpkin_seeds",
    "melon_seeds",
    "beef",
    "cooked_beef",
    "chicken",
    "cooked_chicken",
    "rotten_flesh",
    "ender_pearl",
    "blaze_rod",
    "ghast_tear",
    "gold_nugget",
    "nether_wart",
    "bottle_drinkable",
    "glass_bottle",
    "spider_eye",
    "fermented_spider_eye",
    "blaze_powder",
    "magma_cream",
    "brewing_stand",
    "cauldron",
    "ender_eye",
    "speckled_melon",
    "spawn_egg",
    "experience_bottle",
    "fire_charge",
    "writable_book",
    "written_book",
    "emerald",
    "item_frame",
    "flower_pot",
    "carrot",
    "potato",
    "baked_potato",
    "poisonous_potato",
    "map",
    "golden_carrot",
    "skull_skeleton",
    "carrot_on_a_stick",
    "nether_star",
    "pumpkin_pie",
    "fireworks",
    "firework_charge",
    "enchanted_book",
    "comparator",
    "netherbrick",
    "quartz",
    "tnt_minecart",
    "hopper_minecart",
    "prismarine_shard",
    "prismarine_crystals",
    "rabbit",
    "cooked_rabbit",
    "rabbit_stew",
    "rabbit_foot",
    "rabbit_hide",
    "armor_stand",
    "iron_horse_armor",
    "golden_horse_armor",
    "diamond_horse_armor",
    "lead",
    "name_tag",
    "command_block_minecart",
    "mutton",
    "cooked_mutton",
    "banner",
    "",
    "spruce_door",
    "birch_door",
    "jungle_door",
    "acacia_door",
    "dark_oak_door",
    "record_13",
    "record_cat",
    "record_blocks",
    "record_chirp",
    "record_far",
    "record_mall",
    "record_mellohi",
    "record_stal",
    "record_strad",
    "record_ward",
    "record_11",
    "record_wait",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_items_glint_without_enchantments() {
        assert!(always_glints(322, 1));
        assert!(!always_glints(322, 0));
        assert!(always_glints(403, 0));
        assert!(always_glints(384, 0));
        assert!(always_glints(387, 0));
        assert!(always_glints(399, 0));
        assert!(always_glints(373, 8193));
        assert!(!always_glints(373, 0));
        assert!(!always_glints(373, 16));
        assert!(!always_glints(373, 8192));
        assert!(!always_glints(276, 0));
    }

    #[test]
    fn table_lines_up_with_ids() {
        assert_eq!(item_model(1, 0), Some("stone"));
        assert_eq!(item_model(1, 5), Some("andesite"));
        assert_eq!(item_model(1, 7), None);
        assert_eq!(item_model(4, 0), Some("cobblestone"));
        assert_eq!(item_model(35, 14), Some("red_wool"));
        assert_eq!(item_model(35, 16), None);
        assert_eq!(item_model(95, 3), Some("light_blue_stained_glass"));
        assert_eq!(item_model(171, 15), Some("black_carpet"));
        assert_eq!(item_model(54, 0), Some("chest"));
        assert_eq!(item_model(192, 0), Some("acacia_fence"));
        assert_eq!(item_model(256, 0), Some("iron_shovel"));
        assert_eq!(item_model(276, 300), Some("diamond_sword"));
        assert_eq!(item_model(322, 1), Some("golden_apple"));
        assert_eq!(item_model(351, 4), Some("dye_blue"));
        assert_eq!(item_model(373, 16_421), Some("bottle_splash"));
        assert_eq!(item_model(373, 8_197), Some("bottle_drinkable"));
        assert_eq!(item_model(431, 0), Some("dark_oak_door"));
        assert_eq!(item_model(2256, 0), Some("record_13"));
        assert_eq!(item_model(2267, 0), Some("record_wait"));
        assert_eq!(item_model(426, 0), None);
        assert_eq!(item_model(9, 0), None);
        assert_eq!(item_model(5000, 0), None);
    }

    #[test]
    fn armour_items_map_to_material_and_slot() {
        assert_eq!(armour_material(298, 4), Some(0));
        assert_eq!(armour_material(301, 1), Some(0));
        assert_eq!(armour_material(306, 4), Some(2));
        assert_eq!(armour_material(311, 3), Some(3));
        assert_eq!(armour_material(316, 2), Some(4));
        assert_eq!(armour_material(317, 1), Some(4));
        assert_eq!(armour_material(311, 4), None);
        assert_eq!(armour_material(298, 0), None);
        assert_eq!(armour_material(297, 4), None);
        assert_eq!(armour_material(318, 4), None);
        assert_eq!(armour_material(0, 4), None);
        assert!(is_sword(276) && is_sword(267) && !is_sword(257) && !is_sword(ITEM_BOW));
    }

    #[test]
    fn durability_only_for_damaged_tools() {
        assert_eq!(max_damage(276), 1561);
        assert_eq!(max_damage(1), 0);
        assert_eq!(durability(276, 0), None);
        assert_eq!(durability(1, 3), None);
        assert_eq!(durability(268, 59), Some(1.0));
        assert_eq!(durability(261, 192), Some(0.5));
    }
}
