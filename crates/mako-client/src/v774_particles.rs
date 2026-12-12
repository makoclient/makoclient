//! Block particles in the 1.21.11 world: the pieces that fly off a broken
//! block and the specks that fall off the face being mined. They are plain
//! billboards in the renderer's block layer, textured with a quarter of the
//! block's particle texture.

use mako_particles::Rng;
use mako_physics_v774::InteractionPacket;
use mako_physics_v774::{Aabb, CollisionWorld, collide_swept};
use mako_render::{ParticleBatch, ParticleInstance};

use crate::v774_player::Outgoing;

const CAP: usize = 4096;
const GRID: i32 = 4;
const GRAVITY: f64 = 0.04;
const DRAG: f64 = 0.98;
const GROUND_FRICTION: f64 = 0.7;
const SIZE: f64 = 0.2;
const SHADE: f32 = 0.6;
const HIT_POWER: f64 = 0.2;
const HIT_SCALE: f32 = 0.6;
const HIT_MARGIN: f64 = 0.1;
const LIFETIME: f64 = 4.0;
const QUAD_HALF: f32 = 0.1;
const FACE_AXIS: [usize; 6] = [1, 1, 2, 2, 0, 0];
const ACTION_START_DESTROY: i32 = 0;
const ACTION_STOP_DESTROY: i32 = 2;

type Box3 = [[f32; 3]; 2];

/// The block's particle texture: its atlas rectangle `[u0, v0, u1, v1]` and
/// the tint multiplied into every piece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Texture {
    pub rect: [f32; 4],
    pub tint: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Particle {
    pos: [f64; 3],
    prev: [f64; 3],
    vel: [f64; 3],
    age: i32,
    max_age: i32,
    half_size: f32,
    colour: [f32; 3],
    rect: [f32; 4],
    on_ground: bool,
    light: [u8; 2],
}

/// The blocks the player breaks with the packets of this tick, for the break
/// particles (the server does not send Level Event 2001 to the breaker). A
/// block breaks with Stop Destroy, or with Start Destroy alone when no dig
/// goes on afterwards (a block that breaks on the first tick).
pub fn broken_blocks(packets: &[Outgoing], digging: bool) -> Vec<[i32; 3]> {
    let mut broken = Vec::new();
    for (index, packet) in packets.iter().enumerate() {
        let Outgoing::Interact(InteractionPacket::Action(action)) = packet else {
            continue;
        };
        let stop_follows = matches!(
            packets.get(index + 1),
            Some(Outgoing::Interact(InteractionPacket::Action(next)))
                if next.status == ACTION_STOP_DESTROY && next.location == action.location
        );
        let breaks = action.status == ACTION_STOP_DESTROY
            || (action.status == ACTION_START_DESTROY && !digging && !stop_follows);
        if breaks {
            broken.push([action.location.x, action.location.y, action.location.z]);
        }
    }
    broken
}

/// A random 4x4-pixel piece of a 16x16 texture: a quarter of its width and
/// height at any offset that keeps it inside.
fn sub_rect(rect: [f32; 4], rng: &mut Rng) -> [f32; 4] {
    let width = (rect[2] - rect[0]) / 4.0;
    let height = (rect[3] - rect[1]) / 4.0;
    let u = rect[0] + width * rng.unit() as f32 * 3.0;
    let v = rect[1] + height * rng.unit() as f32 * 3.0;
    [u, v, u + width, v + height]
}

/// The tint a block's particles take from the colour the mesher paints its
/// tinted faces (`None` for untinted blocks). A grass block stays white: its
/// particle texture is dirt.
pub fn tint_of(short_name: &str, mesher_rgb: Option<u32>) -> [f32; 3] {
    match mesher_rgb {
        Some(rgb) if short_name != "grass_block" => {
            [16, 8, 0].map(|shift| ((rgb >> shift) & 0xFF) as f32 / 255.0)
        }
        _ => [1.0; 3],
    }
}

impl Particle {
    fn new(rng: &mut Rng, pos: [f64; 3], push: [f64; 3], texture: Texture) -> Self {
        let mut kick = push.map(|v| v + rng.signed() * 0.4);
        let speed = (rng.unit() + rng.unit() + 1.0) * 0.15;
        let length = kick.iter().map(|v| v * v).sum::<f64>().sqrt();
        if length > 0.0 {
            kick = kick.map(|v| v / length * speed * 0.4);
        }
        kick[1] += 0.1;
        let max_age = ((LIFETIME / (rng.unit() * 0.9 + 0.1)) as i32).max(1);
        let half_size = QUAD_HALF * (rng.unit() as f32 * 0.5 + 0.5);
        Self {
            pos,
            prev: pos,
            vel: kick,
            age: 0,
            max_age,
            half_size,
            colour: texture.tint.map(|channel| channel * SHADE),
            rect: sub_rect(texture.rect, rng),
            on_ground: false,
            light: [15, 0],
        }
    }

