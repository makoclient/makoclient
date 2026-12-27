//! How animals of 1.21.11 move their parts beyond a plain walk and look, and how they sit, lie and
//! sleep: read off the parts of the real client's models as it drew them, frame by frame
//! (`record_model` of `1.21.11-model-mobs`, oracle run 52117287179).

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, FRAC_PI_8, PI};

use glam::{Mat4, Vec3};

use super::mob_models::MobPose;
use super::passive_models::{Look, PPart};
use crate::player_model::Joint;

pub type Act = fn(&mut Rig<'_>, &MobPose, &Look);

const LIMB_FREQUENCY: f32 = 0.6662;

/// The parts of one model, by name.
pub struct Rig<'a> {
    joints: &'a mut [Joint],
    parts: &'static [PPart],
    baby: bool,
    /// Turns and moves the whole model, in blocks, seen from its feet.
    pub(super) lean: Mat4,
}

impl<'a> Rig<'a> {
    pub(super) fn new(joints: &'a mut [Joint], parts: &'static [PPart], baby: bool) -> Self {
        Self {
            joints,
            parts,
            baby,
            lean: Mat4::IDENTITY,
        }
    }

    fn with(&mut self, name: &str, act: impl FnOnce(&mut Joint)) {
        if let Some(i) = self.parts.iter().position(|part| part.name == name)
            && let Some(joint) = self.joints.get_mut(i)
        {
            act(joint);
        }
    }

    /// Both parts called `left_<name>` and `right_<name>`; `side` is 1 on the left, -1 on the right.
    fn pair(&mut self, name: &str, mut act: impl FnMut(&mut Joint, f32)) {
        self.with_side("left_", name, |joint| act(joint, 1.0));
        self.with_side("right_", name, |joint| act(joint, -1.0));
    }

    fn with_side(&mut self, side: &str, name: &str, act: impl FnOnce(&mut Joint)) {
        let at = self
            .parts
            .iter()
            .position(|part| part.name.strip_prefix(side) == Some(name));
        if let Some(joint) = at.and_then(|i| self.joints.get_mut(i)) {
            act(joint);
        }
    }

    /// Babies move their parts half as far.
    fn size(&self) -> f32 {
        if self.baby { 0.5 } else { 1.0 }
    }
}

pub fn wolf(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    let size = rig.size();
    let stride = pose.limb_swing * LIMB_FREQUENCY;
    rig.with("tail", |tail| {
        if look.tame {
            // Seven tame wolves with 1 to 8 of 8 health (`1.21.11-shots-wolf-armour/17_wolf_tail`,
            // oracle run 52146212719).
            tail.angles.x = (0.55 - 0.4 * look.wounds) * PI;
        }
        if !look.angry {
            tail.angles.y = stride.cos() * 1.4 * pose.limb_amount;
        }
    });
    if !look.sitting {
        return;
    }
    rig.with("upper_body", |j| {
        j.pivot.y += 2.0 * size;
        j.angles.x = 1.2566;
    });
    rig.with("body", |j| {
        j.pivot.y += 4.0 * size;
        j.pivot.z -= 2.0 * size;
        j.angles.x = FRAC_PI_4;
    });
    rig.with("tail", |j| {
        j.pivot.y += 9.0 * size;
        j.pivot.z -= 2.0 * size;
    });
    rig.pair("hind_leg", |j, _| {
        j.pivot.y += 6.7 * size;
        j.pivot.z -= 5.0 * size;
        j.angles.x = 4.7124;
    });
    rig.pair("front_leg", |j, side| {
        j.pivot.x -= 0.01 * side * size;
        j.pivot.y += size;
        j.angles.x = 5.8119;
    });
}

