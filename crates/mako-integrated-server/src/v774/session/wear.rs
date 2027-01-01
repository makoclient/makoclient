//! Tools and weapons wear out and break. What costs how much is what the real server took
//! (runs 53168766407, 53171357394 and 53174682349; `traces/1.21.11-server-wear`), and how much an
//! item lasts is in its components.

use mako_physics_v774::dig::DigBlock;
use mako_protocol::v774::entities::clientbound::EntityEvent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::ItemRegistry;
use serde_json::Value;

use super::GameData;
use super::body::OFF_HAND;
use super::{MAIN_HAND, Output, Session, SessionError};

mod armour;

const MAX_DAMAGE_ID: i32 = 2;
const DAMAGE_ID: i32 = 3;
const TOOL_ID: i32 = 28;
const WEAPON_ID: i32 = 29;
const PIERCING_ID: i32 = 38;

const SHEARS: &str = "minecraft:shears";
/// Shears pay for everything that breaks at once but this. What they pay for soul fire is not known.
const FREE_FOR_SHEARS: [&str; 2] = ["minecraft:fire", "minecraft:soul_fire"];
/// What a spear has. It pays in another way, when it stabs.
const STABS: &str = "minecraft:piercing_weapon";

/// These do not work in our worlds yet (#1440, I14). Until they do, an item that has one does not
/// wear at all: it would break far too early, and for good.
const SPARING: [&str; 2] = ["minecraft:unbreaking", "minecraft:mending"];

fn spared(data: Option<&GameData>, stack: &Slot) -> bool {
    let Some(data) = data else {
        return false;
    };
    let numbers = SPARING.map(|name| data.number("minecraft:enchantment", name));
    stack.added.iter().any(|component| match component {
        DataComponent::Enchantments(list) => list
            .iter()
            .any(|&(id, level)| level > 0 && numbers.contains(&Some(id))),
        _ => false,
    })
}

/// The entity event that tells everybody that the item in a slot of the player's menu broke.
fn broken(menu: usize) -> i8 {
    match menu {
        5 => 49,
        6 => 50,
        7 => 51,
        8 => 52,
        OFF_HAND => 48,
        _ => 47,
    }
}

