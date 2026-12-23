//! The ender dragon of 1.8.9, taken over from the client's model.

use std::f32::consts::TAU;

use glam::{Mat4, Vec3};
use mako_assets::MobTexture;

use crate::entities::{EntityMesh, Glow, GlowSheet, Layer};
use crate::mob_draw::{Placed, Sides, WHITE};
use crate::mob_model::MobInstance;
use crate::mob_parts::{Cube, c};
use crate::mob_rig::{LIFT, Pose, joint};
use crate::player_model::{Joint, death_tilt};

pub const SPINE: usize = 24;
const BEND: f32 = 1.5;
const LINK: f32 = 10.0;
/// Colors only what the texture shows, see entities.wgsl.
const HURT_MASK: f32 = 0.25;
const DEATH_TICKS: f32 = 200.0;
const HURT_COLOR: [f32; 4] = [1.0, 0.0, 0.0, 0.5];

/// What the client remembers of a dragon's flight.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DragonFlight {
    /// Wing beats so far.
    pub wing: f32,
    /// Yaw in degrees and height it had this many ticks ago.
    pub spine: [[f32; 2]; SPINE],
}

const HEAD: [Cube; 6] = [
    c([176.0, 44.0], [-6.0, -1.0, -24.0], [12.0, 5.0, 16.0]),
    c([112.0, 30.0], [-8.0, -8.0, -10.0], [16.0, 16.0, 16.0]),
    c([0.0, 0.0], [-5.0, -12.0, -4.0], [2.0, 4.0, 6.0]).flip(),
    c([112.0, 0.0], [-5.0, -3.0, -22.0], [2.0, 2.0, 4.0]).flip(),
    c([0.0, 0.0], [3.0, -12.0, -4.0], [2.0, 4.0, 6.0]),
    c([112.0, 0.0], [3.0, -3.0, -22.0], [2.0, 2.0, 4.0]),
];
const JAW: [Cube; 1] = [c([176.0, 65.0], [-6.0, 0.0, -16.0], [12.0, 4.0, 16.0])];
const NECK: [Cube; 2] = [
    c([192.0, 104.0], [-5.0, -5.0, -5.0], [10.0, 10.0, 10.0]),
    c([48.0, 0.0], [-1.0, -9.0, -3.0], [2.0, 4.0, 6.0]),
];
const BODY: [Cube; 4] = [
    c([0.0, 0.0], [-12.0, 0.0, -16.0], [24.0, 24.0, 64.0]),
    c([220.0, 53.0], [-1.0, -6.0, -10.0], [2.0, 6.0, 12.0]),
    c([220.0, 53.0], [-1.0, -6.0, 10.0], [2.0, 6.0, 12.0]),
    c([220.0, 53.0], [-1.0, -6.0, 30.0], [2.0, 6.0, 12.0]),
];
const WING: [Cube; 2] = [
    c([112.0, 88.0], [-56.0, -4.0, -4.0], [56.0, 8.0, 8.0]),
    c([-56.0, 88.0], [-56.0, 0.0, 2.0], [56.0, 0.0, 56.0]),
];
const WING_TIP: [Cube; 2] = [
    c([112.0, 136.0], [-56.0, -2.0, -2.0], [56.0, 4.0, 4.0]),
    c([-56.0, 144.0], [-56.0, 0.0, 2.0], [56.0, 0.0, 56.0]),
];
const FRONT_LEG: [Cube; 1] = [c([112.0, 104.0], [-4.0, -4.0, -4.0], [8.0, 24.0, 8.0])];
const FRONT_SHIN: [Cube; 1] = [c([226.0, 138.0], [-3.0, -1.0, -3.0], [6.0, 24.0, 6.0])];
const FRONT_FOOT: [Cube; 1] = [c([144.0, 104.0], [-4.0, 0.0, -12.0], [8.0, 4.0, 16.0])];
const REAR_LEG: [Cube; 1] = [c([0.0, 0.0], [-8.0, -4.0, -8.0], [16.0, 32.0, 16.0])];
const REAR_SHIN: [Cube; 1] = [c([196.0, 0.0], [-6.0, -2.0, 0.0], [12.0, 32.0, 12.0])];
const REAR_FOOT: [Cube; 1] = [c([112.0, 0.0], [-9.0, 0.0, -20.0], [18.0, 6.0, 24.0])];

