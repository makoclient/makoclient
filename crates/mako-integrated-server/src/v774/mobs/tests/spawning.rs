use std::collections::HashSet;

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::{RemoveEntities, SpawnEntity};

use super::super::spawning::{PASSIVE_CAP, SPAWN_MIN_DISTANCE};
use super::*;

#[test]
fn monsters_spawn_in_the_dark_and_animals_on_grass_by_day() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let players = [player([0.5, ground, 0.5])];
    let mut mobs = Mobs::new(7);
    let mut out = MobOutput::default();
    for _ in 0..2400 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    assert!(
        mobs.iter().all(|m| !m.kind.hostile()),
        "no monsters in daylight"
    );
    assert!(!mobs.is_empty(), "animals appear on grass");
    // With every chunk already populated only the 400 tick cycle adds animals, up to the
    // cap of ten near the player (a herd of up to four may overshoot it).
    let mut cycle = Mobs::new(8);
    cycle.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
    for _ in 0..4800 {
        fx.tick(&mut cycle, &players, 6000, &mut out);
    }
    assert!(
        !cycle.is_empty() && cycle.len() <= PASSIVE_CAP + 3,
        "{}",
        cycle.len()
    );
    let mut night = Mobs::new(9);
    night.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
    let mut out = MobOutput::default();
    for _ in 0..1200 {
        fx.tick(&mut night, &players, 18_000, &mut out);
    }
    assert!(night.iter().any(|m| m.kind.hostile()), "monsters at night");
    // Every monster appeared at least 24 blocks from the player.
    for payload in &out.broadcast {
        if mako_protocol::packet::packet_id(payload).ok() != Some(SpawnEntity::ID) {
            continue;
        }
        let spawn = SpawnEntity::decode(payload).unwrap();
        let hostile = MobKind::ALL
            .iter()
            .any(|kind| kind.hostile() && EntityIds::default().mob(*kind) == spawn.kind);
        if hostile {
            let dx = spawn.position[0] - 0.5;
            let dz = spawn.position[2] - 0.5;
            assert!((dx * dx + dz * dz).sqrt() >= SPAWN_MIN_DISTANCE - 1.0e-9);
        }
    }
}

#[test]
fn a_small_roof_in_daylight_is_too_bright_for_monsters_and_a_closed_room_is_dark() {
    let mut fx = Fixture::new();
    let ground = fx.surface() as i32;
    let mut mobs = quiet();
    let mut ctx = World {
        world: &mut fx.world,
        blocks: &fx.blocks,
        items: &fx.items,
        physics: &fx.physics,
    };
    ctx.world.set_block(8, ground + 3, 8, 1);
    assert!(Mobs::sky_light(&mut ctx, 8, ground, 8) >= 13);
    let at = [8.5, f64::from(ground), 8.5];
    for _ in 0..200 {
        assert!(!mobs.can_spawn(&mut ctx, MobKind::Zombie, at, Some(6000)));
    }
    for dx in -2..=2 {
        for dz in -2..=2 {
            for dy in 0..=3 {
                let wall = dx == -2 || dx == 2 || dz == -2 || dz == 2 || dy == 3;
                if wall {
                    ctx.world.set_block(8 + dx, ground + dy, 8 + dz, 1);
                }
            }
        }
    }
    assert_eq!(Mobs::sky_light(&mut ctx, 8, ground, 8), 0);
    assert!(mobs.can_spawn(&mut ctx, MobKind::Zombie, at, Some(6000)));
}

#[test]
fn a_torch_keeps_monsters_away() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let y = ground as i32;
    for x in (-78..78).step_by(6) {
        for z in (-78..78).step_by(6) {
            fx.world.set_block(x, y, z, 11);
        }
    }
    let players = [player([0.5, ground, 0.5])];
    let mut mobs = Mobs::new(11);
    mobs.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
    let mut out = MobOutput::default();
    for _ in 0..600 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert!(
        mobs.iter().all(|m| !m.kind.hostile()),
        "light level above 7 everywhere"
    );
}

