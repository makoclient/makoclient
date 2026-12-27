use mako_world::{BlockState, World};

use mako_physics::Aabb;
use mako_world::biome::{Precipitation, precipitation};

use crate::spawn::{self, make};
use crate::{BlockTexture, ParticleSystem, Rng, Setting, Sprite};

fn add(
    system: &mut ParticleSystem,
    id: i32,
    pos: [f64; 3],
    vel: [f64; 3],
    texture: Option<Sprite>,
) {
    if !system.allowed() {
        return;
    }
    if let Some(p) = make(id, pos, vel, texture, &mut system.rng) {
        system.push(p);
    }
}

pub fn note(system: &mut ParticleSystem, block: [i32; 3], note: u8) {
    let at = [
        f64::from(block[0]) + 0.5,
        f64::from(block[1]) + 1.2,
        f64::from(block[2]) + 0.5,
    ];
    add(
        system,
        spawn::NOTE,
        at,
        [f64::from(note) / 24.0, 0.0, 0.0],
        None,
    );
}

fn block_sprite(texture: Option<BlockTexture>) -> Option<Sprite> {
    texture.map(|BlockTexture { rect, tint }| Sprite::Block { rect, tint })
}

fn rotate(v: [f64; 3], pitch: f32, yaw: f32) -> [f64; 3] {
    let pitch = -pitch * std::f32::consts::PI / 180.0;
    let (c, s) = (
        f64::from(mako_physics::cos(pitch)),
        f64::from(mako_physics::sin(pitch)),
    );
    let v = [v[0], v[1] * c + v[2] * s, v[2] * c - v[1] * s];
    let yaw = -yaw * std::f32::consts::PI / 180.0;
    let (c, s) = (
        f64::from(mako_physics::cos(yaw)),
        f64::from(mako_physics::sin(yaw)),
    );
    [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s]
}

pub fn item_crack(
    system: &mut ParticleSystem,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    count: usize,
    texture: Sprite,
) {
    for _ in 0..count {
        let rng = &mut system.rng;
        let vel = [(rng.unit() - 0.5) * 0.1, rng.unit() * 0.1 + 0.1, 0.0];
        let vel = rotate(vel, pitch, yaw);
        let down = -rng.unit() * 0.6 - 0.3;
        let offset = rotate([(rng.unit() - 0.5) * 0.3, down, 0.6], pitch, yaw);
        let pos = [eye[0] + offset[0], eye[1] + offset[1], eye[2] + offset[2]];
        add(
            system,
            spawn::ITEM_CRACK,
            pos,
            [vel[0], vel[1] + 0.05, vel[2]],
            Some(texture),
        );
    }
}

const OBJECT_SNOWBALL: u8 = 61;
const OBJECT_EGG: u8 = 62;
const OBJECT_ENDER_PEARL: u8 = 65;
const THROWN_PARTICLES: usize = 8;
const PEARL_PARTICLES: usize = 32;

pub fn thrown_impact(
    system: &mut ParticleSystem,
    object: u8,
    pos: [f64; 3],
    texture: Option<Sprite>,
) {
    match object {
        OBJECT_SNOWBALL => {
            for _ in 0..THROWN_PARTICLES {
                add(system, spawn::SNOWBALL, pos, [0.0; 3], texture);
            }
        }
        OBJECT_EGG => {
            for _ in 0..THROWN_PARTICLES {
                let rng = &mut system.rng;
                let vel = [
                    (rng.unit() - 0.5) * 0.08,
                    (rng.unit() - 0.5) * 0.08,
                    (rng.unit() - 0.5) * 0.08,
                ];
                add(system, spawn::ITEM_CRACK, pos, vel, texture);
            }
        }
        OBJECT_ENDER_PEARL => {
            for _ in 0..PEARL_PARTICLES {
                let rng = &mut system.rng;
                let at = [pos[0], pos[1] + rng.unit() * 2.0, pos[2]];
                let vel = [rng.gaussian(), 0.0, rng.gaussian()];
                add(system, spawn::PORTAL, at, vel, None);
            }
        }
        _ => {}
    }
}

const RAIN_SPLASHES: f32 = 100.0;
const RAIN_SPREAD: u32 = 10;
const RAIN_HEIGHT_RANGE: f64 = 10.0;

fn stops_rain(id: u16) -> bool {
    mako_physics::blocks_movement(id) || matches!(id, 8..=11)
}

