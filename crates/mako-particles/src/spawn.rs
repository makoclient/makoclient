use mako_protocol::play::particle::Particle as Packet;

use crate::{Behaviour, Particle, ParticleSystem, Rng, Sprite};

pub const EXPLOSION_NORMAL: i32 = 0;
pub const EXPLOSION_LARGE: i32 = 1;
pub const EXPLOSION_HUGE: i32 = 2;
pub const FIREWORKS_SPARK: i32 = 3;
pub const BUBBLE: i32 = 4;
pub const WATER_SPLASH: i32 = 5;
pub const WATER_WAKE: i32 = 6;
pub const SUSPENDED: i32 = 7;
pub const DEPTH_SUSPENDED: i32 = 8;
pub const CRIT: i32 = 9;
pub const CRIT_MAGIC: i32 = 10;
pub const SMOKE: i32 = 11;
pub const SMOKE_LARGE: i32 = 12;
pub const SPELL: i32 = 13;
pub const SPELL_INSTANT: i32 = 14;
pub const SPELL_MOB: i32 = 15;
pub const SPELL_MOB_AMBIENT: i32 = 16;
pub const SPELL_WITCH: i32 = 17;
pub const DRIP_WATER: i32 = 18;
pub const DRIP_LAVA: i32 = 19;
pub const VILLAGER_ANGRY: i32 = 20;
pub const VILLAGER_HAPPY: i32 = 21;
pub const TOWN_AURA: i32 = 22;
pub const NOTE: i32 = 23;
pub const PORTAL: i32 = 24;
pub const ENCHANT: i32 = 25;
pub const FLAME: i32 = 26;
pub const LAVA: i32 = 27;
pub const FOOTSTEP: i32 = 28;
pub const CLOUD: i32 = 29;
pub const REDSTONE: i32 = 30;
pub const SNOWBALL: i32 = 31;
pub const SNOW_SHOVEL: i32 = 32;
pub const SLIME: i32 = 33;
pub const HEART: i32 = 34;
pub const BARRIER: i32 = 35;
pub const ITEM_CRACK: i32 = 36;
pub const BLOCK_CRACK: i32 = 37;
pub const BLOCK_DUST: i32 = 38;
pub const DROPLET: i32 = 39;

fn lifetime(rng: &mut Rng, numerator: f64) -> i32 {
    (numerator / (rng.unit() * 0.8 + 0.2)) as i32
}

fn jitter(rng: &mut Rng, input: [f64; 3], keep: f64, spread: f64) -> [f64; 3] {
    [
        input[0] * keep + rng.signed() * spread,
        input[1] * keep + rng.signed() * spread,
        input[2] * keep + rng.signed() * spread,
    ]
}

pub fn spread_motion(rng: &mut Rng, given: [f64; 3]) -> [f64; 3] {
    let mut motion = given.map(|v| v + rng.signed() * 0.4);
    let speed = (rng.unit() + rng.unit() + 1.0) * 0.15;
    let length = motion.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length > 0.0 {
        motion = motion.map(|v| v / length * speed * 0.4);
    }
    motion[1] += 0.1;
    motion
}

pub fn spell_motion(rng: &mut Rng, sent: [f64; 3]) -> [f64; 3] {
    let start = [0.5 - rng.unit(), sent[1], 0.5 - rng.unit()];
    let mut motion = spread_motion(rng, start);
    motion[1] *= 0.2;
    if sent[0] == 0.0 && sent[2] == 0.0 {
        motion[0] *= 0.1;
        motion[2] *= 0.1;
    }
    motion
}

