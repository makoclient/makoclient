//! The speed of a Particle packet against the real 1.8.9 client, recorded by the oracle
//! (`scenarios/1.8.9-particles-speed`, reduced by `tools/particle-speed-reduce.py`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod particle_speed;

use mako_particles::spawn::{
    BLOCK_CRACK, BLOCK_DUST, CRIT, CRIT_MAGIC, ITEM_CRACK, SLIME, SNOWBALL, from_packet,
};
use mako_particles::{ParticleSystem, Sprite};
use mako_protocol::play::particle::Particle as Packet;
use mako_world::World;

fn packet_of(hex: &str) -> Packet {
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let int = |at: usize| i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let float = |at: usize| f32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    Packet {
        id: int(0),
        long_distance: bytes[4] != 0,
        position: [float(5), float(9), float(13)],
        offset: [float(17), float(21), float(25)],
        speed: float(29),
        count: int(33),
        data: [0, 0],
    }
}

fn sprite(id: i32) -> Option<Sprite> {
    match id {
        BLOCK_CRACK | BLOCK_DUST => Some(Sprite::Block {
            rect: [0.0; 4],
            tint: [1.0; 3],
        }),
        ITEM_CRACK | SNOWBALL | SLIME => Some(Sprite::Item { rect: [0.0; 4] }),
        _ => None,
    }
}

#[test]
fn packet_speed_moves_every_particle_type_like_vanilla_1_8_9() {
    let rows = particle_speed::speed_rows("1.8.9-particles-speed");
    let mut failures = Vec::new();
    for row in &rows {
        let packet = packet_of(row["packet"].as_str().unwrap());
        let many = packet.count != 0;
        let mut system = ParticleSystem::new(u64::from(packet.id.unsigned_abs()) + 1);
        let eye = [0.5, 8.0, 6.5];
        for _ in 0..if many { 40 } else { 400 } {
            from_packet(&mut system, &packet, eye, |id, _| sprite(id));
        }
        if matches!(packet.id, CRIT | CRIT_MAGIC) {
            system.tick(&World::new());
        }
        let ours: Vec<[f64; 3]> = system.particles().iter().map(|p| p.vel).collect();
        let name = format!("particle {} speed {}", packet.id, packet.speed);
        let real = particle_speed::velocities(row);
        particle_speed::compare(&name, many, &real, &ours, &mut failures);
    }
    assert!(rows.len() >= 100, "only {} rows", rows.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
