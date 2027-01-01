use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, MoveEntityPosRot, SetEntityMotion, SpawnEntity,
};
use mako_protocol::v774::hud::clientbound::Animate;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::slot::clientbound::SetEquipment;

use super::super::packets::{
    LIVING_FLAGS_INDEX, MOB_AGGRESSIVE, MOB_FLAGS_INDEX, SPIDER_FLAGS_INDEX,
};
use super::*;

#[test]
fn a_zombie_chases_a_player_and_hits_every_second() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let players = [player([8.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..140 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    let mob = mobs.get(id).unwrap();
    let reach = (players[0].position[0] - mob.position[0]).abs();
    assert!(reach < 1.6, "zombie closed in: {reach}");
    assert!(out.hits.len() >= 2, "hits: {}", out.hits.len());
    for hit in &out.hits {
        assert_eq!(hit.amount, 3.0);
        assert_eq!(hit.damage_type, DAMAGE_MOB_ATTACK);
    }
    assert!(
        ids(&out.broadcast).contains(&Animate::ID),
        "the zombie swings its arm"
    );
}

#[test]
fn creative_players_are_left_alone() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let mut calm = player([2.5, ground, 0.5]);
    calm.targetable = false;
    let mut out = MobOutput::default();
    for _ in 0..100 {
        fx.tick(&mut mobs, &[calm], 6000, &mut out);
    }
    assert!(out.hits.is_empty());
    assert!(mobs.get(id).is_some());
}

#[test]
fn passive_mobs_wander_and_stay_in_the_world() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 40.0])];
    let mut out = MobOutput::default();
    let mut moved = false;
    for _ in 0..1200 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
        let mob = mobs.get(id).unwrap();
        moved |= (mob.position[0] - 0.5).abs() > 1.0 || (mob.position[2] - 0.5).abs() > 1.0;
    }
    assert!(moved, "a cow wanders within a minute");
    assert!(out.hits.is_empty());
    assert!(
        ids(&out.broadcast).contains(&MoveEntityPosRot::ID)
            || ids(&out.broadcast).contains(&MoveEntityPos::ID)
    );
}

/// Ticks in which the real server sent a position move for mob entities.
fn real_move_ticks(trace: &serde_json::Value) -> Vec<i64> {
    let mut out = Vec::new();
    for tick in trace["ticks"].as_array().unwrap() {
        let moved = tick["packets"].as_array().is_some_and(|packets| {
            packets.iter().any(|p| {
                p["type"] == "recv_move_entity" && (p["class"] == "Pos" || p["class"] == "PosRot")
            })
        });
        if moved {
            out.push(tick["tick"].as_i64().unwrap());
        }
    }
    out
}

fn sim_track(
    kind: MobKind,
    at: [f64; 3],
    player_at: [f64; 3],
    ticks: usize,
) -> (Vec<(i64, f64, f64)>, Vec<i64>, usize) {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(kind, [at[0], ground, at[2]], 180.0);
    let players = [player([player_at[0], ground, player_at[2]])];
    let mut track = Vec::new();
    let mut moves = Vec::new();
    let mut motions = 0;
    for tick in 0..ticks {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        let moved = out.broadcast.iter().any(|p| {
            matches!(
                mako_protocol::packet::packet_id(p),
                Ok(MoveEntityPos::ID | MoveEntityPosRot::ID)
            )
        });
        if moved {
            moves.push(tick as i64);
            if out
                .broadcast
                .iter()
                .any(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityMotion::ID))
            {
                motions += 1;
            }
        }
        if let Some(mob) = mobs.get(id) {
            track.push((tick as i64, mob.position[0], mob.position[2]));
        }
    }
    (track, moves, motions)
}

