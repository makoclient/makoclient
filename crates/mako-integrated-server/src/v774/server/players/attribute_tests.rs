//! Somebody takes weapons, puts armour on, sprints, changes the game mode, dies and comes back on
//! the real server (`tools/server-probe/wear.py --part scenes`). Our server gets the same packets,
//! and both the player and a watcher have to hear the same about the player's attributes.

use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::clientbound::UpdateAttributes;
use mako_protocol::v774::entities::serverbound::PlayerCommand;
use mako_protocol::v774::play::clientbound::{Login, SyncPosition};
use mako_protocol::v774::play::serverbound::{ConfirmTeleport, MovePlayerStatusOnly, SetHeldSlot};
use mako_world_v774::{ItemRegistry, ReportNames};
use serde_json::{Value, json};
use std::sync::Arc;

use super::super::super::guests::Guest as Known;
use super::super::super::session::PlayerMode;
use super::super::hostile_tests::{Guest, OWNER, Server, command, config};
use super::super::*;

const TRACE: &str =
    include_str!("../../../../../mako-difftest/traces/1.21.11-server-attributes/scene.json");
const PROBE: u64 = 2;
const LATE: u64 = 3;

const ARMOR: i32 = 0;
const ATTACK_SPEED: i32 = 4;
const BLOCK_RANGE: i32 = 6;
const ENTITY_RANGE: i32 = 10;
const MOVEMENT_SPEED: i32 = 22;
/// What the real server tells every player at once: where the client's own numbers begin.
const BASES: [(i32, f64); 3] = [
    (BLOCK_RANGE, 4.5),
    (ENTITY_RANGE, 3.0),
    (MOVEMENT_SPEED, 0.1_f32 as f64),
];

/// The steps that change the entity data as well. The real server told them after about 30 ms, and
/// what only the items change after 77 to 132 ms.
const SPRINTS: [&str; 4] = [
    "sprint",
    "stop sprinting",
    "sprint, stop and sprint",
    "stop sprinting for good",
];

/// Id, base and modifiers by name. The real server sends them in no fixed order.
type Told = Vec<(i32, f64, Vec<(String, f64, i8)>)>;

fn told(payload: &[u8], who: i32) -> Option<Told> {
    if packet_id(payload).unwrap() != UpdateAttributes::ID {
        return None;
    }
    let packet = UpdateAttributes::decode(payload).unwrap();
    if packet.entity_id != who {
        return None;
    }
    let mut told: Told = packet
        .attributes
        .into_iter()
        .map(|attribute| {
            let modifiers = attribute.modifiers.into_iter();
            let mut modifiers: Vec<_> = modifiers.map(|m| (m.id, m.amount, m.operation)).collect();
            modifiers.sort_by(|a, b| a.0.cmp(&b.0));
            (attribute.id, attribute.base, modifiers)
        })
        .collect();
    told.sort_by_key(|attribute| attribute.0);
    Some(told)
}

fn bytes(hex: &Value) -> Vec<u8> {
    let hex = hex.as_str().unwrap();
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
    (0..hex.len()).step_by(2).map(byte).collect()
}

fn with_id(id: &Value, body: &Value) -> Vec<u8> {
    let id = u8::try_from(id.as_u64().unwrap()).unwrap();
    let mut payload = if id < 0x80 { vec![id] } else { vec![id, 1] };
    payload.extend(bytes(body));
    payload
}

/// The items of the scene under their own numbers, with what the items report says about them.
fn items(trace: &Value) -> ItemRegistry {
    let modifier = |kind: &str, id: &str, amount: f64, slot: &str| {
        json!({"type": format!("minecraft:{kind}"), "id": format!("minecraft:{id}"),
            "amount": amount, "operation": "add_value", "slot": slot})
    };
    let weapon = |damage: f64, speed: f64| {
        json!([
            modifier("attack_damage", "base_attack_damage", damage, "mainhand"),
            modifier("attack_speed", "base_attack_speed", speed, "mainhand"),
        ])
    };
    let worn = |slot: &str, piece: &str, armour: f64, toughness: f64| {
        let id = format!("armor.{piece}");
        json!([
            modifier("armor", &id, armour, slot),
            modifier("armor_toughness", &id, toughness, slot),
        ])
    };
    let modifiers = |name: &str| match name {
        "iron_sword" => weapon(5.0, f64::from(-2.4_f32)),
        "iron_axe" => weapon(8.0, f64::from(-3.1_f32)),
        "trident" => weapon(8.0, f64::from(-2.9_f32)),
        "netherite_hoe" => weapon(0.0, 0.0),
        "iron_helmet" => worn("head", "helmet", 2.0, 0.0),
        "iron_chestplate" => worn("chest", "chestplate", 6.0, 0.0),
        "diamond_chestplate" => worn("chest", "chestplate", 8.0, 2.0),
        "iron_leggings" => worn("legs", "leggings", 5.0, 0.0),
        "netherite_leggings" => {
            let mut list = worn("legs", "leggings", 6.0, 3.0);
            let resists = f64::from(0.1_f32);
            let more = modifier("knockback_resistance", "armor.leggings", resists, "legs");
            list.as_array_mut().unwrap().push(more);
            list
        }
        "leather_boots" => worn("feet", "boots", 1.0, 0.0),
        _ => json!([]),
    };
    let numbers = trace["items"].as_object().unwrap();
    let number = |id: &Value| usize::try_from(id.as_u64().unwrap()).unwrap();
    let mut names: Vec<String> = (0..1600).map(|id| format!("mako:item_{id}")).collect();
    for (name, id) in numbers {
        names[number(id)] = format!("minecraft:{name}");
    }
    let mut report = serde_json::Map::new();
    for name in &names {
        let short = name.trim_start_matches("minecraft:");
        let mut components = json!({"minecraft:max_stack_size": 64,
            "minecraft:attribute_modifiers": modifiers(short)});
        if short == "iron_leggings" {
            components["minecraft:equippable"] = json!({"slot": "legs"});
        }
        report.insert(name.clone(), json!({ "components": components }));
    }
    let report = serde_json::to_vec(&Value::Object(report)).unwrap();
    let order = ReportNames::from_names(names.iter().map(String::as_str));
    ItemRegistry::from_items_report(&report)
        .unwrap()
        .in_network_order(&order)
}

