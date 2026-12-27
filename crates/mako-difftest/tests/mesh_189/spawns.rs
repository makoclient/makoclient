//! Particles that blocks and entities give off, against `SpawnProbe.java` in tools/oracle-189.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use mako_particles::display::display;
use mako_particles::living::{self, Body};
use mako_particles::noises::{self, Noise};
use mako_particles::spawns::Spawn;
use mako_particles::world_events;
use mako_physics::JavaRandom;
use mako_world::{BlockState, Column, ColumnPos, World};

use crate::input::Input;
use crate::spawn_traits::traits;
use crate::{Result, traces};

const MAGIC: &[u8; 8] = b"MKSPWN02";
const AT: [i32; 3] = [8, 200, 8];
/// Draws that the client makes for something else before the particles.
const DRAWS_BEFORE: usize = 40;

/// What the client makes of something, seen and heard.
type Given = (Vec<Spawn>, Vec<Noise>);

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

type Real = (Vec<Spawn>, Vec<Heard>);

#[derive(Debug)]
struct Heard {
    event: String,
    values: [f32; 5],
}

impl PartialEq<Noise> for Heard {
    fn eq(&self, ours: &Noise) -> bool {
        let [x, y, z] = ours.at.map(|v| v as f32);
        let values = [x, y, z, ours.volume, ours.pitch];
        self.event == ours.event && (0..5).all(|i| (self.values[i] - values[i]).abs() < 1e-4)
    }
}

fn same((ours, noises): &Given, (real, heard): &Real) -> bool {
    heard == noises
        && ours.len() == real.len()
        && ours.iter().zip(real).all(|(a, b)| {
            a.id == b.id
                && a.block == b.block
                && (0..3).all(|i| near(a.pos[i], b.pos[i]) && near(a.vel[i], b.vel[i]))
        })
}

fn real(input: &mut Input) -> Result<Real> {
    let count = input.i32()?;
    let spawns = (0..count)
        .map(|_| {
            let id = input.i32()?;
            let pos = [input.f64()?, input.f64()?, input.f64()?];
            let vel = [input.f64()?, input.f64()?, input.f64()?];
            let block = input.i32()?;
            Ok(Spawn {
                block: (block != 0)
                    .then(|| BlockState::new((block & 0xfff) as u16, (block >> 12) as u8)),
                ..Spawn::new(id, pos, vel)
            })
        })
        .collect::<Result<_>>()?;
    let count = input.i32()?;
    let heard = (0..count)
        .map(|_| {
            let event = input.text()?;
            let mut values = [0.0; 5];
            for value in &mut values {
                *value = f32::from_be_bytes(input.array()?);
            }
            Ok(Heard { event, values })
        })
        .collect::<Result<_>>()?;
    Ok((spawns, heard))
}

fn long(input: &mut Input) -> Result<i64> {
    Ok(i64::from_be_bytes(input.array()?))
}

/// One surrounding of a block; counts what differs by the block.
fn block(input: &mut Input, wrong: &mut BTreeMap<String, Vec<String>>) -> Result<usize> {
    let mut world = World::new();
    let [cx, _, cz] = AT.map(|v| v >> 4);
    world.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
    for x in -2..=2 {
        for y in -2..=1 {
            for z in -2..=2 {
                let raw = u16::from_be_bytes(input.array()?);
                let state = BlockState::new(raw >> 4, (raw & 15) as u8);
                world.set_block(AT[0] + x, AT[1] + y, AT[2] + z, state);
            }
        }
    }
    let rained_on = input.flag()?;
    let state = world.block(AT[0], AT[1], AT[2]);
    let runs = input.i32()?;
    for _ in 0..runs {
        let mut rng = JavaRandom::new(long(input)?);
        let real = real(input)?;
        let mut ours = Given::default();
        let (seen, noises) = (&mut ours.0, &mut ours.1);
        display(&world, AT, state, &|_| rained_on, &mut rng, seen, noises);
        if !same(&ours, &real) {
            let around = [[0, -1, 0], [0, -2, 0], [0, 1, 0]]
                .map(|[x, y, z]| world.block(AT[0] + x, AT[1] + y, AT[2] + z));
            wrong
                .entry(format!("block {}", state.id()))
                .or_default()
                .push(format!(
                    "{state:?} below, two below, above {around:?}\n  ours {ours:?}\n  real {real:?}"
                ));
        }
    }
    Ok(runs as usize)
}