/// A component of a stack: its own, or that of its item.
enum Part<'a> {
    Own(&'a DataComponent),
    Usual(&'a Value),
}

/// The component of `stack` that counts. `None` too when the stack has lost that of its item.
fn part<'a>(items: &'a ItemRegistry, stack: &'a Slot, id: i32, name: &str) -> Option<Part<'a>> {
    if let Some(own) = stack.added.iter().find(|component| component.id() == id) {
        return Some(Part::Own(own));
    }
    if stack.removed.contains(&id) {
        return None;
    }
    let item = items.item(u16::try_from(stack.item_id).ok()?)?;
    item.components.get(name).map(Part::Usual)
}

fn number(value: &Value) -> Option<i32> {
    i32::try_from(value.as_i64()?).ok()
}

/// The damage of a stack and the one it breaks at. `None` when it can't wear.
fn durability(items: &ItemRegistry, stack: &Slot) -> Option<(i32, i32)> {
    if stack.is_empty() || stack.added.contains(&DataComponent::Unbreakable) {
        return None;
    }
    let limit = part(items, stack, MAX_DAMAGE_ID, "minecraft:max_damage")?;
    let limit = match limit {
        Part::Own(DataComponent::MaxDamage(limit)) => *limit,
        Part::Own(_) => return None,
        Part::Usual(limit) => number(limit)?,
    };
    let damage = match part(items, stack, DAMAGE_ID, "minecraft:damage") {
        Some(Part::Own(DataComponent::Damage(damage))) => *damage,
        Some(Part::Own(_)) => return None,
        Some(Part::Usual(damage)) => number(damage)?,
        None if stack.removed.contains(&DAMAGE_ID) => return None,
        // Every item of the game that lasts a while begins with a damage of 0.
        None => {
            let item = items.item(u16::try_from(stack.item_id).ok()?)?;
            item.is_damageable.then_some(0)?
        }
    };
    Some((damage.max(0), limit))
}

/// What digging a block with `stack` costs it.
fn dig_cost(items: &ItemRegistry, stack: &Slot, block: &str) -> i32 {
    let cost = match part(items, stack, TOOL_ID, "minecraft:tool") {
        Some(Part::Own(DataComponent::Tool(tool))) => tool.damage_per_block,
        Some(Part::Usual(tool)) => tool.get("damage_per_block").and_then(number).unwrap_or(1),
        _ => return 0,
    };
    let item = u16::try_from(stack.item_id).ok();
    let shears = item.and_then(|id| items.name(id)) == Some(SHEARS);
    let breaks_at_once = DigBlock::new(block, None).hardness.hardness == 0.0;
    if breaks_at_once && (!shears || FREE_FOR_SHEARS.contains(&block)) {
        return 0;
    }
    cost
}

/// What a blow that hurts costs `stack`.
fn blow_cost(items: &ItemRegistry, stack: &Slot) -> i32 {
    if part(items, stack, PIERCING_ID, STABS).is_some() {
        return 0;
    }
    match part(items, stack, WEAPON_ID, "minecraft:weapon") {
        Some(Part::Own(DataComponent::Weapon(weapon))) => weapon.item_damage_per_attack,
        Some(Part::Usual(weapon)) => weapon
            .get("item_damage_per_attack")
            .and_then(number)
            .unwrap_or(1),
        _ => 0,
    }
}

/// What a block was dug with.
#[must_use]
pub(super) struct Dug {
    /// The stack as it was before it wore. What the block gives depends on this one: the hand may be
    /// empty by now.
    pub(super) tool: Slot,
    /// The slot to tell the player of.
    pub(super) worn: Option<usize>,
}

impl Session {
    /// Takes `cost` from what the item in a slot of the menu still lasts. Everybody hears when it
    /// breaks; returns whether the player has to be told of the slot, which comes later. Every cost
    /// goes through here, so this is the place for enchantments that lower it.
    fn wear(&mut self, menu: usize, cost: i32, out: &mut Output) -> Result<bool, SessionError> {
        if !self.mode.mortal() || cost <= 0 {
            return Ok(false);
        }
        let Some(stack) = self.inventory.player_slots.get_mut(menu) else {
            return Ok(false);
        };
        if spared(self.config.data.as_deref(), stack) {
            return Ok(false);
        }
        let Some((damage, limit)) = durability(&self.config.items, stack) else {
            return Ok(false);
        };
        let damage = damage.saturating_add(cost);
        if damage >= limit {
            stack.count -= 1;
            if stack.count <= 0 {
                *stack = Slot::empty();
            }
            out.send_all(&EntityEvent {
                entity_id: self.entity_id,
                status: broken(menu),
            })?;
            return Ok(true);
        }
        let mut added = stack.added.iter_mut();
        match added.find(|component| component.id() == DAMAGE_ID) {
            Some(own) => *own = DataComponent::Damage(damage),
            None => stack.added.push(DataComponent::Damage(damage)),
        }
        Ok(true)
    }

    /// Wears the item in the main hand by digging a block.
    pub(super) fn wear_by_digging(
        &mut self,
        block: u32,
        out: &mut Output,
    ) -> Result<Dug, SessionError> {
        let menu = self.hand_menu_slot(MAIN_HAND);
        let tool = self.inventory.held_item().clone();
        let cost = match self.config.blocks.block_name(block) {
            Some(name) => dig_cost(&self.config.items, &tool, name),
            None => 0,
        };
        let worn = self.wear(menu, cost, out)?.then_some(menu);
        Ok(Dug { tool, worn })
    }

    /// Wears the item in the main hand by a blow that hurt somebody.
    pub(crate) fn wear_by_blow(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let cost = blow_cost(&self.config.items, self.inventory.held_item());
        self.wear_held_by(MAIN_HAND, cost, out)
    }

    /// Takes `cost` from what the item in `hand` still lasts.
    pub(crate) fn wear_held_by(
        &mut self,
        hand: i32,
        cost: i32,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let menu = self.hand_menu_slot(hand);
        if self.wear(menu, cost, out)? {
            self.send_slot_updates(&[menu], out)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_protocol::packet::Packet;
    use mako_protocol::v774::configuration::{Registry, RegistryEntry};
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::play::BlockPos;
    use mako_protocol::v774::slot::Tool;
    use mako_world_v774::{BlockRegistry, Dimension};

    use super::*;
    use crate::save::GameMode;
    use crate::v774::session::{EntityIds, HOTBAR_MENU_FIRST, ServerConfig};
    use crate::v774::world::{FlatBlocks, ServerWorld};

    const HAND: usize = HOTBAR_MENU_FIRST;
    const ITEMS: &[u8] = br##"{"minecraft:air": {}, "minecraft:stick": {}, "minecraft:cobblestone": {},
        "minecraft:iron_pickaxe": {"components": {"minecraft:max_damage": 250, "minecraft:damage": 0,
            "minecraft:tool": {"rules": [{"blocks": "minecraft:stone", "speed": 6.0,
                "correct_for_drops": true}]}}},
        "minecraft:iron_sword": {"components": {"minecraft:max_damage": 250, "minecraft:damage": 0,
            "minecraft:weapon": {}}},
        "minecraft:iron_spear": {"components": {"minecraft:max_damage": 250, "minecraft:damage": 0,
            "minecraft:weapon": {}, "minecraft:piercing_weapon": {}}},
        "minecraft:shears": {"components": {"minecraft:max_damage": 238, "minecraft:damage": 0,
            "minecraft:tool": {"rules": []}}},
        "minecraft:iron_boots": {"components": {"minecraft:max_damage": 195, "minecraft:damage": 0,
            "minecraft:equippable": {"slot": "feet"}}}}"##;

    pub(super) fn session() -> Session {
        Session::new(ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(ItemRegistry::from_items_report(ITEMS).unwrap()),
            ..Default::default()
        })
    }

    pub(super) fn stack(session: &Session, item: &str, added: Vec<DataComponent>) -> Slot {
        let index = session.config.items.index(&format!("minecraft:{item}"));
        Slot {
            count: 1,
            item_id: index.unwrap().into(),
            added,
            removed: Vec::new(),
        }
    }

    /// What is left of a stack that is worn once, if it wears at all.
    fn worn(stack: Slot, cost: i32) -> Option<Slot> {
        let mut session = session();
        session.inventory.player_slots[HAND] = stack;
        let changed = session.wear(HAND, cost, &mut Output::default()).unwrap();
        changed.then(|| session.inventory.player_slots[HAND].clone())
    }

    /// Run 53168766407: the components of the stack count before those of its item.
    #[test]
    fn a_stack_lasts_as_long_as_its_own_components_say() {
        use DataComponent::{Damage, MaxDamage, Unbreakable};
        let session = session();
        let sword = |added| stack(&session, "iron_sword", added);
        let left = worn(sword(vec![MaxDamage(3)]), 2).unwrap();
        assert_eq!(left.added, [MaxDamage(3), Damage(2)]);
        assert!(worn(left, 1).unwrap().is_empty());
        assert!(!worn(sword(vec![Damage(247)]), 2).unwrap().is_empty());
        assert!(worn(sword(vec![Damage(248)]), 2).unwrap().is_empty());

        assert_eq!(worn(sword(vec![Unbreakable]), 1), None);
        for lost in [MAX_DAMAGE_ID, DAMAGE_ID] {
            let mut sword = sword(Vec::new());
            sword.removed.push(lost);
            assert_eq!(worn(sword, 1), None);
        }
        assert_eq!(worn(stack(&session, "stick", Vec::new()), 1), None);
        let half = stack(&session, "stick", vec![MaxDamage(3)]);
        assert_eq!(worn(half, 1), None);
        let lasting = stack(&session, "stick", vec![MaxDamage(3), Damage(0)]);
        assert!(worn(lasting, 1).is_some());
        // From a guest or a file.
        assert!(worn(sword(vec![Damage(i32::MAX)]), 1).unwrap().is_empty());
        let left = worn(sword(vec![Damage(i32::MIN)]), 1).unwrap();
        assert_eq!(left.added, [Damage(1)]);
    }

    #[test]
    fn a_worn_item_keeps_everything_else() {
        let session = session();
        let name = DataComponent::CustomName(Nbt::String("Old".into()));
        let sharp = DataComponent::Enchantments(vec![(33, 5)]);
        let damage = DataComponent::Damage;
        let mut sword = stack(&session, "iron_sword", vec![name, damage(7), sharp]);
        sword.removed.push(5);
        let mut real = sword.clone();
        real.added[1] = damage(8);
        assert_eq!(worn(sword, 1), Some(real));
    }

    #[test]
    fn unbreaking_and_mending_keep_an_item_whole_until_they_work() {
        let registry = |id: &str, names: &[&str]| Registry {
            id: id.to_owned(),
            entries: names
                .iter()
                .map(|name| RegistryEntry {
                    id: (*name).to_owned(),
                    data: None,
                })
                .collect(),
        };
        let names = [
            "minecraft:mending",
            "minecraft:sharpness",
            "minecraft:unbreaking",
        ];
        let data = GameData {
            registries: vec![registry("minecraft:enchantment", &names)],
            tags: Vec::new(),
            entity_ids: EntityIds::default(),
        };
        let session = session();
        let sword = |list: Vec<(i32, i32)>| {
            let enchantments = DataComponent::Enchantments(list);
            stack(&session, "iron_sword", vec![enchantments])
        };
        for (list, expected) in [
            (vec![(0, 1)], true),
            (vec![(1, 5)], false),
            (vec![(1, 5), (2, 3)], true),
            (vec![(2, 0)], false),
            (Vec::new(), false),
        ] {
            let sword = sword(list);
            assert_eq!(spared(Some(&data), &sword), expected, "{sword:?}");
            assert!(!spared(None, &sword));
        }
    }

    /// Run 53174682349: shears pay for what breaks at once, a stick with their component does not.
    #[test]
    fn shears_pay_for_grass_and_other_tools_do_not() {
        let session = session();
        let tool = |damage_per_block| {
            DataComponent::Tool(Box::new(Tool {
                rules: Vec::new(),
                default_mining_speed: 1.0,
                damage_per_block,
                can_destroy_blocks_in_creative: true,
            }))
        };
        let cost = |stack: &Slot, block| dig_cost(&session.config.items, stack, block);
        let shears = stack(&session, "shears", Vec::new());
        let strong = stack(&session, "shears", vec![tool(3)]);
        let stick = stack(&session, "stick", vec![tool(3)]);
        let mut blunt = shears.clone();
        blunt.removed.push(TOOL_ID);
        for (stack, grass, dirt) in [
            (&shears, 1, 1),
            (&strong, 3, 3),
            (&stick, 0, 3),
            (&blunt, 0, 0),
        ] {
            assert_eq!(cost(stack, "minecraft:short_grass"), grass);
            assert_eq!(cost(stack, "minecraft:dirt"), dirt);
            assert_eq!(cost(stack, "minecraft:fire"), 0);
        }
    }

    #[test]
    fn a_spear_does_not_pay_for_a_blow() {
        let session = session();
        let cost = |item| blow_cost(&session.config.items, &stack(&session, item, Vec::new()));
        assert_eq!(["iron_sword", "iron_spear", "stick"].map(cost), [1, 0, 0]);
    }

    /// Nothing but the tool goes, whatever else the player has.
    #[test]
    fn a_tool_that_breaks_is_gone_once() {
        let mut session = session();
        let last = vec![DataComponent::Damage(249)];
        for slot in 0..session.inventory.player_slots.len() {
            let full = stack(&session, "iron_sword", last.clone());
            session.inventory.player_slots[slot] = full;
        }
        let mut real = session.inventory.player_slots.clone();
        real[HAND] = Slot::empty();
        let mut out = Output::default();
        session.wear_by_blow(&mut out).unwrap();
        session.wear_by_blow(&mut out).unwrap();
        assert_eq!(session.inventory.player_slots, real);
        assert_eq!((out.broadcast.len(), out.own.len()), (1, 1));
        session.wear_held_by(1, 1, &mut out).unwrap();
        real[OFF_HAND] = Slot::empty();
        assert_eq!(session.inventory.player_slots, real);
        let event = EntityEvent::decode(&out.broadcast[1]).unwrap();
        assert_eq!(event.status, 48);
    }

    /// Run 53174682349: the stone dropped its item although the pickaxe broke with it.
    #[test]
    fn the_last_block_of_a_tool_drops_what_the_tool_gets() {
        const STONE: u32 = 1;
        let blocks = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}}"#;
        let blocks = BlockRegistry::from_blocks_report(blocks).unwrap();
        let mut session = session();
        session.config.blocks = Arc::new(blocks);
        let last = vec![DataComponent::Damage(249)];
        let pickaxe = stack(&session, "iron_pickaxe", last);
        session.inventory.player_slots[HAND] = pickaxe.clone();
        let mut out = Output::default();
        let dug = session.wear_by_digging(STONE, &mut out).unwrap();
        assert_eq!((dug.tool, dug.worn), (pickaxe.clone(), Some(HAND)));
        assert!(session.inventory.held_item().is_empty());

        let mut world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
        world.set_registry(session.config.blocks.clone());
        let pos = BlockPos { x: 0, y: 0, z: 0 };
        let mut dig = |session: &mut Session| {
            assert!(world.set_block(pos.x, pos.y, pos.z, STONE));
            let mut out = Output::default();
            session.break_block(pos, 1, &mut world, &mut out).unwrap();
            let drops = out.drops.into_iter();
            drops.map(|drop| drop.stack.item_id).collect::<Vec<_>>()
        };
        session.inventory.player_slots[HAND] = pickaxe;
        let cobblestone = session.config.items.index("minecraft:cobblestone").unwrap();
        assert_eq!(dig(&mut session), [i32::from(cobblestone)]);
        assert!(session.inventory.held_item().is_empty());
        assert!(dig(&mut session).is_empty(), "the bare hand gets nothing");
    }
}