struct Scene {
    server: Server,
    probe: Guest,
    who: i32,
}

impl Scene {
    fn new(trace: &Value) -> Self {
        let mut config = config();
        config.items = Arc::new(items(trace));
        let mut server = Server::owned_by("Watcher", 7, config);
        let peaceful = super::super::super::mobs::Difficulty::Peaceful;
        server.state.set_difficulty(peaceful);
        let known = Known::new("Probe".into(), None);
        let probe = server.guest_known(known, PROBE, PlayerMode::Survival, true);
        let who = server.session(PROBE).entity_id();
        Self { server, probe, who }
    }

    /// One tick, and what the player and the watcher heard in it.
    fn tick(&mut self) -> [Vec<Told>; 2] {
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
        let watched: Vec<Vec<u8>> = self.server.owner.try_iter().collect();
        [own, watched].map(|heard| {
            let heard = heard.iter().filter_map(|payload| told(payload, self.who));
            heard.collect()
        })
    }
}

/// Everything about one attribute in `ticks` ticks.
fn heard(scene: &mut Scene, ticks: usize, attribute: i32) -> Vec<Vec<(String, f64, i8)>> {
    let own = (0..ticks).flat_map(|_| {
        let [own, _] = scene.tick();
        own.into_iter().flatten()
    });
    let own = own.filter(|(id, _, _)| *id == attribute);
    own.map(|(_, _, modifiers)| modifiers).collect()
}

