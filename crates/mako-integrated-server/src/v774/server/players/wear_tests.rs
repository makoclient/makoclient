//! Tools and weapons wear out and break as on the real server
//! (`tools/server-probe/wear.py`). `scene.json` is played again packet by packet; `tables.json` has
//! what every item lost for every kind of block and blow.

use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::clientbound::{AcknowledgeBlockChange, EntityEvent};
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind, PlayerAction};
use mako_protocol::v774::play::clientbound::{BlockUpdate, Login, SyncPosition};
use mako_protocol::v774::play::serverbound::{ConfirmTeleport, MovePlayerStatusOnly, SetHeldSlot};
use mako_protocol::v774::slot::clientbound::{ContainerSetSlot, SetEquipment};
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{BlockRegistry, ItemRegistry, ReportNames};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::super::super::guests::Guest as Known;
use super::super::super::session::PlayerMode;
use super::super::hostile_tests::{Guest, Server, command, config};
use super::super::*;

const SCENE: &str =
    include_str!("../../../../../mako-difftest/traces/1.21.11-server-wear/scene.json");
const TABLES: &str =
    include_str!("../../../../../mako-difftest/traces/1.21.11-server-wear/tables.json");
mod armour;

const PROBE: u64 = 2;
/// The block that is dug, beside the player.
const AT: BlockPos = BlockPos { x: 2, y: -60, z: 0 };
const HAND: usize = 36;
const BROKEN_IN_HAND: i8 = 47;
const FIRE: u32 = 97;
/// Long enough for the hardest block of the table with the bare hand.
const DIG_TICKS: usize = 160;

fn tables() -> Value {
    serde_json::from_str(TABLES).unwrap()
}

fn whole(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

/// What the sword and the pickaxe of the scene last, which broke at their 250th point. The other
/// tests don't need to know what the game gives each item, so everything lasts as long here.
const LASTS: i32 = 250;

/// The components of an item of the scene or the tables that are about wear.
fn components(name: &str) -> Value {
    let (material, kind) = name.split_once('_').unwrap_or(("", name));
    // The dig has to be over as soon as in the scene.
    let rules = match name {
        "iron_pickaxe" => {
            json!([{"blocks": "minecraft:stone", "speed": 6.0, "correct_for_drops": true}])
        }
        "iron_sword" => {
            json!([{"blocks": "minecraft:cobweb", "speed": 15.0, "correct_for_drops": true}])
        }
        "golden_shovel" => {
            json!([{"blocks": "minecraft:snow", "speed": 12.0, "correct_for_drops": true}])
        }
        _ => json!([]),
    };
    let mut all = match kind {
        "pickaxe" | "axe" | "hoe" | "shovel" => json!({"minecraft:tool": {"rules": rules},
            "minecraft:weapon": {"item_damage_per_attack": 2}}),
        "sword" | "mace" | "trident" => json!({"minecraft:weapon": {},
            "minecraft:tool": {"damage_per_block": 2, "rules": rules}}),
        "shears" => json!({"minecraft:tool": {"rules": rules}}),
        "elytra" => json!({"minecraft:equippable": {"slot": "chest", "damage_on_hurt": false}}),
        "helmet" => json!({"minecraft:equippable": {"slot": "head"}}),
        "chestplate" => json!({"minecraft:equippable": {"slot": "chest"}}),
        "leggings" => json!({"minecraft:equippable": {"slot": "legs"}}),
        "boots" => json!({"minecraft:equippable": {"slot": "feet"}}),
        "bow" => json!({}),
        _ => return json!({"minecraft:max_stack_size": 64}),
    };
    if material == "netherite" {
        all["minecraft:damage_resistant"] = json!({"types": "#minecraft:is_fire"});
    }
    all["minecraft:max_stack_size"] = json!(1);
    all["minecraft:max_damage"] = json!(LASTS);
    all["minecraft:damage"] = json!(0);
    all
}

/// The items of the scene under their own numbers and behind them those of the tables.
fn items(scene: &Value, tables: &Value) -> ItemRegistry {
    let mut names: Vec<String> = (0..1600).map(|id| format!("mako:item_{id}")).collect();
    for (name, id) in scene["items"].as_object().unwrap() {
        names[usize::try_from(id.as_u64().unwrap()).unwrap()] = format!("minecraft:{name}");
    }
    let dug = tables["dug"].as_object().unwrap().keys().cloned();
    for name in dug
        .chain(armour::pieces())
        .map(|name| format!("minecraft:{name}"))
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let report: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| {
            let components = components(name.trim_start_matches("minecraft:"));
            (name.clone(), json!({ "components": components }))
        })
        .collect();
    let report = serde_json::to_vec(&report).unwrap();
    let order = ReportNames::from_names(names.iter().map(String::as_str));
    ItemRegistry::from_items_report(&report)
        .unwrap()
        .in_network_order(&order)
}

