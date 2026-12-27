//! The camera against the matrices that `CameraProbe.java` in tools/oracle-189 writes.

use std::fs::File;
use std::io::Read;

use flate2::read::GzDecoder;
use glam::{DVec3, Mat4, Vec3};
use mako_client::sim::{camera_pitch, camera_yaw};
use mako_client::view::{Perspective, render_camera, sleeping_camera};
use mako_client_base::{fov, gear};
use mako_physics::trace_any_block_point;
use mako_render::Camera;
use mako_render::first_person::nausea_warp;
use mako_world::{BlockState, Column, ColumnPos, World};

use crate::input::Input;
use crate::{Result, pixels, traces};

const MAGIC: &[u8; 8] = b"MKCAMR01";
const REACH: i32 = 5;
const EYE_CELL: i32 = 201;
const TOLERANCE: f32 = 2.0e-3;

const VIEW: i32 = 0;
const SLEEP: i32 = 1;
const WARP: i32 = 2;

/// The cells that `fill` in the recorder fills.
fn world(id: i32, data: i32) -> World {
    let mut world = World::default();
    for x in -1..=1 {
        for z in -1..=1 {
            world.insert_column(ColumnPos { x, z }, Column::empty());
        }
    }
    let state = BlockState((id << 4 | data) as u16);
    for x in 8 - REACH..=8 + REACH {
        for y in EYE_CELL - REACH..=EYE_CELL + REACH {
            for z in 8 - REACH..=8 + REACH {
                let distance = (x - 8).abs().max((y - EYE_CELL).abs()).max((z - 8).abs());
                if distance > 1 && (x * 7 + y * 3 + z * 5) % 4 != 0 {
                    world.set_block(x, y, z, state);
                }
            }
        }
    }
    world
}

/// The view of a camera as the client has it, around the feet.
fn view_matrix(camera: &Camera, feet: DVec3) -> Mat4 {
    Mat4::from_rotation_x(-camera.pitch)
        * Mat4::from_rotation_y(-camera.yaw)
        * Mat4::from_translation((feet - camera.eye()).as_vec3())
}

struct Case {
    kind: i32,
    id: i32,
    data: i32,
    perspective: Perspective,
    first: Camera,
    projection: Mat4,
    real: Mat4,
    feet: DVec3,
    label: String,
}

fn case(input: &mut Input) -> Result<Case> {
    let (kind, id, data) = (input.i32()?, input.i32()?, input.i32()?);
    let perspective = match input.i32()? {
        0 => Perspective::First,
        1 => Perspective::Back,
        _ => Perspective::Front,
    };
    let (yaw, pitch, eye_height) = (input.f32()?, input.f32()?, input.f32()?);
    let (projection, real, feet) = pixels::camera(input)?;
    let mut first = Camera::new(Vec3::ZERO, 0.0, 0.0);
    first.set_eye(feet + DVec3::Y * f64::from(eye_height));
    first.yaw = camera_yaw(yaw);
    first.pitch = camera_pitch(pitch);
    Ok(Case {
        kind,
        id,
        data,
        perspective,
        first,
        projection,
        real,
        feet,
        label: format!("{kind} {id}:{data} {perspective:?} yaw {yaw} pitch {pitch}"),
    })
}

impl Case {
    fn view(&self, world: &World) -> Mat4 {
        let mut boxes = Vec::new();
        let camera = if self.kind == SLEEP {
            let head = if self.id == 0 {
                [0.0, 1.0]
            } else {
                gear::bed_head(self.data as u16)
            };
            sleeping_camera(&self.first, self.feet, head)
        } else {
            render_camera(&self.first, self.perspective, |from, to| {
                trace_any_block_point(world, from, to, &mut boxes)
            })
        };
        let view = view_matrix(&camera, self.feet);
        if self.kind == WARP {
            let ticks = (self.id * 47 + 1) as f32;
            return nausea_warp(self.id as f32 / 10.0, ticks, self.data == 1) * view;
        }
        view
    }

    /// How long the player has been dying in a case about the field of view.
    fn death(&self) -> Option<f32> {
        u32::try_from(self.data)
            .ok()
            .map(|ticks| ticks as f32 + 1.0)
    }

    fn wrong_field(&self) -> Option<String> {
        let field = 70.0_f32.to_radians() * fov::view_scale(self.id != 0, self.death());
        let ours = 1.0 / (field / 2.0).tan();
        let real = self.projection.y_axis.y;
        ((ours - real).abs() > TOLERANCE)
            .then(|| format!("{}: field of view {ours}, really {real}", self.label))
    }
}

#[test]
#[ignore = "requires a recording of the real client"]
fn cameras_match_the_real_client() -> Result {
    let mut bytes = Vec::new();
    let file = File::open(traces().join("block-mesh-189.bin.gz.camera.gz"))?;
    GzDecoder::new(file).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not such a recording, or an old one: record it again".into());
    }
    let empty = world(0, 0);
    let mut scene = (0, 0, world(0, 0));
    let (mut count, mut wrong) = (0, Vec::new());
    while input.flag()? {
        let case = case(&mut input)?;
        count += 1;
        if case.kind == VIEW && (scene.0, scene.1) != (case.id, case.data) {
            scene = (case.id, case.data, world(case.id, case.data));
        }
        if case.kind > WARP {
            wrong.extend(case.wrong_field());
            // The tilt of the dying is compared in first_person_189.rs.
            if case.death().is_some() {
                continue;
            }
        }
        let ours = case.view(if case.kind == VIEW { &scene.2 } else { &empty });
        if !ours.abs_diff_eq(case.real, TOLERANCE) {
            wrong.push(format!(
                "{}:\n  ours {ours}\n  real {}",
                case.label, case.real
            ));
        }
    }
    println!("{count} cameras, {} wrong", wrong.len());
    for line in wrong.iter().take(12) {
        println!("{line}");
    }
    assert!(count > 1000 && wrong.is_empty());
    Ok(())
}
