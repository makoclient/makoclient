//! Armour wears by what hits the player. `armour.json` has what the pieces lost on the real server.

use mako_protocol::v774::hud::clientbound::DamageEvent;

use super::super::super::super::mobs::{DAMAGE_MOB_ATTACK, MobOutput, PlayerHit};
use super::*;

const ARMOUR: &str =
    include_str!("../../../../../../mako-difftest/traces/1.21.11-server-wear/armour.json");
/// Head, chest, legs and feet in the player's own menu.
const WORN: [usize; 4] = [5, 6, 7, 8];
const PIECES: [&str; 4] = ["helmet", "chestplate", "leggings", "boots"];
/// What everybody hears when all armour breaks at once: feet, legs, chest and head, then the hurt,
/// for which 0 stands.
const BROKEN_THEN_HURT: [i8; 5] = [52, 51, 50, 49, 0];
const IN_FIRE: i32 = 21;

fn armour() -> Value {
    serde_json::from_str(ARMOUR).unwrap()
}

/// All pieces of the materials that were tried.
pub(super) fn pieces() -> impl Iterator<Item = String> {
    let materials = ["leather", "iron", "diamond", "netherite"].into_iter();
    materials.flat_map(|material| PIECES.map(|piece| format!("{material}_{piece}")))
}

impl Scene {
    /// Hurts the player as a mob does, with the damage before armour.
    fn hurt(&mut self, amount: f32, damage_type: i32) {
        let hit = PlayerHit {
            entity_id: self.who,
            amount,
            from: [3.0, -60.0, 3.0],
            attacker: None,
            damage_type,
            knockback: 0.0,
        };
        let out = MobOutput {
            hits: vec![hit],
            ..Default::default()
        };
        self.server.state.apply_mob_output(out);
    }

    fn dress(&mut self, material: &str) {
        let names = PIECES.map(|piece| format!("{material}_{piece}"));
        let stacks: Vec<_> = WORN
            .iter()
            .zip(&names)
            .map(|(&slot, name)| (slot, name.as_str(), 0))
            .collect();
        self.put(&stacks);
    }
}

#[test]
fn armour_wears_by_the_strength_of_the_hit() {
    let tables = tables();
    let armour = armour();
    let mut wrong = Wrong::default();
    for row in armour["armour"].as_array().unwrap() {
        let (material, amount) = (row[0].as_str().unwrap(), row[1].as_f64().unwrap());
        let scene: Value = serde_json::from_str(SCENE).unwrap();
        let mut scene = Scene::new(&scene, &tables);
        scene.dress(material);
        scene.hurt(amount as f32, DAMAGE_MOB_ATTACK);
        assert!(!scene.server.session(PROBE).vitals().dead);
        let lost = WORN.map(|slot| scene.lost(slot));
        let real = [2, 3, 4, 5].map(|at| Some(whole(&row[at])));
        wrong.unless_same(&format!("{material} against {amount}"), lost, real);
    }
    wrong.end();
}

/// While a player cannot be hurt again, a stronger hit counts for what it is stronger by.
#[test]
fn a_second_hit_wears_armour_by_the_difference() {
    let tables = tables();
    let armour = armour();
    let mut wrong = Wrong::default();
    for row in armour["armour_twice"].as_array().unwrap() {
        let scene: Value = serde_json::from_str(SCENE).unwrap();
        let mut scene = Scene::new(&scene, &tables);
        scene.dress("iron");
        for (hit, cost) in [(0, 2), (1, 3)] {
            scene.hurt(row[hit].as_f64().unwrap() as f32, DAMAGE_MOB_ATTACK);
            let real = [Some(whole(&row[cost])); 4];
            let lost = WORN.map(|slot| scene.lost(slot));
            wrong.unless_same(&format!("{row}, hit {hit}"), lost, real);
            scene.tick();
        }
    }
    wrong.end();
}

/// When the player can be hurt again, nothing is left of the hits before.
#[test]
fn a_pause_makes_a_weak_hit_count_again() {
    let tables = tables();
    let scene: Value = serde_json::from_str(SCENE).unwrap();
    let mut scene = Scene::new(&scene, &tables);
    scene.dress("iron");
    let mut lost = 0;
    for (amount, pause, cost) in [(16.0, 12, 4), (4.0, 1, 1), (12.0, 0, 2)] {
        scene.hurt(amount, DAMAGE_MOB_ATTACK);
        lost += cost;
        let pieces = WORN.map(|slot| scene.lost(slot));
        assert_eq!(pieces, [Some(lost); 4], "after the hit of {amount}");
        (0..pause).for_each(|_| drop(scene.tick()));
    }
}

