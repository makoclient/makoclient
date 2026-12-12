//! Entity hitbox sizes for 1.21.11 (protocol 774).
//!
//! Widths and heights come from PrismarineJS minecraft-data `pc/1.21.11/entities.json`
//! (MIT License, see THIRD_PARTY_NOTICES.md). `pickable` says whether the crosshair can
//! target the entity; items, orbs, most projectiles, displays and markers cannot.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntitySize {
    pub width: f32,
    pub height: f32,
    pub pickable: bool,
}

const fn size(width: f32, height: f32, pickable: bool) -> EntitySize {
    EntitySize {
        width,
        height,
        pickable,
    }
}

/// Sorted by name for a binary search.
const SIZES: &[(&str, EntitySize)] = &[
    ("acacia_boat", size(1.375, 0.5625, true)),
    ("acacia_chest_boat", size(1.375, 0.5625, true)),
    ("allay", size(0.35, 0.6, true)),
    ("area_effect_cloud", size(6.0, 0.5, false)),
    ("armadillo", size(0.7, 0.65, true)),
    ("armor_stand", size(0.5, 1.975, true)),
    ("arrow", size(0.5, 0.5, false)),
    ("axolotl", size(0.75, 0.42, true)),
    ("bamboo_chest_raft", size(1.375, 0.5625, true)),
    ("bamboo_raft", size(1.375, 0.5625, true)),
    ("bat", size(0.5, 0.9, true)),
    ("bee", size(0.7, 0.6, true)),
    ("birch_boat", size(1.375, 0.5625, true)),
    ("birch_chest_boat", size(1.375, 0.5625, true)),
    ("blaze", size(0.6, 1.8, true)),
    ("block_display", size(0.0, 0.0, false)),
    ("bogged", size(0.6, 1.99, true)),
    ("breeze", size(0.6, 1.77, true)),
    ("breeze_wind_charge", size(0.3125, 0.3125, false)),
    ("camel", size(1.7, 2.375, true)),
    ("camel_husk", size(1.7, 2.375, true)),
    ("cat", size(0.6, 0.7, true)),
    ("cave_spider", size(0.7, 0.5, true)),
    ("cherry_boat", size(1.375, 0.5625, true)),
    ("cherry_chest_boat", size(1.375, 0.5625, true)),
    ("chest_minecart", size(0.98, 0.7, true)),
    ("chicken", size(0.4, 0.7, true)),
    ("cod", size(0.5, 0.3, true)),
    ("command_block_minecart", size(0.98, 0.7, true)),
    ("copper_golem", size(0.49, 0.98, true)),
    ("cow", size(0.9, 1.4, true)),
    ("creaking", size(0.9, 2.7, true)),
    ("creeper", size(0.6, 1.7, true)),
    ("dark_oak_boat", size(1.375, 0.5625, true)),
    ("dark_oak_chest_boat", size(1.375, 0.5625, true)),
    ("dolphin", size(0.9, 0.6, true)),
    ("donkey", size(1.3964844, 1.5, true)),
    ("dragon_fireball", size(1.0, 1.0, false)),
    ("drowned", size(0.6, 1.95, true)),
    ("egg", size(0.25, 0.25, false)),
    ("elder_guardian", size(1.9975, 1.9975, true)),
    ("end_crystal", size(2.0, 2.0, true)),
    ("ender_dragon", size(16.0, 8.0, true)),
    ("ender_pearl", size(0.25, 0.25, false)),
    ("enderman", size(0.6, 2.9, true)),
    ("endermite", size(0.4, 0.3, true)),
    ("evoker", size(0.6, 1.95, true)),
    ("evoker_fangs", size(0.5, 0.8, false)),
    ("experience_bottle", size(0.25, 0.25, false)),
    ("experience_orb", size(0.5, 0.5, false)),
    ("eye_of_ender", size(0.25, 0.25, false)),
    ("falling_block", size(0.98, 0.98, false)),
    ("fireball", size(1.0, 1.0, true)),
    ("firework_rocket", size(0.25, 0.25, false)),
    ("fishing_bobber", size(0.25, 0.25, false)),
    ("fox", size(0.6, 0.7, true)),
    ("frog", size(0.5, 0.5, true)),
    ("furnace_minecart", size(0.98, 0.7, true)),
    ("ghast", size(4.0, 4.0, true)),
    ("giant", size(3.6, 12.0, true)),
    ("glow_item_frame", size(0.5, 0.5, true)),
    ("glow_squid", size(0.8, 0.8, true)),
    ("goat", size(0.9, 1.3, true)),
    ("guardian", size(0.85, 0.85, true)),
    ("happy_ghast", size(4.0, 4.0, true)),
    ("hoglin", size(1.3964844, 1.4, true)),
    ("hopper_minecart", size(0.98, 0.7, true)),
    ("horse", size(1.3964844, 1.6, true)),
    ("husk", size(0.6, 1.95, true)),
    ("illusioner", size(0.6, 1.95, true)),
    ("interaction", size(0.0, 0.0, false)),
    ("iron_golem", size(1.4, 2.7, true)),
    ("item", size(0.25, 0.25, false)),
    ("item_display", size(0.0, 0.0, false)),
    ("item_frame", size(0.5, 0.5, true)),
    ("jungle_boat", size(1.375, 0.5625, true)),
    ("jungle_chest_boat", size(1.375, 0.5625, true)),
    ("leash_knot", size(0.375, 0.5, true)),
    ("lightning_bolt", size(0.0, 0.0, false)),
    ("lingering_potion", size(0.25, 0.25, false)),
    ("llama", size(0.9, 1.87, true)),
    ("llama_spit", size(0.25, 0.25, false)),
    ("magma_cube", size(0.52, 0.52, true)),
    ("mangrove_boat", size(1.375, 0.5625, true)),
    ("mangrove_chest_boat", size(1.375, 0.5625, true)),
    ("mannequin", size(0.6, 1.8, true)),
    ("marker", size(0.0, 0.0, false)),
    ("minecart", size(0.98, 0.7, true)),
    ("mooshroom", size(0.9, 1.4, true)),
    ("mule", size(1.3964844, 1.6, true)),
    ("nautilus", size(0.875, 0.95, true)),
    ("oak_boat", size(1.375, 0.5625, true)),
    ("oak_chest_boat", size(1.375, 0.5625, true)),
    ("ocelot", size(0.6, 0.7, true)),
    ("ominous_item_spawner", size(0.25, 0.25, false)),
    ("painting", size(0.5, 0.5, true)),
    ("pale_oak_boat", size(1.375, 0.5625, true)),
    ("pale_oak_chest_boat", size(1.375, 0.5625, true)),
    ("panda", size(1.3, 1.25, true)),
    ("parched", size(0.6, 1.99, true)),
    ("parrot", size(0.5, 0.9, true)),
    ("phantom", size(0.9, 0.5, true)),
    ("pig", size(0.9, 0.9, true)),
    ("piglin", size(0.6, 1.95, true)),
    ("piglin_brute", size(0.6, 1.95, true)),
    ("pillager", size(0.6, 1.95, true)),
    ("player", size(0.6, 1.8, true)),
    ("polar_bear", size(1.4, 1.4, true)),
    ("pufferfish", size(0.7, 0.7, true)),
    ("rabbit", size(0.4, 0.5, true)),
    ("ravager", size(1.95, 2.2, true)),
    ("salmon", size(0.7, 0.4, true)),
    ("sheep", size(0.9, 1.3, true)),
    ("shulker", size(1.0, 1.0, true)),
    ("shulker_bullet", size(0.3125, 0.3125, true)),
    ("silverfish", size(0.4, 0.3, true)),
    ("skeleton", size(0.6, 1.99, true)),
    ("skeleton_horse", size(1.3964844, 1.6, true)),
    ("slime", size(0.52, 0.52, true)),
    ("small_fireball", size(0.3125, 0.3125, false)),
    ("sniffer", size(1.9, 1.75, true)),
    ("snow_golem", size(0.7, 1.9, true)),
    ("snowball", size(0.25, 0.25, false)),
    ("spawner_minecart", size(0.98, 0.7, true)),
    ("spectral_arrow", size(0.5, 0.5, false)),
    ("spider", size(1.4, 0.9, true)),
    ("splash_potion", size(0.25, 0.25, false)),
    ("spruce_boat", size(1.375, 0.5625, true)),
    ("spruce_chest_boat", size(1.375, 0.5625, true)),
    ("squid", size(0.8, 0.8, true)),
    ("stray", size(0.6, 1.99, true)),
    ("strider", size(0.9, 1.7, true)),
    ("tadpole", size(0.4, 0.3, true)),
    ("text_display", size(0.0, 0.0, false)),
    ("tnt", size(0.98, 0.98, false)),
    ("tnt_minecart", size(0.98, 0.7, true)),
    ("trader_llama", size(0.9, 1.87, true)),
    ("trident", size(0.5, 0.5, false)),
    ("tropical_fish", size(0.5, 0.4, true)),
    ("turtle", size(1.2, 0.4, true)),
    ("vex", size(0.4, 0.8, true)),
    ("villager", size(0.6, 1.95, true)),
    ("vindicator", size(0.6, 1.95, true)),
    ("wandering_trader", size(0.6, 1.95, true)),
    ("warden", size(0.9, 2.9, true)),
    ("wind_charge", size(0.3125, 0.3125, false)),
    ("witch", size(0.6, 1.95, true)),
    ("wither", size(0.9, 3.5, true)),
    ("wither_skeleton", size(0.7, 2.4, true)),
    ("wither_skull", size(0.3125, 0.3125, false)),
    ("wolf", size(0.6, 0.85, true)),
    ("zoglin", size(1.3964844, 1.4, true)),
    ("zombie", size(0.6, 1.95, true)),
    ("zombie_horse", size(1.3964844, 1.6, true)),
    ("zombie_nautilus", size(0.875, 0.95, true)),
    ("zombie_villager", size(0.6, 1.95, true)),
    ("zombified_piglin", size(0.6, 1.95, true)),
];