pub fn sent_motion(id: i32, particle: &mut Particle, sent: [f64; 3], rng: &mut Rng) {
    let motion = &mut particle.vel;
    match id {
        SMOKE | SMOKE_LARGE | SNOW_SHOVEL => {
            for (v, sent) in motion.iter_mut().zip(sent) {
                *v = sent + (*v - sent) * 0.1;
            }
        }
        FLAME => {
            for (v, sent) in motion.iter_mut().zip(sent) {
                *v += sent * 0.99;
            }
        }
        CLOUD => {
            for (v, sent) in motion.iter_mut().zip(sent) {
                *v += sent * 0.9;
            }
        }
        SPELL | SPELL_INSTANT | SPELL_MOB | SPELL_MOB_AMBIENT | SPELL_WITCH => {
            *motion = spell_motion(rng, sent);
        }
        WATER_SPLASH if sent[1] == 0.0 && (sent[0] != 0.0 || sent[2] != 0.0) => {
            *motion = [sent[0], 0.1, sent[2]];
        }
        WATER_SPLASH | DROPLET => {
            motion[0] -= sent[0] * 0.3;
            motion[2] -= sent[2] * 0.3;
        }
        BLOCK_CRACK => *motion = spread_motion(rng, sent),
        BLOCK_DUST => *motion = sent,
        _ => {}
    }
}

fn base(pos: [f64; 3], vel: [f64; 3], rng: &mut Rng, behaviour: Behaviour) -> Particle {
    let mut p = Particle::new(pos, vel, behaviour);
    let mut kick = [rng.signed() * 0.4, rng.signed() * 0.4, rng.signed() * 0.4];
    let len = (kick[0] * kick[0] + kick[1] * kick[1] + kick[2] * kick[2]).sqrt();
    let speed = (rng.unit() + rng.unit() + 1.0) * 0.15;
    if len > 0.0 {
        for k in &mut kick {
            *k = *k / len * speed * 0.4;
        }
    }
    for (v, k) in p.vel.iter_mut().zip(kick) {
        *v += k;
    }
    p.scale = ((rng.unit() * 0.5 + 0.5) * 2.0) as f32;
    p.max_age = (4.0 / (rng.unit() * 0.9 + 0.1)) as i32;
    p
}

fn drift(drag: f32, animate: bool, lift: bool) -> Behaviour {
    Behaviour::Drift {
        drag,
        animate,
        lift,
    }
}

fn quarter(rect: [f32; 4], rng: &mut Rng) -> [f32; 4] {
    let w = (rect[2] - rect[0]) / 4.0;
    let h = (rect[3] - rect[1]) / 4.0;
    let u = rect[0] + w * rng.unit() as f32 * 3.0;
    let v = rect[1] + h * rng.unit() as f32 * 3.0;
    [u, v, u + w, v + h]
}

fn quarter_sprite(texture: Sprite, rng: &mut Rng) -> Option<Sprite> {
    match texture {
        Sprite::Block { rect, tint } => Some(Sprite::Block {
            rect: quarter(rect, rng),
            tint,
        }),
        Sprite::Item { rect } => Some(Sprite::Item {
            rect: quarter(rect, rng),
        }),
        Sprite::Sheet { .. } | Sprite::Footprint => None,
    }
}

fn breaking(pos: [f64; 3], texture: Option<Sprite>, rng: &mut Rng) -> Option<Particle> {
    let texture = texture?;
    let mut p = base(pos, [0.0; 3], rng, Behaviour::Falling);
    p.sprite = quarter_sprite(texture, rng)?;
    p.vel[1] += 0.1;
    p.gravity = 1.0;
    p.scale /= 2.0;
    Some(p)
}