/// A zombie beside a player who stands until hit, then flies and slides as the recording
/// shows (air friction 0.91 for the first 7 ticks, ground friction 0.546 after). Returns the
/// ticks of the hits, the number of move ticks with a motion packet and the number of move
/// ticks.
fn sim_knocked_player(ticks: usize) -> (Vec<i64>, usize, usize, Vec<f64>) {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.set_difficulty(Difficulty::Normal);
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 3.5], 180.0);
    let mut player_z = 0.5;
    let mut velocity = 0.0;
    let mut air = 0u32;
    let (mut hits, mut motions, mut moves, mut zombie) = (Vec::new(), 0, 0, Vec::new());
    for tick in 0..ticks {
        let players = [player([0.5, ground, player_z])];
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        for hit in &out.hits {
            hits.push(tick as i64);
            let dz = player_z - hit.from[2];
            let kb = hit_knockback([0.0, dz.signum()], hit.knockback, air == 0);
            velocity = kb[2];
            air = 8;
        }
        player_z += velocity;
        // The ground slows the first tick, seven in the air follow (ticks 40 to 49 there).
        velocity *= if matches!(air, 1..=7) { 0.91 } else { 0.546 };
        air = air.saturating_sub(1);
        if velocity.abs() < 0.003 {
            velocity = 0.0;
        }
        let moved = out.broadcast.iter().any(|p| {
            matches!(
                mako_protocol::packet::packet_id(p),
                Ok(MoveEntityPos::ID | MoveEntityPosRot::ID)
            )
        });
        if moved {
            moves += 1;
            if out
                .broadcast
                .iter()
                .any(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityMotion::ID))
            {
                motions += 1;
            }
        }
        zombie.push(mobs.get(id).map_or(0.0, |m| m.position[2]));
    }
    (hits, motions, moves, zombie)
}

#[test]
fn a_zombie_beside_a_knocked_back_player_cycles_like_the_recording() {
    let real = trace3("01_zombie_beside_still_player.json");
    let mut real_hits = Vec::new();
    let (mut real_moves, mut real_motions) = (0, 0);
    for tick in real["ticks"].as_array().unwrap() {
        let packets = tick["packets"].as_array().cloned().unwrap_or_default();
        let t = tick["tick"].as_i64().unwrap();
        if packets.iter().any(|p| p["type"] == "recv_damage_event") {
            real_hits.push(t);
        }
        if packets.iter().any(|p| p["type"] == "recv_move_entity") && t > 20 {
            real_moves += 1;
            if packets.iter().any(|p| {
                p["type"] == "recv_set_entity_motion"
                    && !p["wire"].as_str().unwrap().starts_with("01")
            }) {
                real_motions += 1;
            }
        }
    }
    let (hits, motions, moves, _) = sim_knocked_player(200);
    eprintln!("hits: real {real_hits:?}\n      ours {hits:?}");
    eprintln!(
        "motion packets per move: real {:.2}, ours {:.2}",
        f64::from(real_motions) / f64::from(real_moves),
        motions as f64 / moves as f64
    );
    // The second blow comes after 11 ticks, the others after 19 to 21.
    assert!(hits.len() >= 6, "{hits:?}");
    for (real, ours) in real_hits.windows(2).zip(hits.windows(2)) {
        let (real, ours) = (real[1] - real[0], ours[1] - ours[0]);
        assert!((real - ours).abs() <= 2, "{real_hits:?} {hits:?}");
    }
    let real_share = f64::from(real_motions) / f64::from(real_moves);
    assert!((real_share - motions as f64 / moves as f64).abs() < 0.15);
}

fn trace3(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest/traces/1.21.11-mobs-ai3")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn mean_gap(ticks: &[i64]) -> f64 {
    let gaps: Vec<i64> = ticks
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|gap| *gap <= 6)
        .collect();
    gaps.iter().sum::<i64>() as f64 / gaps.len() as f64
}

