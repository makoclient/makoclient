use mako_integrated_server::{SavedMob, SavedMobs};
use mako_physics::Player;
use mako_world::{BlockState, Column, ColumnPos, World};

use super::testing::{FLOOR, flat};
use super::*;
use crate::survival::Mode;

const NIGHT: u64 = 18_000;
const NOON: u64 = 6_000;

struct Rig {
    world: World,
    player: Player,
    survival: Survival,
    mobs: Mobs,
    changed: Vec<[i32; 3]>,
}

impl Rig {
    fn new(world: World, time: u64) -> Self {
        Self::with_mode(world, time, Mode::Survival)
    }

    fn with_mode(world: World, time: u64, mode: Mode) -> Self {
        Self {
            world,
            player: Player::new(8.5, 64.0, 8.5, 0.0, 0.0),
            survival: Survival::new(mode, [8.5, 64.0, 8.5], Some(time)),
            mobs: Mobs::seeded(Rng::new(21)),
            changed: Vec::new(),
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.mobs.tick(
                &mut self.world,
                &mut self.player,
                &mut self.survival,
                &mut self.changed,
            );
        }
    }

    fn add(&mut self, species: Species, x: f64, y: f64, z: f64) -> i32 {
        self.mobs.add(species, [x, y, z]).expect("room for a mob")
    }

    fn mob(&self, id: i32) -> &Mob {
        self.mobs.list.iter().find(|m| m.id == id).expect("mob")
    }
}

fn wet_pool() -> World {
    let mut world = flat(1);
    for x in -16..32 {
        for z in -16..32 {
            world.set_block(x, 63, z, BlockState::AIR);
            world.set_block(x, 44, z, BlockState::new(1, 0));
            for y in 45..=62 {
                world.set_block(x, y, z, BlockState::new(9, 0));
            }
        }
    }
    world
}

#[test]
fn peaceful_difficulty_removes_hostiles_and_spawns_none() {
    let mut rig = Rig::new(flat(3), NIGHT);
    let zombie = rig.add(Species::Zombie, 30.5, 64.0, 8.5);
    rig.mobs.set_difficulty(0);
    rig.run(2);
    assert!(rig.mobs.list.iter().all(|m| m.id != zombie));
    rig.run(600);
    assert_eq!(rig.mobs.count(Category::Monster), 0);
    rig.mobs.set_difficulty(1);
    rig.run(600);
    assert!(rig.mobs.count(Category::Monster) > 0);
}

#[test]
fn peaceful_difficulty_keeps_the_animals() {
    let mut rig = Rig::new(flat(1), NOON);
    let cow = rig.add(Species::Cow, 4.5, 64.0, 4.5);
    rig.mobs.set_difficulty(0);
    rig.run(100);
    assert!(rig.mobs.list.iter().any(|m| m.id == cow));
}

#[test]
fn the_hostile_cap_follows_the_loaded_area() {
    let mut rig = Rig::new(flat(1), NIGHT);
    rig.run(1200);
    let limit = cap(Category::Monster.base_cap(), 9);
    assert_eq!(limit, 2);
    assert!(rig.mobs.count(Category::Monster) <= limit + 1);
}

#[test]
fn hostiles_also_spawn_next_to_a_creative_player() {
    let mut rig = Rig::with_mode(flat(3), NIGHT, Mode::Creative);
    rig.run(600);
    assert!(rig.mobs.count(Category::Monster) > 0);
    assert_eq!(rig.survival.vitals().health(), 20.0);
}

#[test]
fn hostiles_near_the_player_never_wear_away() {
    let mut rig = Rig::with_mode(flat(3), NIGHT, Mode::Creative);
    let spider = rig.add(Species::Spider, 20.5, 64.0, 8.5);
    rig.run(3000);
    assert!(rig.mobs.list.iter().any(|m| m.id == spider));
}

