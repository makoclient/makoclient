use mako_particles::spawn::{FLAME, WATER_SPLASH, sent_motion, spell_motion, spread_motion};
use mako_particles::{Particle, Rng};

const BLOCK: i32 = 1;
const DUST_PILLAR: i32 = 109;
const BUBBLE_COLUMN_UP: i32 = 72;
const SPLASH: i32 = 68;
const FLAME_ID: i32 = 32;
const WAX_ON: i32 = 99;
const WAX_OFF: i32 = 100;
const SCRAPE: i32 = 102;
const SPELLS: [i32; 8] = [16, 21, 33, 46, 69, 98, 111, 112];
const UNMOVED: [i32; 41] = [
    9, 10, 11, 12, 13, 24, 25, 34, 35, 36, 44, 45, 50, 51, 52, 54, 55, 59, 67, 71, 74, 77, 78, 79,
    80, 81, 82, 83, 84, 85, 86, 87, 88, 90, 93, 94, 95, 96, 104, 113, 114,
];

pub fn given(id: i32, sent: [f64; 3]) -> [f64; 3] {
    match id {
        WAX_ON | WAX_OFF => sent.map(|v| v * 0.005),
        SCRAPE => sent.map(|v| v * 0.01),
        BUBBLE_COLUMN_UP => sent.map(|v| v * 0.2),
        DUST_PILLAR => [0.0, sent[1], 0.0],
        _ if SPELLS.contains(&id) || UNMOVED.contains(&id) => [0.0; 3],
        _ => sent,
    }
}

pub fn adjust(id: i32, particle: &mut Particle, sent: [f64; 3], rng: &mut Rng) {
    match id {
        BLOCK => particle.vel = spread_motion(rng, sent),
        SPLASH => sent_motion(WATER_SPLASH, particle, sent, rng),
        FLAME_ID => sent_motion(FLAME, particle, sent, rng),
        _ if SPELLS.contains(&id) && (sent[0] != 0.0 || sent[2] != 0.0) => {
            particle.vel = spell_motion(rng, sent);
        }
        _ => {}
    }
}
