use mako_protocol::packet::Packet;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;

use super::packets::{FLAG_ON_FIRE, FLAGS_INDEX};
use super::*;
use crate::v774::world::{FlatBlocks, ServerWorld};
use mako_world_v774::Dimension;

mod arrows;
mod combat;
mod explosion;
mod goals;
mod husbandry;
mod loot;
mod movement;
mod orbs;
mod packets;
mod sounds;
mod spawning;

const BLOCKS: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
    "minecraft:torch": {"states": [{"id": 11, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
    "minecraft:stone_slab": {"definition": {"type": "minecraft:slab", "properties": {}},
        "properties": {"type": ["top", "bottom", "double"], "waterlogged": ["true", "false"]},
        "states": [{"id": 20, "default": true, "properties": {"type": "bottom", "waterlogged": "false"}}]},
    "minecraft:oak_fence": {"definition": {"type": "minecraft:fence", "properties": {}},
        "properties": {"east": ["true", "false"], "north": ["true", "false"], "south": ["true", "false"], "waterlogged": ["true", "false"], "west": ["true", "false"]},
        "states": [{"id": 30, "default": true, "properties": {"east": "true", "north": "false", "south": "false", "waterlogged": "false", "west": "true"}}]},
    "minecraft:ladder": {"properties": {"facing": ["north", "south", "west", "east"], "waterlogged": ["true", "false"]},
        "states": [{"id": 50, "default": true, "properties": {"facing": "north", "waterlogged": "false"}}]},
    "minecraft:oak_door": {"properties": {"facing": ["north", "south", "west", "east"], "hinge": ["left", "right"], "open": ["true", "false"]},
        "states": [{"id": 40, "default": true, "properties": {"facing": "north", "hinge": "left", "open": "false"}}]},
    "minecraft:iron_door": {"properties": {"facing": ["north", "south", "west", "east"], "hinge": ["left", "right"], "open": ["true", "false"]},
        "states": [{"id": 41, "default": true, "properties": {"facing": "north", "hinge": "left", "open": "false"}}]}
}"#;
const ITEMS: &[u8] = br#"{
    "minecraft:porkchop": {}, "minecraft:rotten_flesh": {}, "minecraft:bone": {},
    "minecraft:bow": {},
    "minecraft:arrow": {}, "minecraft:gunpowder": {}, "minecraft:string": {},
    "minecraft:beef": {}, "minecraft:leather": {}, "minecraft:feather": {},
    "minecraft:chicken": {}, "minecraft:mutton": {}, "minecraft:white_wool": {},
    "minecraft:dirt": {}, "minecraft:wheat": {}, "minecraft:bucket": {}, "minecraft:egg": {}
}"#;

pub(super) struct Fixture {
    pub(super) world: ServerWorld,
    blocks: BlockRegistry,
    items: ItemRegistry,
    physics: BlockPhysicsTable,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
        let flat = FlatBlocks::from_registry(&blocks);
        Self {
            world: ServerWorld::flat(Dimension::OVERWORLD, flat),
            physics: BlockPhysicsTable::new(&blocks),
            blocks,
            items: ItemRegistry::from_items_report(ITEMS).unwrap(),
        }
    }

    pub(super) fn ctx(&mut self) -> World<'_> {
        World {
            world: &mut self.world,
            blocks: &self.blocks,
            items: &self.items,
            physics: &self.physics,
        }
    }

    pub(super) fn surface(&mut self) -> f64 {
        f64::from(self.world.surface_y())
    }

    pub(super) fn tick(
        &mut self,
        mobs: &mut Mobs,
        players: &[PlayerRef],
        time: i64,
        out: &mut MobOutput,
    ) {
        let mut ctx = World {
            world: &mut self.world,
            blocks: &self.blocks,
            items: &self.items,
            physics: &self.physics,
        };
        mobs.tick(&mut ctx, players, time, out);
    }

    pub(super) fn lightning(
        &mut self,
        mobs: &mut Mobs,
        players: &[PlayerRef],
        storm: bool,
        out: &mut MobOutput,
    ) {
        let mut ctx = World {
            world: &mut self.world,
            blocks: &self.blocks,
            items: &self.items,
            physics: &self.physics,
        };
        mobs.tick_lightning(&mut ctx, players, storm, out);
    }
}

pub(super) fn player(at: [f64; 3]) -> PlayerRef {
    PlayerRef {
        peer: 1,
        entity_id: 1,
        position: at,
        targetable: true,
        held: [0; 2],
        radius: 8,
    }
}

fn ids(payloads: &[Vec<u8>]) -> Vec<i32> {
    payloads
        .iter()
        .filter_map(|p| mako_protocol::packet::packet_id(p).ok())
        .collect()
}

/// A mobs set with the spawn cycle and chunk population kept quiet.
/// Mobs that already know the player: these tests hide it behind blocks, and a mob only
/// starts hunting what it sees.
fn alert(mobs: &mut Mobs) {
    for mob in &mut mobs.list {
        mob.hunt(1);
    }
}

pub(super) fn quiet() -> Mobs {
    let mut mobs = Mobs::new(7);
    mobs.set_spawning(false);
    mobs.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
    mobs
}

