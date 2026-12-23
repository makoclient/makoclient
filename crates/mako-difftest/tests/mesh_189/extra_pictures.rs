//! Lightning and leashes against the pictures that `ExtraProbe.java` in tools/oracle-189 takes of the real client.

use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use glam::{DVec3, Vec3};
use mako_assets::MinecraftDir;
use mako_render::block_models;
use mako_render::entities::EntityMesh;
use mako_render::leash::{LeashHolder, Leashed};
use mako_render::mob_model::{MobInstance, MobKind, MobLook};

use crate::input::Input;
use crate::judge::Gallery;
use crate::pixels;
use crate::studio::{Studio, lamp};
use crate::{Result, VERSION, traces};

const MAGIC: &[u8; 8] = b"MKEXTR01";

enum Shape {
    Lightning {
        seed: i64,
    },
    Leash {
        width: f32,
        height: f32,
        body_yaw: f32,
        holder: DVec3,
        eye_height: f32,
        yaw: f32,
        pitch: f32,
        hung: bool,
    },
}

fn place(input: &mut Input) -> Result<DVec3> {
    Ok(DVec3::new(input.f64()?, input.f64()?, input.f64()?))
}

fn shape(input: &mut Input, kind: i32) -> Result<Shape> {
    if kind == 0 {
        let seed = i64::from_be_bytes(input.array()?);
        return Ok(Shape::Lightning { seed });
    }
    Ok(Shape::Leash {
        width: input.f32()?,
        height: input.f32()?,
        body_yaw: input.f32()?,
        holder: place(input)?,
        eye_height: input.f32()?,
        yaw: input.f32()?,
        pitch: input.f32()?,
        hung: input.flag()?,
    })
}

fn draw(
    mesh: &mut EntityMesh,
    shape: &Shape,
    at: Vec3,
    rel: impl Fn(DVec3) -> Vec3,
    lamp: [f32; 3],
) {
    match *shape {
        Shape::Lightning { seed } => mesh.lightning(at, seed, lamp),
        Shape::Leash {
            width,
            height,
            body_yaw,
            holder,
            eye_height,
            yaw,
            pitch,
            hung,
        } => {
            let mob = Leashed {
                at,
                width,
                height,
                body_yaw,
            };
            let holder = LeashHolder {
                at: rel(holder),
                eye_height,
                yaw,
                pitch,
                hung,
            };
            let mut pig = MobInstance::new(MobKind::Pig, MobLook::default(), at);
            pig.body_yaw = body_yaw;
            pig.light = lamp;
            mesh.mob(&pig);
            mesh.leash(&mob, &holder, lamp);
        }
    }
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn lightning_and_leashes_match_the_real_client() -> Result {
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    let mut studio = Studio::new(&mut jar)?;
    let mut bytes = Vec::new();
    let file = File::open(traces().join("block-mesh-189.bin.gz.extra.gz"))?;
    GzDecoder::new(BufReader::new(file)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not such a recording, or an old one: record it again".into());
    }
    let mut gallery = Gallery::new("extra-pixels-189")?;
    while input.flag()? {
        let name = input.text()?;
        let kind = input.i32()?;
        let light = input.i32()?;
        let at = place(&mut input)?;
        let shape = shape(&mut input, kind)?;
        for angle in 0..2 {
            let view = pixels::view(&mut input, format!("{name}-{angle}"))?;
            if !gallery.wants(&view) {
                continue;
            }
            let ours = studio.draw(&view, |mesh, _, shot| {
                let rel = |v: DVec3| (v - shot.origin.as_dvec3()).as_vec3();
                let lamp = lamp(&view, [light >> 16, light & 0xffff]);
                draw(mesh, &shape, rel(at), rel, lamp);
            })?;
            gallery.show(&view, &ours)?;
        }
    }
    gallery.close()
}