fn top_of(world: &World, x: i32, y: i32, z: i32, state: BlockState, boxes: &mut Vec<Aabb>) -> f64 {
    boxes.clear();
    let mask = Aabb::new(
        f64::from(x),
        f64::from(y),
        f64::from(z),
        f64::from(x) + 1.0,
        f64::from(y) + 1.0,
        f64::from(z) + 1.0,
    );
    mako_physics::collision_boxes(world, x, y, z, state, &mask, boxes);
    boxes
        .iter()
        .map(|b| b.max_y - f64::from(y))
        .fold(None, |top: Option<f64>, h| {
            Some(top.map_or(h, |t| t.max(h)))
        })
        .unwrap_or(1.0)
}

pub fn rain_splashes(
    system: &mut ParticleSystem,
    world: &World,
    feet: [f64; 3],
    rain: f32,
    fancy: bool,
) {
    let strength = if fancy { rain } else { rain / 2.0 };
    if strength <= 0.0 {
        return;
    }
    let mut count = (RAIN_SPLASHES * strength * strength) as u32;
    match system.setting {
        Setting::All => {}
        Setting::Decreased => count >>= 1,
        Setting::Minimal => return,
    }
    let (fx, fz) = (feet[0].floor() as i32, feet[2].floor() as i32);
    let mut boxes = std::mem::take(&mut system.boxes);
    for _ in 0..count {
        let rng = &mut system.rng;
        let x = fx + rng.below(RAIN_SPREAD) as i32 - rng.below(RAIN_SPREAD) as i32;
        let z = fz + rng.below(RAIN_SPREAD) as i32 - rng.below(RAIN_SPREAD) as i32;
        let Some(top) = world.precipitation_height(x, z, stops_rain) else {
            continue;
        };
        if f64::from(top) > feet[1] + RAIN_HEIGHT_RANGE
            || f64::from(top) < feet[1] - RAIN_HEIGHT_RANGE
            || precipitation(world.biome_at(x, z), top) != Precipitation::Rain
        {
            continue;
        }
        let below = top - 1;
        let state = world.block(x, below, z);
        let (dx, dz) = (rng.unit(), rng.unit());
        let (fx, fz) = (f64::from(x) + dx, f64::from(z) + dz);
        if matches!(state.id(), 10 | 11) {
            add(
                system,
                spawn::SMOKE,
                [fx, f64::from(below) + 0.1, fz],
                [0.0; 3],
                None,
            );
        } else if state.id() != 0 {
            let y = f64::from(below as f32 + 0.1) + top_of(world, x, below, z, state, &mut boxes);
            add(system, spawn::DROPLET, [fx, y, fz], [0.0; 3], None);
        }
    }
    system.boxes = boxes;
}

pub fn potion_swirl(
    system: &mut ParticleSystem,
    feet: [f64; 3],
    size: (f32, f32),
    colour: i32,
    ambient: bool,
) {
    let rng = &mut system.rng;
    let pos = [
        feet[0] + (rng.unit() - 0.5) * f64::from(size.0),
        feet[1] + rng.unit() * f64::from(size.1),
        feet[2] + (rng.unit() - 0.5) * f64::from(size.0),
    ];
    let vel = [
        f64::from((colour >> 16) & 0xff) / 255.0,
        f64::from((colour >> 8) & 0xff) / 255.0,
        f64::from(colour & 0xff) / 255.0,
    ];
    let id = if ambient {
        spawn::SPELL_MOB_AMBIENT
    } else {
        spawn::SPELL_MOB
    };
    add(system, id, pos, vel, None);
}

pub fn break_block(system: &mut ParticleSystem, block: [i32; 3], texture: Option<BlockTexture>) {
    for i in 0..4 {
        for j in 0..4 {
            for k in 0..4 {
                let off = [
                    (f64::from(i) + 0.5) / 4.0,
                    (f64::from(j) + 0.5) / 4.0,
                    (f64::from(k) + 0.5) / 4.0,
                ];
                let pos = [
                    f64::from(block[0]) + off[0],
                    f64::from(block[1]) + off[1],
                    f64::from(block[2]) + off[2],
                ];
                let vel = [off[0] - 0.5, off[1] - 0.5, off[2] - 0.5];
                add(system, spawn::BLOCK_CRACK, pos, vel, block_sprite(texture));
            }
        }
    }
}