#[test]
fn a_hunting_zombie_walks_and_syncs_like_the_real_one() {
    let real = trace("01_zombie_hunt.json");
    let track = real_track(&real, "minecraft:zombie");
    // Steady approach: from 10 blocks out to 3 blocks out.
    let at = |z: f64| track.iter().find(|t| t.2 <= z).unwrap().0;
    let real_speed = (10.0 - 3.0) / (at(3.0) - at(10.0)) as f64;
    let (sim, moves, motions) = sim_track(MobKind::Zombie, [0.5, 0.0, 12.5], [0.5, 0.0, 0.5], 200);
    let sim_at = |z: f64| sim.iter().find(|t| t.2 <= z).unwrap().0;
    let sim_speed = (10.0 - 3.0) / (sim_at(3.0) - sim_at(10.0)) as f64;
    eprintln!("zombie: real {real_speed:.4} b/tick, ours {sim_speed:.4}");
    assert!(
        (sim_speed / real_speed - 1.0).abs() < 0.05,
        "real {real_speed}, ours {sim_speed}"
    );
    let real_gap = mean_gap(&real_move_ticks(&real));
    let sim_gap = mean_gap(&moves);
    eprintln!("zombie sync gap: real {real_gap:.2}, ours {sim_gap:.2}");
    assert!((real_gap - sim_gap).abs() < 0.4, "{real_gap} vs {sim_gap}");
    // Velocity packets ride along with the moves on about 60 % of the real move ticks.
    let real_motion = real["ticks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| {
            t["packets"].as_array().is_some_and(|p| {
                p.iter().any(|p| p["type"] == "recv_set_entity_motion")
                    && p.iter().any(|p| p["type"] == "recv_move_entity")
            })
        })
        .count() as f64
        / real_move_ticks(&real).len() as f64;
    let sim_motion = motions as f64 / moves.len() as f64;
    eprintln!("zombie velocity packets per move tick: real {real_motion:.2}, ours {sim_motion:.2}");
    // Against a player who never moves our zombie stops at the player and stops sending;
    // the share is fitted with a knocked-back player in
    // `a_zombie_beside_a_knocked_back_player_cycles_like_the_recording`.
    assert!(real_motion > sim_motion);
    // The real zombie visibly stepped 24 ticks after its spawn packet (the client smooths moves).
    let first = sim.iter().find(|t| (t.2 - 12.5).abs() > 0.05).unwrap().0;
    eprintln!("zombie first step: real 24 ticks, ours {first}");
    assert!(
        (21..=28).contains(&first),
        "ours started after {first} ticks"
    );
}

#[test]
fn wandering_animals_walk_at_the_speed_of_the_real_ones() {
    let real = trace("02_animals_wander.json");
    for (kind, name) in [
        (MobKind::Cow, "minecraft:cow"),
        (MobKind::Pig, "minecraft:pig"),
        (MobKind::Sheep, "minecraft:sheep"),
        (MobKind::Chicken, "minecraft:chicken"),
    ] {
        let real_best = best_speed(&real_track(&real, name), 20);
        let (sim, _, _) = sim_track(kind, [0.5, 0.0, 6.0], [0.5, 0.0, 60.0], 1200);
        let sim_best = best_speed(&sim, 20);
        eprintln!("{name}: real best {real_best:.4}, ours {sim_best:.4}");
        assert!(
            (sim_best / real_best - 1.0).abs() < 0.12,
            "{name}: real {real_best}, ours {sim_best}"
        );
    }
}

/// A zombie shut in a stone ring with one door, the player outside it. Returns the tick the
/// door cell was cleared, if it was.
fn door_run(difficulty: Difficulty, door: u32) -> Option<usize> {
    let mut fx = Fixture::new();
    let ground = fx.surface() as i32;
    for x in -3i32..=3 {
        for z in -3i32..=3 {
            if x.abs() == 3 || z.abs() == 3 {
                for y in 0..3 {
                    fx.world.set_block(x, ground + y, z, 1);
                }
            }
        }
    }
    fx.world.set_block(0, ground, 3, door);
    fx.world.set_block(0, ground + 1, 3, door);
    let mut mobs = quiet();
    mobs.set_difficulty(difficulty);
    // Ten zombies: one in ten can break doors.
    for _ in 0..10 {
        mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
    }
    alert(&mut mobs);
    let players = [player([0.5, f64::from(ground), 8.5])];
    for tick in 0..700 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        for (cell, state) in out.blocks {
            fx.world.set_block(cell[0], cell[1], cell[2], state);
        }
        if fx.world.block(0, ground, 3) == Some(0) {
            return Some(tick);
        }
    }
    None
}

#[test]
fn a_zombie_breaks_a_wooden_door_only_on_hard() {
    let tick = door_run(Difficulty::Hard, 40).expect("a Hard zombie breaks the door");
    assert!(tick >= 200, "it takes a while: {tick}");
    assert!(door_run(Difficulty::Normal, 40).is_none());
    assert!(door_run(Difficulty::Hard, 41).is_none(), "iron holds");
}

fn trace_ticks(dir: &str, name: &str) -> Vec<serde_json::Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest/traces")
        .join(dir)
        .join(name);
    let trace: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    trace["ticks"].as_array().unwrap().clone()
}

