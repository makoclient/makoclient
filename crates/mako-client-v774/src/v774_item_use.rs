//! What holding the use key does with the held 1.21.11 item: its use action
//! and `use_effects`, from the item's default components (the jar's items
//! report) and the slot's component patch.

use mako_physics_v774::{UseAction, UseEffects};
use mako_protocol::v774::slot::{DataComponent, KineticCondition, Slot};
use mako_render::v774::use_arms::SpearUse;
use serde_json::{Map, Value};

use crate::food_bar::FoodValue;

/// Items that work at once when used in the air: the click swings, restarts the hand's rise and
/// is used up (`1.21.11-projectiles`, `1.21.11-pvp` and `1.21.11-use-map-eye` traces). An empty map
/// stays in the hand until the server has filled it.
pub fn works_at_once(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    is_used_up(short) || matches!(short, "fishing_rod" | "map")
}

/// Thrown items the client takes from the stack itself, before the server answers (`use_hold`,
/// `pearl`, `mace_wind`).
pub fn is_used_up(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "snowball"
            | "egg"
            | "blue_egg"
            | "brown_egg"
            | "ender_pearl"
            | "experience_bottle"
            | "splash_potion"
            | "lingering_potion"
            | "wind_charge"
    )
}

/// Full buckets that pour their fluid where the crosshair points: the client swings in the tick
/// of Use Item and the click is used up, so the other hand does not try (`water_bucket_floor`
/// trace: Use Item On, Use Item, Swing, nothing for the off hand).
pub fn pours_fluid(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "water_bucket"
            | "lava_bucket"
            | "powder_snow_bucket"
            | "cod_bucket"
            | "salmon_bucket"
            | "pufferfish_bucket"
            | "tropical_fish_bucket"
            | "axolotl_bucket"
            | "tadpole_bucket"
    )
}

pub fn lights_fire(name: &str) -> bool {
    matches!(name, "minecraft:flint_and_steel" | "minecraft:fire_charge")
}

/// Component ids of `minecraft:use_effects` and `minecraft:bundle_contents` in a slot's removed list.
const USE_EFFECTS_ID: i32 = 5;
const FOOD_ID: i32 = 23;
const BUNDLE_CONTENTS_ID: i32 = 48;