pub fn hit_block(
    system: &mut ParticleSystem,
    block: [i32; 3],
    face: u8,
    texture: Option<BlockTexture>,
) {
    let mut pos = [
        f64::from(block[0]) + system.rng.unit() * 0.8 + 0.1,
        f64::from(block[1]) + system.rng.unit() * 0.8 + 0.1,
        f64::from(block[2]) + system.rng.unit() * 0.8 + 0.1,
    ];
    let margin = 0.1;
    match face {
        0 => pos[1] = f64::from(block[1]) - margin,
        1 => pos[1] = f64::from(block[1]) + 1.0 + margin,
        2 => pos[2] = f64::from(block[2]) - margin,
        3 => pos[2] = f64::from(block[2]) + 1.0 + margin,
        4 => pos[0] = f64::from(block[0]) - margin,
        _ => pos[0] = f64::from(block[0]) + 1.0 + margin,
    }
    if !system.allowed() {
        return;
    }
    if let Some(mut p) = make(
        spawn::BLOCK_CRACK,
        pos,
        [0.0; 3],
        block_sprite(texture),
        &mut system.rng,
    ) {
        for v in &mut p.vel {
            *v *= 0.2;
        }
        p.scale *= 0.6;
        system.push(p);
    }
}

pub fn sprint_dust(
    system: &mut ParticleSystem,
    feet: [f64; 3],
    motion: [f64; 3],
    texture: Option<BlockTexture>,
) {
    let jitter = |rng: &mut Rng| (rng.unit() - 0.5) * 0.6;
    let (dx, dz) = (jitter(&mut system.rng), jitter(&mut system.rng));
    let pos = [feet[0] + dx, feet[1] + 0.1, feet[2] + dz];
    let vel = [-motion[0] * 4.0, 1.5, -motion[2] * 4.0];
    add(system, spawn::BLOCK_CRACK, pos, vel, block_sprite(texture));
}

pub fn critical_wave(
    system: &mut ParticleSystem,
    world: &World,
    centre: [f64; 3],
    width: f32,
    height: f32,
    magic: bool,
    size: f32,
) {
    let id = if magic {
        spawn::CRIT_MAGIC
    } else {
        spawn::CRIT
    };
    for _ in 0..16 {
        let rng = &mut system.rng;
        let v = [rng.signed(), rng.signed(), rng.signed()];
        if v.iter().map(|axis| axis * axis).sum::<f64>() > 1.0 {
            continue;
        }
        let pos = [
            centre[0] + v[0] * f64::from(width) / 4.0,
            centre[1] + v[1] * f64::from(height) / 4.0,
            centre[2] + v[2] * f64::from(width) / 4.0,
        ];
        let vel = [v[0], v[1] + 0.2, v[2]];
        if let Some(mut particle) = make(id, pos, vel, None, &mut system.rng) {
            particle.scale *= size;
            crate::step(&mut particle, world, &mut system.boxes, &mut system.rng);
            system.push(particle);
        }
    }
}

