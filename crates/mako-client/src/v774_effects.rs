//! The particles the 1.21.11 server asks for with the Level Particles packet,
//! and the hit effects the client makes itself (critical hit, enchanted hit,
//! sweep attack, damage indicator). They run on the shared particle system of
//! `mako-particles`; the sprites come from a sheet built from the player's own
//! 1.21.11 particle textures.

use mako_particles::spawn::{
    BLOCK_DUST, BUBBLE, CLOUD, CRIT, CRIT_MAGIC, EXPLOSION_NORMAL, FLAME, HEART, SMOKE, SMOKE_LARGE,
};
use mako_particles::{Behaviour, Particle, ParticleSystem, Rng, Setting, Sprite, make};
use mako_protocol::v774::metadata::ParticleData;
use mako_protocol::v774::play::clientbound::LevelParticles;
use mako_render::ParticleBatch;
use mako_world::World;

use crate::v774_particles::Texture;

const ID_BLOCK: i32 = 1;
const ID_BUBBLE: i32 = 3;
const ID_CLOUD: i32 = 4;
const ID_CRIT: i32 = 6;
const ID_DAMAGE_INDICATOR: i32 = 7;
const ID_ENCHANTED_HIT: i32 = 18;
const ID_EXPLOSION_EMITTER: i32 = 22;
const ID_EXPLOSION: i32 = 23;
const ID_FLAME: i32 = 32;
const ID_HEART: i32 = 45;
const ID_LARGE_SMOKE: i32 = 53;
const ID_POOF: i32 = 57;
const ID_SMOKE: i32 = 60;
const ID_SWEEP_ATTACK: i32 = 65;
const ID_BLOCK_CRUMBLE: i32 = 113;

const GENERIC_CELL: usize = 0;
const BUBBLE_CELL: usize = 32;
const FLAME_CELL: usize = 48;
const CRIT_CELL: usize = 65;
const ENCHANTED_HIT_CELL: usize = 66;
const HEART_CELL: usize = 80;
const SWEEP_CELL: usize = 128;
const DAMAGE_CELL: usize = 144;
const EXPLOSION_CELL: usize = 160;
const SWEEP_FRAMES: i32 = 8;
const EXPLOSION_FRAMES: i32 = 16;
const SWEEP_LIFETIME: i32 = 4;
const DAMAGE_LIFETIME: i32 = 20;

const NEAR_SQUARED: f64 = 32.0 * 32.0;
const FAR_SQUARED: f64 = 512.0 * 512.0;
const MAX_PER_PACKET: i32 = 1000;
const MAX_EMITTERS: usize = 64;
const TRACKING_TICKS: i32 = 3;
const TRACKING_TRIES: usize = 16;
const EXPLOSION_EMITTER_TICKS: i32 = 8;
const EXPLOSION_EMITTER_CHILDREN: usize = 6;
const EXPLOSION_EMITTER_SPREAD: f64 = 4.0;

/// The cells of the particle sheet and the 1.21.11 textures that fill them.
/// The first 128 cells keep the layout the shared particle system expects.
pub fn sheet_cells() -> Vec<(usize, String)> {
    let mut cells = Vec::new();
    for frame in 0..8 {
        cells.push((GENERIC_CELL + frame, format!("generic_{frame}")));
        cells.push((SWEEP_CELL + frame, format!("sweep_{frame}")));
    }
    for frame in 0..EXPLOSION_FRAMES as usize {
        cells.push((EXPLOSION_CELL + frame, format!("explosion_{frame}")));
    }
    for (cell, name) in [
        (BUBBLE_CELL, "bubble"),
        (FLAME_CELL, "flame"),
        (CRIT_CELL, "critical_hit"),
        (ENCHANTED_HIT_CELL, "critical_hit"),
        (HEART_CELL, "heart"),
        (DAMAGE_CELL, "damage"),
    ] {
        cells.push((cell, name.to_string()));
    }
    cells
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain(i32),
    Block,
    Sweep,
    Explosion,
    ExplosionEmitter,
    Damage,
}