pub fn cat(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    let size = rig.size();
    if !look.sitting {
        rig.with("tail2", |tail| {
            tail.angles.x += FRAC_PI_4 * pose.limb_swing.cos() * pose.limb_amount;
        });
        lie_down(rig, look);
        return;
    }
    rig.with("body", |j| {
        j.pivot.y -= 4.0 * size;
        j.pivot.z += 5.0 * size;
        j.angles.x = FRAC_PI_4;
    });
    rig.with("head", |j| {
        j.pivot.y -= 3.3 * size;
        j.pivot.z += size;
    });
    rig.with("tail1", |j| {
        j.pivot.y += 8.0 * size;
        j.pivot.z -= 2.0 * size;
        j.angles.x = 1.7279;
    });
    rig.with("tail2", |j| {
        j.pivot.y += 2.0 * size;
        j.pivot.z -= 0.8 * size;
        j.angles.x = 2.6704;
    });
    rig.pair("front_leg", |j, _| {
        j.pivot.y += 2.0 * size;
        j.pivot.z -= 2.0 * size;
        j.angles.x = -0.1571;
    });
    rig.pair("hind_leg", |j, _| {
        j.pivot.y += 3.0 * size;
        j.pivot.z -= 4.0 * size;
        j.angles.x = -FRAC_PI_2;
    });
}

/// A cat on a bed rolls onto its side and stretches; one that only relaxes lifts its head.
fn lie_down(rig: &mut Rig<'_>, look: &Look) {
    let size = rig.size();
    if look.relax > 0.0 {
        rig.with("head", |j| toward(&mut j.angles.x, -0.5818, look.relax));
    }
    if look.lie <= 0.0 {
        return;
    }
    let lie = look.lie;
    rig.lean = Mat4::from_translation(Vec3::new(0.4, 0.15, 0.1) * lie)
        * Mat4::from_rotation_z(FRAC_PI_2 * lie);
    rig.with("head", |j| {
        toward(&mut j.angles.z, -1.2708, lie);
        toward(&mut j.angles.y, 1.2708, lie);
    });
    // The legs are stretched out from the start.
    rig.with("left_front_leg", |j| j.angles.x = -1.2708);
    rig.with("right_front_leg", |j| {
        j.pivot.x += size;
        j.angles.x = -0.4708;
        j.angles.z = -0.2;
    });
    rig.with("left_hind_leg", |j| j.angles.x = -0.4);
    rig.with("right_hind_leg", |j| {
        j.pivot.x += 0.8 * size;
        j.pivot.y += 2.0 * size;
        j.angles.x = 0.5;
        j.angles.z = -0.5;
    });
    rig.with("tail1", |j| toward(&mut j.angles.x, 0.8, look.lie_tail));
    rig.with("tail2", |j| toward(&mut j.angles.x, -0.4, look.lie_tail));
}

fn toward(value: &mut f32, target: f32, share: f32) {
    *value += (target - *value) * share;
}