pub fn death_puff(system: &mut ParticleSystem, feet: [f64; 3], width: f32, height: f32) {
    for _ in 0..20 {
        let rng = &mut system.rng;
        let vel = [
            rng.gaussian() * 0.02,
            rng.gaussian() * 0.02,
            rng.gaussian() * 0.02,
        ];
        let pos = [
            feet[0] + rng.unit() * f64::from(width) * 2.0 - f64::from(width),
            feet[1] + rng.unit() * f64::from(height),
            feet[2] + rng.unit() * f64::from(width) * 2.0 - f64::from(width),
        ];
        add(system, spawn::EXPLOSION_NORMAL, pos, vel, None);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_note_rises_from_above_the_block_and_takes_its_colour_from_the_pitch() {
        let mut system = ParticleSystem::new(3);
        note(&mut system, [10, 64, -4], 0);
        note(&mut system, [10, 64, -4], 8);
        let [low, high] = [system.particles()[0], system.particles()[1]];
        for p in [low, high] {
            assert_eq!(p.pos, [10.5, 65.2, -3.5]);
            assert_eq!(p.sprite, Sprite::Sheet { cell: [0, 4] });
            assert_eq!(p.max_age, 6);
            assert!(p.vel[1] > 0.15);
        }
        assert!((low.colour[0] - 0.35).abs() < 1e-6);
        assert_ne!(low.colour, high.colour);
    }

    use super::*;
    use mako_world::{Column, ColumnPos};

    const TEX: Option<BlockTexture> = Some(BlockTexture::plain([0.0, 0.0, 0.25, 0.25]));

    fn world() -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world
    }

    fn floor(world: &mut World, id: u16, biome: u8) {
        for cx in -1..=1 {
            for cz in -1..=1 {
                let mut column = Column::empty();
                column.biomes = Some(Box::new([biome; 256]));
                world.insert_column(ColumnPos { x: cx, z: cz }, column);
            }
        }
        for x in -16..32 {
            for z in -16..32 {
                world.set_block(x, 60, z, BlockState::new(id, 0));
            }
        }
    }

    #[test]
    fn rain_splashes_land_on_top_of_the_ground() {
        let mut world = World::new();
        floor(&mut world, 1, 1);
        let mut system = ParticleSystem::new(3);
        rain_splashes(&mut system, &world, [8.5, 61.0, 8.5], 1.0, true);
        assert!(system.len() > 50, "{}", system.len());
        for p in system.particles() {
            assert!((p.pos[1] - 61.1).abs() < 1e-4, "{}", p.pos[1]);
        }
        let mut weak = ParticleSystem::new(3);
        rain_splashes(&mut weak, &world, [8.5, 61.0, 8.5], 1.0, false);
        assert!(weak.len() < system.len());
        let mut dry = World::new();
        floor(&mut dry, 1, 2);
        let mut none = ParticleSystem::new(3);
        rain_splashes(&mut none, &dry, [8.5, 61.0, 8.5], 1.0, true);
        assert!(none.is_empty());
    }

    #[test]
    fn potion_swirls_take_the_metadata_colour() {
        let mut system = ParticleSystem::new(2);
        potion_swirl(&mut system, [0.0, 60.0, 0.0], (0.6, 1.8), 0xff0000, true);
        let p = system.particles()[0];
        assert_eq!(p.colour, [1.0, 0.0, 0.0]);
        assert!(p.alpha < 0.5);
    }

    #[test]
    fn breaking_a_block_throws_sixty_four_pieces() {
        let mut system = ParticleSystem::new(1);
        break_block(&mut system, [0, 5, 0], TEX);
        assert_eq!(system.len(), 64);
    }

    #[test]
    fn a_tinted_texture_colours_every_piece() {
        let mut system = ParticleSystem::new(1);
        let tinted = Some(BlockTexture {
            rect: [0.0, 0.0, 0.25, 0.25],
            tint: [0.5, 1.0, 0.25],
        });
        break_block(&mut system, [0, 5, 0], tinted);
        assert!(
            system
                .particles()
                .iter()
                .all(|p| p.colour == [0.3, 0.6, 0.15])
        );
        let mut plain = ParticleSystem::new(1);
        break_block(&mut plain, [0, 5, 0], TEX);
        assert!(plain.particles().iter().all(|p| p.colour == [0.6; 3]));
    }

    #[test]
    fn a_death_puff_throws_twenty_clouds_inside_the_hitbox() {
        let mut system = ParticleSystem::new(1);
        death_puff(&mut system, [10.0, 5.0, 10.0], 0.6, 1.8);
        assert_eq!(system.len(), 20);
        for p in system.particles() {
            assert!((9.4..=10.6).contains(&p.pos[0]));
            assert!((5.0..=6.8).contains(&p.pos[1]));
            assert!((9.4..=10.6).contains(&p.pos[2]));
        }
    }

    #[test]
    fn a_dig_hit_throws_one_piece_outside_the_hit_face() {
        let mut system = ParticleSystem::new(1);
        hit_block(&mut system, [0, 5, 0], 1, TEX);
        assert_eq!(system.len(), 1);
        assert!(system.particles()[0].pos[1] > 6.0);
    }

    #[test]
    fn no_texture_means_no_block_pieces() {
        let mut system = ParticleSystem::new(1);
        break_block(&mut system, [0, 5, 0], None);
        assert!(system.is_empty());
    }

    #[test]
    fn critical_waves_use_the_damage_particle_sprites_at_age_one() {
        for (magic, cell) in [(false, [1, 4]), (true, [2, 4])] {
            let mut system = ParticleSystem::new(1);
            critical_wave(&mut system, &world(), [0.0, 5.0, 0.0], 0.6, 1.8, magic, 1.0);
            assert!((1..=16).contains(&system.len()));
            for spark in system.particles() {
                assert_eq!(spark.sprite, crate::Sprite::Sheet { cell });
                assert_eq!(spark.age, 1);
            }
        }
    }

    #[test]
    fn critical_wave_size_scales_every_spark() {
        let mut plain = ParticleSystem::new(9);
        let mut big = ParticleSystem::new(9);
        critical_wave(&mut plain, &world(), [0.0, 5.0, 0.0], 0.6, 1.8, false, 1.0);
        critical_wave(&mut big, &world(), [0.0, 5.0, 0.0], 0.6, 1.8, false, 1.5);
        assert_eq!(plain.len(), big.len());
        for (a, b) in plain.particles().iter().zip(big.particles()) {
            assert_eq!(b.scale, a.scale * 1.5);
        }
    }
}