pub fn make(
    id: i32,
    pos: [f64; 3],
    vel: [f64; 3],
    texture: Option<Sprite>,
    rng: &mut Rng,
) -> Option<Particle> {
    let mut p = match id {
        EXPLOSION_NORMAL => {
            let mut p = base(
                pos,
                [0.0; 3],
                rng,
                Behaviour::Smoke {
                    drag: 0.9,
                    base: 0,
                    lift: false,
                },
            );
            p.vel = jitter(rng, vel, 1.0, 0.05);
            p.max_age = (rng.unit() * 8.0) as i32 + 4;
            p.colour = [(rng.unit() * 0.3 + 0.7) as f32; 3];
            p.scale *= 1.5;
            p
        }
        EXPLOSION_LARGE | EXPLOSION_HUGE => {
            let mut p = Particle::new(
                pos,
                [0.0; 3],
                Behaviour::Fixed {
                    frame: 0,
                    frames: 6,
                },
            );
            p.scale = 1.0 - vel[0] as f32 * 0.5;
            p.collides = false;
            p.full_bright = true;
            p.colour = [(rng.unit() * 0.3 + 0.7) as f32; 3];
            p
        }
        FIREWORKS_SPARK => {
            let mut p = base(pos, vel, rng, Behaviour::Spark);
            p.vel = vel;
            p.max_age = 48 + rng.below(12) as i32;
            p.scale = 0.75;
            p
        }
        BUBBLE => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Bubble);
            p.scale *= 0.2 + rng.unit() as f32 * 0.8;
            p.vel = jitter(rng, vel, 0.2, 0.02);
            p.max_age = lifetime(rng, 8.0);
            p.set_index(32);
            p
        }
        WATER_SPLASH | DROPLET => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Splash);
            p.gravity = if id == DROPLET { 0.06 } else { 0.04 };
            p.vel = jitter(rng, vel, 0.3, 0.02);
            p.vel[1] = rng.unit() * 0.2 + 0.1;
            p.max_age = lifetime(rng, 8.0);
            p.set_index(19 + rng.below(4) as i32);
            p
        }
        WATER_WAKE => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Wake);
            p.vel = vel;
            p.max_age = lifetime(rng, 8.0);
            p.set_index(19);
            p
        }
        SUSPENDED | DEPTH_SUSPENDED => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Suspended);
            p.pos[1] -= 0.125;
            p.vel = [0.0; 3];
            p.colour = [0.4, 0.4, 0.7];
            p.scale *= 0.3 + rng.unit() as f32 * 0.4;
            p.max_age = lifetime(rng, 16.0);
            p.set_index(0);
            p
        }
        CRIT | CRIT_MAGIC => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Crit);
            p.vel = vel.map(|axis| axis * 0.4 + (rng.signed() - rng.signed()) * 0.01);
            p.vel[1] += 0.01;
            p.colour = [(rng.unit() * 0.3 + 0.6) as f32; 3];
            p.max_age = (6.0 / (rng.unit() * 0.8 + 0.6)) as i32;
            p.scale *= 0.75;
            if id == CRIT_MAGIC {
                p.colour[0] *= 0.3;
                p.colour[1] *= 0.8;
            }
            p.set_index(if id == CRIT_MAGIC { 66 } else { 65 });
            p
        }
        SMOKE | SMOKE_LARGE => {
            let mut p = base(
                pos,
                vel,
                rng,
                Behaviour::Smoke {
                    drag: 0.96,
                    base: 0,
                    lift: true,
                },
            );
            p.colour = [(rng.unit() * 0.1) as f32; 3];
            if id == SMOKE_LARGE {
                p.scale *= 2.5;
            }
            p.max_age = lifetime(rng, 8.0);
            p
        }
        SPELL | SPELL_INSTANT | SPELL_MOB | SPELL_MOB_AMBIENT | SPELL_WITCH => {
            let mut p = base(
                pos,
                [0.0; 3],
                rng,
                Behaviour::Smoke {
                    drag: 0.96,
                    base: 128,
                    lift: true,
                },
            );
            p.vel = jitter(rng, vel, 0.1, 0.1);
            p.max_age = lifetime(rng, 8.0);
            p.scale *= 0.75;
            if id == SPELL_MOB_AMBIENT {
                p.alpha = 0.15;
            }
            if id == SPELL_WITCH {
                let c = 0.5 + rng.unit() as f32 * 0.5;
                p.colour = [c, 0.0, c];
            }
            if matches!(id, SPELL_MOB | SPELL_MOB_AMBIENT) {
                p.colour = [vel[0] as f32, vel[1] as f32, vel[2] as f32];
                p.vel = [0.0; 3];
            }
            p
        }
        DRIP_WATER | DRIP_LAVA => {
            let mut p = Particle::new(
                pos,
                [0.0; 3],
                Behaviour::Drip {
                    lava: id == DRIP_LAVA,
                    hang: 40,
                },
            );
            p.gravity = 0.06;
            p.scale = 1.5;
            p.max_age = lifetime(rng, 64.0);
            p.set_index(113);
            p
        }
        VILLAGER_ANGRY => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.86, false, true));
            p.vel = jitter(rng, vel, 0.01, 0.02);
            p.vel[1] += 0.1;
            p.set_index(81);
            p.max_age = 16;
            p.scale *= 1.5;
            p
        }
        TOWN_AURA | VILLAGER_HAPPY => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Countdown { drag: 0.99 });
            p.vel = jitter(rng, [0.0; 3], 0.0, 0.002);
            p.colour = [(rng.unit() * 0.2 + 0.2) as f32; 3];
            p.max_age = lifetime(rng, 16.0) + 40;
            p.set_index(0);
            if id == VILLAGER_HAPPY {
                p.colour = [1.0; 3];
                p.set_index(82);
            }
            p
        }
        NOTE => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.66, false, true));
            p.vel = [vel[0] * 0.01, vel[1] * 0.01 + 0.2, vel[2] * 0.01];
            let hue = vel[0] as f32 * std::f32::consts::TAU;
            let third = std::f32::consts::TAU / 3.0;
            p.colour = [
                (hue.sin() * 0.65 + 0.35).max(0.0),
                ((hue + third).sin() * 0.65 + 0.35).max(0.0),
                ((hue + 2.0 * third).sin() * 0.65 + 0.35).max(0.0),
            ];
            p.scale *= 2.0;
            p.max_age = 6;
            p.set_index(64);
            p
        }
        PORTAL | ENCHANT => {
            let portal = id == PORTAL;
            let behaviour = if portal {
                Behaviour::Portal { origin: pos }
            } else {
                Behaviour::Enchant { origin: pos }
            };
            let mut p = base(pos, [0.0; 3], rng, behaviour);
            p.vel = vel;
            let c = (rng.unit() * 0.6 + 0.4) as f32;
            p.colour = if portal {
                [c * 0.9, c * 0.3, c]
            } else {
                [c * 0.72, c * 0.72, c * 0.9]
            };
            p.scale = (rng.unit() * 0.5 + 0.5) as f32 * 0.5 + 0.2;
            p.max_age = (rng.unit() * 10.0) as i32 + if portal { 40 } else { 30 };
            p.collides = false;
            p.set_index(if portal {
                32 + rng.below(8) as i32
            } else {
                160 + rng.below(16) as i32
            });
            p
        }
        FLAME => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.96, false, true));
            p.vel = jitter(rng, vel, 0.01, 0.01);
            p.max_age = lifetime(rng, 8.0) + 4;
            p.full_bright = true;
            p.set_index(48);
            p
        }
        LAVA => {
            let mut p = Particle::new(pos, [0.0; 3], Behaviour::Lava);
            p.vel = [
                rng.signed() * 0.004,
                rng.unit() * 0.4 + 0.05,
                rng.signed() * 0.004,
            ];
            p.scale = (rng.unit() * 2.0 + 1.0) as f32;
            p.max_age = lifetime(rng, 16.0);
            p.full_bright = true;
            p.set_index(49);
            p
        }
        FOOTSTEP => {
            let mut p = Particle::new(
                pos,
                [0.0; 3],
                Behaviour::Fixed {
                    frame: 0,
                    frames: 200,
                },
            );
            p.collides = false;
            p.scale = 1.25;
            p.sprite = Sprite::Footprint;
            p
        }
        CLOUD => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.96, true, false));
            p.vel = jitter(rng, vel, 0.1, 0.02);
            p.colour = [1.0 - (rng.unit() * 0.3) as f32; 3];
            p.scale *= 1.125;
            p.max_age = lifetime(rng, 8.0);
            p
        }
        REDSTONE => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.96, true, true));
            p.vel = spread_motion(rng, [0.0; 3]).map(|v| v * 0.1);
            let shade = (rng.unit() * 0.4 + 0.6) as f32;
            p.colour = if vel == [0.0; 3] {
                [shade, 0.0, 0.0]
            } else {
                [
                    (vel[0] as f32).max(0.0) * shade,
                    (vel[1] as f32).max(0.0) * shade,
                    (vel[2] as f32).max(0.0) * shade,
                ]
            };
            p.max_age = lifetime(rng, 8.0);
            p.set_index(64);
            p
        }
        SNOWBALL | SLIME => breaking(pos, texture, rng)?,
        ITEM_CRACK => {
            let mut p = breaking(pos, texture, rng)?;
            for (v, add) in p.vel.iter_mut().zip(vel) {
                *v = *v * 0.1 + add;
            }
            p
        }
        SNOW_SHOVEL => {
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Shovel);
            p.vel = jitter(rng, vel, 1.0, 0.1);
            p.max_age = lifetime(rng, 8.0);
            p.colour = [(rng.unit() * 0.3 + 0.7) as f32; 3];
            p
        }
        HEART => {
            let mut p = base(pos, [0.0; 3], rng, drift(0.86, false, true));
            p.vel = [vel[0] * 0.01, vel[1] * 0.01 + 0.1, vel[2] * 0.01];
            p.set_index(80);
            p.max_age = 16;
            p.scale *= 1.5;
            p
        }
        BARRIER => {
            let mut p = Particle::new(pos, [0.0; 3], Behaviour::Falling);
            p.set_index(80);
            p.max_age = 80;
            p.full_bright = true;
            p
        }
        BLOCK_CRACK | BLOCK_DUST => {
            let Some(Sprite::Block { rect, tint }) = texture else {
                return None;
            };
            let mut p = base(pos, [0.0; 3], rng, Behaviour::Falling);
            p.gravity = 1.0;
            if id == BLOCK_DUST {
                p.vel = jitter(rng, vel, 1.0, 0.04);
                p.vel[1] = vel[1] + 0.1;
            }
            p.scale *= 0.5;
            p.colour = tint.map(|channel| 0.6 * channel);
            p.max_age = (4.0 / (rng.unit() * 0.9 + 0.1)) as i32;
            p.sprite = Sprite::Block {
                rect: quarter(rect, rng),
                tint,
            };
            p
        }
        _ => return None,
    };
    p.max_age = p.max_age.max(1);
    Some(p)
}