pub fn fox(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    let size = rig.size();
    if look.sleeping {
        rig.with("body", |j| {
            j.pivot.y += 5.0 * size;
            j.angles.z = -FRAC_PI_2;
        });
        rig.with("head", |j| {
            j.pivot.x += 2.0 * size;
            j.pivot.y += 2.99 * size;
            j.angles.x = 0.0;
            j.angles.y = -2.0944;
            j.angles.z = (pose.age * 0.027).cos() / 22.0;
        });
        let (tail, back) = if rig.baby {
            (-2.1817, 2.0)
        } else {
            (-2.618, 0.0)
        };
        rig.with("tail", |j| j.angles.x = tail);
        rig.with("body", |j| j.pivot.z += back);
    } else if look.sitting {
        rig.with("body", |j| {
            j.pivot.y -= 7.0 * size;
            j.pivot.z += 3.0 * size;
            j.angles.x = FRAC_PI_6;
        });
        rig.with("tail", |j| {
            j.pivot.z -= size;
            j.angles.x = FRAC_PI_4;
        });
        let (up, back) = if rig.baby {
            (1.75, -0.375)
        } else {
            (6.5, 2.75)
        };
        rig.with("head", |j| {
            j.pivot.y -= up;
            j.pivot.z += back;
        });
        rig.pair("front_leg", |j, _| j.angles.x = -0.2618);
        rig.pair("hind_leg", |j, _| {
            j.pivot.y += 4.0 * size;
            j.pivot.z -= 0.25 * size;
            j.angles.x = -1.309;
        });
    } else if look.creeps {
        let wag = pose.age.cos() * 0.01;
        rig.with("body", |j| {
            j.pivot.y += look.creep * size;
            j.angles.x = 1.6755;
            j.angles.y = wag;
        });
        rig.with("head", |j| j.pivot.y += look.creep * size);
        rig.pair("hind_leg", |j, _| j.angles.z = wag);
        rig.pair("front_leg", |j, _| j.angles.z = wag * 0.5);
    }
    if !look.sleeping {
        rig.with("head", |j| j.angles.z = look.ask * 0.11 * PI);
    }
    if look.stuck {
        // It paddles with its legs in the snow. The real client moves them on with every picture it
        // draws, not with the ticks: the same angles come in runs of 30 and of 60 pictures a second.
        let paddle = look.paddle.cos() * 0.1;
        rig.pair("front_leg", |j, side| j.angles.x = side * paddle);
        rig.pair("hind_leg", |j, side| j.angles.x = -side * paddle);
    }
    if look.dives || look.stuck {
        rig.lean = Mat4::from_rotation_x(-pose.head_pitch.to_radians());
    }
}

/// The haunches and forelegs of a hopping rabbit.
pub fn rabbit(rig: &mut Rig<'_>, _: &MobPose, look: &Look) {
    let hop = (look.hop * PI).sin();
    rig.pair("haunch", |j, _| j.angles.x += hop * 0.8727);
    rig.pair("front_leg", |j, _| j.angles.x -= hop * 0.6981);
}

pub fn goat(rig: &mut Rig<'_>, _: &MobPose, look: &Look) {
    if look.ram > 0.0 {
        rig.with("head", |j| j.angles.x = look.ram * FRAC_PI_6);
    }
}

pub fn bee(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    if pose.on_ground {
        rig.pair("wing", |j, side| j.angles.y = side * 0.2618);
        return;
    }
    let beat = (pose.age * 2.1).cos() * 0.4712;
    rig.pair("wing", |j, side| j.angles.z = -side * beat);
    let wave = (pose.age * 0.18).cos();
    let legs = if look.angry {
        [0.0; 3]
    } else {
        [
            FRAC_PI_8 - wave * 0.3142,
            FRAC_PI_4,
            FRAC_PI_4 - wave * 0.1571,
        ]
    };
    for (name, bend) in ["front_legs", "middle_legs", "back_legs"]
        .into_iter()
        .zip(legs)
    {
        rig.with(name, |j| j.angles.x = bend);
    }
    if look.angry {
        return;
    }
    rig.with("bone", |j| {
        j.pivot.y -= wave * 0.9;
        j.angles.x = 0.1 + wave * 0.0785;
    });
    rig.pair("antenna", |j, _| j.angles.x = wave * 0.0943);
}

/// Points of a motion that runs in straight lines: seconds, then the value.
pub(super) type Line = &'static [(f32, f32)];

pub(super) fn along(line: Line, seconds: f32) -> f32 {
    let at = line.partition_point(|&(t, _)| t <= seconds);
    match (at.checked_sub(1).and_then(|i| line.get(i)), line.get(at)) {
        (Some(&(t0, a)), Some(&(t1, b))) => a + (b - a) * (seconds - t0) / (t1 - t0),
        (Some(&(_, a)), None) | (None, Some(&(_, a))) => a,
        (None, None) => 0.0,
    }
}

