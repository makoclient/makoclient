use mako_protocol::packet::Packet;
use mako_protocol::v774::hud::clientbound::TakeItemEntity;

use super::*;
use crate::v774::save::{MAX_SAVED_ORBS, SavedOrbV774};

#[test]
fn a_death_orb_carries_the_points() {
    let mut mobs = quiet();
    let packets = mobs.spawn_orb([0.5, 64.0, 0.5], 42);
    assert_eq!(packets.len(), 2, "spawn and value data");
    assert_eq!(mobs.orb_count(), 1);
    assert!(mobs.spawn_orb([0.5, 64.0, 0.5], 0).is_empty());
}

#[test]
fn orbs_fly_to_the_player_and_give_experience() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    let mut swing = attacker(100);
    swing.position[1] = ground;
    mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
    assert_eq!(mobs.orb_count(), 1);
    let players = [player([4.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..80 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    assert_eq!(out.experience, vec![(1, 5)], "a zombie is worth 5 points");
    assert_eq!(mobs.orb_count(), 0);
    assert!(ids(&out.broadcast).contains(&TakeItemEntity::ID));
}

#[test]
fn the_oldest_orbs_are_left_out_when_there_are_too_many() {
    let items = Fixture::new().items;
    let saved: Vec<SavedOrbV774> = (1..=MAX_SAVED_ORBS as u32 + 1)
        .rev()
        .map(|age| SavedOrbV774 {
            position: [0.5, 64.0, 0.5],
            velocity: [0.01, -0.02, 0.03],
            value: 3,
            age,
        })
        .collect();
    let mut mobs = quiet();
    mobs.restore_orbs(&saved);
    assert_eq!(mobs.to_saved(&items).orbs, saved[1..]);
}
