use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::{EntityEvent, RemoveEntities, SetEntityMotion};
use mako_protocol::v774::hud::clientbound::{DamageEvent, Sound};
use mako_protocol::v774::metadata::clientbound::SetEntityData;

use super::super::combat::attack_damage;
use super::*;

#[test]
fn weapons_and_charge_scale_the_damage() {
    assert_eq!(weapon(None), (1.0, 4.0));
    assert_eq!(weapon(Some("minecraft:diamond_sword")), (7.0, 1.6));
    assert_eq!(weapon(Some("minecraft:stone_axe")), (9.0, 0.8));
    assert_eq!(weapon(Some("minecraft:iron_pickaxe")), (4.0, 1.2));
    assert_eq!(weapon(Some("minecraft:dirt")), (1.0, 4.0));
    // Fully charged after the weapon period, a critical hit 1.5 times.
    assert_eq!(attack_damage(7.0, 1.6, 40, false, false), 7.0);
    assert_eq!(attack_damage(7.0, 1.6, 40, true, false), 10.5);
    assert_eq!(
        attack_damage(7.0, 1.6, 40, true, true),
        7.0,
        "no crit while sprinting"
    );
    // A swing right after the last one does a fifth of the damage.
    let weak = attack_damage(7.0, 1.6, 0, false, false);
    assert!((weak - 7.0 * (0.2 + 0.8 * (0.5f32 / 12.5).powi(2))).abs() < 1.0e-5);
}

#[test]
fn a_hit_sends_a_damage_event_new_health_and_knockback() {
    let fx = Fixture::new();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, 70.0, 0.5], 0.0);
    mobs.list[0].on_ground = true;
    let (applied, out) = mobs.player_attack(id, attacker(100), 4.0, 1.6, &fx.items);
    assert!(applied);
    assert_eq!(
        ids(&out.broadcast),
        vec![
            DamageEvent::ID,
            Sound::ID,
            SetEntityData::ID,
            SetEntityMotion::ID
        ]
    );
    let event = DamageEvent::decode(&out.broadcast[0]).unwrap();
    assert_eq!(event.entity_id, id);
    assert_eq!(event.source_type_id, DAMAGE_PLAYER_ATTACK);
    assert_eq!(event.source_cause_id, Some(1));
    let mob = mobs.get(id).unwrap();
    // The real zombie loses 3.936 by a blow of 4 (`1.21.11-mob-gear-2/e_armour`).
    assert_eq!(mob.health, 16.064);
    // Pushed away from the attacker (who stands at -z): +z, up 0.4.
    assert!((mob.velocity[2] - 0.4).abs() < 1.0e-9, "{:?}", mob.velocity);
    assert!((mob.velocity[1] - 0.4).abs() < 1.0e-9);
    // A second hit inside the invulnerability window does nothing.
    let (second, _) = mobs.player_attack(id, attacker(100), 4.0, 1.6, &fx.items);
    assert!(!second);
    assert_eq!(mobs.get(id).unwrap().health, 16.064);
}

#[test]
fn a_kill_follows_the_real_servers_packet_order_and_drops_loot_and_experience() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let mut swing = attacker(100);
    swing.position[1] = ground;
    let (applied, out) = mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
    assert!(applied);
    // Real server (`1.21.11-entity-state`, hurt; sound from `mobs-ai2`): damage event, the
    // death sound, entity event 3, then the pose and health data.
    assert_eq!(
        ids(&out.broadcast)[..4],
        [
            DamageEvent::ID,
            Sound::ID,
            EntityEvent::ID,
            SetEntityData::ID
        ]
    );
    let event = EntityEvent::decode(&out.broadcast[2]).unwrap();
    assert_eq!((event.entity_id, event.status), (id, 3));
    // The real data packet for the dying zombie: index 6 pose serializer 0x14 value 7,
    // index 9 float 0.
    let mut want = Vec::new();
    mako_protocol::codec::write_var_int(&mut want, SetEntityData::ID);
    mako_protocol::codec::write_var_int(&mut want, id);
    want.extend([6, 0x14, 7, 9, 3, 0, 0, 0, 0, 0xff]);
    assert_eq!(out.broadcast[3], want);
    assert!(mobs.get(id).unwrap().is_dead());
    assert!(
        out.drops.iter().all(|drop| drop.stack.count > 0),
        "loot is real stacks"
    );
    assert_eq!(mobs.orb_count(), 1, "one orb of experience");
    // Twenty ticks later: the poof event, then removal.
    let players = [player([0.5, ground, 20.0])];
    let mut later = MobOutput::default();
    for _ in 0..25 {
        fx.tick(&mut mobs, &players, 6000, &mut later);
    }
    let seen = ids(&later.broadcast);
    let poof = seen.iter().position(|id| *id == EntityEvent::ID).unwrap();
    let removal = seen
        .iter()
        .position(|id| *id == RemoveEntities::ID)
        .unwrap();
    assert!(poof < removal);
    assert!(mobs.get(id).is_none());
}

#[test]
fn a_sprinting_hit_knocks_back_further() {
    let fx = Fixture::new();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Cow, [0.5, 70.0, 0.5], 0.0);
    let mut sprint = attacker(100);
    sprint.sprinting = true;
    mobs.player_attack(id, sprint, 4.0, 1.6, &fx.items);
    let mob = mobs.get(id).unwrap();
    assert!((mob.velocity[2] - 0.9).abs() < 1.0e-9, "{:?}", mob.velocity);
}