/// The size of an entity type by its registry name, with or without the `minecraft:` prefix.
pub fn entity_size(name: &str) -> Option<EntitySize> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    SIZES
        .binary_search_by(|(key, _)| (*key).cmp(name))
        .ok()
        .map(|index| SIZES[index].1)
}

/// Whether an entity of this type pushes the player when their boxes
/// overlap: mobs, players, boats and minecarts. Items, orbs, projectiles,
/// hanging entities and armour stands do not (armour stands checked in the
/// `1.21.11-push` recordings).
pub fn pushes_player(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if matches!(
        short,
        "armor_stand"
            | "end_crystal"
            | "fireball"
            | "glow_item_frame"
            | "interaction"
            | "item_frame"
            | "leash_knot"
            | "painting"
            | "shulker_bullet"
    ) {
        return false;
    }
    entity_size(short).is_some_and(|size| size.pickable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobs_players_and_vehicles_push_but_items_and_stands_do_not() {
        for name in [
            "minecraft:player",
            "zombie",
            "chicken",
            "oak_boat",
            "minecart",
        ] {
            assert!(pushes_player(name), "{name}");
        }
        for name in ["armor_stand", "item", "experience_orb", "arrow", "painting"] {
            assert!(!pushes_player(name), "{name}");
        }
    }

    #[test]
    fn table_is_sorted_for_the_binary_search() {
        assert!(SIZES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn players_mobs_and_objects() {
        assert_eq!(entity_size("minecraft:player"), Some(size(0.6, 1.8, true)));
        assert_eq!(entity_size("zombie"), Some(size(0.6, 1.95, true)));
        assert_eq!(
            entity_size("minecraft:item").map(|s| s.pickable),
            Some(false)
        );
        assert_eq!(entity_size("minecraft:not_an_entity"), None);
    }
}