#[test]
fn armour_wears_only_by_what_it_protects_from() {
    let tables = tables();
    let armour = armour();
    let mut wrong = Wrong::default();
    for (kind, wears) in armour["hurts"].as_object().unwrap() {
        let scene: Value = serde_json::from_str(SCENE).unwrap();
        let mut scene = Scene::new(&scene, &tables);
        scene.dress("iron");
        scene.hurt(8.0, kind.parse().unwrap());
        let real = [Some(if wears.as_bool().unwrap() { 2 } else { 0 }); 4];
        let lost = WORN.map(|slot| scene.lost(slot));
        wrong.unless_same(&format!("the damage type {kind}"), lost, real);
    }
    wrong.end();
}

/// Each time the fire under the player hurts, every piece loses a point, but netherite none. To
/// burn on afterwards costs nothing. The watcher stands in the same fire and is hurt too.
#[test]
fn fire_wears_all_armour_but_netherite() {
    for (material, cost) in [("iron", 1), ("netherite", 0)] {
        let scene: Value = serde_json::from_str(SCENE).unwrap();
        let mut scene = Scene::new(&scene, &tables());
        scene.dress(material);
        let feet = BlockPos { x: 0, ..AT };
        scene.server.state.set_block(feet, FIRE);
        let mut burnt = 0;
        for tick in 0..60 {
            if tick == 25 {
                scene.server.state.set_block(feet, 0);
            }
            let [own, _] = scene.sent();
            let hurt = own.iter().filter_map(|p| DamageEvent::decode(p).ok());
            let burns =
                |hurt: &DamageEvent| hurt.entity_id == scene.who && hurt.source_type_id == IN_FIRE;
            burnt += hurt.filter(burns).count();
        }
        assert!(burnt > 0);
        let real = [Some(i32::try_from(burnt).unwrap() * cost); 4];
        let lost = WORN.map(|slot| scene.lost(slot));
        assert_eq!(lost, real, "{material}, hurt {burnt} times");
    }
}

/// The pieces break before anybody hears of the hurt, and still protect from it.
#[test]
fn armour_breaks_with_its_last_hit() {
    let tables = tables();
    let armour = armour();
    let scene: Value = serde_json::from_str(SCENE).unwrap();
    let mut scene = Scene::new(&scene, &tables);
    scene.put(&[
        (WORN[0], "iron_helmet", LASTS - 1),
        (WORN[1], "iron_chestplate", LASTS - 1),
        (WORN[2], "iron_leggings", LASTS - 1),
        (WORN[3], "iron_boots", LASTS - 1),
    ]);
    scene.tick();
    let before = scene.server.session(PROBE).vitals().health;
    scene.hurt(4.0, DAMAGE_MOB_ATTACK);
    let sent = scene.sent();
    for (sent, name) in sent.iter().zip(["Probe", "Watcher"]) {
        let order: Vec<i8> = sent
            .iter()
            .filter_map(|payload| match packet_id(payload).unwrap() {
                DamageEvent::ID => Some(0),
                EntityEvent::ID => EntityEvent::decode(payload).ok().map(|event| event.status),
                _ => None,
            })
            .collect();
        assert_eq!(order, BROKEN_THEN_HURT, "{name}");
    }
    assert_eq!(WORN.map(|slot| scene.lost(slot)), [None; 4]);
    let lost = before - scene.server.session(PROBE).vitals().health;
    let real = armour["armour_last_hit"].as_f64().unwrap() as f32;
    assert!((lost - real).abs() < 1e-3, "{lost} instead of {real}");
}

/// Elytra are worn on the chest and do not wear by being hit.
#[test]
fn elytra_do_not_wear_by_a_hit() {
    let tables = tables();
    let scene: Value = serde_json::from_str(SCENE).unwrap();
    let mut scene = Scene::new(&scene, &tables);
    scene.put(&[(WORN[1], "elytra", 0), (WORN[0], "iron_helmet", 0)]);
    scene.hurt(8.0, DAMAGE_MOB_ATTACK);
    assert_eq!(scene.lost(WORN[1]), Some(0));
    assert_eq!(scene.lost(WORN[0]), Some(2));
}
