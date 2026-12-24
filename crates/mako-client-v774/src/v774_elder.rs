//! The elder guardian that swims past the camera when it curses the player with mining fatigue:
//! a see-through model that follows the view for 30 ticks. The server sends it as game event 10
//! or as the `elder_guardian` particle.
//!
//! Its path and its fading are measured on real frames (oracle runs 51201428340 and 51204313825,
//! scenes `1.21.11-shots-elder`). In 19 frames of `08_wide`, whose partial ticks are recorded,
//! the model turns about the eye from 60 degrees up to 90 degrees down at an even rate: every
//! fitted angle is within 0.4 degrees (0.08 ticks) of that. Its alpha comes from the same texels
//! before a black and before a white wall (`02_black`, `03_white`). It stands in the world: a
//! wall half a block away hides it (`05_wall_near`), but the night does not darken it
//! (`06_night`).
//!
//! The faces are blended from the farthest middle to the nearest, each hides what comes after it
//! and lies behind it, and both of its sides are lit as if they faced the eye. Of every mix of
//! draw order, depth, culling and shading this fits the real frames best: five of them drawn
//! again from the model are off by 3 of 255 levels on average, the next best mix by 4 and faces
//! lit by their own side by 11. The light stands still in the world: looking west (`09_west`,
//! oracle run 51212615504) the same model is off by 4, with a light that turns along by 13.

use glam::{DVec3, Mat3, Vec3};
use mako_audio::{Category, PlayRequest};
use mako_protocol::v774::play::clientbound::GameEvent;
use mako_render::v774::mob_models::{MOB_MODELS, MobQuad};
use mako_render::v774::{EntityMeshV774, passing_elder};

use crate::v774_game::entities::mob_base_slot;

/// How long one passes, in ticks. The frames after the last one still show it.
pub const TICKS: u32 = 30;

const NAME: &str = "minecraft:elder_guardian";

/// Whether this game event sends one past the camera.
pub fn is_curse(event: &GameEvent) -> bool {
    event.reason == 10
}

/// What a curse sounds like to a player whose feet are at `feet`. A silent guardian sends the
/// value 0 and is not heard (oracle run 51203591593, scenes `1.21.11-elder-curse`).
pub fn curse_sound(event: &GameEvent, feet: [f64; 3]) -> Option<PlayRequest> {
    (is_curse(event) && event.value == 1.0).then(|| PlayRequest {
        event: "minecraft:entity.elder_guardian.curse".to_string(),
        at: Some(feet),
        volume: 1.0,
        pitch: 1.0,
        category: Some(Category::Hostile),
        seed: None,
        range: None,
    })
}

#[derive(Default)]
pub struct Curse {
    /// The model in view space before its swing, built the first time one passes.
    model: Vec<MobQuad>,
    turned: Vec<MobQuad>,
}

/// The swing about the view's side to side axis, radians, `t` of the way through.
fn swing(t: f32) -> f32 {
    (60.0 - 150.0 * t).to_radians()
}

fn alpha(t: f32) -> f32 {
    0.05 + 0.5 * (std::f32::consts::PI * t).sin()
}

impl Curse {
    /// Adds one passing guardian, `age` ticks old, to the world's mesh. `view` turns view space
    /// into the world's axes and `eye` is where the camera is.
    pub fn draw(&mut self, age: f32, eye: DVec3, view: Mat3, mesh: &mut EntityMeshV774) {
        let t = age / TICKS as f32;
        if !(0.0..=1.0 + 1.0 / TICKS as f32).contains(&t) {
            return;
        }
        let Some(index) = MOB_MODELS.iter().position(|m| m.name == NAME) else {
            return;
        };
        if self.model.is_empty() {
            self.model = passing_elder::quads();
        }
        let turn = Mat3::from_rotation_x(swing(t));
        let eye = (eye - mesh.origin().as_dvec3()).as_vec3();
        let far = |quad: &MobQuad| quad.corners.iter().sum::<Vec3>().length_squared();
        self.turned.clear();
        self.turned.extend_from_slice(&self.model);
        self.turned
            .sort_unstable_by(|a, b| far(b).total_cmp(&far(a)));
        let whole = view * turn;
        for quad in &mut self.turned {
            let corners = quad.corners.map(|corner| whole * corner);
            let normal = whole * quad.normal;
            quad.corners = corners.map(|corner| eye + corner);
            // Both sides of a face are lit as if they faced the eye.
            quad.normal = if normal.dot(corners[0]) > 0.0 {
                -normal
            } else {
                normal
            };
        }
        mesh.push_layers(
            &self.turned,
            mob_base_slot(index),
            passing_elder::TEX_SIZE,
            alpha(t).max(0.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Angles fitted to real frames of `08_wide` (age in ticks, degrees up).
    #[test]
    fn it_swings_as_the_real_one() {
        for (age, degrees) in [
            (2.62, 46.82),
            (6.0, 29.94),
            (10.0, 10.02),
            (14.04, -10.12),
            (20.04, -39.96),
            (24.06, -60.07),
            (28.08, -80.03),
        ] {
            let ours = swing(age / TICKS as f32).to_degrees();
            assert!((ours - degrees).abs() < 0.4, "{age}: {ours} {degrees}");
        }
    }

    /// Alphas measured on the same texel before black and before white, at ages in ticks.
    #[test]
    fn it_fades_as_the_real_one() {
        for (age, real) in [
            (1.77, 0.137),
            (4.46, 0.284),
            (7.94, 0.419),
            (11.58, 0.515),
            (14.48, 0.551),
            (17.35, 0.532),
            (21.75, 0.427),
            (24.45, 0.328),
            (26.48, 0.219),
        ] {
            let ours = alpha(age / TICKS as f32);
            assert!((ours - real).abs() < 0.015, "{age}: {ours} {real}");
        }
    }

    #[test]
    fn it_is_drawn_only_while_it_passes() {
        let mut curse = Curse::default();
        let mut mesh = EntityMeshV774::default();
        for (age, drawn) in [(31.5, false), (-0.1, false), (0.0, true), (30.5, true)] {
            mesh.clear();
            curse.draw(age, DVec3::ZERO, Mat3::IDENTITY, &mut mesh);
            assert_eq!(!mesh.is_empty(), drawn, "{age}");
        }
    }
}
