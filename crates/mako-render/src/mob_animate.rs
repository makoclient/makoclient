//! The poses of 1.8.9 mobs, taken over from the client's models.

use std::f32::consts::{FRAC_PI_2, PI};

use glam::Vec3;

use crate::mob_animate_beasts as beasts;
use crate::mob_model::{MobInstance, MobKind, graze_pose, slam_pitch};
use crate::mob_parts::*;
use crate::mob_rig::{Rig, around, triangle};

const MAGMA_SLICES: usize = 8;
const LIMB_FREQUENCY: f32 = 0.6662;
const ROSE_ARM: f32 = -0.8;
const ROSE_WOBBLE: f32 = 0.025;

pub(crate) fn gait(p: &MobInstance) -> (f32, f32) {
    (p.limb_swing * LIMB_FREQUENCY, p.limb_amount)
}

pub(crate) fn quad_legs(rig: &mut Rig, first: usize, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.angles(first).x = s.cos() * 1.4 * a;
    rig.angles(first + 1).x = (s + PI).cos() * 1.4 * a;
    rig.angles(first + 2).x = (s + PI).cos() * 1.4 * a;
    rig.angles(first + 3).x = s.cos() * 1.4 * a;
}

/// The arms' own movement while a mob stands still.
fn idle(p: &MobInstance) -> Vec3 {
    let sway = (p.age * 0.09).cos() * 0.05 + 0.05;
    Vec3::new((p.age * 0.067).sin() * 0.05, 0.0, sway)
}

fn biped(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.look(BIPED_HEAD, p);
    rig.angles(BIPED_RIGHT_LEG).x = s.cos() * 1.4 * a;
    rig.angles(BIPED_LEFT_LEG).x = (s + PI).cos() * 1.4 * a;
    let turn = (p.swing.sqrt() * PI * 2.0).sin() * 0.2;
    rig.angles(BIPED_BODY).y = turn;
    let shoulder = Vec3::new(-turn.cos(), 0.0, turn.sin()) * 5.0;
    let (right, left) = (rig.joints[BIPED_RIGHT_ARM], rig.joints[BIPED_LEFT_ARM]);
    *rig.pivot(BIPED_RIGHT_ARM) = shoulder.with_y(right.pivot.y);
    *rig.pivot(BIPED_LEFT_ARM) = (-shoulder).with_y(left.pivot.y);
    let rest = 1.0 - (1.0 - p.swing).powi(4);
    let chop = (p.swing * PI).sin();
    let look = chop * (0.7 - rig.joints[BIPED_HEAD].angles.x) * 0.75;
    *rig.angles(BIPED_RIGHT_ARM) = Vec3::new(
        (s + PI).cos() * a - ((rest * PI).sin() * 1.2 + look),
        turn * 3.0,
        chop * -0.4,
    ) + idle(p);
    *rig.angles(BIPED_LEFT_ARM) = Vec3::new(s.cos() * a + turn, turn, 0.0) - idle(p);
}

fn raised_arms(rig: &mut Rig, p: &MobInstance) {
    let f = (p.swing * PI).sin();
    let g = ((1.0 - (1.0 - p.swing) * (1.0 - p.swing)) * PI).sin();
    let raise = -FRAC_PI_2 - (f * 1.2 - g * 0.4);
    let out = 0.1 - f * 0.6;
    *rig.angles(BIPED_RIGHT_ARM) = Vec3::new(raise, -out, 0.0) + idle(p);
    *rig.angles(BIPED_LEFT_ARM) = Vec3::new(raise, out, 0.0) - idle(p);
}

fn enderman(rig: &mut Rig, p: &MobInstance) {
    biped(rig, p);
    for i in BIPED_RIGHT_ARM..=BIPED_LEFT_LEG {
        let x = &mut rig.angles(i).x;
        *x = (*x * 0.5).clamp(-0.4, 0.4);
    }
    if p.look.carried != 0 {
        for (arm, side) in [(BIPED_RIGHT_ARM, 1.0), (BIPED_LEFT_ARM, -1.0)] {
            rig.angles(arm).x = -0.5;
            rig.angles(arm).z = 0.05 * side;
        }
    }
    rig.pivot(BIPED_RIGHT_ARM).z = 0.0;
    rig.pivot(BIPED_LEFT_ARM).z = 0.0;
    rig.joints[BIPED_HAT] = rig.joints[BIPED_HEAD];
    if p.look.bits != 0 {
        rig.pivot(BIPED_HEAD).y -= 5.0;
    }
}

fn golem(rig: &mut Rig, p: &MobInstance) {
    rig.look(GOLEM_HEAD, p);
    let (t, a) = (triangle(p.limb_swing, 13.0), p.limb_amount);
    rig.angles(GOLEM_LEFT_LEG).x = -1.5 * t * a;
    rig.angles(GOLEM_RIGHT_LEG).x = 1.5 * t * a;
    let (right, left) = if let Some(pitch) = slam_pitch(p.slam) {
        (pitch, pitch)
    } else if p.rose > 0.0 {
        (ROSE_ARM + triangle(p.rose.ceil(), 70.0) * ROSE_WOBBLE, 0.0)
    } else {
        ((-0.2 + 1.5 * t) * a, (-0.2 - 1.5 * t) * a)
    };
    rig.angles(GOLEM_RIGHT_ARM).x = right;
    rig.angles(GOLEM_LEFT_ARM).x = left;
}