#[test]
fn every_kind_is_known_by_its_name() {
    for kind in MobKind::ALL {
        assert_eq!(MobKind::from_name(kind.name()), Some(kind));
    }
}

/// What all orbs are worth. The real server makes several orbs of most amounts
/// (`1.21.11-experience/blocks.json`, run 53168766877), so the tests count points.
fn points(mobs: &Mobs) -> i32 {
    mobs.orbs
        .iter()
        .map(|orb| orb.value * orb.count as i32)
        .sum()
}

fn attacker(since: u64) -> Attacker {
    Attacker {
        entity_id: 1,
        position: [0.5, 70.0, -1.5],
        yaw: 0.0,
        sprinting: false,
        falling: false,
        since_last_attack: since,
        looting: 0,
    }
}

#[test]
fn zombies_burn_in_daylight_and_not_at_night() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 60.0])];
    let mut out = MobOutput::default();
    for _ in 0..45 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    let mob = mobs.get(id).unwrap();
    assert!(mob.burning > 0);
    assert!(mob.health < 20.0, "fire hurts every second");
    let flags = out
        .broadcast
        .iter()
        .filter_map(|p| SetEntityData::decode(p).ok())
        .find(|d| d.entries.iter().any(|e| e.index == FLAGS_INDEX))
        .expect("the on fire flag is sent");
    assert_eq!(flags.entries[0].value, EntityDataValue::Byte(FLAG_ON_FIRE));
    let (night, _) = mobs.spawn(MobKind::Zombie, [4.5, ground, 0.5], 0.0);
    for _ in 0..45 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert_eq!(mobs.get(night).unwrap().burning, 0);
}

#[test]
fn mobs_survive_a_save_and_do_not_repopulate_their_chunks() {
    let fx = Fixture::new();
    let mut mobs = quiet();
    mobs.mark_populated([(1, 2), (-3, 4)]);
    let (id, _) = mobs.spawn(MobKind::Cow, [3.5, 64.0, 9.5], 90.0);
    mobs.list.iter_mut().find(|m| m.id == id).unwrap().health = 4.0;
    mobs.spawn(MobKind::Zombie, [5.5, 64.0, 9.5], 0.0);
    let saved = mobs.to_saved(&fx.items);
    assert_eq!(saved.mobs.len(), 2);
    assert!(saved.populated.contains(&[-3, 4]) && saved.populated.contains(&[1, 2]));
    let mut back = quiet();
    back.restore(&saved, &fx.items);
    assert_eq!(back.len(), 2);
    let cow = back.iter().find(|m| m.kind == MobKind::Cow).unwrap();
    assert_eq!(cow.position, [3.5, 64.0, 9.5]);
    assert!((cow.health - 4.0).abs() < 1e-6);
    assert_eq!(back.to_saved(&fx.items), saved);
}

#[test]
fn the_animals_of_a_far_explored_world_can_be_read_again() {
    let fx = Fixture::new();
    let mut mobs = Mobs::new(7);
    for i in 0..MAX_SAVED_MOBS as i32 + 10 {
        let at = [i % 128, i / 128].map(|side| f64::from(side) * 47.123_456_789 - 12_345.678_9);
        mobs.spawn(MobKind::Chicken, [at[0], 64.0, at[1]], 123.456);
    }
    for mob in &mut mobs.list {
        mob.gear = Some(Gear::default());
    }
    mobs.mark_populated((-200..200).flat_map(|x| (-200..200).map(move |z| (x, z))));
    mobs.park_far(&[], &mut MobOutput::default());
    assert!(mobs.is_empty());
    let saved = mobs.to_saved(&fx.items);
    assert_eq!(saved.mobs.len(), MAX_SAVED_MOBS);
    assert_eq!(saved.others.count(), 10);
    let dir = tempfile::tempdir().unwrap();
    super::super::save::write_mobs(dir.path(), &saved).unwrap();
    let read = super::super::save::read_mobs(dir.path()).unwrap();
    assert_eq!(read, saved);
    let mut back = quiet();
    back.restore(&read, &fx.items);
    assert_eq!(back.len(), MAX_SAVED_MOBS);
}

// ---- fits against the real 1.21.11 server (`traces/1.21.11-mobs-ai`) ----

fn trace(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest/traces/1.21.11-mobs-ai")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// (tick, x, z) of the first entity of `kind` in each tick of a trace, as the real client held it.
fn real_track(trace: &serde_json::Value, kind: &str) -> Vec<(i64, f64, f64)> {
    trace["ticks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tick| {
            let e = tick["entity_state"]
                .as_array()?
                .iter()
                .find(|e| e["type"] == kind)?;
            Some((
                tick["tick"].as_i64()?,
                e["pos"][0].as_f64()?,
                e["pos"][2].as_f64()?,
            ))
        })
        .collect()
}

/// The best distance covered in any window of `window` ticks, per tick.
fn best_speed(track: &[(i64, f64, f64)], window: usize) -> f64 {
    track
        .windows(window + 1)
        .map(|w| {
            let (a, b) = (w[0], w[window]);
            (b.1 - a.1).hypot(b.2 - a.2) / (b.0 - a.0) as f64
        })
        .fold(0.0, f64::max)
}