/// One beat of a bat's wings, half a second long.
pub fn bat(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    if look.hanging {
        for name in ["body", "head"] {
            rig.with(name, |j| {
                j.pivot.y = 16.5;
                j.angles.x = PI;
            });
        }
        rig.pair("wing", |j, side| {
            j.pivot.z = 1.0;
            j.angles.y = side * 0.1745;
        });
        rig.pair("wing_tip", |j, side| j.angles.y = side * 2.0944);
        return;
    }
    const HEIGHT: Line = &[
        (0.0, 17.9),
        (0.0084, 18.0),
        (0.05, 17.0),
        (0.175, 15.0),
        (0.425, 17.0),
        (0.5, 17.9),
    ];
    const BODY: Line = &[(0.0, 42.5), (0.05, 40.0), (0.3, 52.5), (0.5, 42.5)];
    const HEAD: Line = &[(0.0, 2.67), (0.05, 0.0), (0.175, 20.0), (0.5, 2.67)];
    const FEET: Line = &[
        (0.0, 5.5),
        (0.05, 10.0),
        (0.175, -21.25),
        (0.3, -12.5),
        (0.5, 5.5),
    ];
    const WING: Line = &[
        (0.0, 79.0),
        (0.05, 85.0),
        (0.175, -55.0),
        (0.3, 50.0),
        (0.425, 70.0),
        (0.5, 79.0),
    ];
    const TIP: Line = &[
        (0.0, -14.5),
        (0.05, 10.0),
        (0.0917, 65.0),
        (0.2583, -135.0),
        (0.5, -14.5),
    ];
    let t = (pose.age / 20.0).rem_euclid(0.5);
    let turn = |line: Line| along(line, t).to_radians();
    for (name, line) in [("body", BODY), ("head", HEAD)] {
        rig.with(name, |j| {
            j.pivot.y = along(HEIGHT, t);
            j.angles.x = turn(line);
        });
    }
    rig.with("feet", |j| j.angles.x = turn(FEET));
    rig.pair("wing", |j, side| j.angles.y = -side * turn(WING));
    rig.pair("wing_tip", |j, side| j.angles.y = -side * turn(TIP));
}

/// A swimming fish sways with its whole body; out of water it lies on its side, `lift` (blocks)
/// off the ground, and beats faster by `rush` and wider by `throw`.
fn fish(rig: &mut Rig<'_>, pose: &MobPose, lift: Vec3, rush: f32, throw: f32) {
    let dry = !pose.swim_in_water;
    let (rush, throw) = if dry { (rush, throw) } else { (1.0, 1.0) };
    let sway = 0.075 * throw * (pose.age * 0.6 * rush).sin();
    rig.lean = Mat4::from_rotation_y(sway);
    if dry {
        rig.lean *= Mat4::from_translation(lift) * Mat4::from_rotation_z(FRAC_PI_2);
    }
}

fn tail_beat(pose: &MobPose, speed: f32, width: f32) -> f32 {
    let width = if pose.swim_in_water {
        width
    } else {
        width * 1.5
    };
    -width * (pose.age * speed).sin()
}

pub fn cod(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    fish(rig, pose, Vec3::new(0.1, 0.1, -0.1), 1.0, 1.0);
    rig.with("tail_fin", |j| j.angles.y = tail_beat(pose, 0.6, 0.45));
}

pub fn tropical_fish(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    fish(rig, pose, Vec3::new(0.2, 0.1, 0.0), 1.0, 1.0);
    for tail in ["tail", "b_tail"] {
        rig.with(tail, |j| j.angles.y = tail_beat(pose, 0.6, 0.45));
    }
}

pub fn salmon(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    fish(rig, pose, Vec3::new(0.2, 0.1, 0.0), 1.7, 1.3);
    let (speed, width) = if pose.swim_in_water {
        (0.6, 0.25)
    } else {
        (1.02, 0.325)
    };
    rig.with("body_back", |j| {
        j.angles.y = -width * (pose.age * speed).sin()
    });
}