/// The explosion types, drawn whatever the Particles option says and however far away.
pub(crate) fn always_drawn(id: i32) -> bool {
    matches!(id, EXPLOSION_NORMAL | EXPLOSION_LARGE | EXPLOSION_HUGE)
}

pub fn from_packet(
    system: &mut ParticleSystem,
    packet: &Packet,
    eye: [f64; 3],
    texture: impl Fn(i32, [i32; 2]) -> Option<Sprite>,
) {
    let at = packet.position.map(f64::from);
    let forced = packet.long_distance || always_drawn(packet.id);
    if !ParticleSystem::in_range(eye, at, forced) {
        return;
    }
    let texture = texture(packet.id, packet.data);
    if packet.id == EXPLOSION_HUGE {
        system.huge_explosion(at);
        return;
    }
    if packet.count == 0 {
        let vel = packet.offset.map(|o| f64::from(o * packet.speed));
        if (forced || system.allowed())
            && let Some(mut p) = make(packet.id, at, vel, texture, &mut system.rng)
        {
            sent_motion(packet.id, &mut p, vel, &mut system.rng);
            system.push(p);
        }
        return;
    }
    let speed = f64::from(packet.speed);
    for _ in 0..ParticleSystem::clamp_count(packet.count) {
        if !forced && !system.allowed() {
            continue;
        }
        let rng = &mut system.rng;
        let mut pos = at;
        for (p, o) in pos.iter_mut().zip(packet.offset) {
            *p += rng.gaussian() * f64::from(o);
        }
        let vel = [
            rng.gaussian() * speed,
            rng.gaussian() * speed,
            rng.gaussian() * speed,
        ];
        if let Some(mut p) = make(packet.id, pos, vel, texture, rng) {
            sent_motion(packet.id, &mut p, vel, rng);
            system.push(p);
        }
    }
}

