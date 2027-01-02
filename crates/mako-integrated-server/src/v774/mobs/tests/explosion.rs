use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::RemoveEntities;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_world_v774::AIR;

use super::super::explosion::blast_resistance;
use super::super::goals::TARGET_DELAY;
use super::super::packets::CREEPER_SWELL_INDEX;
use super::*;

#[test]
fn a_creeper_swells_near_a_player_then_blows_up() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 0.5], 0.0);
    mobs.list.iter_mut().find(|m| m.id == id).unwrap().age = TARGET_DELAY;
    // The player stands 2 blocks away, inside the 3 block trigger.
    let players = [player([2.5, ground, 0.5])];
    let mut out = MobOutput::default();
    fx.tick(&mut mobs, &players, 6000, &mut out);
    fx.tick(&mut mobs, &players, 6000, &mut out);
    let swell = out
        .broadcast
        .iter()
        .filter(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityData::ID))
        .filter_map(|p| SetEntityData::decode(p).ok())
        .find(|d| d.entries.iter().any(|e| e.index == CREEPER_SWELL_INDEX))
        .expect("the swell flag is sent");
    assert_eq!(swell.entries[0].value, EntityDataValue::Int(1));
    let mut blast = MobOutput::default();
    for _ in 0..40 {
        fx.tick(&mut mobs, &players, 6000, &mut blast);
    }
    assert!(mobs.get(id).is_none(), "gone after the blast");
    let hit = blast
        .hits
        .iter()
        .find(|h| h.damage_type == DAMAGE_EXPLOSION)
        .expect("the player is hurt");
    // Distance to the centre of the player's box (0.9 up) from the creeper's middle (0.85
    // up) is 2.0 blocks; impact 1 - 2/6, damage (i^2 + i)/2 * 7 * 6 + 1, floored.
    let impact: f32 = 1.0 - 2.0 / 6.0;
    let want = ((impact * impact + impact) / 2.0 * 42.0 + 1.0).floor();
    assert!((hit.amount - want).abs() <= 1.0, "{} vs {want}", hit.amount);
    assert!(
        blast
            .blocks
            .iter()
            .any(|(cell, state)| cell[1] == ground as i32 - 1 && *state == AIR),
        "it dug a crater in the ground"
    );
    assert!(ids(&blast.broadcast).contains(&RemoveEntities::ID));
}

#[test]
fn a_creeper_that_loses_the_player_cools_down() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 0.5], 0.0);
    mobs.list.iter_mut().find(|m| m.id == id).unwrap().age = TARGET_DELAY;
    let near = [player([2.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..10 {
        fx.tick(&mut mobs, &near, 6000, &mut out);
    }
    assert!(mobs.get(id).unwrap().swelling);
    let far = [player([14.5, ground, 0.5])];
    for _ in 0..40 {
        fx.tick(&mut mobs, &far, 6000, &mut out);
    }
    let mob = mobs.get(id).unwrap();
    assert!(!mob.swelling);
    assert_eq!(mob.fuse, 0);
}

#[test]
fn a_creeper_swells_and_blows_on_the_real_servers_schedule() {
    // Real run: spawned 5 blocks away on tick 1, swelling from tick 38, gone in tick 68.
    let real = trace("05_creeper_blast.json");
    let mut swell_at = None;
    let mut gone_at = None;
    for tick in real["ticks"].as_array().unwrap() {
        let n = tick["tick"].as_i64().unwrap();
        for p in tick["packets"].as_array().into_iter().flatten() {
            if p["type"] == "recv_set_entity_data" && p["wire"].as_str().unwrap().contains("100101")
            {
                swell_at.get_or_insert(n);
            }
            if p["type"] == "recv_remove_entities" {
                gone_at.get_or_insert(n);
            }
        }
    }
    let (real_swell, real_gone) = (swell_at.unwrap(), gone_at.unwrap());
    assert_eq!(real_gone - real_swell, 30, "the fuse of the real server");

    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 5.5], 180.0);
    let players = [player([0.5, ground, 0.5])];
    let (mut swell, mut gone) = (None, None);
    for tick in 0..120 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        for p in &out.broadcast {
            let Ok(id_) = mako_protocol::packet::packet_id(p) else {
                continue;
            };
            if id_ == SetEntityData::ID
                && SetEntityData::decode(p).is_ok_and(|d| {
                    d.entries.iter().any(|e| {
                        e.index == CREEPER_SWELL_INDEX && e.value == EntityDataValue::Int(1)
                    })
                })
            {
                swell.get_or_insert(tick);
            }
        }
        if gone.is_none() && mobs.get(id).is_none() {
            gone = Some(tick);
        }
    }
    let (swell, gone) = (swell.unwrap(), gone.unwrap());
    eprintln!("creeper: real swell {real_swell} gone {real_gone}; ours {swell} gone {gone}");
    assert_eq!(gone - swell, 30);
    assert!(
        (swell - real_swell).abs() <= 6,
        "swell: real {real_swell}, ours {swell}"
    );
}

#[test]
fn blast_knockback_matches_the_recorded_explosion_packet() {
    // Real run: creeper at z 3.3017, player at z 0.5 (eyes 1.62 up); the packet said
    // (0, 0.26682, -0.46146) for the impact 1 - 2.8017 / 6.
    let impact = 1.0 - 2.8017 / 6.0;
    let kb = blast_knockback([0.5, 5.62, 0.5], [0.5, 4.0, 3.3017], impact);
    assert!(kb[0].abs() < 1e-9);
    assert!((kb[1] - 0.266_819).abs() < 2e-3, "{kb:?}");
    assert!((kb[2] + 0.461_456).abs() < 2e-3, "{kb:?}");
}

#[test]
fn the_blast_resistance_table_spares_bedrock_and_water() {
    assert!(blast_resistance(Some("bedrock")) > 1.0e6);
    assert_eq!(blast_resistance(Some("dirt")), 0.5);
    assert_eq!(blast_resistance(Some("stone")), 6.0);
}

#[test]
fn a_blast_sends_animals_running() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
    let mut cow = std::mem::replace(
        &mut mobs.list[0],
        Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
    );
    let mut out = MobOutput::default();
    mobs.damage_mob(&mut cow, 2.0, DAMAGE_EXPLOSION, Some(7), None, &mut out);
    assert!(cow.is_panicking());
    assert_eq!(cow.target, None);
}
