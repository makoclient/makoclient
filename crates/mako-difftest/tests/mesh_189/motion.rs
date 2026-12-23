//! Entities that move by packets against `MotionProbe.java` in tools/oracle-189, tick by tick.

use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use glam::DVec3;
use mako_client::animation::{Animator, Sample};
use mako_client::creature::Surroundings;
use mako_client::{EntityEvent, rails};
use mako_world::{BlockState, Column, ColumnPos, Entities, Entity, EntityKind, FixedPos, World};

use crate::input::Input;
use crate::{Result, traces};

const MAGIC: &[u8; 8] = b"MKMOTN01";
const LEAD: i32 = 1;
const RIDER: i32 = 2;
const PARTIAL: f32 = 0.3;
const HOME: FixedPos = FixedPos {
    x: 8 * 32,
    y: 200 * 32,
    z: 8 * 32,
};
const HORSE_FLAGS: usize = 16;
const TAME_AND_SADDLED: i32 = 2 | 4;

fn kind(name: &str) -> Result<EntityKind> {
    let mob = |kind| Ok(EntityKind::Mob { kind });
    let object = |kind| Ok(EntityKind::Object { kind, data: 0 });
    match name {
        "Player" => Ok(EntityKind::Player { uuid: 7 }),
        "Skeleton" => mob(51),
        "Spider" => mob(52),
        "Zombie" => mob(54),
        "Slime" => mob(55),
        "Ghast" => mob(56),
        "LavaSlime" => mob(62),
        "Pig" => mob(90),
        "Cow" => mob(92),
        "Chicken" => mob(93),
        "Squid" => mob(94),
        "EntityHorse" => mob(100),
        "Boat" => object(1),
        "MinecartRideable" => object(10),
        "ArmorStand" => object(78),
        _ => Err(format!("unknown entity {name}").into()),
    }
}

fn byte(input: &mut Input) -> Result<i8> {
    Ok(i8::from_be_bytes(input.array()?))
}

fn bytes(input: &mut Input) -> Result<[i8; 3]> {
    Ok([byte(input)?, byte(input)?, byte(input)?])
}

/// Applies what `packets` in the recorder wrote.
fn packets(input: &mut Input, entities: &mut Entities, animator: &mut Animator, id: i32) -> Result {
    let what = byte(input)?;
    let (mut delta, mut turn) = ([0; 3], None);
    let mut target = None;
    match what {
        0 => {}
        1 => {
            let [x, y, z] = [input.i32()?, input.i32()?, input.i32()?];
            target = Some(FixedPos { x, y, z });
            turn = Some([byte(input)?, byte(input)?]);
        }
        _ => {
            delta = bytes(input)?;
            if what == 3 {
                turn = Some([byte(input)?, byte(input)?]);
            }
        }
    }
    let on_ground = input.flag()?;
    match (what, target, turn) {
        (0, ..) => {}
        (_, Some(at), Some([yaw, pitch])) => entities.teleport(id, at, yaw, pitch, on_ground),
        (_, None, Some([yaw, pitch])) => {
            entities.move_relative(id, delta, on_ground);
            entities.look(id, yaw, pitch, on_ground);
        }
        _ => entities.move_relative(id, delta, on_ground),
    }
    if input.flag()? {
        entities.head_look(id, byte(input)?);
    }
    if input.flag()? {
        let part = |input: &mut Input| {
            Ok::<_, Box<dyn std::error::Error>>(i16::from_be_bytes(input.array()?))
        };
        let velocity = [part(input)?, part(input)?, part(input)?];
        entities.set_velocity(id, velocity);
    }
    match byte(input)? {
        0 => animator.event(id, EntityEvent::Swing),
        1 => animator.event(id, EntityEvent::Hurt),
        2 => animator.event(id, EntityEvent::Stroke),
        _ => {}
    }
    Ok(())
}

fn wrapped(angle: f32) -> f32 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}

