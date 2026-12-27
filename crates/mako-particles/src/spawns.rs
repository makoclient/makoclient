//! Particles that the client makes by itself, before it is known whether they show.

use mako_world::BlockState;

use crate::{ParticleSystem, Setting, Sprite, make, spawn};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spawn {
    pub id: i32,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    /// The block that a crumb is from.
    pub block: Option<BlockState>,
}

impl Spawn {
    pub fn new(id: i32, pos: [f64; 3], vel: [f64; 3]) -> Self {
        Self {
            id,
            pos,
            vel,
            block: None,
        }
    }

    pub fn still(id: i32, pos: [f64; 3]) -> Self {
        Self::new(id, pos, [0.0; 3])
    }
}

impl ParticleSystem {
    /// Adds what is near enough to `viewer`; explosions show from anywhere.
    pub fn show(
        &mut self,
        viewer: [f64; 3],
        spawns: &[Spawn],
        sprite: impl Fn(&Spawn) -> Option<Sprite>,
    ) {
        for one in spawns {
            let always = one.id <= spawn::EXPLOSION_HUGE;
            if !always
                && (self.setting == Setting::Minimal
                    || !Self::in_range(viewer, one.pos, false)
                    || !self.allowed())
            {
                continue;
            }
            if one.id == spawn::EXPLOSION_HUGE {
                self.huge_explosion(one.pos);
            } else if let Some(particle) =
                make(one.id, one.pos, one.vel, sprite(one), &mut self.rng)
            {
                self.push(particle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_particles_stay_hidden_but_explosions_do_not() {
        let mut system = ParticleSystem::new(1);
        let far = [30.0, 0.0, 0.0];
        let spawns = [spawn::SMOKE, spawn::EXPLOSION_LARGE].map(|id| Spawn::still(id, far));
        system.show([0.0; 3], &spawns, |_| None);
        assert_eq!(system.len(), 1);
        system.show(far, &spawns, |_| None);
        assert_eq!(system.len(), 3);
        system.setting = Setting::Minimal;
        system.show(far, &spawns, |_| None);
        assert_eq!(system.len(), 4);
    }
}
