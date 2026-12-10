//! What eating an item gives. The numbers come from the item components of
//! the player's own game data (`minecraft:food` and `minecraft:consumable`);
//! when a data set lacks them the Minecraft Wiki table below stands in.

use mako_world_v774::ItemRegistry;

const DEFAULT_CONSUME_TICKS: i32 = 32;
const TICKS_PER_SECOND: f64 = 20.0;
const MAX_CONSUME_TICKS: i32 = 1200;
const MAX_NUTRITION: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Food {
    pub nutrition: i32,
    pub saturation: f32,
    pub can_always_eat: bool,
    pub ticks: i32,
    /// The item left in the hand when the last one is eaten (a bowl).
    pub remainder: Option<i32>,
}

/// Minecraft Wiki values: nutrition, saturation, eating ticks, always edible.
fn wiki(short_name: &str) -> Option<(i32, f32, i32, bool)> {
    let eat = |nutrition, saturation| Some((nutrition, saturation, DEFAULT_CONSUME_TICKS, false));
    match short_name {
        "apple" => eat(4, 2.4),
        "baked_potato" => eat(5, 6.0),
        "beef" | "porkchop" => eat(3, 1.8),
        "beetroot" => eat(1, 1.2),
        "potato" => eat(1, 0.6),
        "bread" => eat(5, 6.0),
        "carrot" => eat(3, 3.6),
        "chicken" | "rabbit" => eat(2, 1.2),
        "cod" | "salmon" => eat(2, 0.4),
        "cooked_beef" | "cooked_porkchop" => eat(8, 12.8),
        "cooked_chicken" => eat(6, 7.2),
        "cooked_cod" => eat(5, 6.0),
        "cooked_mutton" | "cooked_salmon" => eat(6, 9.6),
        "cooked_rabbit" => eat(5, 6.0),
        "cookie" => eat(2, 0.4),
        "melon_slice" => eat(2, 1.2),
        "mutton" => eat(2, 1.2),
        "pumpkin_pie" => eat(8, 4.8),
        "rotten_flesh" => eat(4, 0.8),
        "sweet_berries" | "glow_berries" => eat(2, 0.4),
        "golden_carrot" => eat(6, 14.4),
        "golden_apple" | "enchanted_golden_apple" => Some((4, 9.6, DEFAULT_CONSUME_TICKS, true)),
        "dried_kelp" => Some((1, 0.6, 17, false)),
        _ => None,
    }
}

/// The food an item is, `None` when it cannot be eaten.
pub fn food_of(items: &ItemRegistry, item_id: i32) -> Option<Food> {
    let entry = u16::try_from(item_id).ok().and_then(|id| items.item(id))?;
    let components = &entry.components;
    let remainder = components
        .get("minecraft:use_remainder")
        .and_then(|remainder| remainder.get("id"))
        .and_then(|id| id.as_str())
        .and_then(|name| items.index(name))
        .map(i32::from);
    let consume_ticks = components
        .get("minecraft:consumable")
        .and_then(|consumable| consumable.get("consume_seconds"))
        .and_then(|seconds| seconds.as_f64())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| ((seconds * TICKS_PER_SECOND).round() as i32).clamp(1, MAX_CONSUME_TICKS));
    if let Some(food) = components.get("minecraft:food") {
        let nutrition = food.get("nutrition")?.as_i64()?.clamp(0, MAX_NUTRITION);
        let saturation = food
            .get("saturation")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        return Some(Food {
            nutrition: nutrition as i32,
            saturation: saturation.clamp(0.0, f64::from(MAX_NUTRITION as i32)) as f32,
            can_always_eat: food
                .get("can_always_eat")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            ticks: consume_ticks.unwrap_or(DEFAULT_CONSUME_TICKS),
            remainder,
        });
    }
    let (nutrition, saturation, ticks, can_always_eat) = wiki(&entry.short_name)?;
    Some(Food {
        nutrition,
        saturation,
        can_always_eat,
        ticks: consume_ticks.unwrap_or(ticks),
        remainder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: &str = r#"{
        "minecraft:apple": {"components": {
            "minecraft:food": {"nutrition": 4, "saturation": 2.4},
            "minecraft:consumable": {"consume_seconds": 1.6}
        }},
        "minecraft:golden_apple": {"components": {
            "minecraft:food": {"nutrition": 4, "saturation": 9.6, "can_always_eat": true}
        }},
        "minecraft:dried_kelp": {"components": {
            "minecraft:food": {"nutrition": 1, "saturation": 0.6},
            "minecraft:consumable": {"consume_seconds": 0.865}
        }},
        "minecraft:mushroom_stew": {"components": {
            "minecraft:food": {"nutrition": 6, "saturation": 7.2},
            "minecraft:use_remainder": {"id": "minecraft:bowl"},
            "minecraft:max_stack_size": 1
        }},
        "minecraft:bowl": {},
        "minecraft:bread": {},
        "minecraft:stone": {},
        "minecraft:milk_bucket": {"components": {"minecraft:consumable": {}}}
    }"#;

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(ITEMS.as_bytes()).unwrap()
    }

    fn food(name: &str) -> Option<Food> {
        let items = items();
        food_of(&items, i32::from(items.index(name).unwrap()))
    }

    #[test]
    fn the_components_of_the_item_data_decide() {
        let apple = food("minecraft:apple").unwrap();
        assert_eq!(apple.nutrition, 4);
        assert!((apple.saturation - 2.4).abs() < 1e-6);
        assert_eq!(apple.ticks, 32);
        assert!(!apple.can_always_eat);
        let golden = food("minecraft:golden_apple").unwrap();
        assert!(golden.can_always_eat);
        assert_eq!(golden.ticks, 32, "the default eating time");
        assert_eq!(food("minecraft:dried_kelp").unwrap().ticks, 17);
    }

    #[test]
    fn a_use_remainder_names_the_item_left_behind() {
        let items = items();
        let stew = food("minecraft:mushroom_stew").unwrap();
        assert_eq!(stew.remainder, items.index("minecraft:bowl").map(i32::from));
        assert_eq!(food("minecraft:apple").unwrap().remainder, None);
    }

    #[test]
    fn the_wiki_table_covers_data_without_food_components() {
        let bread = food("minecraft:bread").unwrap();
        assert_eq!(bread.nutrition, 5);
        assert!((bread.saturation - 6.0).abs() < 1e-6);
        assert_eq!(bread.ticks, 32);
    }

    #[test]
    fn blocks_and_drinks_are_not_food() {
        assert_eq!(food("minecraft:stone"), None);
        assert_eq!(food("minecraft:milk_bucket"), None);
        assert_eq!(food_of(&items(), -1), None);
        assert_eq!(food_of(&items(), 999), None);
    }
}