    fn bounds(&self) -> Aabb {
        let half = SIZE / 2.0;
        Aabb::new(
            self.pos[0] - half,
            self.pos[1],
            self.pos[2] - half,
            self.pos[0] + half,
            self.pos[1] + SIZE,
            self.pos[2] + half,
        )
    }

    /// One game tick: age, gravity, collision, drag and friction. `false`
    /// once the particle has lived its time.
    fn step(&mut self, world: &impl CollisionWorld) -> bool {
        self.prev = self.pos;
        if self.age >= self.max_age {
            return false;
        }
        self.age += 1;
        self.vel[1] -= GRAVITY;
        let moved = collide_swept(
            &self.bounds(),
            self.vel[0],
            self.vel[1],
            self.vel[2],
            0.0,
            false,
            world,
        );
        self.pos = [
            self.pos[0] + moved.dx,
            self.pos[1] + moved.dy,
            self.pos[2] + moved.dz,
        ];
        self.on_ground = moved.collided_y && self.vel[1] < 0.0;
        for (velocity, collided) in
            self.vel
                .iter_mut()
                .zip([moved.collided_x, moved.collided_y, moved.collided_z])
        {
            if collided {
                *velocity = 0.0;
            }
        }
        self.vel = self.vel.map(|v| v * DRAG);
        if self.on_ground {
            self.vel[0] *= GROUND_FRICTION;
            self.vel[2] *= GROUND_FRICTION;
        }
        true
    }
}

pub struct BlockParticles {
    items: Vec<Particle>,
    cursor: usize,
    rng: Rng,
}