pub fn pufferfish(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    rig.lean = Mat4::from_translation(Vec3::Y * (pose.age * 0.05).cos() * 0.08);
    let wave = 0.2 - (pose.age * 0.2).sin() * 0.4;
    for name in ["small_left_fin", "mid_left_blue_fin", "left_blue_fin"] {
        rig.with(name, |j| j.angles.z = wave);
    }
    for name in ["small_right_fin", "mid_right_blue_fin", "right_blue_fin"] {
        rig.with(name, |j| j.angles.z = -wave);
    }
}

pub fn tadpole(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    rig.with("tail", |j| j.angles.y = tail_beat(pose, 0.3, 0.25));
}

/// A frog's walk: 1.25 seconds over 16.7 units of walking, full at two fifths of a run. Straight
/// lines between the points went through 159 recorded frames within 0.2 degrees
/// (`1.21.11-model-animals/04_moves`, oracle run 52126931690). Its head never turns.
pub fn frog(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    let amount = (pose.limb_amount * 2.5).min(1.0);
    if amount <= 0.0 {
        return;
    }
    let t = (pose.limb_swing * 0.075).rem_euclid(1.25);
    for (name, walk) in &FROG_WALK {
        let [x, y, z, rx, ry, rz] = walk.map(|line| along(line, t) * amount);
        rig.with(name, |j| {
            j.pivot += Vec3::new(x, y, z);
            j.angles += Vec3::new(rx, ry, rz) * PI / 180.0;
        });
    }
}

/// Pixels along x, y and z, then degrees about them.
const FROG_WALK: [(&str, [Line; 6]); 5] = [
    (
        "body",
        [
            &[],
            &[],
            &[],
            &[
                (0.0, 0.0),
                (0.2917, -7.5),
                (0.625, 0.0),
                (0.9583, -7.5),
                (1.25, 0.0),
            ],
            &[(0.0, 5.0), (0.625, -5.0), (1.25, 5.0)],
            &[(0.0, 0.0), (0.2917, 7.5), (0.9583, -7.5), (1.25, 0.0)],
        ],
    ),
    (
        "left_arm",
        [
            &[
                (0.0, 0.0),
                (0.2917, -0.5),
                (0.625, -0.5),
                (0.9583, 0.5),
                (1.25, 0.0),
            ],
            &[
                (0.0, -0.1),
                (0.2917, 0.25),
                (0.625, -0.1),
                (0.9583, -1.0),
                (1.25, -0.1),
            ],
            &[(0.0, -2.0), (0.625, 2.0), (1.25, -2.0)],
            &[
                (0.0, 0.0),
                (0.2917, 7.5),
                (0.625, 0.0),
                (0.7917, 22.5),
                (1.125, -45.0),
                (1.25, 0.0),
            ],
            &[(0.0, -5.0), (0.625, 0.0), (1.125, 0.0), (1.25, -5.0)],
            &[(0.0, 0.0), (0.2917, -7.5), (0.625, 0.0), (1.25, 0.0)],
        ],
    ),
    (
        "right_arm",
        [
            &[(0.0, 0.5), (0.2917, -0.5), (0.9583, 0.5), (1.25, 0.5)],
            &[
                (0.0, -0.1),
                (0.2917, -1.0),
                (0.625, -0.1),
                (0.9583, 0.25),
                (1.25, -0.1),
            ],
            &[(0.0, 2.0), (0.625, -2.0), (0.9583, -0.13), (1.25, 2.0)],
            &[
                (0.0, 0.0),
                (0.125, 22.5),
                (0.4583, -45.0),
                (0.625, 0.0),
                (0.9583, 7.5),
                (1.25, 0.0),
            ],
            &[(0.0, 0.0), (0.4583, 0.0), (0.625, 5.0), (1.25, 0.0)],
            &[(0.0, 0.0), (0.625, 0.0), (0.9583, 7.5), (1.25, 0.0)],
        ],
    ),
    (
        "left_leg",
        [
            &[],
            &[
                (0.0, -0.1),
                (0.1667, -0.1),
                (0.4583, -2.0),
                (0.7917, -0.1),
                (1.25, -0.1),
            ],
            &[
                (0.0, 1.2),
                (0.1667, 2.0),
                (0.4583, 1.06),
                (0.7917, -1.0),
                (1.25, 1.2),
            ],
            &[
                (0.0, 0.0),
                (0.1667, 0.0),
                (0.2917, 45.0),
                (0.625, -45.0),
                (0.7917, 0.0),
                (1.25, 0.0),
            ],
            &[],
            &[],
        ],
    ),
    (
        "right_leg",
        [
            &[],
            &[
                (0.0, -1.14),
                (0.1667, -0.1),
                (0.7917, -0.1),
                (1.125, -2.0),
                (1.25, -1.14),
            ],
            &[
                (0.0, 0.11),
                (0.1667, -1.0),
                (0.7917, 2.0),
                (1.125, 0.95),
                (1.25, 0.11),
            ],
            &[
                (0.0, -33.75),
                (0.0417, -45.0),
                (0.1667, 0.0),
                (0.7917, 0.0),
                (0.9583, 45.0),
                (1.25, -33.75),
            ],
            &[],
            &[],
        ],
    ),
];

