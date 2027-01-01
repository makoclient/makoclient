//! The speed of a Level Particles packet against the real 1.21.11 client, recorded by the oracle
//! (`scenarios/1.21.11-particles-speed`, reduced by `tools/particle-speed-reduce.py`). Every type
//! was sent once as one particle flying east (count 0) and once as 30 particles of speed 1. Sculk
//! soul was sent again as 500 particles, since 30 random speeds are too few for the bound.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod particle_speed;

use mako_client_v774::v774_effects::Effects;
use mako_client_v774::v774_more_particles::ItemTexture;
use mako_client_v774::v774_particles::Texture;
use mako_protocol::v774::metadata::{Particle as WireParticle, ParticleData};
use mako_protocol::v774::play::clientbound::LevelParticles;

const AT: [f64; 3] = [0.5, 8.0, 6.5];

fn data_of(id: i32) -> ParticleData {
    match id {
        1 | 29 | 109 | 113 => ParticleData::BlockState(1),
        14 => ParticleData::Dust {
            color: 0xFF0000,
            scale: 1.0,
        },
        15 => ParticleData::DustColorTransition {
            from_color: 0xFF0000,
            to_color: 0x0000FF,
            scale: 1.0,
        },
        16 | 46 => ParticleData::Spell {
            color: 0xFFFFFF,
            power: 1.0,
        },
        21 | 36 => ParticleData::Color(-1),
        38 => ParticleData::SculkCharge(0.0),
        _ => ParticleData::None,
    }
}

fn born(id: i32, many: bool) -> Vec<[f64; 3]> {
    let packet = LevelParticles {
        long_distance: true,
        always_show: false,
        position: AT,
        offset: if many { [0.0; 3] } else { [1.0, 0.0, 0.0] },
        speed: 1.0,
        count: if many { 30 } else { 0 },
        particle: WireParticle {
            id,
            data: data_of(id),
        },
    };
    let mut effects = Effects::new(u64::from(id.unsigned_abs()) + 1);
    let item = ItemTexture {
        solid: [0.0; 4],
        quarters: [[1.0; 3]; 4],
        texels: None,
    };
    for _ in 0..if many { 40 } else { 400 } {
        effects.on_packet_with(
            &packet,
            AT,
            |_| {
                Some(Texture {
                    rect: [0.0; 4],
                    tint: [1.0; 3],
                })
            },
            |_| None,
            Some(item),
        );
    }
    effects.particles().iter().map(|p| p.vel).collect()
}

#[test]
fn packet_speed_moves_every_particle_type_like_vanilla_1_21_11() {
    let rows = particle_speed::speed_rows("1.21.11-particles-speed");
    let mut failures = Vec::new();
    for row in &rows {
        let id = row["id"].as_i64().unwrap() as i32;
        let many = row["many"].as_bool().unwrap();
        let ours = born(id, many);
        let name = row["name"].as_str().unwrap();
        particle_speed::compare(
            name,
            many,
            &particle_speed::velocities(row),
            &ours,
            &mut failures,
        );
    }
    assert!(rows.len() >= 190, "only {} rows", rows.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