/// (tick, value) of every data entry with `index` (a byte entry) the server sent.
fn real_bytes(ticks: &[serde_json::Value], index: u8) -> Vec<(i64, u8)> {
    let mut out = Vec::new();
    for tick in ticks {
        for p in tick["packets"].as_array().into_iter().flatten() {
            let wire = p["wire"].as_str().unwrap_or_default();
            if p["type"] != "recv_set_entity_data" {
                continue;
            }
            let bytes: Vec<u8> = (0..wire.len() / 2)
                .map(|i| u8::from_str_radix(&wire[i * 2..i * 2 + 2], 16).unwrap())
                .collect();
            // Entity id, then (index, serializer 0 = byte, value) until 0xff.
            let mut at = 1;
            while at + 2 < bytes.len() && bytes[at + 1] == 0 {
                if bytes[at] == index {
                    out.push((tick["tick"].as_i64().unwrap(), bytes[at + 2]));
                }
                at += 3;
            }
        }
    }
    out
}

/// (tick, value) of every byte entry with `index` in `payloads` of the given tick.
fn sent_bytes(payloads: &[Vec<u8>], index: u8, tick: i64, out: &mut Vec<(i64, u8)>) {
    for payload in payloads {
        if mako_protocol::packet::packet_id(payload).ok() != Some(SetEntityData::ID) {
            continue;
        }
        for entry in SetEntityData::decode(payload).unwrap().entries {
            if entry.index == index
                && let EntityDataValue::Byte(value) = entry.value
            {
                out.push((tick, value as u8));
            }
        }
    }
}

#[test]
fn a_skeleton_holds_draws_and_circles_like_the_real_one() {
    let real = trace_ticks("1.21.11-mobs-ai2", "01_skeleton_bow.json");
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Skeleton, [0.5, ground, 12.5], 180.0);
    let players = [player([0.5, ground, 0.5])];
    let (mut using, mut aggressive, mut arrows) = (Vec::new(), Vec::new(), Vec::new());
    let mut equipment = None;
    let mut track = Vec::new();
    for tick in 1..=200 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        sent_bytes(&out.broadcast, LIVING_FLAGS_INDEX, tick, &mut using);
        sent_bytes(&out.broadcast, MOB_FLAGS_INDEX, tick, &mut aggressive);
        for payload in &out.broadcast {
            match mako_protocol::packet::packet_id(payload) {
                Ok(SetEquipment::ID) => equipment = Some(payload.clone()),
                Ok(SpawnEntity::ID) => arrows.push(tick),
                _ => {}
            }
        }
        let mob = mobs.get(id).unwrap();
        track.push((tick, mob.position[0], mob.position[2]));
    }
    // The recorded packet after its entity id: main hand, one bow (item 894 there, the test
    // registry's own id here), no components.
    let payload = equipment.expect("the bow is shown");
    let bow = u8::try_from(fx.items.index("minecraft:bow").unwrap()).unwrap();
    assert!(bow < 0x80);
    assert_eq!(payload[payload.len() - 5..], [0, 1, bow, 0, 0]);
    let recorded = real
        .iter()
        .flat_map(|t| t["packets"].as_array().cloned().unwrap_or_default())
        .find(|p| p["type"] == "recv_set_equipment")
        .unwrap();
    assert!(recorded["wire"].as_str().unwrap().ends_with("0001fe060000"));
    let real_using: Vec<(i64, u8)> = real_bytes(&real, LIVING_FLAGS_INDEX)
        .into_iter()
        .filter(|(t, _)| *t <= 200)
        .collect();
    eprintln!("using: real {real_using:?}\n       ours {using:?}\narrows {arrows:?}");
    assert_eq!(using.len(), real_using.len());
    for (ours, theirs) in using.iter().zip(&real_using) {
        assert_eq!(ours.1, theirs.1);
        assert!((ours.0 - theirs.0).abs() <= 2, "{ours:?} {theirs:?}");
    }
    assert_eq!(aggressive.first().map(|a| a.1), Some(MOB_AGGRESSIVE as u8));
    assert_eq!(aggressive.len(), 1);
    assert_eq!(arrows.len(), 3);
    assert!((arrows[0] - 21).abs() <= 2 && (arrows[1] - arrows[0]) == 60);
    // It walks for a second, then circles at the recorded pace (0.097 blocks a tick).
    let speed = best_speed(&track[29..60], 5);
    assert!((speed / 0.097 - 1.0).abs() < 0.15, "{speed}");
}