/// The blocks of the scene and the floor under their own numbers, and behind them those of the
/// tables.
fn blocks(scene: &Value, tables: &Value) -> BlockRegistry {
    let mut numbers: BTreeMap<String, u64> = BTreeMap::from([
        ("air".into(), 0),
        ("grass_block".into(), 9),
        ("bedrock".into(), 85),
        ("fire".into(), u64::from(FIRE)),
    ]);
    for (name, id) in scene["blocks"].as_object().unwrap() {
        numbers.insert(name.clone(), id.as_u64().unwrap());
    }
    let mut next = 20_000;
    let dug = tables["dug"].as_object().unwrap().values();
    let dug = dug.flat_map(|costs| costs.as_object().unwrap().keys().cloned());
    let instant = tables["instant"].as_array().unwrap().iter();
    let instant = instant.map(|name| name.as_str().unwrap().to_owned());
    for name in dug.chain(instant) {
        numbers.entry(name).or_insert_with(|| {
            next += 1;
            next
        });
    }
    // What stands beside the spawn in every test.
    for id in [88, 89, 90, 91, 92, 93, 95, 100, 101] {
        numbers.insert(format!("beside_the_spawn_{id}"), id);
    }
    let report: serde_json::Map<String, Value> = numbers
        .into_iter()
        .map(|(name, id)| {
            let states = json!({"states": [{"id": id, "default": true}]});
            (format!("minecraft:{name}"), states)
        })
        .collect();
    BlockRegistry::from_blocks_report(&serde_json::to_vec(&report).unwrap()).unwrap()
}

/// What counts of what a player hears: an item that broke, the dug block, the stacks of the own
/// menu and the answer to the dig. Stacks are item, count and damage.
#[derive(Debug, Clone, PartialEq)]
enum Heard {
    Broke(i8),
    Block(i32),
    Stack(i16, (i32, i32, i32)),
    Holds(u8, (i32, i32, i32)),
    Answer,
}