/// Whether a bundle in use throws a stack out after this many ticks: at once, and from the 13th tick on every
/// other tick (`bundle_hold`, run 52346909981).
pub fn bundle_throw_due(ticks: u32) -> bool {
    ticks == 1 || ticks >= 13 && ticks % 2 == 1
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HeldUse {
    pub action: UseAction,
    pub effects: UseEffects,
    /// Ticks of use before the item blocks attacks (`blocks_attacks` block delay).
    pub block_delay: Option<u32>,
    /// Ticks a consumable takes to finish (`consume_seconds`), 0 for anything else.
    pub consume_ticks: u32,
    /// The consumable is drunk, not eaten.
    pub drink: bool,
    /// Using it looks through it (the spyglass).
    pub spyglass: bool,
    /// The items whose use has its own first-person look.
    pub tool: Option<HeldTool>,
    /// Ticks a crossbow takes to load.
    pub charge_ticks: u32,
    /// The windows of a spear (`spear_windows`).
    pub spear: Option<[i32; 4]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldTool {
    Brush,
    Horn,
    Bundle,
}

/// `minecraft:consumable` without a `consume_seconds` takes 1.6 seconds.
const DEFAULT_CONSUME_TICKS: u32 = 32;
/// The use animation ids of eating and drinking in the data component.
const ANIMATION_DRINK: i32 = 2;

/// What `minecraft:use_remainder` leaves when the item is used up.
pub fn default_remainder(components: &Map<String, Value>) -> Option<(&str, i32)> {
    let left = components.get("minecraft:use_remainder")?;
    let count = left.get("count").and_then(Value::as_i64).unwrap_or(1);
    Some((left.get("id")?.as_str()?, i32::try_from(count).ok()?))
}

/// What eating `slot` gives: its own `minecraft:food`, else the one of the item.
pub fn food_value(slot: &Slot, components: &Map<String, Value>) -> Option<FoodValue> {
    let own = slot.added.iter().find_map(|component| match component {
        DataComponent::Food(food) => Some(food),
        _ => None,
    });
    if let Some(own) = own {
        return Some(FoodValue {
            food: own.nutrition,
            saturation: own.saturation,
            always_edible: own.can_always_eat,
        });
    }
    if slot.removed.contains(&FOOD_ID) {
        return None;
    }
    let food = components.get("minecraft:food")?;
    Some(FoodValue {
        food: i32::try_from(food.get("nutrition")?.as_i64()?).ok()?,
        saturation: food.get("saturation")?.as_f64()? as f32,
        always_edible: food
            .get("can_always_eat")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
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
            "trident" => UseAction::Trident {
                riptide: 0,
                last_point: false,
            },
            "firework_rocket" => UseAction::Rocket,
            // An ender eye is held, and slows the player, until the key goes up (`e03_walk`).
            "spyglass" | "goat_horn" | "brush" | "ender_eye" => UseAction::Hold,
            _ if components.contains_key("minecraft:blocks_attacks")
                || components.contains_key("minecraft:kinetic_weapon")
                || components.contains_key("minecraft:bundle_contents") =>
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
    let consumable = components.get("minecraft:consumable");
    let consume_ticks = match (action, consumable) {
        (UseAction::Consume { .. }, Some(consumable)) => consumable
            .get("consume_seconds")
            .and_then(Value::as_f64)
            .map_or(DEFAULT_CONSUME_TICKS, |seconds| (seconds * 20.0) as u32),
        (UseAction::Consume { .. }, None) => DEFAULT_CONSUME_TICKS,
        _ => 0,
    };
    let drink = consumable
        .and_then(|c| c.get("animation"))
        .and_then(Value::as_str)
        == Some("drink");
    HeldUse {
        action,
        effects,
        block_delay,
        consume_ticks,
        drink,
        spyglass: short == "spyglass",
        tool: match short {
            "brush" => Some(HeldTool::Brush),
            "goat_horn" => Some(HeldTool::Horn),
            _ if components.contains_key("minecraft:bundle_contents") => Some(HeldTool::Bundle),
            _ => None,
        },
        charge_ticks: CROSSBOW_CHARGE_TICKS,
        spear: None,
    }
}

/// `base` with the slot's component patch applied.
pub fn patched(mut base: HeldUse, slot: &Slot) -> HeldUse {
    if slot.removed.contains(&USE_EFFECTS_ID) {
        base.effects = UseEffects::DEFAULT;
    }
    if base.tool == Some(HeldTool::Bundle) && slot.removed.contains(&BUNDLE_CONTENTS_ID) {
        base.action = UseAction::None;
        base.tool = None;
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
            DataComponent::Consumable(consumable) => {
                if base.action == UseAction::None {
                    base.action = UseAction::Consume {
                        food: false,
                        can_always_eat: false,
                    };
                }
                base.consume_ticks = (consumable.consume_seconds * 20.0) as u32;
                base.drink = consumable.animation == ANIMATION_DRINK;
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

/// The level of the Riptide enchantment in the slot's component patch, 0 without it.
/// `enchantment_name` turns an enchantment registry id into its name.
pub fn riptide_level<'a>(slot: &Slot, enchantment_name: impl Fn(i32) -> Option<&'a str>) -> u8 {
    for component in &slot.added {
        if let DataComponent::Enchantments(list) = component {
            for (id, level) in list {
                if enchantment_name(*id) == Some("minecraft:riptide") {
                    return (*level).clamp(0, i32::from(u8::MAX)) as u8;
                }
            }
        }
    }
    0
}

/// Ticks a crossbow takes to load: 25, five less for every level of Quick Charge
/// (minecraft.wiki/w/Quick_Charge).
pub fn crossbow_charge_ticks<'a>(
    slot: &Slot,
    enchantment_name: impl Fn(i32) -> Option<&'a str>,
) -> u32 {
    let level = slot
        .added
        .iter()
        .filter_map(|component| match component {
            DataComponent::Enchantments(list) => Some(list),
            _ => None,
        })
        .flatten()
        .find(|(id, _)| enchantment_name(*id) == Some("minecraft:quick_charge"))
        .map_or(0, |(_, level)| (*level).clamp(0, 5) as u32);
    CROSSBOW_CHARGE_TICKS - 5 * level.min(5)
}

const CROSSBOW_CHARGE_TICKS: u32 = 25;

/// The delay of a spear and how long its charge throws riders off, knocks back and hurts, in ticks: the
/// `kinetic_weapon` component of the stack or of the item (the game's items report).
pub fn spear_windows(name: &str, stack: &Slot) -> Option<[i32; 4]> {
    let own = stack.added.iter().find_map(|component| match component {
        DataComponent::KineticWeapon(weapon) => Some(weapon),
        _ => None,
    });
    if let Some(weapon) = own {
        let window = |condition: Option<KineticCondition>| {
            condition.map_or(0, |condition| condition.max_duration_ticks)
        };
        return Some([
            weapon.delay_ticks.max(0),
            window(weapon.dismount_conditions),
            window(weapon.knockback_conditions),
            window(weapon.damage_conditions),
        ]);
    }
    Some(match name {
        "minecraft:wooden_spear" => [15, 100, 200, 300],
        "minecraft:stone_spear" => [14, 90, 180, 275],
        "minecraft:copper_spear" => [13, 80, 165, 250],
        "minecraft:iron_spear" => [12, 50, 135, 225],
        "minecraft:golden_spear" => [14, 70, 170, 275],
        "minecraft:diamond_spear" => [10, 60, 130, 200],
        "minecraft:netherite_spear" => [8, 50, 110, 175],
        _ => return None,
    })
}

/// The `swing_animation` type of an item that is stabbed with (Minecraft Wiki, "Slot data").
const STAB: i32 = 2;

/// How many ticks a stab with a spear lasts (`swing_animation` in the game's items report).
pub const STABS: [(&str, i32); 7] = [
    ("minecraft:wooden_spear", 13),
    ("minecraft:stone_spear", 15),
    ("minecraft:copper_spear", 17),
    ("minecraft:iron_spear", 19),
    ("minecraft:golden_spear", 19),
    ("minecraft:diamond_spear", 21),
    ("minecraft:netherite_spear", 23),
];

/// How long a stab with `stack` lasts, `None` for an item that swings.
pub fn stab_ticks(name: Option<&str>, stack: &Slot) -> Option<i32> {
    if stack.is_empty() {
        return None;
    }
    let own = stack.added.iter().find_map(|component| match component {
        DataComponent::SwingAnimation(swing) => Some((swing.kind, swing.duration)),
        _ => None,
    });
    match own {
        Some((kind, ticks)) => (kind == STAB).then_some(ticks.max(1)),
        None => STABS
            .iter()
            .find(|(spear, _)| Some(*spear) == name)
            .map(|&(_, ticks)| ticks),
    }
}

/// The spear in use for the poses of arm and hand, `ticks` after the use began.
pub fn spear_use([delay, dismount, knockback, damage]: [i32; 4], ticks: f32) -> SpearUse {
    let after = |window: i32| delay.saturating_add(window) as f32;
    SpearUse {
        ticks,
        delay: delay as f32,
        dismount: after(dismount),
        knockback: after(knockback),
        damage: after(damage),
    }
}

/// The model a loaded crossbow is drawn with, `None` for any other stack.
pub fn loaded_crossbow_model<'a>(
    name: &str,
    slot: &Slot,
    item_name: impl Fn(i32) -> Option<&'a str>,
) -> Option<&'static str> {
    if name != "minecraft:crossbow" {
        return None;
    }
    let first = slot.added.iter().find_map(|component| match component {
        DataComponent::ChargedProjectiles(list) => list.first(),
        _ => None,
    })?;
    Some(
        if item_name(first.item_id) == Some("minecraft:firework_rocket") {
            "minecraft:crossbow_firework"
        } else {
            "minecraft:crossbow_arrow"
        },
    )
}

/// Whether the stack is down to its last durability point (damage of at least max damage - 1),
/// where a glider stops gliding and a trident cannot be used. `default_max` is the item's own
/// `max_damage`.
pub fn on_last_point(slot: &Slot, default_max: Option<i32>) -> bool {
    let (mut max, mut damage) = (default_max, 0);
    for component in &slot.added {
        match component {
            DataComponent::Unbreakable => return false,
            DataComponent::MaxDamage(value) => max = Some(*value),
            DataComponent::Damage(value) => damage = *value,
            _ => {}
        }
    }
    max.is_some_and(|max| damage >= max - 1)
}

/// Arrows a bow or crossbow can shoot.
pub fn is_arrow(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "arrow" | "spectral_arrow" | "tipped_arrow"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::v774::slot::Food;
    use serde_json::json;

    fn components(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn food_comes_from_the_stack_first_and_then_from_the_item() {
        let steak = components(json!({"minecraft:food": {"nutrition": 8, "saturation": 12.8}}));
        let value = |slot: &Slot, item: &Map<String, Value>| {
            food_value(slot, item).map(|food| (food.food, food.saturation, food.always_edible))
        };
        let mut slot = Slot::empty();
        assert_eq!(value(&slot, &steak), Some((8, 12.8, false)));
        assert_eq!(value(&slot, &Map::new()), None);
        slot.removed = vec![FOOD_ID];
        assert_eq!(value(&slot, &steak), None);
        slot.removed.clear();
        slot.added = vec![DataComponent::Food(Food {
            nutrition: 2,
            saturation: 0.5,
            can_always_eat: true,
        })];
        assert_eq!(value(&slot, &steak), Some((2, 0.5, true)));
        assert_eq!(slot.added[0].id(), FOOD_ID);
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
    fn a_trident_reads_its_riptide_level_and_durability() {
        let mut slot = Slot::empty();
        slot.added
            .push(DataComponent::Enchantments(vec![(3, 2), (9, 3)]));
        let name = |id| (id == 9).then_some("minecraft:riptide");
        assert_eq!(riptide_level(&slot, name), 3);
        assert_eq!(riptide_level(&Slot::empty(), name), 0);
        slot.added.push(DataComponent::Damage(248));
        assert!(!on_last_point(&slot, Some(250)));
        slot.added.push(DataComponent::Damage(249));
        assert!(on_last_point(&slot, Some(250)));
        assert!(!on_last_point(&slot, None));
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
}