#[test]
fn a_zombie_raises_its_arms_on_the_way_and_drops_them_at_the_first_hit() {
    let real = real_bytes(
        &trace_ticks("1.21.11-mobs-ai", "01_zombie_hunt.json"),
        MOB_FLAGS_INDEX,
    );
    let raised = real.iter().find(|r| r.1 == 4).unwrap().0;
    let dropped = real.iter().find(|r| r.1 == 0 && r.0 > raised).unwrap().0;
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Zombie, [0.5, ground, 12.5], 180.0);
    let players = [player([0.5, ground, 0.5])];
    let mut ours = Vec::new();
    let mut first_hit = 0;
    for tick in 1..=300 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        sent_bytes(&out.broadcast, MOB_FLAGS_INDEX, tick, &mut ours);
        if first_hit == 0 && !out.hits.is_empty() {
            first_hit = tick;
        }
    }
    eprintln!("arms: real up {raised} down {dropped}; ours {ours:?}, hit {first_hit}");
    assert_eq!(ours.len(), 2, "{ours:?}");
    assert!(ours[0].1 == 4 && (ours[0].0 - raised).abs() <= 5);
    assert_eq!(ours[1], (first_hit, 0));
}

#[test]
fn a_spider_climbs_a_wall_to_get_to_the_player() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    for x in -6..=6 {
        for y in 0..4 {
            fx.world.set_block(x, ground as i32 + y, 4, 1);
        }
    }
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
    alert(&mut mobs);
    let players = [player([0.5, ground, 9.5])];
    let (mut highest, mut flags) = (ground, Vec::new());
    for tick in 0..200 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        sent_bytes(&out.broadcast, SPIDER_FLAGS_INDEX, tick, &mut flags);
        highest = highest.max(mobs.get(id).unwrap().position[1]);
    }
    assert!(highest >= ground + 4.0, "{highest}");
    assert!(mobs.get(id).unwrap().position[2] > 5.0, "over the wall");
    assert_eq!(flags.first().map(|f| f.1), Some(1));
    assert_eq!(flags.last().map(|f| f.1), Some(0));
}

#[test]
fn a_spider_leaps_from_a_few_blocks_and_bites_only_up_close() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 8.5])];
    let mut highest = ground;
    for _ in 0..200 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        let mob = mobs.get(id).unwrap();
        highest = highest.max(mob.position[1]);
        if !out.hits.is_empty() {
            assert!((players[0].position[2] - mob.position[2]).abs() < 1.83);
        }
    }
    assert!(highest > ground + 0.5, "it leapt: {highest}");
}

#[test]
fn a_spider_leaves_you_alone_in_the_light_until_hit() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 8.5])];
    let mut out = MobOutput::default();
    for _ in 0..100 {
        fx.tick(&mut mobs, &players, 6_000, &mut out);
    }
    assert_eq!(mobs.list[0].target, None, "daylight");
    let mut close = attacker(100);
    close.position = mobs.get(id).unwrap().position;
    let (hit, _) = mobs.player_attack(id, close, 1.0, 4.0, &fx.items);
    assert!(hit);
    for _ in 0..40 {
        fx.tick(&mut mobs, &players, 6_000, &mut out);
    }
    assert_eq!(mobs.list[0].target, Some(1));
}

#[test]
fn a_zombie_forgets_a_player_it_cannot_see_after_three_seconds() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 20.5])];
    let mut out = MobOutput::default();
    for _ in 0..40 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert_eq!(mobs.list[0].target, Some(1));
    let [x, _, z] = mobs.list[0].position.map(|v| v.floor() as i32);
    // A closed box round the zombie.
    for dx in -2i32..=2 {
        for dz in -2i32..=2 {
            if dx.abs() == 2 || dz.abs() == 2 {
                for y in 0..3 {
                    fx.world.set_block(x + dx, ground as i32 + y, z + dz, 1);
                }
            }
        }
    }
    for _ in 0..40 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert_eq!(mobs.list[0].target, Some(1), "still after it");
    for _ in 0..40 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert_eq!(mobs.list[0].target, None);
}