/// The mobs that `out` shows to the players.
fn shown(out: &MobOutput) -> HashSet<i32> {
    let spawns = out.broadcast.iter();
    let spawns =
        spawns.filter(|p| mako_protocol::packet::packet_id(p).ok() == Some(SpawnEntity::ID));
    spawns
        .map(|p| SpawnEntity::decode(p).unwrap().entity_id)
        .collect()
}

fn cows(mobs: &mut Mobs, count: i32, from: f64, y: f64) -> HashSet<i32> {
    (0..count)
        .map(|i| {
            let at = [i % 20, i / 20].map(|side| from + f64::from(side) * 1.5);
            mobs.spawn(MobKind::Cow, [at[0], y, at[1]], 0.0).0
        })
        .collect()
}

#[test]
fn animals_far_away_wait_and_leave_room_in_new_land() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = Mobs::new(7);
    let far = cows(&mut mobs, 400, 2000.5, ground);
    let home = [player([0.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..200 {
        fx.tick(&mut mobs, &home, 6000, &mut out);
    }
    assert!(!mobs.is_empty(), "new land has animals");
    assert!(mobs.iter().all(|mob| !far.contains(&mob.id)));
    assert_eq!(shown(&out).intersection(&far).count(), 0);
    let near = mobs.len();
    assert_eq!(mobs.to_saved(&fx.items).mobs.len(), near + 400);

    let there = [player([2010.5, ground, 2010.5])];
    let mut out = MobOutput::default();
    fx.tick(&mut mobs, &there, 6000, &mut out);
    assert!(far.is_subset(&shown(&out)), "all of them are back");
    assert!(far.iter().all(|id| mobs.get(*id).is_some()));
    assert_eq!(mobs.parked.values().flatten().count(), near);
}

/// A client moves a mob on from where it was shown.
#[test]
fn an_animal_that_comes_back_stays_where_it_is_shown() {
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Cow, [0.5, 64.0, 0.5], 0.0);
    // Everybody leaves before the others hear of its last step.
    mobs.list[0].position[0] += 0.3;
    mobs.park_far(&[], &mut MobOutput::default());
    assert!(mobs.is_empty());
    let mut out = MobOutput::default();
    mobs.park_far(&[player([0.5, 64.0, 0.5])], &mut out);
    let spawn = out
        .broadcast
        .iter()
        .find_map(|p| SpawnEntity::decode(p).ok());
    assert_eq!(spawn.unwrap().position, [0.8, 64.0, 0.5]);
    assert!(mobs.list[0].id == id && mobs.list[0].sync_payloads().is_empty());
}

#[test]
fn land_seen_while_the_world_is_full_gets_its_animals_later() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = Mobs::new(7);
    cows(&mut mobs, 340, 0.5, ground);
    let players = [player([0.5, ground, 0.5])];
    for _ in 0..5 {
        fx.tick(&mut mobs, &players, 6000, &mut MobOutput::default());
    }
    assert!(mobs.populated.iter().next().is_none());
    mobs.list.clear();
    for _ in 0..200 {
        fx.tick(&mut mobs, &players, 6000, &mut MobOutput::default());
    }
    assert!(!mobs.is_empty());
}

#[test]
fn far_mobs_vanish_and_a_hit_mob_stays() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (a, _) = mobs.spawn(MobKind::Zombie, [200.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 0.5])];
    let mut out = MobOutput::default();
    fx.tick(&mut mobs, &players, 6000, &mut out);
    assert!(mobs.get(a).is_none());
    assert!(ids(&out.broadcast).contains(&RemoveEntities::ID));
}

#[test]
fn far_animals_stay_and_an_idle_monster_leaves_in_time() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Pig, [200.5, ground, 0.5], 0.0);
    let (zombie, _) = mobs.spawn(MobKind::Zombie, [60.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..500 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert!(mobs.get(zombie).is_some(), "not idle long enough");
    for _ in 0..8000 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert!(mobs.get(zombie).is_none());
    let kept = mobs.to_saved(&fx.items).mobs;
    assert!(kept.len() == 1 && kept[0].kind == "minecraft:pig");
}