impl BlockParticles {
    pub fn new(seed: u64) -> Self {
        Self {
            items: Vec::new(),
            cursor: 0,
            rng: Rng::new(seed),
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.cursor = 0;
    }

    fn push(&mut self, particle: Particle) {
        if self.items.len() < CAP {
            self.items.push(particle);
        } else {
            self.items[self.cursor] = particle;
            self.cursor = (self.cursor + 1) % CAP;
        }
    }

    /// The pieces of a broken block: a 4x4x4 grid of them, each pushed away
    /// from the block's centre.
    pub fn destroy(&mut self, block: [i32; 3], texture: Texture) {
        for i in 0..GRID {
            for j in 0..GRID {
                for k in 0..GRID {
                    let offset = [i, j, k].map(|n| (f64::from(n) + 0.5) / f64::from(GRID));
                    let pos = [0, 1, 2].map(|axis| f64::from(block[axis]) + offset[axis]);
                    let push = offset.map(|v| v - 0.5);
                    let particle = Particle::new(&mut self.rng, pos, push, texture);
                    self.push(particle);
                }
            }
        }
    }

    /// One speck off the face being mined, `face` in the order down, up,
    /// north, south, west, east, spawned just outside the block's shape.
    pub fn hit(&mut self, block: [i32; 3], face: u8, shape: Box3, texture: Texture) {
        let [min, max] = shape.map(|corner| corner.map(f64::from));
        let mut pos = [0, 1, 2].map(|axis| {
            f64::from(block[axis])
                + self.rng.unit() * (max[axis] - min[axis] - SIZE)
                + HIT_MARGIN
                + min[axis]
        });
        let axis = FACE_AXIS[usize::from(face).min(5)];
        pos[axis] = f64::from(block[axis])
            + if face.is_multiple_of(2) {
                min[axis] - HIT_MARGIN
            } else {
                max[axis] + HIT_MARGIN
            };
        let mut particle = Particle::new(&mut self.rng, pos, [0.0; 3], texture);
        particle.vel = [
            particle.vel[0] * HIT_POWER,
            (particle.vel[1] - 0.1) * HIT_POWER + 0.1,
            particle.vel[2] * HIT_POWER,
        ];
        particle.half_size *= HIT_SCALE;
        self.push(particle);
    }

    /// Advances every particle one game tick. `light` gives the sky and block
    /// light at a block position.
    pub fn tick(&mut self, world: &impl CollisionWorld, light: impl Fn(i32, i32, i32) -> [u8; 2]) {
        self.items.retain_mut(|particle| {
            let alive = particle.step(world);
            if alive {
                let [x, y, z] = particle.pos.map(|v| v.floor() as i32);
                particle.light = light(x, y, z);
            }
            alive
        });
        if self.cursor >= self.items.len() {
            self.cursor = 0;
        }
    }

    /// Adds the particles to the batch's block layer, `partial` of the way
    /// from the last tick to this one.
    pub fn fill(&self, batch: &mut ParticleBatch, partial: f64) {
        let t = partial.clamp(0.0, 1.0);
        // Relative to the batch's origin in f64, like every other particle.
        let origin = batch.origin.as_dvec3().to_array();
        for particle in &self.items {
            let position = [0, 1, 2].map(|axis| {
                let at = particle.prev[axis] + (particle.pos[axis] - particle.prev[axis]) * t;
                (at - origin[axis]) as f32
            });
            let [red, green, blue] = particle
                .colour
                .map(|channel| (channel.clamp(0.0, 1.0) * 255.0) as u8);
            batch.blocks.push(ParticleInstance {
                position,
                half_size: particle.half_size,
                uv: particle.rect,
                color: [red, green, blue, 255],
                light: ParticleInstance::lit(particle.light[0], particle.light[1]),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::BlockPhysics;
    use mako_physics_v774::collision::push_block_boxes;
    use mako_protocol::v774::entities::serverbound::PlayerAction;
    use mako_protocol::v774::play::BlockPos;

    use super::*;

    /// A world of solid blocks below a height, for the physics tests.
    struct Floor {
        top: i32,
    }

    impl CollisionWorld for Floor {
        fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
            if y < self.top {
                BlockPhysics::SOLID
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    const STONE: Texture = Texture {
        rect: [0.25, 0.5, 0.5, 0.75],
        tint: [1.0; 3],
    };
    const CUBE: Box3 = [[0.0; 3], [1.0; 3]];

    fn action(status: i32, x: i32) -> Outgoing {
        Outgoing::Interact(InteractionPacket::Action(PlayerAction {
            status,
            location: BlockPos { x, y: 64, z: 0 },
            face: 1,
            sequence: 1,
        }))
    }

    #[test]
    fn a_stop_destroy_breaks_a_block_and_a_lone_start_only_when_no_dig_goes_on() {
        let stop = [action(0, 1), action(2, 1)];
        assert_eq!(broken_blocks(&stop, false), [[1, 64, 0]]);
        let instant = [action(0, 2)];
        assert_eq!(broken_blocks(&instant, false), [[2, 64, 0]]);
        assert!(broken_blocks(&instant, true).is_empty());
        assert!(broken_blocks(&[action(1, 2)], false).is_empty());
        assert!(broken_blocks(&[], false).is_empty());
    }

    #[test]
    fn a_broken_block_throws_a_four_by_four_by_four_grid() {
        let mut particles = BlockParticles::new(1);
        let block = [10, 64, -3];
        particles.destroy(block, STONE);
        assert_eq!(particles.items.len(), 64);
        let mut cells: Vec<[i32; 3]> = particles
            .items
            .iter()
            .map(|p| {
                [0, 1, 2].map(|axis| {
                    let local = p.pos[axis] - f64::from(block[axis]);
                    assert!((0.0..1.0).contains(&local));
                    (local * 4.0).floor() as i32
                })
            })
            .collect();
        cells.sort_unstable();
        cells.dedup();
        assert_eq!(cells.len(), 64);
        assert!(particles.items.iter().all(|p| p.pos == p.prev));
    }

    #[test]
    fn spawn_velocity_size_and_lifetime_stay_in_vanilla_ranges() {
        let mut particles = BlockParticles::new(7);
        for _ in 0..20 {
            particles.destroy([0; 3], STONE);
        }
        for p in &particles.items {
            let speed = (p.vel[0].powi(2) + (p.vel[1] - 0.1).powi(2) + p.vel[2].powi(2)).sqrt();
            assert!(speed <= 3.0 * 0.15 * 0.4 + 1e-9, "{speed}");
            assert!(speed >= 0.15 * 0.4 - 1e-9, "{speed}");
            assert!((4..=40).contains(&p.max_age), "{}", p.max_age);
            assert!((0.05..=0.1).contains(&p.half_size), "{}", p.half_size);
            assert!((p.colour[0] - 0.6).abs() < 1e-6);
        }
        assert!(particles.items.iter().any(|p| p.max_age >= 20));
        assert!(particles.items.iter().any(|p| p.vel[0] > 0.0));
        assert!(particles.items.iter().any(|p| p.vel[0] < 0.0));
    }

    #[test]
    fn a_piece_is_a_quarter_of_the_texture_inside_it() {
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let [u0, v0, u1, v1] = sub_rect(STONE.rect, &mut rng);
            assert!((u1 - u0 - 0.0625).abs() < 1e-6 && (v1 - v0 - 0.0625).abs() < 1e-6);
            assert!(
                u0 >= 0.25 && u1 <= 0.5 && v0 >= 0.5 && v1 <= 0.75,
                "{u0} {v0}"
            );
        }
    }

    #[test]
    fn a_tick_applies_gravity_then_drag() {
        let mut p = Particle::new(&mut Rng::new(1), [0.5, 10.0, 0.5], [0.0; 3], STONE);
        p.vel = [0.1, 0.2, 0.0];
        assert!(p.step(&Floor { top: 0 }));
        assert!((p.vel[1] - (0.2 - 0.04) * 0.98).abs() < 1e-12);
        assert!((p.vel[0] - 0.1 * 0.98).abs() < 1e-12);
        assert!((p.pos[1] - (10.0 + 0.2 - 0.04)).abs() < 1e-9);
        assert!((p.pos[0] - 0.6).abs() < 1e-9);
        assert_eq!(p.prev, [0.5, 10.0, 0.5]);
        assert!(!p.on_ground);
    }

    #[test]
    fn a_piece_lands_on_the_floor_slows_down_and_expires() {
        let world = Floor { top: 5 };
        let mut p = Particle::new(&mut Rng::new(1), [0.5, 5.3, 0.5], [0.0; 3], STONE);
        p.vel = [0.1, 0.0, 0.0];
        p.max_age = 12;
        for _ in 0..8 {
            assert!(p.step(&world));
        }
        assert!(p.on_ground);
        assert!((p.pos[1] - 5.0).abs() < 1e-9, "{}", p.pos[1]);
        let before = p.vel[0];
        assert!(p.step(&world));
        assert!((p.vel[0] - before * 0.98 * 0.7).abs() < 1e-12);
        while p.step(&world) {}
        assert_eq!(p.age, 12);
    }

    #[test]
    fn a_hit_speck_spawns_just_outside_the_face_and_is_small_and_slow() {
        let mut particles = BlockParticles::new(5);
        let slab: Box3 = [[0.0; 3], [1.0, 0.5, 1.0]];
        for face in 0..6u8 {
            particles.hit([2, 70, 2], face, slab, STONE);
        }
        let p = &particles.items;
        assert_eq!(p.len(), 6);
        assert!((p[0].pos[1] - 69.9).abs() < 1e-9);
        assert!((p[1].pos[1] - 70.6).abs() < 1e-9);
        assert!((p[2].pos[2] - 1.9).abs() < 1e-9);
        assert!((p[3].pos[2] - 3.1).abs() < 1e-9);
        assert!((p[4].pos[0] - 1.9).abs() < 1e-9);
        assert!((p[5].pos[0] - 3.1).abs() < 1e-9);
        for speck in p {
            assert!(speck.half_size <= 0.1 * 0.6 + 1e-6);
            assert!(speck.vel[0].abs() <= 0.18 * 0.2 + 1e-9);
            assert!((speck.vel[1] - 0.1).abs() <= 0.18 * 0.2 + 1e-9);
            assert!(speck.pos[0] >= 1.9 && speck.pos[0] <= 3.1);
            assert!(speck.pos[1] >= 69.9 && speck.pos[1] <= 70.6);
        }
        let mut full = BlockParticles::new(5);
        full.hit([0; 3], 1, CUBE, STONE);
        assert!((full.items[0].pos[1] - 1.1).abs() < 1e-9);
    }

    #[test]
    fn grass_and_leaf_tints_apply_but_a_grass_block_stays_white() {
        assert_eq!(tint_of("stone", None), [1.0; 3]);
        assert_eq!(tint_of("grass_block", Some(0x7C_BD_6B)), [1.0; 3]);
        let leaves = tint_of("oak_leaves", Some(0x48_B5_18));
        assert!((leaves[0] - 72.0 / 255.0).abs() < 1e-6);
        assert!((leaves[1] - 181.0 / 255.0).abs() < 1e-6);
        assert!((leaves[2] - 24.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn ticking_removes_expired_pieces_and_fill_interpolates() {
        let world = Floor { top: 0 };
        let mut particles = BlockParticles::new(9);
        particles.destroy([0, 20, 0], STONE);
        for _ in 0..41 {
            particles.tick(&world, |_, _, _| [12, 3]);
        }
        assert!(particles.items.is_empty());
        particles.destroy([0, 20, 0], STONE);
        particles.tick(&world, |_, _, _| [12, 3]);
        let mut batch = ParticleBatch::default();
        particles.fill(&mut batch, 0.5);
        assert_eq!(batch.blocks.len(), 64);
        let (first, instance) = (&particles.items[0], &batch.blocks[0]);
        let middle = (first.prev[1] + first.pos[1]) / 2.0;
        assert!((f64::from(instance.position[1]) - middle).abs() < 1e-4);
        assert_eq!(instance.light, ParticleInstance::lit(12, 3));
        assert_eq!(instance.uv, first.rect);
        assert!(batch.sheet.is_empty() && batch.items.is_empty());
    }

    #[test]
    fn the_ring_overwrites_the_oldest_pieces_at_the_cap() {
        let mut particles = BlockParticles::new(2);
        for _ in 0..70 {
            particles.destroy([0; 3], STONE);
        }
        assert_eq!(particles.items.len(), CAP);
        assert_eq!(particles.cursor, (70 * 64 - CAP) % CAP);
    }
}