/// The effect for a 1.21.11 particle type id, `None` for the types the client
/// does not draw yet.
fn kind(id: i32) -> Option<Kind> {
    Some(match id {
        ID_CRIT => Kind::Plain(CRIT),
        ID_ENCHANTED_HIT => Kind::Plain(CRIT_MAGIC),
        ID_DAMAGE_INDICATOR => Kind::Damage,
        ID_SWEEP_ATTACK => Kind::Sweep,
        ID_EXPLOSION => Kind::Explosion,
        ID_EXPLOSION_EMITTER => Kind::ExplosionEmitter,
        ID_SMOKE => Kind::Plain(SMOKE),
        ID_LARGE_SMOKE => Kind::Plain(SMOKE_LARGE),
        ID_POOF => Kind::Plain(EXPLOSION_NORMAL),
        ID_CLOUD => Kind::Plain(CLOUD),
        ID_FLAME => Kind::Plain(FLAME),
        ID_HEART => Kind::Plain(HEART),
        ID_BUBBLE => Kind::Plain(BUBBLE),
        ID_BLOCK | ID_BLOCK_CRUMBLE => Kind::Block,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EmitterKind {
    Tracking {
        base: [f64; 3],
        width: f64,
        height: f64,
        magic: bool,
    },
    Explosion {
        pos: [f64; 3],
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Emitter {
    kind: EmitterKind,
    age: i32,
}

pub struct Effects {
    system: ParticleSystem,
    world: World,
    emitters: Vec<Emitter>,
}

fn frames(pos: [f64; 3], first: usize, count: i32, max_age: i32) -> Particle {
    let mut particle = Particle::new(
        pos,
        [0.0; 3],
        Behaviour::Frames {
            first: first as i32,
            frames: count,
        },
    );
    particle.collides = false;
    particle.full_bright = true;
    particle.max_age = max_age;
    particle.set_index(first as i32);
    particle
}

impl Effects {
    pub fn new(seed: u64) -> Self {
        Self {
            system: ParticleSystem::new(seed),
            world: World::new(),
            emitters: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.system.clear();
        self.emitters.clear();
    }

    pub fn set_setting(&mut self, setting: Setting) {
        self.system.setting = setting;
    }

    fn spawn(&mut self, kind: Kind, pos: [f64; 3], vel: [f64; 3], sprite: Option<Sprite>) {
        let rng = &mut self.system.rng;
        let particle = match kind {
            Kind::Plain(id) => make(id, pos, vel, None, rng),
            Kind::Block => make(BLOCK_DUST, pos, vel, sprite, rng),
            Kind::Sweep => Some(sweep(pos, vel[0], rng)),
            Kind::Explosion => Some(explosion(pos, vel[0], rng)),
            Kind::Damage => {
                make(CRIT, pos, [vel[0], vel[1] + 1.0, vel[2]], None, rng).map(|mut particle| {
                    particle.max_age = DAMAGE_LIFETIME;
                    particle.set_index(DAMAGE_CELL as i32);
                    particle
                })
            }
            Kind::ExplosionEmitter => None,
        };
        if let Some(particle) = particle {
            self.system.push(particle);
        }
    }

    /// Handles a Level Particles packet. `block` gives the particle texture
    /// of a block state id. `eye` is the camera position.
    pub fn on_packet(
        &mut self,
        packet: &LevelParticles,
        eye: [f64; 3],
        block: impl Fn(i32) -> Option<Texture>,
    ) {
        let Some(kind) = kind(packet.particle.id) else {
            return;
        };
        let at = packet.position;
        let distance: f64 = [0, 1, 2]
            .map(|axis| (eye[axis] - at[axis]).powi(2))
            .iter()
            .sum();
        let limit = if packet.long_distance {
            FAR_SQUARED
        } else {
            NEAR_SQUARED
        };
        if distance > limit {
            return;
        }
        let sprite = match (&packet.particle.data, kind) {
            (ParticleData::BlockState(state), Kind::Block) => {
                let texture = block(*state);
                match texture {
                    Some(texture) => Some(Sprite::Block {
                        rect: texture.rect,
                        tint: texture.tint,
                    }),
                    None => return,
                }
            }
            (_, Kind::Block) => return,
            _ => None,
        };
        if kind == Kind::ExplosionEmitter {
            self.add_emitter(EmitterKind::Explosion { pos: at });
            return;
        }
        let always = packet.always_show;
        if packet.count == 0 {
            let vel = [0, 1, 2].map(|axis| f64::from(packet.offset[axis] * packet.speed));
            if always || self.system.allowed() {
                self.spawn(kind, at, vel, sprite);
            }
            return;
        }
        let speed = f64::from(packet.speed);
        let count = packet.count.clamp(0, MAX_PER_PACKET) as usize;
        for _ in 0..count {
            if !always && !self.system.allowed() {
                continue;
            }
            let rng = &mut self.system.rng;
            let pos =
                [0, 1, 2].map(|axis| at[axis] + rng.gaussian() * f64::from(packet.offset[axis]));
            let vel = [
                rng.gaussian() * speed,
                rng.gaussian() * speed,
                rng.gaussian() * speed,
            ];
            self.spawn(kind, pos, vel, sprite);
        }
    }

    fn add_emitter(&mut self, kind: EmitterKind) {
        if self.emitters.len() < MAX_EMITTERS {
            self.emitters.push(Emitter { kind, age: 0 });
        }
    }

    /// The burst of critical hit (or, with `magic`, enchanted hit) particles
    /// around a struck entity: three ticks of up to sixteen particles inside
    /// its box, like the server's Animate packet with action 4 or 5 makes.
    /// `feet` is the entity position, `width` and `height` its box.
    pub fn crit_burst(&mut self, feet: [f64; 3], width: f64, height: f64, magic: bool) {
        self.add_emitter(EmitterKind::Tracking {
            base: feet,
            width,
            height,
            magic,
        });
    }

    fn tick_emitters(&mut self) {
        let mut emitters = std::mem::take(&mut self.emitters);
        for emitter in &mut emitters {
            match emitter.kind {
                EmitterKind::Tracking {
                    base,
                    width,
                    height,
                    magic,
                } => {
                    let id = if magic { CRIT_MAGIC } else { CRIT };
                    for _ in 0..TRACKING_TRIES {
                        let rng = &mut self.system.rng;
                        let d = [rng.signed(), rng.signed(), rng.signed()];
                        if d.iter().map(|v| v * v).sum::<f64>() > 1.0 {
                            continue;
                        }
                        if !self.system.allowed() {
                            continue;
                        }
                        let pos = [
                            base[0] + width * d[0] / 4.0,
                            base[1] + height * (0.5 + d[1] / 4.0),
                            base[2] + width * d[2] / 4.0,
                        ];
                        self.spawn(Kind::Plain(id), pos, [d[0], d[1] + 0.2, d[2]], None);
                    }
                }
                EmitterKind::Explosion { pos } => {
                    let scale = f64::from(emitter.age as f32 / EXPLOSION_EMITTER_TICKS as f32);
                    for _ in 0..EXPLOSION_EMITTER_CHILDREN {
                        let rng = &mut self.system.rng;
                        let at = [0, 1, 2].map(|axis| {
                            pos[axis] + (rng.unit() - rng.unit()) * EXPLOSION_EMITTER_SPREAD
                        });
                        self.spawn(Kind::Explosion, at, [scale, 0.0, 0.0], None);
                    }
                }
            }
            emitter.age += 1;
        }
        emitters.retain(|emitter| {
            let life = match emitter.kind {
                EmitterKind::Tracking { .. } => TRACKING_TICKS,
                EmitterKind::Explosion { .. } => EXPLOSION_EMITTER_TICKS,
            };
            emitter.age < life
        });
        self.emitters = emitters;
    }

    /// Advances every particle one game tick. `light` gives the sky and block
    /// light at a block position.
    pub fn tick(&mut self, light: impl Fn(i32, i32, i32) -> [u8; 2]) {
        self.tick_emitters();
        self.system.tick_with_light(&self.world, light);
    }

    /// Adds the particles to the batch. It clears the batch first, so call it
    /// before the other particle layers fill theirs.
    pub fn fill(&self, batch: &mut ParticleBatch, partial: f64) {
        self.system.fill(batch, partial);
    }
}

fn sweep(pos: [f64; 3], strength: f64, rng: &mut Rng) -> Particle {
    let mut particle = frames(pos, SWEEP_CELL, SWEEP_FRAMES, SWEEP_LIFETIME);
    let shade = (rng.unit() * 0.6 + 0.4) as f32;
    particle.colour = [shade; 3];
    particle.scale = 10.0 * (1.0 - strength as f32 * 0.5);
    particle
}

fn explosion(pos: [f64; 3], progress: f64, rng: &mut Rng) -> Particle {
    let mut particle = frames(
        pos,
        EXPLOSION_CELL,
        EXPLOSION_FRAMES,
        6 + rng.below(4) as i32,
    );
    let shade = (rng.unit() * 0.6 + 0.4) as f32;
    particle.colour = [shade; 3];
    particle.scale = 20.0 * (1.0 - progress as f32 * 0.5);
    particle
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::metadata::Particle as WireParticle;

    use super::*;

    fn packet(id: i32, count: i32, at: [f64; 3]) -> LevelParticles {
        LevelParticles {
            long_distance: false,
            always_show: true,
            position: at,
            offset: [0.25, 0.25, 0.25],
            speed: 0.1,
            count,
            particle: WireParticle {
                id,
                data: ParticleData::None,
            },
        }
    }

    const EYE: [f64; 3] = [0.0, 64.0, 0.0];

    fn no_block(_: i32) -> Option<Texture> {
        None
    }

    fn lit(_: i32, _: i32, _: i32) -> [u8; 2] {
        [12, 3]
    }

    #[test]
    fn the_hit_particle_ids_match_the_1_21_11_registry_order() {
        assert_eq!(kind(6), Some(Kind::Plain(CRIT)));
        assert_eq!(kind(7), Some(Kind::Damage));
        assert_eq!(kind(18), Some(Kind::Plain(CRIT_MAGIC)));
        assert_eq!(kind(65), Some(Kind::Sweep));
        assert_eq!(kind(23), Some(Kind::Explosion));
        assert_eq!(kind(22), Some(Kind::ExplosionEmitter));
        assert_eq!(kind(60), Some(Kind::Plain(SMOKE)));
        assert_eq!(kind(53), Some(Kind::Plain(SMOKE_LARGE)));
        assert_eq!(kind(1), Some(Kind::Block));
        assert_eq!(kind(113), Some(Kind::Block));
    }

    #[test]
    fn unknown_particle_types_are_skipped() {
        let mut effects = Effects::new(1);
        for id in [0, 5, 14, 47, 103, 114, 500, -1] {
            effects.on_packet(&packet(id, 4, [0.0; 3]), [0.0; 3], no_block);
        }
        assert_eq!(effects.system.len(), 0);
    }

    #[test]
    fn a_packet_spawns_its_count_inside_the_range() {
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(ID_CRIT, 12, [1.0, 64.0, 1.0]), EYE, no_block);
        assert_eq!(effects.system.len(), 12);
        let mut far = packet(ID_CRIT, 12, [100.0, 64.0, 0.0]);
        effects.on_packet(&far, EYE, no_block);
        assert_eq!(effects.system.len(), 12);
        far.long_distance = true;
        effects.on_packet(&far, EYE, no_block);
        assert_eq!(effects.system.len(), 24);
        effects.on_packet(&packet(ID_CRIT, 0, [1.0, 64.0, 1.0]), EYE, no_block);
        assert_eq!(effects.system.len(), 25);
    }

    #[test]
    fn a_huge_count_is_capped() {
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(ID_SMOKE, 100_000, [0.0; 3]), [0.0; 3], no_block);
        assert_eq!(effects.system.len(), MAX_PER_PACKET as usize);
    }

    #[test]
    fn the_particle_setting_thins_out_packets_unless_always_show() {
        let mut effects = Effects::new(3);
        effects.set_setting(Setting::Minimal);
        let mut shown = packet(ID_CRIT, 20, [0.0; 3]);
        shown.always_show = false;
        effects.on_packet(&shown, [0.0; 3], no_block);
        assert_eq!(effects.system.len(), 0);
        shown.always_show = true;
        effects.on_packet(&shown, [0.0; 3], no_block);
        assert_eq!(effects.system.len(), 20);
    }

    #[test]
    fn a_block_particle_needs_the_block_state_and_its_texture() {
        let mut effects = Effects::new(1);
        let mut block = packet(ID_BLOCK, 5, [0.0; 3]);
        effects.on_packet(&block, [0.0; 3], |_| unreachable!());
        assert_eq!(effects.system.len(), 0);
        block.particle.data = ParticleData::BlockState(9);
        effects.on_packet(&block, [0.0; 3], no_block);
        assert_eq!(effects.system.len(), 0);
        let texture = Texture {
            rect: [0.25, 0.5, 0.5, 0.75],
            tint: [1.0; 3],
        };
        effects.on_packet(&block, [0.0; 3], |state| {
            assert_eq!(state, 9);
            Some(texture)
        });
        assert_eq!(effects.system.len(), 5);
        assert!(
            effects
                .system
                .particles()
                .iter()
                .all(|p| matches!(p.sprite, Sprite::Block { .. }))
        );
    }

    #[test]
    fn a_sweep_slash_plays_eight_frames_in_four_ticks() {
        let mut effects = Effects::new(1);
        effects.spawn(Kind::Sweep, [0.0, 70.0, 0.0], [1.0, 0.0, 0.0], None);
        let cell = |effects: &Effects| match effects.system.particles()[0].sprite {
            Sprite::Sheet { cell } => cell[1] * 16 + cell[0],
            _ => -1,
        };
        assert_eq!(cell(&effects), SWEEP_CELL as i32);
        assert!((effects.system.particles()[0].scale - 5.0).abs() < 1e-6);
        let mut seen = Vec::new();
        for _ in 0..4 {
            effects.tick(lit);
            seen.push(cell(&effects) - SWEEP_CELL as i32);
        }
        assert_eq!(seen, [1, 3, 5, 7]);
        effects.tick(lit);
        assert_eq!(effects.system.len(), 0);
    }

    #[test]
    fn a_damage_indicator_lives_twenty_ticks_and_rises() {
        let mut effects = Effects::new(1);
        effects.on_packet(
            &packet(ID_DAMAGE_INDICATOR, 0, [0.0; 3]),
            [0.0; 3],
            no_block,
        );
        let particle = effects.system.particles()[0];
        assert_eq!(particle.max_age, DAMAGE_LIFETIME);
        assert!(particle.vel[1] > 0.2);
        assert_eq!(
            particle.sprite,
            Sprite::Sheet {
                cell: [DAMAGE_CELL as i32 % 16, DAMAGE_CELL as i32 / 16]
            }
        );
    }

    #[test]
    fn a_crit_burst_spawns_for_three_ticks_inside_the_entity() {
        let mut effects = Effects::new(2);
        effects.crit_burst([10.0, 64.0, 10.0], 0.6, 1.8, false);
        let mut total = 0;
        for tick in 0..5 {
            effects.tick(lit);
            if tick == 2 {
                total = effects.system.len();
            }
        }
        assert!(total > 10 && total <= 3 * TRACKING_TRIES, "{total}");
        assert!(effects.emitters.is_empty());
        for particle in effects.system.particles() {
            assert!((particle.pos[0] - 10.0).abs() < 3.0);
            assert!(particle.pos[1] > 63.0 && particle.pos[1] < 70.0);
        }
    }

    #[test]
    fn an_explosion_emitter_ends_after_eight_ticks() {
        let mut effects = Effects::new(1);
        effects.on_packet(
            &packet(ID_EXPLOSION_EMITTER, 0, [0.0; 3]),
            [0.0; 3],
            no_block,
        );
        assert_eq!(effects.emitters.len(), 1);
        for _ in 0..8 {
            effects.tick(lit);
        }
        assert!(effects.emitters.is_empty());
        assert!(!effects.system.is_empty());
    }

    #[test]
    fn fill_puts_sheet_particles_in_the_sheet_layer_with_the_world_light() {
        let mut effects = Effects::new(1);
        effects.spawn(Kind::Sweep, [0.0, 70.0, 0.0], [0.0, 0.0, 0.0], None);
        effects.tick(lit);
        let mut batch = ParticleBatch::default();
        effects.fill(&mut batch, 1.0);
        assert_eq!(batch.sheet.len(), 1);
        assert!(batch.blocks.is_empty());
    }

    #[test]
    fn the_sheet_has_a_cell_for_every_sprite_the_effects_use() {
        let cells = sheet_cells();
        for cell in [
            CRIT_CELL,
            ENCHANTED_HIT_CELL,
            DAMAGE_CELL,
            SWEEP_CELL + 7,
            EXPLOSION_CELL + 15,
            GENERIC_CELL + 7,
        ] {
            assert!(cells.iter().any(|(c, _)| *c == cell), "{cell}");
        }
        assert!(cells.iter().all(|(c, _)| *c < 256));
    }
}
