//! Horses, donkeys and mules of 1.8.9, taken over from the client's model.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, PI};

use glam::{Mat4, Vec3};
use mako_assets::MobTexture;

use crate::entities::EntityMesh;
use crate::horse_parts::*;
use crate::mob_draw::{Placed, WHITE};
use crate::mob_model::MobInstance;
use crate::mob_rig::{Pose, joint};

const SADDLED: u8 = 4;
const CHESTED: u8 = 8;
const FOAL: f32 = 0.5;
const SHIN: f32 = 7.0;
const HEAD_LIMIT: f32 = 20.0;
const LEAN: f32 = 0.261_799_4;

fn scaled(scale: [f32; 3], y: f32, z: f32) -> Mat4 {
    Mat4::from_scale(scale.into()) * Mat4::from_translation(Vec3::new(0.0, y, z))
}

/// Places of the legs, the body and the head. A foal has long legs and a big head.
fn groups(p: &MobInstance, root: Mat4) -> [Mat4; 3] {
    if !p.look.baby {
        return [root; 3];
    }
    let legs = scaled([FOAL, 0.75, FOAL], 0.95 * FOAL, 0.0);
    let body = scaled([FOAL; 3], 1.35 * FOAL, 0.0);
    let feed = p.feed;
    let drop = 0.9 * FOAL * feed + 1.35 * FOAL * (1.0 - feed);
    let head = scaled([0.625; 3], drop, 0.15 * FOAL * feed);
    [root * legs, root * body, root * head]
}

struct Gait {
    /// How far the horse rears, and what is left of its walk.
    up: f32,
    down: f32,
    step: f32,
    amount: f32,
    paw: f32,
}

fn legs(out: &mut Vec<Placed>, place: Mat4, g: &Gait) {
    for (i, leg) in HIND.iter().enumerate() {
        let (x, side) = [(4.0, -1.0), (-4.0, 1.0)][i];
        let swing = side * g.step * 0.5 * g.amount;
        let thigh = LEAN * g.up + swing * g.down;
        let shin = -0.087_266_46 * g.up + (swing - (-swing).max(0.0)) * g.down;
        let knee = [
            x,
            9.0 + (FRAC_PI_2 + thigh).sin() * SHIN,
            11.0 + (PI * 1.5 + thigh).cos() * SHIN,
        ];
        out.push(Placed::new(
            &leg.0,
            place * joint([x, 9.0, 11.0], [thigh, 0.0, 0.0]),
        ));
        out.push(Placed::new(&leg.1, place * joint(knee, [shin, 0.0, 0.0])));
    }
    let (y, z) = (-2.0 * g.up + 9.0 * g.down, -2.0 * g.up - 8.0 * g.down);
    for (i, leg) in FRONT.iter().enumerate() {
        let (x, side) = [(4.0, 1.0), (-4.0, -1.0)][i];
        let swing = side * g.step * 0.8 * g.amount;
        let bend = (side * g.step * 0.5 * g.amount).max(0.0);
        let thigh = (-PI / 3.0 + side * g.paw) * g.up + swing * g.down;
        let shin =
            (thigh + PI * (0.2 + side * g.paw * 0.2).max(0.0)) * g.up + (swing + bend) * g.down;
        let knee = [
            x,
            y + (FRAC_PI_2 + thigh).sin() * SHIN,
            z + (PI * 1.5 + thigh).cos() * SHIN,
        ];
        out.push(Placed::new(
            &leg.0,
            place * joint([x, y, z], [thigh, 0.0, 0.0]),
        ));
        out.push(Placed::new(&leg.1, place * joint(knee, [shin, 0.0, 0.0])));
    }
}

