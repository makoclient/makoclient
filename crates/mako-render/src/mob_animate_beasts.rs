//! Poses of the mobs with more than a head and legs, see `mob_animate`.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use glam::Vec3;

use crate::mob_animate::{gait, quad_legs};
use crate::mob_model::{MobInstance, hop_curve};
use crate::mob_parts::*;
use crate::mob_rig::Rig;

pub(crate) fn spider(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.look(SPIDER_HEAD, p);
    let q = PI / 4.0;
    let z = [-q, q, -q * 0.74, q * 0.74, -q * 0.74, q * 0.74, -q, q];
    let f2 = std::f32::consts::FRAC_PI_8;
    let y = [f2 * 2.0, -f2 * 2.0, f2, -f2, -f2, f2, -f2 * 2.0, f2 * 2.0];
    let d = [
        -((s * 2.0).cos() * 0.4) * a,
        -((s * 2.0 + PI).cos() * 0.4) * a,
        -((s * 2.0 + PI / 2.0).cos() * 0.4) * a,
        -((s * 2.0 + PI * 1.5).cos() * 0.4) * a,
    ];
    let l = [
        (s.sin() * 0.4).abs() * a,
        ((s + PI).sin() * 0.4).abs() * a,
        ((s + PI / 2.0).sin() * 0.4).abs() * a,
        ((s + PI * 1.5).sin() * 0.4).abs() * a,
    ];
    for i in 0..8 {
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        let leg = rig.angles(3 + i);
        leg.z = z[i] + sign * l[i / 2];
        leg.y = y[i] + sign * d[i / 2];
    }
}

pub(crate) fn blaze(rig: &mut Rig, p: &MobInstance) {
    let mut f = p.age * PI * -0.1;
    for i in 0..4 {
        rig.pivot(i).y = -2.0 + (((i * 2) as f32 + p.age) * 0.25).cos();
        rig.pivot(i).x = f.cos() * 9.0;
        rig.pivot(i).z = f.sin() * 9.0;
        f += PI / 2.0;
    }
    f = PI / 4.0 + p.age * PI * 0.03;
    for i in 4..8 {
        rig.pivot(i).y = 2.0 + (((i * 2) as f32 + p.age) * 0.25).cos();
        rig.pivot(i).x = f.cos() * 7.0;
        rig.pivot(i).z = f.sin() * 7.0;
        f += PI / 2.0;
    }
    f = 0.471_238_9 + p.age * PI * -0.05;
    for i in 8..12 {
        rig.pivot(i).y = 11.0 + ((i as f32 * 1.5 + p.age) * 0.5).cos();
        rig.pivot(i).x = f.cos() * 5.0;
        rig.pivot(i).z = f.sin() * 5.0;
        f += PI / 2.0;
    }
    rig.look(BLAZE_HEAD, p);
}

pub(crate) fn wolf(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    let (sits, angry, tame) = (
        p.look.bits & 1 != 0,
        p.look.bits & 2 != 0,
        p.look.bits & 4 != 0,
    );
    rig.look(WOLF_HEAD, p);
    rig.turn_z_first(WOLF_HEAD);
    rig.turn_z_first(WOLF_TAIL);
    quad_legs(rig, WOLF_LEGS, p);
    let tail = if angry {
        1.539_380_4
    } else if tame {
        (0.55 - (20.0 - p.look.health) * 0.02) * PI
    } else {
        PI / 5.0
    };
    rig.angles(WOLF_TAIL).x = tail;
    if !angry {
        rig.angles(WOLF_TAIL).y = s.cos() * 1.4 * a;
    }
    if sits {
        let mut sit = |part: usize, pivot: [f32; 3], x: f32| {
            *rig.pivot(part) = pivot.into();
            rig.angles(part).x = x;
        };
        sit(WOLF_MANE, [-1.0, 16.0, -3.0], PI * 0.4);
        sit(WOLF_BODY, [0.0, 18.0, 0.0], FRAC_PI_4);
        sit(WOLF_TAIL, [-1.0, 21.0, 6.0], tail);
        sit(WOLF_LEGS, [-2.5, 22.0, 2.0], PI * 1.5);
        sit(WOLF_LEGS + 1, [0.5, 22.0, 2.0], PI * 1.5);
        sit(WOLF_LEGS + 2, [-2.49, 17.0, -4.0], 5.811_947);
        sit(WOLF_LEGS + 3, [0.51, 17.0, -4.0], 5.811_947);
    }
    let roll = |delay: f32| {
        let h = ((p.shake * 2.0 - delay) / 1.8).clamp(0.0, 1.0) * PI;
        h.sin() * (h * 11.0).sin() * 0.15 * PI
    };
    rig.angles(WOLF_HEAD).z = p.beg * 0.15 * PI + roll(0.0);
    rig.angles(WOLF_MANE).z = roll(0.08);
    rig.angles(WOLF_BODY).z = roll(0.16);
    rig.angles(WOLF_TAIL).z = roll(0.2);
}