#[test]
fn a_hit_cow_runs_at_the_real_panic_pace_and_stops_after_the_last_hit() {
    let real = trace("04_hit_and_panic.json");
    let track = real_track(&real, "minecraft:cow");
    let leg = |track: &[(i64, f64, f64)], from: i64, to: i64| {
        let a = track.iter().find(|t| t.0 >= from).unwrap();
        let b = track.iter().find(|t| t.0 >= to).unwrap();
        (b.1 - a.1).hypot(b.2 - a.2) / (b.0 - a.0) as f64
    };
    // Hit on ticks 21 and 61: ran 30-60, ran again 65-105, still by tick 115.
    let (real_a, real_b, real_rest) = (
        leg(&track, 35, 60),
        leg(&track, 65, 105),
        leg(&track, 111, 121),
    );

    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 4.5], 0.0);
    mobs.list[0].goal = Goal::Idle { ticks: 10_000 };
    let players = [player([0.5, ground, 0.5])];
    let mut sim = Vec::new();
    for tick in 0..130 {
        if tick == 20 || tick == 60 {
            // The real run used a damage command with no reach; stand just behind the cow.
            let behind = mobs.get(id).unwrap().position;
            let swing = Attacker {
                entity_id: 1,
                position: [behind[0], ground, behind[2] - 1.0],
                yaw: 0.0,
                sprinting: false,
                falling: false,
                since_last_attack: 100,
                looting: 0,
            };
            mobs.player_attack(id, swing, 3.0, 4.0, &fx.items);
        }
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 6000, &mut out);
        let mob = mobs.get(id).unwrap();
        sim.push((tick, mob.position[0], mob.position[2]));
    }
    let (sim_a, sim_b, sim_rest) = (leg(&sim, 34, 59), leg(&sim, 64, 104), leg(&sim, 110, 120));
    eprintln!(
        "cow panic: real {real_a:.3} {real_b:.3} {real_rest:.3}; ours {sim_a:.3} {sim_b:.3} {sim_rest:.3}"
    );
    assert!((sim_a / real_a - 1.0).abs() < 0.2, "first run");
    assert!((sim_b / real_b - 1.0).abs() < 0.2, "second run");
    assert!(sim_rest < 0.03 && real_rest < 0.03, "still afterwards");
}

#[test]
fn armour_follows_the_wiki_formula() {
    // Full iron (15 points) against 10 damage: 40 % off.
    let iron: f32 = [
        "iron_helmet",
        "iron_chestplate",
        "iron_leggings",
        "iron_boots",
    ]
    .iter()
    .map(|n| armour_piece(n).0)
    .sum();
    assert_eq!(iron, 15.0);
    assert!((armour_reduction(10.0, iron, 0.0) - 6.0).abs() < 1e-5);
    // Full diamond (20 points, toughness 8) against 4 damage: 19/25 off.
    let diamond: (f32, f32) = ["helmet", "chestplate", "leggings", "boots"]
        .iter()
        .map(|p| armour_piece(&format!("minecraft:diamond_{p}")))
        .fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert_eq!(diamond, (20.0, 8.0));
    assert!((armour_reduction(4.0, diamond.0, diamond.1) - 0.96).abs() < 1e-5);
    assert_eq!(armour_reduction(5.0, 0.0, 0.0), 5.0);
    assert!(armour_applies(DAMAGE_MOB_ATTACK) && !armour_applies(DAMAGE_FALL));
}

#[test]
fn difficulty_scales_damage_and_peaceful_clears_monsters() {
    assert_eq!(Difficulty::Easy.scale(3.0), 2.5);
    assert_eq!(Difficulty::Easy.scale(1.0), 1.0);
    assert_eq!(Difficulty::Normal.scale(3.0), 3.0);
    assert_eq!(Difficulty::Hard.scale(3.0), 4.5);
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.set_difficulty(Difficulty::Peaceful);
    mobs.spawn(MobKind::Zombie, [4.5, ground, 0.5], 0.0);
    let (cow, _) = mobs.spawn(MobKind::Cow, [-4.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 0.5])];
    let mut out = MobOutput::default();
    fx.tick(&mut mobs, &players, 18_000, &mut out);
    assert_eq!(mobs.len(), 1, "the zombie is gone");
    assert!(mobs.get(cow).is_some(), "animals stay");
}

#[test]
fn a_melee_hit_pushes_the_player_as_the_zombie_recording_shows() {
    // Recorded: zombie at z 2.09, player at 0.5 on the ground, strength 0.4.
    let kb = hit_knockback([0.0, -1.0], 0.4, true);
    assert!(kb[0].abs() < 1e-9);
    assert!((kb[1] - 0.275_16).abs() < 2e-4, "{kb:?}");
    assert!((kb[2] + 0.2184).abs() < 1e-4, "{kb:?}");
}

#[test]
fn hitting_one_zombie_brings_the_others() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (hit, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    mobs.spawn(MobKind::Zombie, [20.5, ground, 0.5], 0.0);
    mobs.spawn(MobKind::Skeleton, [8.5, ground, 0.5], 0.0);
    mobs.spawn(MobKind::Zombie, [50.5, ground, 0.5], 0.0);
    let mut close = attacker(100);
    close.position = [0.5, ground, 2.5];
    assert!(mobs.player_attack(hit, close, 1.0, 4.0, &fx.items).0);
    let targets: Vec<bool> = mobs.iter().map(|m| m.target.is_some()).collect();
    assert_eq!(targets, [true, true, false, false]);
}