fn villager(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.look(VILLAGER_HEAD, p);
    rig.angles(VILLAGER_RIGHT_LEG).x = s.cos() * 1.4 * a * 0.5;
    rig.angles(VILLAGER_LEFT_LEG).x = (s + PI).cos() * 1.4 * a * 0.5;
    if p.kind != MobKind::Witch {
        return;
    }
    let phase = p.age.floor() * 0.01 * p.id.rem_euclid(10) as f32;
    rig.angles(VILLAGER_NOSE).x = (phase.sin() * 4.5).to_radians();
    rig.angles(VILLAGER_NOSE).z = (phase.cos() * 2.5).to_radians();
    if p.holding {
        rig.angles(VILLAGER_NOSE).x = -0.9;
        *rig.pivot(VILLAGER_NOSE) += Vec3::new(0.0, 3.0, -1.5);
    }
}

fn sheep(rig: &mut Rig, p: &MobInstance) {
    rig.look(QUAD_HEAD, p);
    quad_legs(rig, QUAD_LEGS, p);
    if let Some((drop, pitch)) = graze_pose(p.graze) {
        rig.pivot(QUAD_HEAD).y += drop;
        rig.angles(QUAD_HEAD).x = pitch;
    }
    for i in 6..12 {
        rig.joints[i].angles = rig.joints[i - 6].angles;
    }
    rig.pivot(6).y = rig.pivot(QUAD_HEAD).y;
}

fn crawler(rig: &mut Rig, p: &MobInstance, parts: usize, turn: f32, shift: f32) {
    for i in 0..parts {
        let phase = p.age * 0.9 + i as f32 * 0.15 * PI;
        let spread = (i as f32 - 2.0).abs();
        rig.angles(i).y = phase.cos() * PI * turn * (1.0 + spread);
        rig.pivot(i).x = phase.sin() * PI * shift * spread;
    }
}

fn snowman(rig: &mut Rig, p: &MobInstance) {
    rig.look(SNOWMAN_HEAD, p);
    let turn = p.head_yaw.to_radians() * 0.25;
    rig.angles(SNOWMAN_BODY).y = turn;
    let side = Vec3::new(turn.cos(), 0.0, -turn.sin()) * 5.0;
    *rig.angles(SNOWMAN_RIGHT_HAND) = Vec3::new(0.0, turn, 1.0);
    *rig.angles(SNOWMAN_LEFT_HAND) = Vec3::new(0.0, PI + turn, -1.0);
    *rig.pivot(SNOWMAN_RIGHT_HAND) += side;
    *rig.pivot(SNOWMAN_LEFT_HAND) -= side;
}

pub(crate) fn animate(rig: &mut Rig, p: &MobInstance, eye: Option<Vec3>) {
    let (s, a) = gait(p);
    match p.kind {
        MobKind::Zombie | MobKind::PigZombie | MobKind::Giant | MobKind::Skeleton => {
            biped(rig, p);
            raised_arms(rig, p);
            rig.joints[BIPED_HAT] = rig.joints[BIPED_HEAD];
        }
        MobKind::Creeper => {
            rig.look(CREEPER_HEAD, p);
            quad_legs(rig, 2, p);
        }
        MobKind::Spider | MobKind::CaveSpider => beasts::spider(rig, p),
        MobKind::Enderman => enderman(rig, p),
        MobKind::Pig | MobKind::Cow | MobKind::Mooshroom => {
            rig.look(QUAD_HEAD, p);
            quad_legs(rig, QUAD_LEGS, p);
        }
        MobKind::Sheep => sheep(rig, p),
        MobKind::Chicken => {
            for i in 0..3 {
                rig.look(i, p);
            }
            rig.angles(4).x = s.cos() * 1.4 * a;
            rig.angles(5).x = (s + PI).cos() * 1.4 * a;
            rig.angles(6).z = p.flap;
            rig.angles(7).z = -p.flap;
        }
        MobKind::Villager | MobKind::Witch => villager(rig, p),
        MobKind::Wolf => beasts::wolf(rig, p),
        MobKind::IronGolem => golem(rig, p),
        MobKind::Squid => {
            for i in 1..9 {
                rig.angles(i).x = p.flap;
                rig.angles(i).y = around(i - 1, 8);
            }
        }
        MobKind::Bat => beasts::bat(rig, p),
        MobKind::Blaze => beasts::blaze(rig, p),
        MobKind::Ghast => {
            for i in 0..9 {
                rig.angles(GHAST_TENTACLES + i).x = 0.2 * (p.age * 0.3 + i as f32).sin() + 0.4;
            }
        }
        MobKind::Silverfish => {
            crawler(rig, p, 7, 0.05, 0.2);
            rig.angles(7).y = rig.joints[2].angles.y;
            for (layer, base) in [(8, 4), (9, 1)] {
                rig.angles(layer).y = rig.joints[base].angles.y;
                rig.pivot(layer).x = rig.joints[base].pivot.x;
            }
        }
        MobKind::Endermite => crawler(rig, p, 4, 0.01, 0.1),
        MobKind::Ocelot => beasts::ocelot(rig, p),
        MobKind::Rabbit => beasts::rabbit(rig, p),
        MobKind::Guardian => beasts::guardian(rig, p, eye),
        MobKind::Snowman => snowman(rig, p),
        MobKind::Wither => beasts::wither(rig, p),
        MobKind::MagmaCube => {
            for i in 0..MAGMA_SLICES {
                rig.pivot(i).y = (i as f32 - 4.0) * p.stretch.max(0.0) * 1.7;
            }
        }
        MobKind::Horse | MobKind::Dragon | MobKind::Slime => {}
    }
}