const STATUS_TAME_FAILED: i8 = 6;
const STATUS_TAMED: i8 = 7;
const STATUS_VILLAGER_HEARTS: i8 = 12;
const STATUS_VILLAGER_ANGRY: i8 = 13;
const STATUS_VILLAGER_HAPPY: i8 = 14;
const STATUS_WITCH_MAGIC: i8 = 15;
const STATUS_IN_LOVE: i8 = 18;
const STATUS_SPAWN_POOF: i8 = 20;
const STATUS_BURST: i32 = 7;
const VILLAGER_BURST: i32 = 5;
const POOF_BURST: i32 = 20;
const WITCH_MIN: u32 = 10;
const WITCH_SPREAD: u32 = 35;
const STATUS_SPEED: f64 = 0.02;
const WITCH_LIFT: f64 = 0.4;
const WITCH_HALF: f64 = 0.13;
const WITCH_SPAN: f64 = 0.24;

fn status_effect(status: i8) -> Option<(i32, i32, f64)> {
    match status {
        STATUS_TAME_FAILED => Some((SMOKE, STATUS_BURST, 0.5)),
        STATUS_TAMED | STATUS_IN_LOVE => Some((HEART, STATUS_BURST, 0.5)),
        STATUS_VILLAGER_HEARTS => Some((HEART, VILLAGER_BURST, 1.0)),
        STATUS_VILLAGER_ANGRY => Some((VILLAGER_ANGRY, VILLAGER_BURST, 1.0)),
        STATUS_VILLAGER_HAPPY => Some((VILLAGER_HAPPY, VILLAGER_BURST, 1.0)),
        STATUS_SPAWN_POOF => Some((EXPLOSION_NORMAL, POOF_BURST, 0.0)),
        _ => None,
    }
}