pub(crate) fn ocelot(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    let look = &p.look;
    let sits = look.bits & 1 != 0 && !look.sneaking && !look.sprinting;
    rig.look(OCELOT_HEAD, p);
    let (phases, wag) = if look.sprinting && !look.sneaking {
        ([0.0, 0.3, PI + 0.3, PI], 0.314_159_27)
    } else {
        let wag = if look.sneaking {
            0.471_238_94
        } else {
            FRAC_PI_4
        };
        ([0.0, PI, PI, 0.0], wag)
    };
    for (i, phase) in phases.into_iter().enumerate() {
        rig.angles(OCELOT_LEGS + i).x = (s + phase).cos() * a;
    }
    rig.angles(OCELOT_TAIL2).x = 1.727_876_1 + wag * p.limb_swing.cos() * a;
    let mut shift = |part: usize, y: f32, z: f32| *rig.pivot(part) += Vec3::new(0.0, y, z);
    if look.sneaking {
        shift(OCELOT_BODY, 1.0, 0.0);
        shift(OCELOT_HEAD, 2.0, 0.0);
        shift(OCELOT_TAIL1, 1.0, 0.0);
        shift(OCELOT_TAIL2, -4.0, 2.0);
    } else if look.sprinting {
        shift(OCELOT_TAIL2, -5.0, 2.0);
    } else if sits {
        shift(OCELOT_BODY, -4.0, 5.0);
        shift(OCELOT_HEAD, -3.3, 1.0);
        shift(OCELOT_TAIL1, 8.0, -2.0);
        shift(OCELOT_TAIL2, 2.0, -0.8);
        shift(OCELOT_LEGS, 3.0, -4.0);
        shift(OCELOT_LEGS + 1, 3.0, -4.0);
        shift(OCELOT_LEGS + 2, 2.0, -2.0);
        shift(OCELOT_LEGS + 3, 2.0, -2.0);
        rig.angles(OCELOT_BODY).x = FRAC_PI_4;
        rig.angles(OCELOT_TAIL1).x = 1.727_876_1;
        rig.angles(OCELOT_TAIL2).x = 2.670_354;
        for (leg, x) in [
            (0, -FRAC_PI_2),
            (1, -FRAC_PI_2),
            (2, -0.157_079_64),
            (3, -0.157_079_64),
        ] {
            rig.angles(OCELOT_LEGS + leg).x = x;
        }
    }
    if look.sneaking || look.sprinting {
        rig.angles(OCELOT_TAIL1).x = FRAC_PI_2;
    }
}

