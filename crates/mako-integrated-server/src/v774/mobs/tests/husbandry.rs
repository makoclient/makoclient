use mako_protocol::packet::Packet;
use mako_protocol::v774::metadata::clientbound::SetEntityData;

use super::*;

fn husbandry_wire(name: &str, packet: &str) -> Vec<(i64, String)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest/traces/1.21.11-mobs-husbandry")
        .join(name);
    let trace: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    trace["traffic"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["name"] == packet)
        .map(|t| {
            (
                t["tick"].as_i64().unwrap(),
                t["wire"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn holding(at: [f64; 3], item: &str, items: &ItemRegistry) -> PlayerRef {
    PlayerRef {
        held: [i32::from(items.index(item).unwrap()), 0],
        ..player(at)
    }
}

#[test]
fn shearing_a_sheep_sends_what_the_real_server_sends() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Sheep, [0.5, ground, 2.5], 0.0);
    mobs.list[0].farm.colour = 14;
    let mut out = MobOutput::default();
    assert_eq!(
        mobs.use_item(id, "minecraft:shears", &mut out),
        ItemUse::Wore
    );
    let data = out
        .broadcast
        .iter()
        .find(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityData::ID))
        .unwrap();
    // Index 17, a byte: sheared and red, as recorded.
    let recorded = husbandry_wire("01_shear.json", "minecraft:set_entity_data");
    let tail = hex(&data[data.len() - 4..]);
    assert_eq!(tail, "11001eff");
    assert!(recorded.iter().any(|(_, wire)| wire.ends_with(&tail)));
    assert!((1..=3).contains(&mobs.pending_loot.len()));
    assert!(
        mobs.pending_loot
            .iter()
            .all(|loot| loot.name == "minecraft:red_wool" && loot.count == 1)
    );
    let mut again = MobOutput::default();
    assert_eq!(
        mobs.use_item(id, "minecraft:shears", &mut again),
        ItemUse::Nothing
    );
    assert!(again.broadcast.is_empty());
}

#[test]
fn two_fed_cows_court_and_have_a_calf_like_the_real_ones() {
    let hearts = husbandry_wire("03_breed.json", "minecraft:entity_event");
    let fed: Vec<i64> = hearts
        .iter()
        .filter(|(_, wire)| wire.ends_with("12"))
        .map(|(tick, _)| *tick)
        .collect();
    let real = fed[2] - fed[1];
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (a, _) = mobs.spawn(MobKind::Cow, [-0.3, ground, 2.3], 0.0);
    let (b, _) = mobs.spawn(MobKind::Cow, [1.3, ground, 2.3], 0.0);
    let players = [player([0.5, ground, 0.5])];
    let mut out = MobOutput::default();
    assert_eq!(
        mobs.use_item(a, "minecraft:wheat", &mut out),
        ItemUse::Eaten
    );
    assert_eq!(
        mobs.use_item(a, "minecraft:wheat", &mut out),
        ItemUse::Nothing
    );
    assert_eq!(
        mobs.use_item(b, "minecraft:wheat", &mut out),
        ItemUse::Eaten
    );
    let born = (1..200)
        .find(|_| {
            fx.tick(&mut mobs, &players, 6000, &mut out);
            mobs.len() == 3
        })
        .expect("a calf");
    assert!((born - real).abs() <= 3, "{born} vs {real}");
    let calf = mobs.iter().find(|m| m.id != a && m.id != b).unwrap();
    assert_eq!(calf.size(), (0.45, 0.7));
    assert!((1..=7).contains(&points(&mobs)));
    assert_eq!(
        mobs.use_item(a, "minecraft:wheat", &mut MobOutput::default()),
        ItemUse::Nothing,
        "parents wait five minutes"
    );
}

#[test]
fn a_cow_follows_wheat_and_stops_short_of_the_player() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 8.5], 0.0);
    let players = [holding([0.5, ground, 0.5], "minecraft:wheat", &fx.items)];
    let mut out = MobOutput::default();
    for _ in 0..300 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    let z = mobs.get(id).unwrap().position[2];
    assert!((1.5..=3.2).contains(&z), "{z}");
}

#[test]
fn a_calf_walks_after_a_grown_cow() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
    let (calf, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 7.5], 0.0);
    mobs.list[1].farm = Husbandry::wild(0, true);
    let players = [player([20.5, ground, 0.5])];
    let mut out = MobOutput::default();
    let mut closest = f64::MAX;
    for _ in 0..100 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
        let adult = mobs.iter().find(|m| m.id != calf).unwrap().position;
        let young = mobs.get(calf).unwrap().position;
        closest = closest.min((adult[0] - young[0]).hypot(adult[2] - young[2]));
    }
    assert!(closest < 3.5, "{closest}");
}

#[test]
fn hens_lay_and_cows_give_milk() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (hen, _) = mobs.spawn(MobKind::Chicken, [0.5, ground, 0.5], 0.0);
    let (cow, _) = mobs.spawn(MobKind::Cow, [4.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 3.5])];
    let egg = i32::from(fx.items.index("minecraft:egg").unwrap());
    let mut out = MobOutput::default();
    for _ in 0..12_001 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    assert!(out.drops.iter().any(|drop| drop.stack.item_id == egg));
    let mut milk = MobOutput::default();
    assert_eq!(
        mobs.use_item(cow, "minecraft:bucket", &mut milk),
        ItemUse::Milked
    );
    assert_eq!(
        mobs.use_item(hen, "minecraft:bucket", &mut milk),
        ItemUse::Nothing
    );
}

#[test]
fn dyes_colour_sheep_and_mix_in_lambs() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Sheep, [0.5, ground, 0.5], 0.0);
    let mut out = MobOutput::default();
    assert_eq!(
        mobs.use_item(id, "minecraft:blue_dye", &mut out),
        ItemUse::Eaten
    );
    assert_eq!(mobs.list[0].farm.colour, 11);
    assert_eq!(
        mobs.use_item(id, "minecraft:blue_dye", &mut out),
        ItemUse::Nothing
    );
    mobs.list[0].farm.sheared = true;
    assert_eq!(
        mobs.use_item(id, "minecraft:red_dye", &mut out),
        ItemUse::Nothing,
        "a sheared sheep takes no dye"
    );
    assert_eq!(mobs.list[0].farm.colour, 11);
    assert_eq!(Husbandry::lamb_colour(11, 14, true), 10);
    assert_eq!(Husbandry::lamb_colour(14, 0, false), 6);
    assert_eq!(Husbandry::lamb_colour(12, 5, false), 5);
}