/// Everything that is not as on the real server, so that one failure shows the whole picture.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    fn unless_same<T: PartialEq + std::fmt::Debug>(&mut self, what: &str, ours: T, real: T) {
        if ours != real {
            self.0.push(format!("{what}: {ours:?} instead of {real:?}"));
        }
    }

    fn end(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

/// Nothing and a damage of 0 are the same for the player.
fn damage(stack: &Slot) -> i32 {
    let mut added = stack.added.iter();
    let damage = added.find_map(|component| match component {
        DataComponent::Damage(damage) => Some(*damage),
        _ => None,
    });
    damage.unwrap_or(0)
}

fn about(stack: &Slot) -> (i32, i32, i32) {
    if stack.is_empty() {
        (0, 0, 0)
    } else {
        (stack.item_id, stack.count, damage(stack))
    }
}

fn heard(payload: &[u8], who: i32) -> Option<Heard> {
    match packet_id(payload).unwrap() {
        EntityEvent::ID => {
            let event = EntityEvent::decode(payload).unwrap();
            let broke = event.entity_id == who && (47..=52).contains(&event.status);
            broke.then_some(Heard::Broke(event.status))
        }
        BlockUpdate::ID => {
            let update = BlockUpdate::decode(payload).unwrap();
            (update.location == AT).then_some(Heard::Block(update.block_state))
        }
        ContainerSetSlot::ID => {
            let set = ContainerSetSlot::decode(payload).unwrap();
            (set.container_id == 0).then(|| Heard::Stack(set.slot, about(&set.item)))
        }
        SetEquipment::ID => {
            let worn = SetEquipment::decode(payload).unwrap();
            let (slot, stack) = worn.slots.first()?;
            (worn.entity_id == who).then(|| Heard::Holds(*slot, about(stack)))
        }
        AcknowledgeBlockChange::ID => Some(Heard::Answer),
        _ => None,
    }
}

fn recorded(line: &Value) -> Heard {
    let number = |at: usize| whole(&line[at]);
    let stack = || (number(3), number(4), line[5].as_i64().unwrap_or(0) as i32);
    match line[1].as_str().unwrap() {
        "event" => Heard::Broke(i8::try_from(number(2)).unwrap()),
        "block" => Heard::Block(number(2)),
        "slot" => Heard::Stack(i16::try_from(number(2)).unwrap(), stack()),
        "holds" => Heard::Holds(u8::try_from(number(2)).unwrap(), stack()),
        _ => Heard::Answer,
    }
}

fn with_id(packet: &Value) -> Vec<u8> {
    let mut payload = vec![u8::try_from(packet[0].as_u64().unwrap()).unwrap()];
    let hex = packet[1].as_str().unwrap();
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
    payload.extend((0..hex.len()).step_by(2).map(byte));
    payload
}

struct Scene {
    server: Server,
    probe: Guest,
    who: i32,
}

impl Scene {
    fn new(scene: &Value, tables: &Value) -> Self {
        let mut config = config();
        config.items = Arc::new(items(scene, tables));
        config.blocks = Arc::new(blocks(scene, tables));
        let mut server = Server::owned_by("Watcher", 7, config);
        let peaceful = super::super::super::mobs::Difficulty::Peaceful;
        server.state.set_difficulty(peaceful);
        let known = Known::new("Probe".into(), None);
        let probe = server.guest_known(known, PROBE, PlayerMode::Survival, true);
        let who = server.session(PROBE).entity_id();
        let mut scene = Self { server, probe, who };
        scene.tick();
        scene.run("tp @s 0.5 -60 0.5");
        scene.tick();
        scene
    }

    /// Ready for a table: the player has `item` in the main hand in Survival Mode.
    fn holding(tables: &Value, item: &str) -> Self {
        let scene = serde_json::from_str(SCENE).unwrap();
        let mut scene = Self::new(&scene, tables);
        scene.put(&[(HAND, item, 0)]);
        scene
    }

    fn run(&mut self, text: &str) {
        self.server.send(PROBE, &command(text));
    }

    /// Puts items with this damage into the menu and leaves the player in Survival Mode.
    fn put(&mut self, stacks: &[(usize, &str, i32)]) {
        self.run("gamemode creative");
        for &(slot, name, damage) in stacks {
            let item = self.stack(name, damage);
            let slot = i16::try_from(slot).unwrap();
            self.server.send(PROBE, &SetCreativeModeSlot { slot, item });
        }
        self.run("gamemode survival");
        self.tick();
    }

    fn stack(&self, name: &str, damage: i32) -> Slot {
        let items = &self.server.state.config.items;
        let index = items.index(&format!("minecraft:{name}"));
        let mut stack = Slot::empty();
        (stack.item_id, stack.count) = (i32::from(index.unwrap()), 1);
        if damage > 0 {
            stack.added.push(DataComponent::Damage(damage));
        }
        stack
    }

    fn slot(&self, slot: usize) -> &Slot {
        &self.server.session(PROBE).inventory().player_slots[slot]
    }

    /// What the piece in `slot` has lost, or `None` when it is gone.
    fn lost(&self, slot: usize) -> Option<i32> {
        let stack = self.slot(slot);
        (!stack.is_empty()).then(|| damage(stack))
    }

    /// One tick, and what the player and the watcher were sent in it.
    fn sent(&mut self) -> [Vec<Vec<u8>>; 2] {
        self.server.state.tick();
        let mut own: Vec<Vec<u8>> = self.probe.rx.try_iter().collect();
        // The numbers of the packets mean something else before the game.
        let login = |payload: &Vec<u8>| packet_id(payload).unwrap() == Login::ID;
        if let Some(at) = own.iter().position(login) {
            own.drain(..at);
        }
        for payload in &own {
            if packet_id(payload).unwrap() == SyncPosition::ID {
                let teleport_id = SyncPosition::decode(payload).unwrap().teleport_id;
                self.server.send(PROBE, &ConfirmTeleport { teleport_id });
                self.server.send(PROBE, &MovePlayerStatusOnly { flags: 1 });
            }
        }
        [own, self.server.owner.try_iter().collect()]
    }

    fn tick(&mut self) -> [Vec<Heard>; 2] {
        let who = self.who;
        self.sent().map(|sent| {
            let heard = sent.iter().filter_map(|payload| heard(payload, who));
            heard.collect()
        })
    }

    fn act(&mut self, status: i32) {
        let action = PlayerAction {
            status,
            location: AT,
            face: 1,
            sequence: 1,
        };
        self.server.send(PROBE, &action);
    }

    /// Digs the named block to the end.
    fn dig(&mut self, name: &str) {
        let blocks = self.server.state.config.blocks.clone();
        let state = blocks.default_state(&format!("minecraft:{name}")).unwrap();
        self.server.state.set_block(AT, state);
        self.act(0);
        if self.server.state.world.block(AT.x, AT.y, AT.z) == Some(state) {
            (0..DIG_TICKS).for_each(|_| drop(self.tick()));
            self.act(2);
        }
        let left = self.server.state.world.block(AT.x, AT.y, AT.z);
        assert_eq!(left, Some(0), "{name} is still there");
        self.tick();
    }

    /// The number of a cow beside the player.
    fn cow(&mut self) -> i32 {
        self.run("summon cow 1.5 -60 1.5");
        // Numbers only go up.
        let ids = self.server.state.mobs.iter().map(|mob| mob.id);
        ids.max().unwrap()
    }

    fn hit(&mut self, target: i32) {
        let blow = Interact {
            target,
            kind: InteractKind::Attack,
            sneaking: false,
        };
        self.server.send(PROBE, &blow);
    }
}

#[test]
fn a_tool_wears_and_breaks_in_the_same_packets_as_on_the_real_server() {
    let recording: Value = serde_json::from_str(SCENE).unwrap();
    let mut scene = Scene::new(&recording, &tables());
    let mut wrong = Wrong::default();
    for step in recording["steps"].as_array().unwrap() {
        let name = step["name"].as_str().unwrap();
        for packet in step["packets"].as_array().unwrap() {
            scene.server.give(PROBE, with_id(packet));
        }
        let mut ours: [Vec<Heard>; 2] = Default::default();
        for _ in 0..step["ticks"].as_u64().unwrap() {
            for (ours, new) in ours.iter_mut().zip(scene.tick()) {
                ours.extend(new);
            }
        }
        if !name.ends_with(": start") && !name.ends_with(": stop") {
            continue;
        }
        for (ours, listener) in ours.iter().zip(["Probe", "Watcher"]) {
            let real = step["told"].as_array().unwrap().iter();
            let real = real.filter(|heard| heard[0] == listener);
            let real: Vec<Heard> = real.map(recorded).collect();
            wrong.unless_same(&format!("{name}, as {listener} hears it"), ours, &real);
        }
    }
    wrong.end();
}

#[test]
fn digging_costs_what_it_costs_on_the_real_server() {
    let tables = tables();
    let mut wrong = Wrong::default();
    for (item, costs) in tables["dug"].as_object().unwrap() {
        let mut scene = Scene::holding(&tables, item);
        for (block, cost) in costs.as_object().unwrap() {
            scene.put(&[(HAND, item, 0)]);
            scene.dig(block);
            let what = format!("{item} on {block}");
            wrong.unless_same(&what, scene.lost(HAND), Some(whole(cost)));
        }
    }
    wrong.end();
}

/// All blocks that break at the first touch, for a tool and for shears.
#[test]
fn blocks_without_hardness_cost_only_shears_something() {
    let tables = tables();
    let instant = tables["instant"].as_array().unwrap();
    assert!(instant.len() > 100);
    let mut wrong = Wrong::default();
    for (item, cost) in tables["instant_cost"].as_object().unwrap() {
        let free: Vec<&Value> = tables["instant_free"][item]
            .as_array()
            .unwrap()
            .iter()
            .collect();
        let mut scene = Scene::holding(&tables, item);
        for block in instant {
            scene.put(&[(HAND, item, 0)]);
            scene.dig(block.as_str().unwrap());
            let cost = if free.contains(&block) {
                0
            } else {
                whole(cost)
            };
            let what = format!("{item} on {block}");
            wrong.unless_same(&what, scene.lost(HAND), Some(cost));
        }
    }
    wrong.end();
}

#[test]
fn a_blow_costs_what_it_costs_on_the_real_server() {
    let tables = tables();
    let mut wrong = Wrong::default();
    for (item, cost) in tables["hits"].as_object().unwrap() {
        let mut scene = Scene::holding(&tables, item);
        let cow = scene.cow();
        scene.hit(cow);
        let real = Some(whole(cost));
        wrong.unless_same(&format!("a blow with {item}"), scene.lost(HAND), real);
        // The next one comes too early to hurt.
        scene.hit(cow);
        wrong.unless_same(&format!("{item}, too early"), scene.lost(HAND), real);
    }
    wrong.end();
}

#[test]
fn a_sword_breaks_with_its_last_blow_and_still_hurts() {
    let tables = tables();
    let mut scene = Scene::holding(&tables, "iron_sword");
    scene.put(&[(HAND, "iron_sword", LASTS - 1)]);
    scene.tick();
    let cow = scene.cow();
    scene.hit(cow);
    let [own, others] = scene.tick();
    let gone = Heard::Stack(36, (0, 0, 0));
    assert_eq!(own, [Heard::Broke(BROKEN_IN_HAND), gone]);
    let empty = Heard::Holds(0, (0, 0, 0));
    assert_eq!(others, [Heard::Broke(BROKEN_IN_HAND), empty]);
    let mob = scene.server.state.mobs.get(cow).unwrap();
    assert!(mob.health < 10.0, "the blow is lost with the sword");
}

/// Blows at several mobs in one tick: each that hurts costs something, and what is left of the tick
/// is fought with the bare hand.
#[test]
fn a_sword_breaks_once_in_a_fight() {
    let tables = tables();
    let mut scene = Scene::holding(&tables, "iron_sword");
    scene.put(&[
        (HAND, "iron_sword", LASTS - 2),
        (45, "iron_sword", LASTS - 2),
    ]);
    scene.tick();
    let cows = [(); 4].map(|()| scene.cow());
    for cow in cows {
        scene.hit(cow);
    }
    let [own, others] = scene.tick();
    for heard in [&own, &others] {
        let broke = heard
            .iter()
            .filter(|heard| matches!(heard, Heard::Broke(_)));
        assert_eq!(broke.count(), 1, "{heard:?}");
    }
    assert_eq!((scene.lost(HAND), scene.lost(45)), (None, Some(LASTS - 2)));
}

#[test]
fn nothing_wears_in_creative_mode() {
    let tables = tables();
    let mut scene = Scene::holding(&tables, "iron_sword");
    scene.put(&[(HAND + 1, "iron_pickaxe", 0)]);
    scene.run("gamemode creative");
    let cow = scene.cow();
    scene.hit(cow);
    scene.server.send(PROBE, &SetHeldSlot { slot: 1 });
    scene.server.state.set_block(AT, 1);
    scene.act(0);
    scene.tick();
    assert_eq!((scene.lost(HAND), scene.lost(HAND + 1)), (Some(0), Some(0)));
}

#[test]
fn what_cannot_break_does_not_wear() {
    let tables = tables();
    let mut scene = Scene::holding(&tables, "iron_pickaxe");
    scene.run("gamemode creative");
    let mut item = scene.stack("iron_pickaxe", 0);
    item.added.push(DataComponent::Unbreakable);
    let slot = i16::try_from(HAND).unwrap();
    scene
        .server
        .send(PROBE, &SetCreativeModeSlot { slot, item });
    scene.run("gamemode survival");
    scene.dig("dirt");
    let cow = scene.cow();
    scene.hit(cow);
    assert_eq!(scene.lost(HAND), Some(0));
    assert_eq!(scene.slot(HAND).added, [DataComponent::Unbreakable]);
}