pub fn parrot(rig: &mut Rig<'_>, pose: &MobPose, look: &Look) {
    const LEG: f32 = -0.0299;
    let stride = pose.limb_swing * LIMB_FREQUENCY;
    let perched = look.sitting;
    let airborne = !pose.on_ground && !perched;
    let flap = if perched { 0.0 } else { look.flap };
    let down = if perched { 1.9 } else { flap * 0.3 };
    for name in [
        "head",
        "body",
        "tail",
        "left_wing",
        "right_wing",
        "left_leg",
        "right_leg",
    ] {
        rig.with(name, |j| j.pivot.y += down);
    }
    rig.pair("wing", |j, side| j.angles.z = -side * (0.0873 + flap));
    if perched {
        rig.with("tail", |j| j.angles.x += FRAC_PI_6);
        rig.pair("leg", |j, _| j.angles.x += FRAC_PI_2);
        return;
    }
    rig.with("tail", |j| {
        j.angles.x += stride.cos() * 0.3 * pose.limb_amount;
    });
    rig.pair("leg", |j, side| {
        j.angles.x = LEG + side * stride.cos() * 1.4 * pose.limb_amount;
        if airborne {
            j.angles.x += 0.6981;
        }
    });
}

pub fn horse(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    let amount = pose.limb_amount;
    rig.with("head_parts", |j| {
        let nod = if amount > 0.2 {
            (pose.limb_swing * 0.8).cos() * 0.15 * amount
        } else {
            0.0
        };
        j.angles.x += pose.head_pitch.to_radians() + nod;
        j.angles.y = pose.head_yaw.clamp(-20.0, 20.0).to_radians();
    });
    let size = rig.size();
    rig.with("tail", |j| {
        j.pivot.y += amount * size;
        j.pivot.z += amount * 2.0 * size;
        j.angles.x += amount * 0.75;
    });
}

pub fn snow_golem(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    let turn = pose.head_yaw.to_radians() * 0.25;
    let (sin, cos) = turn.sin_cos();
    rig.with("upper_body", |j| j.angles.y = turn);
    rig.pair("arm", |j, side| {
        j.pivot.x = side * cos * 5.0;
        j.pivot.z = -side * sin * 5.0;
        j.angles.y = turn + if side < 0.0 { PI } else { 0.0 };
    });
}