#[test]
fn animals_in_unloaded_chunks_wait_and_come_back_with_their_chunk() {
    let mut rig = Rig::new(flat(9), NOON);
    let cow = rig.add(Species::Cow, 100.5, 64.0, 8.5);
    let zombie = rig.add(Species::Zombie, 100.5, 64.0, 9.5);
    rig.run(2);
    assert!(rig.world.entities.get(cow).is_some());
    let pos = ColumnPos { x: 6, z: 0 };
    let column = rig.world.remove_column(pos).expect("column");
    rig.run(25);
    assert!(rig.mobs.list.iter().all(|m| m.id != cow && m.id != zombie));
    assert!(rig.world.entities.get(cow).is_none());
    assert_eq!(rig.mobs.saved([0.0; 3]).mobs.len(), 1);
    rig.world.insert_column(pos, column);
    rig.mobs.populate(&rig.world, (6, 0));
    assert!(rig.mobs.list.iter().any(|m| m.id == cow));
    assert_eq!(rig.mobs.parked_total, 0);
    rig.run(2);
    assert!(rig.world.entities.get(cow).is_some());
}

#[test]
fn walking_into_new_land_still_finds_animals_after_a_big_area_was_populated() {
    let mut rig = Rig::new(flat(9), NOON);
    for cz in -9..=9 {
        for cx in -9..=9 {
            rig.mobs.populate(&rig.world, (cx, cz));
        }
    }
    let before = rig.mobs.len();
    assert!(before > 30);
    let mut far = World::new();
    for cz in 10..=19 {
        for cx in -9..=9 {
            far.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
        }
    }
    for x in -144..144 {
        for z in 160..320 {
            far.set_block(x, FLOOR, z, BlockState::new(2, 0));
        }
    }
    for cz in 10..=19 {
        for cx in -9..=9 {
            rig.mobs.populate(&far, (cx, cz));
        }
    }
    assert!(rig.mobs.len() > before);
}

#[test]
fn baby_animals_grow_up_and_their_entity_follows() {
    let mut rig = Rig::new(flat(1), NOON);
    let id = rig
        .mobs
        .spawn_egg(Species::Pig, [4.5, 64.0, 4.5], true)
        .expect("room");
    rig.mobs.list.iter_mut().for_each(|m| m.growing = -4);
    rig.run(1);
    assert!(rig.world.entities.get(id).expect("entity").is_baby());
    assert!(rig.mob(id).shape().height < Species::Pig.size().1);
    rig.run(6);
    assert!(!rig.mob(id).is_baby());
    assert!(!rig.world.entities.get(id).expect("entity").is_baby());
}

#[test]
fn only_ageable_animals_can_be_babies() {
    let mut mobs = Mobs::seeded(Rng::new(5));
    mobs.spawn_egg(Species::Zombie, [1.0, 64.0, 1.0], true)
        .expect("room");
    mobs.spawn_egg(Species::Squid, [2.0, 50.0, 2.0], true)
        .expect("room");
    let wolf = mobs
        .spawn_egg(Species::Wolf, [3.0, 64.0, 3.0], true)
        .expect("room");
    let babies: Vec<i32> = mobs
        .list
        .iter()
        .filter(|m| m.is_baby())
        .map(|m| m.id)
        .collect();
    assert_eq!(babies, vec![wolf]);
}

#[test]
fn baby_data_survives_a_save_and_bad_values_are_clamped() {
    let mut mobs = Mobs::seeded(Rng::new(6));
    mobs.spawn_egg(Species::Cow, [1.5, 64.0, 1.5], true)
        .expect("room");
    mobs.list.iter_mut().for_each(|m| m.growing = -777);
    let saved = mobs.saved([0.0; 3]);
    assert_eq!(saved.mobs[0].growing, -777);
    let mut fresh = Mobs::seeded(Rng::new(7));
    fresh.restore(&saved);
    assert_eq!(fresh.list[0].growing, -777);

    let hostile = SavedMob {
        kind: 54,
        position: [1.0, 64.0, 1.0],
        health: 5.0,
        growing: -99,
        ..SavedMob::default()
    };
    let wild = SavedMob {
        kind: 90,
        growing: i64::MIN,
        ..hostile.clone()
    };
    let mut other = Mobs::seeded(Rng::new(8));
    other.restore(&SavedMobs {
        mobs: vec![hostile, wild],
        populated: Vec::new(),
    });
    let zombie = other
        .list
        .iter()
        .find(|m| m.species == Species::Zombie)
        .expect("zombie");
    assert_eq!(zombie.growing, 0);
    let pig = other
        .list
        .iter()
        .find(|m| m.species == Species::Pig)
        .expect("pig");
    assert_eq!(pig.growing, -MAX_GROWING as i32);
}