/// What an entity gives off, after `rng` and the random numbers of the world.
fn ours(name: &str, body: &Body, extra: &[f64], rng: &mut JavaRandom, seed: i64) -> Given {
    let (mut out, mut heard) = Given::default();
    let flag = |i: usize| extra.get(i).is_some_and(|v| *v != 0.0);
    match name {
        "enderman" => living::portal_dust(body, -0.25, rng, &mut out),
        "endermite" => living::portal_dust(body, 0.0, rng, &mut out),
        "blaze" => {
            noises::blaze(body, false, rng, &mut heard);
            living::blaze_smoke(body, rng, &mut out);
        }
        "flop" => noises::guardian_flop(body, &mut heard),
        "wings" => noises::dragon_wings(body, rng, &mut heard),
        "dispense" => world_events::dispenser_smoke(AT, extra[0] as i32, rng, &mut out),
        "eyebreak" => {
            let [x, y, z] = AT.map(f64::from);
            world_events::shards([x + 0.5, y, z + 0.5], rng, &mut out);
            world_events::eye_ring(AT, &mut out);
        }
        "potion" => {
            world_events::shards(AT.map(f64::from), rng, &mut out);
            let instant = matches!(extra[0] as i32 & 15, 5 | 12);
            let swirls = world_events::potion_swirls(AT, instant, rng);
            out.extend(swirls.iter().map(|swirl| swirl.spawn));
            heard.push(Noise {
                event: "game.potion.smash",
                at: AT.map(|v| f64::from(v) + 0.5),
                volume: 1.0,
                pitch: rng.next_float() * 0.1 + 0.9,
            });
        }
        "wither" => {
            let mut world = JavaRandom::new(seed);
            let flares = [0; 3].map(|_| flag(0) && world.next_int(4) == 0);
            living::wither_smoke(body, flares, flag(1), rng, &mut out);
        }
        "slime" => living::slime_splat(body, extra[0] as i32, flag(1), rng, &mut out),
        "wolf" => living::wolf_shake(body, extra[0] as f32, rng, &mut out),
        "love" => living::love_heart(body, rng, &mut out),
        "dragon" => {
            let mut body = *body;
            if flag(0) {
                living::dragon_blast(&body, true, rng, &mut out);
                body.pos[1] += f64::from(0.1_f32);
            }
            living::dragon_blast(&body, false, rng, &mut out);
        }
        "arrow" if flag(0) => living::arrow_sparks(body, &mut out),
        "arrow" | "thrown" => living::trail_bubbles(body, &mut out),
        "fireball" => {
            if flag(0) {
                living::trail_bubbles(body, &mut out);
            }
            living::fuse_smoke(body, &mut out);
        }
        "eye" if flag(0) => living::trail_bubbles(body, &mut out),
        "eye" => living::eye_dust(body, rng, &mut out),
        "fuse" => living::fuse_smoke(body, &mut out),
        "furnace" => {
            if rng.next_int(4) == 0 {
                living::cart_smoke(body, &mut out);
            }
        }
        "boat" => living::boat_spray(body, rng, &mut out),
        "golem" => {
            if rng.next_int(5) == 0 {
                let below = BlockState::new(extra[0] as u16, 0);
                living::golem_crumbs(body, below, rng, &mut out);
            }
        }
        "swim" => living::guardian_wake(body, rng, &mut out),
        "beam" => {
            let target = [extra[0], extra[1], extra[2]];
            living::guardian_beam(
                body,
                extra[4] as f32,
                target,
                extra[3] as f32,
                rng,
                &mut out,
            );
        }
        "splash" => living::splash(body, rng, &mut out),
        "burst" => {
            let at = AT;
            world_events::spawner_burst(at, rng, &mut out);
        }
        "growth" => world_events::growth(AT, extra[0] as i32, extra[1], rng, &mut out),
        "explosion" => {
            let blocks: Vec<_> = extra[4..]
                .chunks(3)
                .map(|at| (at[0] as i32, at[1] as i32, at[2] as i32))
                .collect();
            let centre = [extra[1], extra[2], extra[3]];
            world_events::explosion(centre, extra[0] as f32, &blocks, rng, &mut out);
        }
        _ => panic!("unknown case {name}"),
    }
    (out, heard)
}

fn entity(input: &mut Input, wrong: &mut BTreeMap<String, Vec<String>>) -> Result {
    let name = input.text()?;
    let seed = long(input)?;
    let mut was = [0.0; 11];
    for value in &mut was {
        *value = input.f64()?;
    }
    let [x, y, z, mx, my, mz, width, height, yaw, pitch, body_yaw] = was;
    let body = Body {
        pos: [x, y, z],
        motion: [mx, my, mz],
        width: width as f32,
        height: height as f32,
        yaw: yaw as f32,
        pitch: pitch as f32,
        body_yaw: body_yaw as f32,
    };
    let count = input.i32()?;
    let extra = (0..count)
        .map(|_| input.f64())
        .collect::<Result<Vec<_>>>()?;
    let real = real(input)?;
    let mut rng = JavaRandom::new(seed);
    let matches = (0..DRAWS_BEFORE).any(|_| {
        let ours = ours(&name, &body, &extra, &mut rng.clone(), seed);
        rng.next_float();
        same(&ours, &real)
    });
    if !matches {
        let ours = ours(&name, &body, &extra, &mut JavaRandom::new(seed), seed);
        wrong.entry(name).or_default().push(format!(
            "{body:?} {extra:?}\n  ours {ours:?}\n  real {real:?}"
        ));
    }
    Ok(())
}

#[test]
#[ignore = "needs a recording from tools/oracle-189"]
fn particles_appear_like_in_the_real_client() -> Result {
    let path = traces().join("block-mesh-189.bin.gz.spawns.gz");
    let mut data = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut data)?;
    let mut input = Input::new(data);
    assert_eq!(&input.array::<8>()?, MAGIC);
    let mut wrong = BTreeMap::new();
    let mut checked = 0;
    loop {
        match input.array::<1>()?[0] {
            0 => break,
            1 => checked += block(&mut input, &mut wrong)?,
            _ => {
                entity(&mut input, &mut wrong)?;
                checked += 1;
            }
        }
    }
    traits(&mut input, &mut wrong)?;
    println!("{checked} checked");
    for (name, cases) in &wrong {
        println!("case {name}: {} wrong, such as {}", cases.len(), cases[0]);
    }
    assert!(wrong.is_empty(), "{} sources differ", wrong.len());
    Ok(())
}