#[test]
fn a_player_is_told_its_attributes_like_by_the_real_server() {
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut scene = Scene::new(&trace);
    // Everything that differs, so that one failure shows the whole picture.
    let mut wrong = Vec::new();
    let mut first: [Vec<Told>; 2] = Default::default();
    for _ in 0..4 {
        for (first, new) in first.iter_mut().zip(scene.tick()) {
            first.extend(new);
        }
    }
    let bases: Told = BASES.map(|(id, base)| (id, base, Vec::new())).to_vec();
    if first != [[bases.clone()], [bases]] {
        wrong.push(format!("after joining: {first:?}"));
    }

    let who = i32::try_from(trace["who"].as_i64().unwrap()).unwrap();
    for step in trace["steps"].as_array().unwrap() {
        let name = step["name"].as_str().unwrap();
        for packet in step["packets"].as_array().unwrap() {
            let payload = with_id(&packet[0], &packet[1]);
            scene.server.give(PROBE, payload);
        }
        // The real server tells changes of attributes in every second tick, or at once together
        // with a change of the entity data.
        let latest = if SPRINTS.contains(&name) { 1 } else { 3 };
        let mut ours: [Vec<Told>; 2] = Default::default();
        for tick in 1..=step["ticks"].as_u64().unwrap() {
            for (ours, new) in ours.iter_mut().zip(scene.tick()) {
                if !new.is_empty() && tick > latest {
                    wrong.push(format!("{name}: late, in tick {tick}"));
                }
                ours.extend(new);
            }
        }
        for (ours, listener) in ours.iter().zip(["Probe", "Watcher"]) {
            let real = step["told"].as_array().unwrap().iter();
            let real = real.filter(|heard| heard[0] == listener);
            let mut real: Vec<Told> = real
                .filter_map(|heard| told(&with_id(&json!(UpdateAttributes::ID), &heard[1]), who))
                .collect();
            // Whoever sees a player come back is told everything twice.
            let mut ours = ours.clone();
            ours.dedup();
            real.dedup();
            if ours != real {
                let what = format!("{name}, as {listener} hears it");
                wrong.push(format!("{what}: {ours:?} instead of {real:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Plays one step of the recording and waits until everything about it was told.
fn play(scene: &mut Scene, trace: &Value, name: &str) {
    let mut steps = trace["steps"].as_array().unwrap().iter();
    let step = steps.find(|step| step["name"] == name).unwrap();
    for packet in step["packets"].as_array().unwrap() {
        scene.server.give(PROBE, with_id(&packet[0], &packet[1]));
    }
    (0..3).for_each(|_| drop(scene.tick()));
}

/// What only the items change is told on a beat of two ticks.
#[test]
fn items_are_told_in_every_second_tick() {
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut scene = Scene::new(&trace);
    play(&mut scene, &trace, "creative");
    play(&mut scene, &trace, "the hotbar");
    let mut told_after = |slot: i16, pause: usize| {
        (0..pause).for_each(|_| drop(scene.tick()));
        scene.server.send(PROBE, &SetHeldSlot { slot });
        (1..9).find(|_| !scene.tick()[0].is_empty())
    };
    assert!(told_after(1, 0).is_some());
    assert_eq!(told_after(0, 0), Some(2), "right after the beat");
    assert_eq!(told_after(1, 1), Some(1), "right before the beat");
    assert_eq!(told_after(0, 2), Some(2), "a whole beat later");
}

/// Only Creative Mode reaches farther.
#[test]
fn a_spectator_has_the_plain_reach() {
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut scene = Scene::new(&trace);
    play(&mut scene, &trace, "creative");
    scene.server.send(PROBE, &command("gamemode spectator"));
    let told = heard(&mut scene, 3, ENTITY_RANGE);
    assert!(told.len() == 1 && told[0].is_empty(), "{told:?}");
}

#[test]
fn a_newcomer_hears_the_attributes_of_those_who_are_there() {
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut scene = Scene::new(&trace);
    for name in ["creative", "the hotbar", "a helmet"] {
        play(&mut scene, &trace, name);
    }
    let known = Known::new("Late".into(), None);
    let late = scene
        .server
        .guest_known(known, LATE, PlayerMode::Survival, false);
    scene.server.state.tick();
    let mut news: Vec<Vec<u8>> = late.rx.try_iter().collect();
    let login = |payload: &Vec<u8>| packet_id(payload).unwrap() == Login::ID;
    news.drain(..news.iter().position(login).unwrap());
    let all: Told = news
        .iter()
        .filter_map(|payload| told(payload, scene.who))
        .flatten()
        .collect();
    let modifiers = |id: i32| {
        let of = all.iter().find(|attribute| attribute.0 == id);
        of.map(|attribute| attribute.2.clone()).unwrap_or_default()
    };
    let speed = f64::from(-2.4_f32);
    let named = |id: &str, amount: f64| vec![(format!("minecraft:{id}"), amount, 0)];
    assert_eq!(modifiers(ATTACK_SPEED), named("base_attack_speed", speed));
    assert_eq!(modifiers(ARMOR), named("armor.helmet", 2.0));
    let range = named("creative_mode_entity_range", 2.0);
    assert_eq!(modifiers(ENTITY_RANGE), range);
}

/// The client takes its speed from the last packet, so one about the cold must not end the sprint:
/// `1.21.11-mixed-moves/mix_1_02.json` has both modifiers together 194 times.
#[test]
fn powder_snow_and_a_sprint_slow_and_speed_up_together() {
    const POWDER_SNOW: u32 = 87;
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut scene = Scene::new(&trace);
    (0..4).for_each(|_| drop(scene.tick()));
    let sprint = PlayerCommand {
        entity_id: scene.who,
        action: 1,
        jump_boost: 0,
    };
    scene.server.send(PROBE, &sprint);
    let sprinting = ("minecraft:sprinting".to_owned(), f64::from(0.3_f32), 2);
    let told = heard(&mut scene, 3, MOVEMENT_SPEED);
    assert_eq!(told, [[sprinting]], "the sprint alone");

    let [x, y, z] = scene.server.session(PROBE).position();
    let [x, y, z] = [x, y, z].map(|v| v.floor() as i32);
    scene
        .server
        .state
        .set_block(BlockPos { x, y, z }, POWDER_SNOW);
    let told = heard(&mut scene, 10, MOVEMENT_SPEED);
    assert!(!told.is_empty(), "nothing about the cold");
    for modifiers in told {
        let names: Vec<&str> = modifiers.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(names, ["minecraft:powder_snow", "minecraft:sprinting"]);
    }
}

/// The owner of the world is a player like any other.
#[test]
fn the_owner_hears_about_its_own_attributes_too() {
    let server = {
        let mut server = Server::new(config());
        (0..4).for_each(|_| server.state.tick());
        server
    };
    let who = server.session(OWNER).entity_id();
    let mut news: Vec<Vec<u8>> = server.owner.try_iter().collect();
    let login = |payload: &Vec<u8>| packet_id(payload).unwrap() == Login::ID;
    news.drain(..news.iter().position(login).unwrap());
    let heard: Vec<Told> = news
        .iter()
        .filter_map(|payload| told(payload, who))
        .collect();
    let bases: Told = BASES.map(|(id, base)| (id, base, Vec::new())).to_vec();
    assert_eq!(heard, [bases]);
}
