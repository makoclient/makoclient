use super::super::goals::TARGET_DELAY;
use super::*;

#[test]
fn a_mob_falls_and_stands_on_the_ground() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground + 6.0, 0.5], 0.0);
    let players = [player([0.5, ground, 30.0])];
    let mut out = MobOutput::default();
    for _ in 0..60 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    let mob = mobs.get(id).unwrap();
    assert!(mob.on_ground, "landed");
    assert!(
        (mob.position[1] - ground).abs() < 1.0e-6,
        "{:?}",
        mob.position
    );
    // Falling 6 blocks costs 3 hp (the distance beyond 3).
    assert_eq!(mob.health, 17.0);
}

#[test]
fn mobs_are_stopped_by_walls_and_jump_one_block_ledges() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let stone = 1;
    let y = ground as i32;
    // A one block step at x = 3 and a two block wall at x = 6.
    for z in -3..=3 {
        fx.world.set_block(3, y, z, stone);
        fx.world.set_block(6, y, z, stone);
        fx.world.set_block(6, y + 1, z, stone);
    }
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], -90.0);
    alert(&mut mobs);
    // A player beyond the wall draws the zombie east.
    let players = [player([12.5, ground, 0.5])];
    let mut out = MobOutput::default();
    for _ in 0..200 {
        fx.tick(&mut mobs, &players, 6000, &mut out);
    }
    let mob = mobs.get(id).unwrap();
    assert!(
        mob.position[0] > 3.5,
        "climbed the step: {:?}",
        mob.position
    );
    assert!(
        mob.position[0] < 6.0,
        "stopped by the wall: {:?}",
        mob.position
    );
}

#[test]
fn a_mob_walks_up_a_slab_and_a_fence_stops_it() {
    let mut fx = Fixture::new();
    let ground = fx.surface() as i32;
    // A slab strip across the way at z = 3, a fence line at z = 8.
    for x in -10..=10 {
        fx.world.set_block(x, ground, 3, 20);
        fx.world.set_block(x, ground, 8, 30);
    }
    let mut mobs = quiet();
    let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
    mobs.list[0].age = TARGET_DELAY;
    let players = [player([0.5, f64::from(ground), 7.0])];
    let mut out = MobOutput::default();
    let mut top = f64::MIN;
    for _ in 0..100 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        top = top.max(mobs.get(zombie).unwrap().position[1]);
    }
    let z = mobs.get(zombie).unwrap();
    assert!(
        z.position[2] > 5.5,
        "it crossed the slab strip: z {}",
        z.position[2]
    );
    assert!(
        top < f64::from(ground) + 0.55,
        "it stepped, it did not jump: {top}"
    );
    // The fence is 1.5 high for collisions: a zombie after a player behind it stays in front.
    let players = [player([0.5, f64::from(ground), 12.5])];
    for _ in 0..300 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    assert!(
        mobs.get(zombie).unwrap().position[2] < 8.1,
        "the fence held: {:?}",
        mobs.get(zombie).unwrap().position
    );
}

#[test]
fn a_zombie_walks_around_a_wall_to_reach_the_player() {
    let mut fx = Fixture::new();
    let ground = fx.surface() as i32;
    // A 3 high wall across the way, 13 wide.
    for x in -6..=6 {
        for y in 0..3 {
            fx.world.set_block(x, ground + y, 4, 1);
        }
    }
    let mut mobs = quiet();
    let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
    alert(&mut mobs);
    let players = [player([0.5, f64::from(ground), 8.5])];
    let mut out = MobOutput::default();
    let mut crossed = None;
    for tick in 0..500 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        if crossed.is_none() && mobs.get(zombie).unwrap().position[2] > 5.0 {
            crossed = Some(tick);
        }
    }
    let tick = crossed.expect("it found the way around the wall");
    eprintln!("zombie got past the wall after {tick} ticks");
    assert!(tick < 400);
}

#[test]
fn a_zombie_walks_up_a_ladder_to_a_player_on_a_ledge() {
    let mut fx = Fixture::new();
    let ground = fx.surface() as i32;
    for x in -2..=2 {
        for z in 3..=5 {
            for y in 0..6 {
                fx.world.set_block(x, ground + y, z, 1);
            }
        }
    }
    for y in 0..6 {
        fx.world.set_block(0, ground + y, 2, 50);
    }
    let mut mobs = quiet();
    let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
    alert(&mut mobs);
    let players = [player([0.5, f64::from(ground + 6), 4.5])];
    let mut top = None;
    for tick in 0..300 {
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        if top.is_none() && mobs.get(zombie).unwrap().position[1] >= f64::from(ground + 6) - 0.1 {
            top = Some(tick);
        }
    }
    let tick = top.expect("it climbed the ladder");
    eprintln!("zombie reached the ledge after {tick} ticks");
    assert!(tick < 200);
}