fn wrap(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

fn shift(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

/// Walks along neck or tail, one link further with each call.
struct Chain {
    at: Vec3,
}

impl Chain {
    fn link(&mut self, angles: Vec3) -> Mat4 {
        let joint = Joint {
            pivot: self.at,
            angles,
        };
        let flat = angles.x.cos() * LINK;
        self.at += Vec3::new(
            -angles.y.sin() * flat,
            angles.x.sin() * LINK,
            -angles.y.cos() * flat,
        );
        joint.matrix()
    }
}

fn root(p: &MobInstance) -> Mat4 {
    let spine = &p.dragon.spine;
    Mat4::from_translation(p.position)
        * Mat4::from_rotation_y(-spine[7][0].to_radians())
        * Mat4::from_rotation_x(((spine[5][1] - spine[10][1]) * 10.0).to_radians())
        * shift(0.0, 0.0, 1.0)
        * death_tilt(p.death)
        * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
        * shift(0.0, -LIFT, 0.0)
}

fn limbs(out: &mut Vec<Placed>, body: Mat4, beat: f32, lift: f32) {
    let sway = lift * 0.1;
    let bent = |x: f32| [x, 0.0, 0.0];
    for (side, sides) in [(1.0, Sides::Outer), (-1.0, Sides::OuterMirrored)] {
        let body = body * Mat4::from_scale(Vec3::new(side, 1.0, 1.0));
        let mut add = |cubes, at: Mat4| {
            out.push(Placed {
                sides,
                ..Placed::new(cubes, at)
            });
        };
        let wing = body
            * joint(
                [-12.0, 5.0, 2.0],
                [0.125 - beat.cos() * 0.2, 0.25, (beat.sin() + 0.125) * 0.8],
            );
        let fold = -((beat + 2.0).sin() + 0.5) * 0.75;
        add(&WING, wing);
        add(&WING_TIP, wing * joint([-56.0, 0.0, 0.0], [0.0, 0.0, fold]));
        let leg = body * joint([-12.0, 20.0, 2.0], bent(1.3 + sway));
        let shin = leg * joint([0.0, 20.0, -1.0], bent(-0.5 - sway));
        add(&FRONT_LEG, leg);
        add(&FRONT_SHIN, shin);
        add(
            &FRONT_FOOT,
            shin * joint([0.0, 23.0, 0.0], bent(0.75 + sway)),
        );
        let leg = body * joint([-16.0, 16.0, 42.0], bent(1.0 + sway));
        let shin = leg * joint([0.0, 32.0, -4.0], bent(0.5 + sway));
        add(&REAR_LEG, leg);
        add(&REAR_SHIN, shin);
        add(
            &REAR_FOOT,
            shin * joint([0.0, 31.0, 4.0], bent(0.75 + sway)),
        );
    }
}

fn parts(p: &MobInstance, transform: Mat4) -> Vec<Placed> {
    let mut out = Vec::with_capacity(36);
    let DragonFlight { wing, spine } = &p.dragon;
    let beat = wing * TAU;
    let bob = (beat - 1.0).sin() + 1.0;
    let lift = (bob * bob + bob * 2.0) * 0.05;
    let root =
        transform * shift(0.0, lift - 2.0, -3.0) * Mat4::from_rotation_x((lift * 2.0).to_radians());
    let bank = wrap(spine[5][0] - spine[10][0]);
    let middle = wrap(spine[5][0] + bank / 2.0);

    let mut neck = Chain {
        at: Vec3::new(0.0, 20.0, -12.0),
    };
    let base = spine[6];
    for i in 0..5 {
        let [yaw, height] = spine[5 - i];
        let wave = (i as f32 * 0.45 + beat).cos() * 0.15;
        let angles = Vec3::new(
            wave + (height - base[1]).to_radians() * BEND * 5.0,
            wrap(yaw - base[0]).to_radians() * BEND,
            -wrap(yaw - middle).to_radians() * BEND,
        );
        out.push(Placed::new(&NECK, root * neck.link(angles)));
    }
    let yaw = spine[0][0];
    let head = root
        * joint(
            neck.at.to_array(),
            [
                0.0,
                wrap(yaw - base[0]).to_radians(),
                -wrap(yaw - middle).to_radians(),
            ],
        );
    out.push(Placed::new(&HEAD, head));
    let jaw = (beat.sin() + 1.0) * 0.2;
    out.push(Placed::new(
        &JAW,
        head * joint([0.0, 4.0, -8.0], [jaw, 0.0, 0.0]),
    ));

    let body = root
        * shift(0.0, 1.0, 0.0)
        * Mat4::from_rotation_z((-bank * BEND).to_radians())
        * shift(0.0, -1.0, 0.0);
    out.push(Placed::new(&BODY, body * joint([0.0, 4.0, 8.0], [0.0; 3])));
    limbs(&mut out, body, beat, lift);

    let mut tail = Chain {
        at: Vec3::new(0.0, 10.0, 60.0),
    };
    let base = spine[11];
    let mut wave = 0.0;
    for i in 0..12 {
        let [yaw, height] = spine[12 + i];
        wave += (i as f32 * 0.45 + beat).sin() * 0.05;
        let angles = Vec3::new(
            wave + (height - base[1]).to_radians() * BEND * 5.0,
            (wrap(yaw - base[0]) * BEND + 180.0).to_radians(),
            wrap(yaw - middle).to_radians() * BEND,
        );
        out.push(Placed::new(&NECK, root * tail.link(angles)));
    }
    out
}

impl EntityMesh {
    pub(crate) fn dragon(&mut self, pose: &Pose, extra: [f32; 2]) {
        let p = &pose.mob;
        let place = pose.transform * root(p);
        let parts = parts(p, place);
        // The wings are cut off behind, which puts them in the other layer.
        let bodies = [Layer::Living, Layer::Model].map(|layer| layer as usize);
        let first = bodies.map(|layer| self.batches[layer].vertices.len());
        for part in &parts {
            self.cubes(part, MobTexture::Dragon, WHITE, extra);
        }
        // What the shader hides of a dying dragon, see `shade` in entities.wgsl.
        let gone = (p.dying.floor() / DEATH_TICKS * 255.0).min(255.0) as u8;
        for (layer, first) in bodies.into_iter().zip(first) {
            for vertex in &mut self.batches[layer].vertices[first..] {
                vertex.lamp[3] = 255 - gone;
            }
        }
        if p.hurt && p.death == 0.0 {
            for part in &parts {
                self.cubes(part, MobTexture::Dragon, HURT_COLOR, [HURT_MASK, extra[1]]);
            }
        }
        let eyes = Glow::eyes(MobTexture::DragonEyes, GlowSheet::Large);
        let glowing = Layer::Emissive as usize;
        let first = self.batches[glowing].vertices.len();
        for part in &parts {
            self.glowing(part, &eyes, 0.0);
        }
        for vertex in &mut self.batches[glowing].vertices[first..] {
            vertex.color[3] = 1.0 - f32::from(gone) / 255.0;
        }
        if p.dying > 0.0 {
            self.dragon_rays(place, p.dying, p.light);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mob_model::texture_origin;

    #[test]
    fn the_shader_knows_where_the_dragon_falls_apart() {
        let to = texture_origin(MobTexture::DragonExploding);
        for (name, from) in [
            ("BODY", MobTexture::Dragon),
            ("EYES", MobTexture::DragonEyes),
        ] {
            let from = texture_origin(from);
            let [dx, dy] = [to.0 as i32 - from.0 as i32, to.1 as i32 - from.1 as i32];
            let line = format!("{name}_DISSOLVE: vec2<f32> = vec2<f32>({dx}.0, {dy}.0)");
            assert!(include_str!("entities.wgsl").contains(&line), "{line}");
        }
    }
}
