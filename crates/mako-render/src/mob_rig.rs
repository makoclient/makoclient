//! Where the parts of a 1.8.9 mob are.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3};

use crate::mob_animate::animate;
use crate::mob_model::{MobInstance, MobKind, Spec, creeper_swell, spec_for};
use crate::mob_parts::{MAX_PARTS, Part};
use crate::player_model::{Joint, PIXEL, death_tilt};

pub(crate) const LIFT: f32 = 1.507_812_5;
const BABY_STRIDE: f32 = 3.0;
const INVULNERABLE_TICKS: f32 = 220.0;

pub(crate) struct Rig {
    pub joints: [Joint; MAX_PARTS],
    /// Parts that a wolf turns about z before the other axes, one bit each.
    z_first: u64,
}

impl Rig {
    pub fn new(parts: &[Part]) -> Self {
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        for (joint, part) in joints.iter_mut().zip(parts) {
            joint.pivot = Vec3::from(part.pivot);
            joint.angles = Vec3::from(part.angles);
        }
        Self { joints, z_first: 0 }
    }

    pub fn angles(&mut self, i: usize) -> &mut Vec3 {
        &mut self.joints[i].angles
    }

    pub fn pivot(&mut self, i: usize) -> &mut Vec3 {
        &mut self.joints[i].pivot
    }

    pub fn look(&mut self, i: usize, p: &MobInstance) {
        let a = self.angles(i);
        a.y = p.head_yaw.to_radians();
        a.x = p.head_pitch.to_radians();
    }

    pub fn turn_z_first(&mut self, i: usize) {
        self.z_first |= 1 << i;
    }

    pub fn matrix(&self, i: usize) -> Mat4 {
        let joint = &self.joints[i];
        if self.z_first & 1 << i == 0 {
            return joint.matrix();
        }
        Mat4::from_translation(joint.pivot * PIXEL)
            * Mat4::from_rotation_y(joint.angles.y)
            * Mat4::from_rotation_x(joint.angles.x)
            * Mat4::from_rotation_z(joint.angles.z)
    }
}

/// A mob with everything that depends on its pose worked out.
pub(crate) struct Pose {
    pub mob: MobInstance,
    pub spec: Spec,
    pub rig: Rig,
    pub root: Mat4,
    /// What the caller puts before the place in the world, for spawners and menus.
    pub transform: Mat4,
    /// `root` for the parts that a baby draws with its big head, and for the others.
    pub head: Mat4,
    pub body: Mat4,
}

impl Pose {
    pub fn new(p: &MobInstance, eye: Option<Vec3>, transform: Option<Mat4>) -> Self {
        let mut mob = *p;
        if mob.look.baby {
            mob.limb_swing *= BABY_STRIDE;
        }
        if mob.look.converting {
            mob.body_yaw += (mob.age.floor() * 3.25).cos() * PI * 0.25;
        }
        let spec = spec_for(mob.kind, &mob.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, &mob, eye);
        let root = root_matrix(&mob, spec.scale);
        let transform = transform.unwrap_or(Mat4::IDENTITY);
        let root = transform * root;
        let (head, body) = if mob.look.baby {
            baby_groups(mob.kind)
        } else {
            (Mat4::IDENTITY, Mat4::IDENTITY)
        };
        Self {
            head: root * head,
            body: root * body,
            mob,
            spec,
            rig,
            root,
            transform,
        }
    }

    pub fn part(&self, i: usize) -> Mat4 {
        let group = if self.spec.parts[i].head {
            self.head
        } else {
            self.body
        };
        group * self.rig.matrix(i)
    }
}

fn baby_groups(kind: MobKind) -> (Mat4, Mat4) {
    let shift = |y: f32, z: f32| Mat4::from_translation(Vec3::new(0.0, y, z) * PIXEL);
    let scaled = |scale: f32, y: f32, z: f32| Mat4::from_scale(Vec3::splat(scale)) * shift(y, z);
    let head = match kind {
        MobKind::Zombie | MobKind::PigZombie => scaled(0.75, 16.0, 0.0),
        MobKind::Pig => shift(4.0, 4.0),
        MobKind::Sheep => shift(8.0, 4.0),
        MobKind::Cow | MobKind::Mooshroom => shift(8.0, 6.0),
        MobKind::Wolf | MobKind::Rabbit | MobKind::Chicken => shift(5.0, 2.0),
        MobKind::Ocelot => scaled(0.75, 10.0, 4.0),
        _ => return (Mat4::IDENTITY, Mat4::IDENTITY),
    };
    (head, scaled(0.5, 24.0, 0.0))
}

fn root_matrix(p: &MobInstance, scale: f32) -> Mat4 {
    let turn = Mat4::from_rotation_y((180.0 - p.body_yaw).to_radians());
    let lift = |y: f32| Mat4::from_translation(Vec3::new(0.0, y, 0.0));
    let mut m = Mat4::from_translation(p.position);
    m *= match p.kind {
        MobKind::Squid => {
            let [tilt, roll] = p.lean.map(f32::to_radians);
            let lean = Mat4::from_rotation_x(tilt) * Mat4::from_rotation_y(roll);
            lift(0.5) * turn * lean * lift(-1.2)
        }
        MobKind::Bat if p.look.bits & 1 != 0 => lift(-0.1) * turn,
        MobKind::Bat => lift((p.age * 0.3).cos() * 0.1) * turn,
        _ => turn,
    };
    m *= match p.kind {
        MobKind::Squid => Mat4::IDENTITY,
        MobKind::Spider | MobKind::CaveSpider | MobKind::Silverfish | MobKind::Endermite => {
            death_tilt(p.death) * death_tilt(p.death)
        }
        _ => death_tilt(p.death),
    };
    if p.flip > 0.0 {
        m *= lift(p.flip) * Mat4::from_rotation_z(PI);
    }
    if p.kind == MobKind::IronGolem && p.limb_amount >= 0.01 {
        let sway = 6.5 * triangle(p.limb_swing + 6.0, 13.0);
        m *= Mat4::from_rotation_z(sway.to_radians());
    }
    let scale = match p.kind {
        MobKind::Creeper => creeper_swell(p.swell),
        MobKind::Wither if p.look.invulnerable > 0 => {
            let left = p.look.invulnerable as f32 - p.age.fract();
            Vec3::splat(scale - left / INVULNERABLE_TICKS * 0.5)
        }
        MobKind::Slime | MobKind::MagmaCube => {
            let wide = 1.0 / (p.stretch / (scale * 0.5 + 1.0) + 1.0);
            Vec3::new(wide, 1.0 / wide, wide) * scale
        }
        _ => Vec3::splat(scale),
    };
    m * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0) * scale) * lift(-LIFT)
}

pub(crate) fn joint(pivot: [f32; 3], angles: [f32; 3]) -> Mat4 {
    Joint {
        pivot: pivot.into(),
        angles: angles.into(),
    }
    .matrix()
}

pub(crate) fn triangle(p: f32, q: f32) -> f32 {
    ((p % q - q * 0.5).abs() - q * 0.25) / (q * 0.25)
}

/// Angle around a circle of `n` steps, starting at one quarter.
pub(crate) fn around(i: usize, n: usize) -> f32 {
    i as f32 * -TAU / n as f32 + std::f32::consts::FRAC_PI_2
}
