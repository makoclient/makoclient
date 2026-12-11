//! What holding the use key does with the held 1.21.11 item: its use action
//! and `use_effects`, from the item's default components (the jar's items
//! report) and the slot's component patch.

use mako_physics_v774::{UseAction, UseEffects};
use mako_protocol::v774::slot::{DataComponent, Slot};
use serde_json::{Map, Value};

/// Component id of `minecraft:use_effects` in a slot's removed list.
const USE_EFFECTS_ID: i32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HeldUse {
    pub action: UseAction,
    pub effects: UseEffects,
    /// Ticks of use before the item blocks attacks (`blocks_attacks` block delay).
    pub block_delay: Option<u32>,
}

/// The use of an item from its id and default components.
pub fn default_use(name: &str, components: &Map<String, Value>) -> HeldUse {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    let action = if let Some(food) = components.get("minecraft:food") {
        UseAction::Consume {
            food: true,
            can_always_eat: food
                .get("can_always_eat")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    } else if components.contains_key("minecraft:consumable") {
        UseAction::Consume {
            food: false,
            can_always_eat: false,
        }
    } else {
        match short {
            "bow" => UseAction::Bow,
            "crossbow" => UseAction::Crossbow {
                charged: components
                    .get("minecraft:charged_projectiles")
                    .and_then(Value::as_array)
                    .is_some_and(|list| !list.is_empty()),
            },
            "trident" | "spyglass" | "goat_horn" | "brush" => UseAction::Hold,
            _ if components.contains_key("minecraft:blocks_attacks")
                || components.contains_key("minecraft:kinetic_weapon") =>
            {
                UseAction::Hold
            }
            _ => UseAction::None,
        }
    };
    let effects = components
        .get("minecraft:use_effects")
        .map_or(UseEffects::DEFAULT, |value| UseEffects {
            can_sprint: value
                .get("can_sprint")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            speed_multiplier: value
                .get("speed_multiplier")
                .and_then(Value::as_f64)
                .map_or(UseEffects::DEFAULT.speed_multiplier, |v| v as f32),
        });
    let block_delay = components.get("minecraft:blocks_attacks").map(|blocks| {
        let seconds = blocks
            .get("block_delay_seconds")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32;
        (seconds * 20.0).round() as u32
    });
    HeldUse {
        action,
        effects,
        block_delay,
    }
}

/// `base` with the slot's component patch applied.
pub fn patched(mut base: HeldUse, slot: &Slot) -> HeldUse {
    if slot.removed.contains(&USE_EFFECTS_ID) {
        base.effects = UseEffects::DEFAULT;
    }
    for component in &slot.added {
        match component {
            DataComponent::UseEffects(effects) => {
                base.effects = UseEffects {
                    can_sprint: effects.can_sprint,
                    speed_multiplier: effects.speed_multiplier,
                };
            }
            DataComponent::Food(food) => {
                base.action = UseAction::Consume {
                    food: true,
                    can_always_eat: food.can_always_eat,
                };
            }
            DataComponent::Consumable(_) if base.action == UseAction::None => {
                base.action = UseAction::Consume {
                    food: false,
                    can_always_eat: false,
                };
            }
            DataComponent::ChargedProjectiles(list) => {
                if let UseAction::Crossbow { charged } = &mut base.action {
                    *charged = !list.is_empty();
                }
            }
            _ => {}
        }
    }
    base
}

/// Arrows a bow or crossbow can shoot.
pub fn is_arrow(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "arrow" | "spectral_arrow" | "tipped_arrow"
    )
}

/// Blocks whose right click does something on the client before the held
/// item gets a turn (open a screen, toggle, eat cake). Vanilla then sends no
/// Use Item packet after Use Item On.
pub fn block_has_action(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if short.starts_with("iron_") && (short.ends_with("_door") || short.ends_with("_trapdoor")) {
        return false;
    }
    const SUFFIXES: [&str; 8] = [
        "_door",
        "_trapdoor",
        "_fence_gate",
        "_button",
        "_bed",
        "_shulker_box",
        "anvil",
        "_sign",
    ];
    SUFFIXES.iter().any(|suffix| short.ends_with(suffix))
        || short == "shulker_box"
        || matches!(
            short,
            "chest"
                | "trapped_chest"
                | "ender_chest"
                | "barrel"
                | "crafting_table"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "enchanting_table"
                | "brewing_stand"
                | "hopper"
                | "dispenser"
                | "dropper"
                | "crafter"
                | "beacon"
                | "loom"
                | "stonecutter"
                | "grindstone"
                | "cartography_table"
                | "smithing_table"
                | "lectern"
                | "lever"
                | "note_block"
                | "repeater"
                | "comparator"
                | "daylight_detector"
                | "bell"
                | "jukebox"
                | "cake"
                | "respawn_anchor"
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn components(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn reads_the_items_report_components() {
        let beef = default_use(
            "minecraft:cooked_beef",
            &components(
                json!({"minecraft:consumable": {}, "minecraft:food": {"nutrition": 8}, "minecraft:use_effects": {}}),
            ),
        );
        assert_eq!(
            beef.action,
            UseAction::Consume {
                food: true,
                can_always_eat: false
            }
        );
        assert_eq!(beef.effects, UseEffects::DEFAULT);
        let apple = default_use(
            "minecraft:golden_apple",
            &components(
                json!({"minecraft:consumable": {}, "minecraft:food": {"can_always_eat": true}}),
            ),
        );
        assert_eq!(
            apple.action,
            UseAction::Consume {
                food: true,
                can_always_eat: true
            }
        );
        let spear = default_use(
            "minecraft:iron_spear",
            &components(
                json!({"minecraft:kinetic_weapon": {}, "minecraft:use_effects": {"can_sprint": true, "speed_multiplier": 1.0}}),
            ),
        );
        assert_eq!(spear.action, UseAction::Hold);
        assert!(spear.effects.can_sprint);
        assert_eq!(spear.effects.speed_multiplier, 1.0);
        let shield = default_use(
            "minecraft:shield",
            &components(json!({"minecraft:blocks_attacks": {"block_delay_seconds": 0.25}})),
        );
        assert_eq!(shield.action, UseAction::Hold);
        assert_eq!(shield.block_delay, Some(5));
        assert_eq!(spear.block_delay, None);
        assert_eq!(
            default_use("minecraft:stone", &Map::new()).action,
            UseAction::None
        );
    }

    #[test]
    fn a_charged_crossbow_is_not_held() {
        let crossbow = default_use("minecraft:crossbow", &Map::new());
        let mut slot = Slot::empty();
        slot.added
            .push(DataComponent::ChargedProjectiles(vec![Slot::empty()]));
        assert_eq!(
            patched(crossbow, &slot).action,
            UseAction::Crossbow { charged: true }
        );
    }

    #[test]
    fn plain_blocks_let_the_item_be_used() {
        assert!(block_has_action("minecraft:chest"));
        assert!(block_has_action("minecraft:oak_door"));
        assert!(!block_has_action("minecraft:iron_door"));
        assert!(!block_has_action("minecraft:stone"));
        assert!(!block_has_action("minecraft:grass_block"));
    }
}