#[test]
fn squid_swim_about_inside_the_water() {
    let mut rig = Rig::new(wet_pool(), NOON);
    let squid = rig.add(Species::Squid, 8.5, 54.0, 8.5);
    let start = rig.mob(squid).body.pos;
    for _ in 0..400 {
        rig.run(1);
        let pos = rig.mob(squid).body.pos;
        let block = rig
            .world
            .block(
                pos[0].floor() as i32,
                pos[1].floor() as i32,
                pos[2].floor() as i32,
            )
            .id();
        assert!(matches!(block, 8 | 9), "{pos:?} {block}");
    }
    let end = rig.mob(squid).body.pos;
    assert!(distance(start, end) > 1.0);
    assert!(end[1] > 45.0 && end[1] < 63.0);
    assert!(rig.mob(squid).body.in_water);
}

#[test]
fn squid_spawn_in_water_up_to_their_cap() {
    let mut rig = Rig::new(wet_pool(), NOON);
    rig.run(600);
    let squid = rig.mobs.count(Category::Water);
    assert!(squid > 0);
    assert!(squid <= cap(Category::Water.base_cap(), 9) + 1);
    assert!(
        rig.mobs
            .list
            .iter()
            .filter(|m| m.species == Species::Squid)
            .all(|m| m.body.pos[1] > 45.0 && m.body.pos[1] < 63.0)
    );
}

#[test]
fn the_new_animals_drop_their_vanilla_loot() {
    assert_eq!(Species::Squid.drops(0).len(), 1);
    assert_eq!(Species::Squid.drops(0)[0].item, 351);
    assert!(Species::Wolf.drops(0).is_empty());
    assert!(Species::Ocelot.drops(0).is_empty());
    assert_eq!(Species::Horse.drops(0)[0].item, 334);
    assert_eq!(Species::Mooshroom.drops(0).len(), 2);
    assert_eq!(Species::Rabbit.drops(0)[1].item, 411);
    assert_eq!(cooked(411), 412);
    for species in Species::ALL {
        assert_eq!(
            Species::from_entity_kind(species.entity_kind()),
            Some(species)
        );
        assert!(species.max_health() > 0.0);
    }
}

type Crowd = (Vec<(i32, [u64; 3], u32, u32)>, Vec<String>);

fn crowd_run(parallel_from: usize) -> Crowd {
    let mut rig = Rig::with_mode(flat(4), NIGHT, Mode::Creative);
    rig.mobs.parallel_from = parallel_from;
    let kinds = [
        Species::Cow,
        Species::Sheep,
        Species::Zombie,
        Species::Skeleton,
        Species::Pig,
        Species::Spider,
    ];
    for index in 0..150 {
        let x = -20.5 + f64::from(index % 15) * 3.0;
        let z = -20.5 + f64::from(index / 15) * 4.0;
        rig.add(kinds[index as usize % kinds.len()], x, 64.0, z);
    }
    let mut events = Vec::new();
    for _ in 0..300 {
        rig.run(1);
        events.extend(rig.mobs.drain_events().map(|event| format!("{event:?}")));
        events.extend(rig.mobs.drain_sounds().map(|sound| format!("{sound:?}")));
    }
    let mobs = rig
        .mobs
        .list
        .iter()
        .map(|m| {
            (
                m.id,
                m.body.pos.map(f64::to_bits),
                m.yaw.to_bits(),
                m.health.to_bits(),
            )
        })
        .collect();
    (mobs, events)
}

#[test]
fn mob_threads_give_the_same_result_as_one_thread() {
    let alone = crowd_run(usize::MAX);
    let shared = crowd_run(0);
    assert!(alone.0.len() > 100, "the crowd survived: {}", alone.0.len());
    let moved = |m: &(i32, [u64; 3], u32, u32)| (f64::from_bits(m.1[0]) + 20.5) % 3.0 != 0.0;
    assert!(
        alone.0.iter().filter(|m| moved(m)).count() > 10,
        "the crowd stood still"
    );
    assert_eq!(alone.0.len(), shared.0.len(), "mob count");
    for (a, b) in alone.0.iter().zip(&shared.0) {
        assert_eq!(a, b, "mob state");
    }
    let first = alone.1.iter().zip(&shared.1).position(|(a, b)| a != b);
    assert_eq!(
        first.map(|at| (&alone.1[at], &shared.1[at])),
        None,
        "events of {} and {}",
        alone.1.len(),
        shared.1.len()
    );
    assert_eq!(alone.1.len(), shared.1.len());
}