fn parts(p: &MobInstance, root: Mat4) -> Vec<Placed> {
    let mut out = Vec::with_capacity(32);
    let [leg_place, body_place, head_place] = groups(p, root);
    let amount = p.limb_amount;
    let (up, down) = (p.rear, 1.0 - p.rear);
    let step = (p.limb_swing * 0.6662 + PI).cos();
    let swing = step * 0.8 * amount;

    let yaw = p.head_yaw.clamp(-HEAD_LIMIT, HEAD_LIMIT).to_radians();
    let mut pitch = p.head_pitch.to_radians();
    if amount > 0.2 {
        pitch += (p.limb_swing * 0.4).cos() * 0.15 * amount;
    }
    let calm = 1.0 - up.max(p.feed);
    let nod = up * (LEAN + pitch) + p.feed * 2.18166 + calm * (FRAC_PI_6 + pitch);
    let turn = up * yaw + calm * yaw;
    let head_at = [
        0.0,
        up * -6.0 + p.feed * 11.0 + calm * 4.0,
        -up - p.feed * 10.0 - calm * 10.0,
    ];
    let head = joint(head_at, [nod, turn, 0.0]);
    let tilt = up * -FRAC_PI_4;

    let long_ears = matches!(p.look.variant, 1 | 2);
    if p.look.bits & SADDLED != 0 && !p.look.baby {
        let seat = [0.0, up * 0.5 + down * 2.0, up * 11.0 + down * 2.0];
        out.push(Placed::new(&HARNESS, root * head));
        out.push(Placed::new(&SADDLE, root * joint(seat, [tilt, 0.0, 0.0])));
        for (i, stirrup) in STIRRUPS.iter().enumerate() {
            let side = [1.0, -1.0][i];
            let angles = if p.ridden {
                [-PI / 3.0, 0.0, 0.0]
            } else {
                [swing / 3.0, 0.0, side * swing / 5.0]
            };
            let at = [side * 5.0, seat[1], seat[2]];
            out.push(Placed::new(stirrup, root * joint(at, angles)));
        }
        if p.ridden {
            out.push(Placed::new(
                &REINS,
                root * joint(head_at, [pitch, turn, 0.0]),
            ));
        }
    }
    let gait = Gait {
        up,
        down,
        step,
        amount,
        paw: (p.age * 0.6 + PI).cos(),
    };
    legs(&mut out, leg_place, &gait);

    let (droop, swish) = if p.swish {
        (0.0, (p.age * 0.7).cos())
    } else {
        ((-1.3089 + amount * 1.5).min(0.0), 0.0)
    };
    let tail_at = [0.0, up * 9.0 + down * 3.0, 14.0];
    let place = |cubes, at: Mat4| Placed::new(cubes, body_place * at);
    out.push(place(&TORSO, joint([0.0, 11.0, 9.0], [tilt, 0.0, 0.0])));
    out.push(place(&TAIL, joint(tail_at, [droop, swish, 0.0])));
    out.push(place(
        &TAIL_TIP,
        joint(tail_at, [-0.2618 + droop, swish, 0.0]),
    ));
    out.push(place(&NECK, head));
    out.push(place(&MANE, head));

    let place = |cubes, at: Mat4| Placed::new(cubes, head_place * at);
    if long_ears {
        for (ear, side) in LONG_EARS.iter().zip([1.0, -1.0]) {
            out.push(place(ear, joint(head_at, [nod, turn, side * LEAN])));
        }
    } else {
        out.push(place(&EARS, head));
    }
    let (open, shut) = (p.chew, 0.02);
    out.push(place(&HEAD, head));
    out.push(place(
        &UPPER_JAW,
        head * joint([0.0, shut, shut - open], [-0.094_247_78 * open, 0.0, 0.0]),
    ));
    out.push(place(
        &LOWER_JAW,
        head * joint([0.0, 0.0, open], [0.157_079_64 * open, 0.0, 0.0]),
    ));
    if p.look.bits & CHESTED != 0 && !p.look.baby {
        let saddled = p.look.bits & SADDLED != 0;
        let moved = [up * 5.5 + down * 3.0, up * 15.0 + down * 10.0];
        let [y, z] = if saddled { moved } else { [3.0, 10.0] };
        let sides = [([-7.5, y, z], 1.0), ([4.5, moved[0], moved[1]], -1.0)];
        for (chest, (at, side)) in CHESTS.iter().zip(sides) {
            out.push(Placed::new(
                chest,
                root * joint(at, [side * swing / 5.0, FRAC_PI_2, 0.0]),
            ));
        }
    }
    out
}

fn layers(p: &MobInstance) -> [Option<MobTexture>; 2] {
    if p.look.variant != 0 {
        return [None; 2];
    }
    let marking = match p.look.marking {
        1 => Some(MobTexture::HorseMarkWhite),
        2 => Some(MobTexture::HorseMarkWhitefield),
        3 => Some(MobTexture::HorseMarkWhiteDots),
        4 => Some(MobTexture::HorseMarkBlackDots),
        _ => None,
    };
    let armour = match p.look.armour {
        1 => Some(MobTexture::HorseArmorIron),
        2 => Some(MobTexture::HorseArmorGold),
        3 => Some(MobTexture::HorseArmorDiamond),
        _ => None,
    };
    [marking, armour]
}

impl EntityMesh {
    pub(crate) fn horse(&mut self, pose: &Pose, extra: [f32; 2]) {
        let parts = parts(&pose.mob, pose.root);
        let textures = [Some(pose.spec.texture)]
            .into_iter()
            .chain(layers(&pose.mob));
        // The client lays all textures over each other before it draws them.
        for texture in textures.flatten() {
            for part in &parts {
                self.cubes(part, texture, WHITE, extra);
            }
            self.blended = true;
        }
        self.blended = false;
    }
}