pub fn turtle(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    let amount = pose.limb_amount;
    let stride = (pose.limb_swing * LIMB_FREQUENCY).cos() * 1.4 * amount;
    rig.pair("front_leg", |j, side| j.angles.x = side * stride);
    if !pose.swim_in_water {
        rig.pair("hind_leg", |j, side| j.angles.x = -side * stride);
        if pose.on_ground {
            // It also swings its flippers forward and back, more than a whole turn at a run.
            let step = (pose.limb_swing * 5.0).cos() * amount;
            rig.pair("front_leg", |j, side| j.angles.y = side * step * 8.0);
            rig.pair("hind_leg", |j, side| j.angles.y = side * step * 3.0);
        }
        return;
    }
    let slow = (pose.limb_swing * LIMB_FREQUENCY * 0.6).cos() * 0.5 * amount;
    rig.pair("hind_leg", |j, side| j.angles.x = -side * slow);
    rig.pair("front_leg", |j, side| j.angles.z = side * slow);
}

pub fn camel(rig: &mut Rig<'_>, _: &MobPose, look: &Look) {
    if !look.sitting {
        return;
    }
    rig.with("body", |j| j.pivot.y += 19.9);
    rig.with("tail", |j| j.angles.x = 0.9599);
    rig.pair("front_leg", |j, side| {
        j.pivot.y += 20.6;
        j.pivot.z += 12.0;
        j.angles.x = -FRAC_PI_2;
        j.angles.y = -side * 0.1745;
    });
    rig.pair("hind_leg", |j, side| {
        j.pivot.x += side;
        j.pivot.y += 20.5;
        j.pivot.z += 5.0;
        j.angles.x = -FRAC_PI_2;
        j.angles.y = -side * 0.2618;
    });
}

/// A strider turns its whole body to look and waddles: it sinks and rolls with every step and lifts its feet, and its bristles
/// sway and bounce. Each number went through the recorded models within 0.0005
/// (`1.21.11-model-mobs`, oracle run 52117287179).
pub fn strider(rig: &mut Rig<'_>, pose: &MobPose, _: &Look) {
    let amount = pose.limb_amount.min(0.25);
    let step = pose.limb_swing * 0.75;
    let (hop, roll) = ((step * 2.0).cos() * amount, (step * 2.0).sin() * amount);
    rig.with("body", |j| {
        j.pivot.y -= 4.0 * hop;
        j.angles = Vec3::new(
            pose.head_pitch.to_radians(),
            pose.head_yaw.to_radians(),
            0.4 * roll,
        );
    });
    rig.pair("leg", |j, side| {
        j.pivot.y -= side * 4.0 * step.sin() * amount;
        j.angles.x = side * 2.0 * step.sin() * amount;
        j.angles.z = side * PI / 18.0 * step.cos() * amount;
    });
    let slow = (pose.age * 0.2).sin();
    let fast = (pose.age * 0.4).sin();
    for (name, sway, bounce) in [
        ("top_bristle", 0.1 * fast, 0.6),
        ("middle_bristle", 0.1 * slow, 1.2),
        ("bottom_bristle", -0.05 * fast, 1.3),
    ] {
        rig.pair(name, |j, _| j.angles.z += sway - bounce * hop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v774::{MAX_PARTS, passive_model};

    #[test]
    fn a_tame_wolf_lowers_its_tail_with_its_health() {
        let model = passive_model("minecraft:wolf").unwrap();
        for (wounds, recorded) in [(0.0, 1.7279), (0.375, 1.2566), (0.875, 0.6283)] {
            let look = Look {
                tame: true,
                wounds,
                ..Look::default()
            };
            let pose = MobPose {
                body_yaw: 180.0,
                ..MobPose::default()
            };
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            model.pose_parts(&pose, &look, &mut mats);
            let down = mats[model.part_index("tail").unwrap()].transform_vector3(Vec3::Y);
            let angle = down.z.atan2(-down.y);
            assert!((angle - recorded).abs() < 1e-3, "{wounds}: {angle}");
        }
    }
}