pub(crate) fn bat(rig: &mut Rig, p: &MobInstance) {
    rig.look(BAT_HEAD, p);
    let hangs = p.look.bits & 1 != 0;
    let (wing, tip) = if hangs {
        *rig.angles(BAT_HEAD) =
            Vec3::new(p.head_pitch.to_radians(), PI - p.head_yaw.to_radians(), PI);
        rig.pivot(BAT_HEAD).y = -2.0;
        *rig.pivot(BAT_RIGHT_WING) = Vec3::new(-3.0, 0.0, 3.0);
        *rig.pivot(BAT_LEFT_WING) = Vec3::new(3.0, 0.0, 3.0);
        rig.angles(BAT_BODY).x = PI;
        rig.angles(BAT_RIGHT_WING).x = -0.157_079_64;
        rig.angles(BAT_LEFT_WING).x = -0.157_079_64;
        (PI * -0.4, PI * -0.55)
    } else {
        rig.angles(BAT_BODY).x = FRAC_PI_4 + (p.age * 0.1).cos() * 0.15;
        let wing = (p.age * 1.3).cos() * PI * 0.25;
        (wing, wing * 0.5)
    };
    rig.angles(BAT_RIGHT_WING).y = wing;
    rig.angles(BAT_LEFT_WING).y = -wing;
    rig.angles(BAT_RIGHT_TIP).y = tip;
    rig.angles(BAT_LEFT_TIP).y = -tip;
}

pub(crate) fn rabbit(rig: &mut Rig, p: &MobInstance) {
    for (part, turn) in [
        (RABBIT_HEAD, 0.0),
        (2, -0.261_799_4),
        (3, 0.261_799_4),
        (4, 0.0),
    ] {
        rig.look(part, p);
        rig.angles(part).y += turn;
    }
    let hop = hop_curve(p.hop);
    for (parts, swing, rest) in [
        ([6, 7], -40.0, -11.0),
        ([8, 9], 50.0, -21.0),
        ([10, 11], 50.0, 0.0),
    ] {
        for part in parts {
            rig.angles(part).x = (hop * swing + rest).to_radians();
        }
    }
}

/// How far a guardian's eye turns to the viewer, whose place comes as seen from the guardian's eye.
fn guardian_gaze(yaw: f32, pitch: f32, to: Vec3) -> f32 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let away = Vec3::new(-to.x, 0.0, -to.z).normalize_or_zero();
    let across = (-sin * away.z - cos * away.x) * pitch.to_radians().cos();
    across.abs().sqrt() * 2.0 * across.signum()
}

pub(crate) fn guardian(rig: &mut Rig, p: &MobInstance, eye: Option<Vec3>) {
    rig.look(GUARDIAN_BODY, p);
    let drawn_in = (1.0 - p.spikes) * 0.55;
    for i in 0..12 {
        let out = 1.0 + (p.age * 1.5 + i as f32).cos() * 0.01 - drawn_in;
        let from = rig.pivot(GUARDIAN_SPIKES + i);
        *from = Vec3::Y * 16.0 + (*from - Vec3::Y * 16.0) * out;
    }
    for i in 0..3 {
        rig.angles(GUARDIAN_TAIL + i).y = p.tail.sin() * PI * 0.05 * (i + 1) as f32;
    }
    if let Some(eye) = p.gaze.or(eye) {
        let to = eye - (p.position + Vec3::Y * p.look.eye_height());
        rig.pivot(GUARDIAN_EYE).y = if to.y > 0.0 { 0.0 } else { 1.0 };
        rig.pivot(GUARDIAN_EYE).x = guardian_gaze(p.body_yaw + p.head_yaw, p.head_pitch, to);
    }
}

pub(crate) fn wither(rig: &mut Rig, p: &MobInstance) {
    let f = (p.age * 0.1).cos();
    let tilt = (0.065 + 0.05 * f) * PI;
    rig.angles(1).x = tilt;
    rig.pivot(2).y = 6.9 + tilt.cos() * 10.0;
    rig.pivot(2).z = -0.5 + tilt.sin() * 10.0;
    rig.angles(2).x = (0.265 + 0.1 * f) * PI;
    rig.look(3, p);
    for (head, [yaw, pitch]) in p.side_heads.into_iter().enumerate() {
        rig.angles(4 + head).y = yaw.to_radians();
        rig.angles(4 + head).x = pitch.to_radians();
    }
}
