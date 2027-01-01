//! A rider on an ender pearl against the flight the real 1.21.11 client gave that pearl
//! (`1.21.11-projectiles/pearl_up`). The server mounts the player on the pearl and names its place
//! only every few ticks; in between the real client flies it. No ride of a pearl was recorded, so
//! the seat is the one the recorded passive rides use: the vehicle's height, less the rider's own
//! attachment.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use mako_client_v774::v774_player::LocalPlayer;
use mako_physics_v774::{Aabb, BlockPhysics, CollisionWorld, Input};
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{SetPassengers, SpawnEntity};
use mako_world_v774::{Dimension, World};
use serde_json::Value;

const TICK: f32 = 0.05;
const SEAT: f64 = 0.25 - 0.6;
/// The real client's pearl also takes the server's small corrections, which this ride is not sent.
const SYNC: f64 = 5e-3;
const FLOWN: usize = 40;

struct Air;

impl CollisionWorld for Air {
    fn block_physics(&self, _: i32, _: i32, _: i32) -> BlockPhysics {
        BlockPhysics::AIR
    }

    fn block_boxes(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) {}

    fn is_loaded(&self, _: i32, _: i32) -> bool {
        true
    }
}

fn bits(value: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(value.as_str().unwrap(), 16).unwrap())
}

fn recorded() -> Vec<([f64; 3], [f64; 3])> {
    let trace: Value =
        serde_json::from_str(include_str!("../traces/1.21.11-projectiles/pearl_up.json")).unwrap();
    trace["ticks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tick| tick["projectiles"].as_array()?.first())
        .map(|pearl| {
            (
                ["x", "y", "z"].map(|key| bits(&pearl[key])),
                ["motion_x", "motion_y", "motion_z"].map(|key| bits(&pearl[key])),
            )
        })
        .take(FLOWN)
        .collect()
}

#[test]
fn a_rider_of_an_ender_pearl_flies_with_it() {
    let flight = recorded();
    assert_eq!(flight.len(), FLOWN);
    let (start, motion) = flight[0];
    let mut world = World::new(Dimension::OVERWORLD);
    world.entities.spawn(&SpawnEntity {
        entity_id: 2,
        uuid: 2,
        kind: 0,
        position: start,
        velocity: LpVec3(motion),
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
        data: 0,
    });
    assert!(world.entities.set_passengers(&SetPassengers {
        entity_id: 2,
        passengers: vec![1],
    }));
    let mut local = LocalPlayer::new();
    local.set_entity_names(vec!["minecraft:ender_pearl".into()]);
    local.join(1, 0, false);
    local.apply_position(
        &mako_protocol::v774::play::clientbound::SyncPosition {
            teleport_id: 1,
            position: start,
            motion: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            relative: 0,
        },
        &mut Vec::new(),
    );
    let mut out = Vec::new();
    for (tick, (at, _)) in flight.iter().enumerate().skip(1) {
        local.gather_pushers(&world, "MakoOracle");
        local.advance(TICK, Input::default(), &Air, &mut out);
        let ours = local.position();
        let wanted = [at[0], at[1] + SEAT, at[2]];
        for (ours, wanted) in ours.into_iter().zip(wanted) {
            assert!(
                (ours - wanted).abs() < SYNC,
                "tick {tick}: {ours} against {wanted}"
            );
        }
    }
}