pub fn entity_status(
    system: &mut ParticleSystem,
    status: i8,
    feet: [f64; 3],
    (width, height): (f64, f64),
) {
    let (id, count, lift, half, span) = match status {
        STATUS_WITCH_MAGIC => {
            let count = (WITCH_MIN + system.rng.below(WITCH_SPREAD)) as i32;
            (
                SPELL_WITCH,
                count,
                height + WITCH_LIFT,
                WITCH_HALF,
                WITCH_SPAN,
            )
        }
        _ => match status_effect(status) {
            Some((id, count, lift)) => (id, count, lift, width, height),
            None => return,
        },
    };
    for _ in 0..count {
        if !always_drawn(id) && !system.allowed() {
            return;
        }
        let rng = &mut system.rng;
        let pos = [
            feet[0] + rng.signed() * half,
            feet[1] + lift + rng.unit() * span,
            feet[2] + rng.signed() * half,
        ];
        let vel = [
            rng.gaussian() * STATUS_SPEED,
            rng.gaussian() * STATUS_SPEED,
            rng.gaussian() * STATUS_SPEED,
        ];
        if let Some(p) = make(id, pos, vel, None, rng) {
            system.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_statuses_spawn_their_particles_around_the_box() {
        for (status, expected) in [(7, 7), (18, 7), (6, 7), (12, 5), (13, 5), (14, 5), (20, 20)] {
            let mut system = ParticleSystem::new(1);
            entity_status(&mut system, status, [0.0, 64.0, 0.0], (0.6, 0.8));
            assert_eq!(system.len(), expected, "status {status}");
        }
        let mut system = ParticleSystem::new(1);
        entity_status(&mut system, 15, [0.0, 64.0, 0.0], (0.6, 1.9));
        assert!((10..45).contains(&system.len()));
        let mut system = ParticleSystem::new(1);
        entity_status(&mut system, 2, [0.0, 64.0, 0.0], (0.6, 0.8));
        assert_eq!(system.len(), 0);
    }

    fn packet(id: i32, count: i32) -> Packet {
        Packet {
            id,
            long_distance: false,
            position: [1.0, 2.0, 3.0],
            offset: [0.5, 0.5, 0.5],
            speed: 0.1,
            count,
            data: [0, 0],
        }
    }

    #[test]
    fn every_plain_id_makes_a_live_particle() {
        let mut rng = Rng::new(5);
        for id in (0..=35)
            .filter(|id| ![SNOWBALL, SLIME].contains(id))
            .chain([39])
        {
            let p = make(id, [0.0; 3], [0.1, 0.1, 0.1], None, &mut rng);
            assert!(p.is_some_and(|p| p.max_age >= 1), "id {id}");
        }
    }

    #[test]
    fn block_ids_need_a_texture_and_use_a_quarter_of_it() {
        let mut rng = Rng::new(5);
        assert!(make(BLOCK_CRACK, [0.0; 3], [0.0; 3], None, &mut rng).is_none());
        let p = make(
            BLOCK_DUST,
            [0.0; 3],
            [0.0; 3],
            Some(Sprite::Block {
                rect: [0.0, 0.0, 0.4, 0.4],
                tint: [1.0, 0.5, 0.0],
            }),
            &mut rng,
        )
        .unwrap();
        let Sprite::Block { rect, tint } = p.sprite else {
            panic!("not a block sprite")
        };
        assert!((rect[2] - rect[0] - 0.1).abs() < 1e-6);
        assert_eq!(tint, [1.0, 0.5, 0.0]);
        assert_eq!(p.colour, [0.6, 0.3, 0.0]);
    }

    #[test]
    fn a_huge_explosion_emits_large_ones_for_eight_ticks() {
        let mut system = ParticleSystem::new(1);
        from_packet(
            &mut system,
            &packet(EXPLOSION_HUGE, 1),
            [1.0, 2.0, 3.0],
            |_, _| None,
        );
        assert!(system.is_empty());
        assert_eq!(system.emitter_count(), 1);
        let world = mako_world::World::new();
        for _ in 0..8 {
            system.tick(&world);
        }
        assert_eq!(system.emitter_count(), 0);
        assert!(system.len() >= 6);
    }

    #[test]
    fn unknown_ids_make_nothing() {
        let mut rng = Rng::new(5);
        assert!(make(99, [0.0; 3], [0.0; 3], None, &mut rng).is_none());
        assert!(make(ITEM_CRACK, [0.0; 3], [0.0; 3], None, &mut rng).is_none());
    }

    #[test]
    fn item_cracks_use_a_quarter_of_the_item_icon_and_fall() {
        let mut rng = Rng::new(9);
        let icon = Sprite::Item {
            rect: [0.5, 0.5, 0.6, 0.7],
        };
        for id in [ITEM_CRACK, SNOWBALL, SLIME] {
            let p = make(id, [0.0; 3], [0.0, 0.2, 0.0], Some(icon), &mut rng).unwrap();
            let Sprite::Item { rect } = p.sprite else {
                panic!("not an item sprite")
            };
            assert!((rect[2] - rect[0] - 0.025).abs() < 1e-6);
            assert!((rect[3] - rect[1] - 0.05).abs() < 1e-6);
            assert!(rect[0] >= 0.5 && rect[2] <= 0.6 + 1e-6);
            assert_eq!(p.gravity, 1.0);
            assert_eq!(p.colour, [1.0; 3]);
            assert!(p.scale <= 1.0);
            if id == ITEM_CRACK {
                assert!(p.vel[1] > 0.2 - 0.03);
            }
        }
    }

    #[test]
    fn item_crack_packets_ask_for_the_item_and_its_damage() {
        let mut system = ParticleSystem::new(1);
        let mut item = packet(ITEM_CRACK, 3);
        item.data = [344, 2];
        from_packet(&mut system, &item, [1.0, 2.0, 3.0], |id, data| {
            assert_eq!((id, data), (ITEM_CRACK, [344, 2]));
            Some(Sprite::Item {
                rect: [0.0, 0.0, 0.1, 0.1],
            })
        });
        assert_eq!(system.len(), 3);
    }

    #[test]
    fn count_zero_spawns_one_particle() {
        let mut system = ParticleSystem::new(1);
        from_packet(&mut system, &packet(CLOUD, 0), [1.0, 2.0, 3.0], |_, _| None);
        assert_eq!(system.len(), 1);
    }

    #[test]
    fn count_spawns_that_many_and_range_limits_them() {
        let mut system = ParticleSystem::new(1);
        from_packet(&mut system, &packet(CLOUD, 25), [1.0, 2.0, 3.0], |_, _| {
            None
        });
        assert_eq!(system.len(), 25);
        let mut far = ParticleSystem::new(1);
        from_packet(&mut far, &packet(CLOUD, 25), [500.0, 2.0, 3.0], |_, _| None);
        assert_eq!(far.len(), 0);
    }

    #[test]
    fn minimal_setting_spawns_nothing() {
        let mut system = ParticleSystem::new(1);
        system.setting = crate::Setting::Minimal;
        from_packet(&mut system, &packet(CLOUD, 25), [1.0, 2.0, 3.0], |_, _| {
            None
        });
        assert!(system.is_empty());
    }
}