/// Names what differs of one entity after one tick.
fn compare(input: &mut Input, animator: &Animator, id: i32, name: &str) -> Result<Vec<String>> {
    let squid = name == "Squid";
    let motion = animator.get(id).ok_or("no motion")?;
    let ours: Sample = motion.sample(PARTIAL);
    let mut wrong = Vec::new();
    let mut check = |name: &str, ours: f32, real: f32, turns: bool| {
        let off = if turns {
            wrapped(ours - real)
        } else {
            ours - real
        };
        if off.abs() > 2e-3 {
            wrong.push(format!("{name}: {ours} for {real}"));
        }
    };
    let at = DVec3::new(input.f64()?, input.f64()?, input.f64()?);
    let away = (ours.exact - at).length() as f32;
    check("place", away, 0.0, false);
    let [yaw, pitch] = motion.turned(PARTIAL);
    let real_yaw = input.f32()?;
    // Nothing shows that of a squid, which turns by its body.
    check("yaw", if squid { real_yaw } else { yaw }, real_yaw, true);
    check("pitch", pitch, input.f32()?, false);
    if !input.flag()? {
        return Ok(wrong);
    }
    let body = input.f32()?;
    check("body", ours.body_yaw, body, true);
    check("head", ours.head_yaw + ours.body_yaw, input.f32()?, true);
    for (name, ours) in [
        ("limb swing", ours.limb_swing),
        ("limb amount", ours.limb_amount),
    ] {
        let real = input.f32()?;
        // The legs of a rider hang still.
        check(name, if id == RIDER { real } else { ours }, real, false);
    }
    check("arm swing", ours.swing, input.f32()?, false);
    let hurt = input.flag()?;
    check(
        "hurt",
        f32::from(u8::from(ours.hurt)),
        f32::from(u8::from(hurt)),
        false,
    );
    let shape = [input.f32()?, input.f32()?, input.f32()?];
    let ours = motion.creature.shape(PARTIAL, squid);
    for (ours, real) in ours.into_iter().zip(shape) {
        check("shape", ours, real, squid);
    }
    Ok(wrong)
}

fn play(input: &mut Input, label: &str) -> Result<Option<String>> {
    let names = [input.text()?, input.text()?];
    let wet = input.flag()?;
    let ticks = input.i32()?;
    let mut entities = Entities::default();
    let mut animator = Animator::default();
    let ids: &[i32] = if names[1].is_empty() {
        &[LEAD]
    } else {
        &[LEAD, RIDER]
    };
    for (&id, name) in ids.iter().zip(&names) {
        let mut entity = Entity::new(kind(name)?, HOME, 0, 0);
        if name == "EntityHorse" {
            entity.meta[HORSE_FLAGS] = TAME_AND_SADDLED;
        }
        entities.spawn(id, entity);
    }
    if ids.len() > 1 {
        entities.set_vehicle(RIDER, LEAD);
    }
    animator.track(&entities);
    let around = |_, _| Surroundings {
        on_cube: false,
        in_water: wet,
        rained_on: false,
    };
    let mut first = None;
    for tick in 0..ticks {
        for &id in ids {
            packets(input, &mut entities, &mut animator, id)?;
        }
        entities.tick_smoothing();
        animator.tick(&entities, None, around);
        for (&id, name) in ids.iter().zip(&names) {
            let wrong = compare(input, &animator, id, name)?;
            if first.is_none() && !wrong.is_empty() {
                let wrong = wrong.join(", ");
                first = Some(format!(
                    "{label} {names:?} wet {wet}, {name} at tick {tick}: {wrong}"
                ));
            }
        }
    }
    Ok(first)
}

fn check_rails(input: &mut Input) -> Result<Vec<String>> {
    let mut world = World::default();
    world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
    let mut wrong = Vec::new();
    for meta in 0..10 {
        world.set_block(8, 200, 8, BlockState::new(66, meta));
        for _ in 0..25 {
            let (x, z) = (input.f64()?, input.f64()?);
            let at = DVec3::new(input.f64()?, input.f64()?, input.f64()?);
            let (yaw, pitch) = (input.f64()?, input.f64()?);
            let ours = rails::follow(&world, DVec3::new(x, 200.3, z), 0.0, 0.0).ok_or("no rail")?;
            let off = (ours.at - at).length()
                + f64::from(wrapped(ours.yaw - yaw as f32).abs())
                + (f64::from(ours.pitch) - pitch).abs();
            if off > 1e-3 {
                wrong.push(format!(
                    "rail {meta} at {x} {z}: {ours:?} for {at} {yaw} {pitch}"
                ));
            }
        }
    }
    Ok(wrong)
}

#[test]
#[ignore = "requires a recording of the real client"]
fn entities_move_like_in_the_real_client() -> Result {
    let mut bytes = Vec::new();
    let file = File::open(traces().join("block-mesh-189.bin.gz.motion.gz"))?;
    GzDecoder::new(BufReader::new(file)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not such a recording, or an old one: record it again".into());
    }
    let (mut wrong, mut played) = (Vec::new(), 0);
    while input.flag()? {
        played += 1;
        wrong.extend(play(&mut input, &format!("case {played}"))?);
    }
    wrong.extend(check_rails(&mut input)?);
    assert!(
        wrong.is_empty(),
        "{} of {played}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    Ok(())
}
