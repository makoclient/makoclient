use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3, Vec4};
use mako_assets::ItemDisplay;
use mako_world::SkinModel;

pub const PIXEL: f32 = 1.0 / 16.0;
pub const MODEL_SCALE: f32 = 0.9375;
pub const MODEL_LIFT: f32 = 1.507_812_5;
pub const SNEAK_DROP: f32 = 0.125;
pub const SNEAK_MODEL_SHIFT: f32 = 0.2;
pub const PLAYER_HEIGHT: f32 = 1.8;
pub const NAME_TAG_LIFT: f32 = 0.5;
const LIMB_FREQUENCY: f32 = 0.6662;
const LEG_SWING: f32 = 1.4;
const HEAD_OUTER: f32 = 0.5;
const BODY_OUTER: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Head,
    Body,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
}

pub const PARTS: [PartKind; 6] = [
    PartKind::Head,
    PartKind::Body,
    PartKind::RightArm,
    PartKind::LeftArm,
    PartKind::RightLeg,
    PartKind::LeftLeg,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinBox {
    pub part: PartKind,
    pub uv: [f32; 2],
    pub origin: Vec3,
    pub size: Vec3,
    pub inflate: f32,
    pub outer: bool,
    pub mirror: bool,
}

pub(crate) const fn skin_box(
    part: PartKind,
    uv: [f32; 2],
    origin: [f32; 3],
    size: [f32; 3],
    inflate: f32,
) -> SkinBox {
    SkinBox {
        part,
        uv,
        origin: Vec3::new(origin[0], origin[1], origin[2]),
        size: Vec3::new(size[0], size[1], size[2]),
        inflate,
        outer: inflate > 0.0,
        mirror: false,
    }
}

pub fn skin_boxes(model: SkinModel) -> [SkinBox; 12] {
    let arm = match model {
        SkinModel::Classic => 4.0,
        SkinModel::Slim => 3.0,
    };
    let right_arm_x = -arm + 1.0;
    use PartKind::*;
    [
        skin_box(Head, [0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], 0.0),
        skin_box(Body, [16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0], 0.0),
        skin_box(
            RightArm,
            [40.0, 16.0],
            [right_arm_x, -2.0, -2.0],
            [arm, 12.0, 4.0],
            0.0,
        ),
        skin_box(
            LeftArm,
            [32.0, 48.0],
            [-1.0, -2.0, -2.0],
            [arm, 12.0, 4.0],
            0.0,
        ),
        skin_box(
            RightLeg,
            [0.0, 16.0],
            [-2.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            0.0,
        ),
        skin_box(
            LeftLeg,
            [16.0, 48.0],
            [-2.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            0.0,
        ),
        skin_box(
            Head,
            [32.0, 0.0],
            [-4.0, -8.0, -4.0],
            [8.0, 8.0, 8.0],
            HEAD_OUTER,
        ),
        skin_box(
            Body,
            [16.0, 32.0],
            [-4.0, 0.0, -2.0],
            [8.0, 12.0, 4.0],
            BODY_OUTER,
        ),
        skin_box(
            RightArm,
            [40.0, 32.0],
            [right_arm_x, -2.0, -2.0],
            [arm, 12.0, 4.0],
            BODY_OUTER,
        ),
        skin_box(
            LeftArm,
            [48.0, 48.0],
            [-1.0, -2.0, -2.0],
            [arm, 12.0, 4.0],
            BODY_OUTER,
        ),
        skin_box(
            RightLeg,
            [0.0, 32.0],
            [-2.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            BODY_OUTER,
        ),
        skin_box(
            LeftLeg,
            [0.0, 48.0],
            [-2.0, 0.0, -2.0],
            [4.0, 12.0, 4.0],
            BODY_OUTER,
        ),
    ]
}

pub const ARMOUR_OUTER: f32 = 1.0;
pub const ARMOUR_LEGGINGS: f32 = 0.5;
pub const ARMOUR_SLOTS: usize = 4;

const fn armour_box(
    part: PartKind,
    uv: [f32; 2],
    origin: [f32; 3],
    size: [f32; 3],
    inflate: f32,
    mirror: bool,
) -> SkinBox {
    let mut b = skin_box(part, uv, origin, size, inflate);
    b.mirror = mirror;
    b
}

const HELMET_BOXES: [SkinBox; 2] = [
    armour_box(
        PartKind::Head,
        [0.0, 0.0],
        [-4.0, -8.0, -4.0],
        [8.0, 8.0, 8.0],
        ARMOUR_OUTER,
        false,
    ),
    // Empty in the textures of the client, but not in those of many resource packs.
    armour_box(
        PartKind::Head,
        [32.0, 0.0],
        [-4.0, -8.0, -4.0],
        [8.0, 8.0, 8.0],
        ARMOUR_OUTER + HEAD_OUTER,
        false,
    ),
];

const CHESTPLATE_BOXES: [SkinBox; 3] = [
    armour_box(
        PartKind::Body,
        [16.0, 16.0],
        [-4.0, 0.0, -2.0],
        [8.0, 12.0, 4.0],
        ARMOUR_OUTER,
        false,
    ),
    armour_box(
        PartKind::RightArm,
        [40.0, 16.0],
        [-3.0, -2.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_OUTER,
        false,
    ),
    armour_box(
        PartKind::LeftArm,
        [40.0, 16.0],
        [-1.0, -2.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_OUTER,
        true,
    ),
];

const LEGGINGS_BOXES: [SkinBox; 3] = [
    armour_box(
        PartKind::Body,
        [16.0, 16.0],
        [-4.0, 0.0, -2.0],
        [8.0, 12.0, 4.0],
        ARMOUR_LEGGINGS,
        false,
    ),
    armour_box(
        PartKind::RightLeg,
        [0.0, 16.0],
        [-2.0, 0.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_LEGGINGS,
        false,
    ),
    armour_box(
        PartKind::LeftLeg,
        [0.0, 16.0],
        [-2.0, 0.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_LEGGINGS,
        true,
    ),
];

const BOOTS_BOXES: [SkinBox; 2] = [
    armour_box(
        PartKind::RightLeg,
        [0.0, 16.0],
        [-2.0, 0.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_OUTER,
        false,
    ),
    armour_box(
        PartKind::LeftLeg,
        [0.0, 16.0],
        [-2.0, 0.0, -2.0],
        [4.0, 12.0, 4.0],
        ARMOUR_OUTER,
        true,
    ),
];

pub fn armour_boxes(slot: usize) -> &'static [SkinBox] {
    match slot {
        0 => &BOOTS_BOXES,
        1 => &LEGGINGS_BOXES,
        2 => &CHESTPLATE_BOXES,
        3 => &HELMET_BOXES,
        _ => &[],
    }
}

pub fn armour_layer(slot: usize) -> u8 {
    u8::from(slot == 1)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub corners: [Vec3; 4],
    pub uv: [f32; 4],
    pub normal: Vec3,
}

/// The faces in the order in which the client draws them, which shows where they share a depth.
pub fn box_faces(b: &SkinBox) -> [Face; 6] {
    let faces = faces_by_side(b);
    DRAW_ORDER.map(|i| faces[i])
}

/// The indices of the sides in the order in which the client draws them.
pub(crate) const DRAW_ORDER: [usize; 6] = [3, 2, 4, 5, 0, 1];

/// North, south, west, east, the top and the bottom.
pub(crate) fn faces_by_side(b: &SkinBox) -> [Face; 6] {
    let points = box_points(b);
    let uvs = box_uvs(b);
    let normals = [
        Vec3::NEG_Z,
        Vec3::Z,
        Vec3::NEG_X,
        Vec3::X,
        Vec3::NEG_Y,
        Vec3::Y,
    ];
    std::array::from_fn(|i| Face {
        corners: FACE_POINTS[i].map(|p| points[p]),
        uv: uvs[i],
        normal: normals[i],
    })
}

/// The faces with the underside as the 1.21.11 client has drawn it so far.
// TODO: use `box_faces` there too once a recording of the real 1.21.11 client confirms it.
pub fn box_faces_v774(b: &SkinBox) -> [Face; 6] {
    let mut faces = faces_by_side(b);
    faces[5].uv.swap(1, 3);
    faces
}

/// The corners of each face as indices into `box_points`, in the order of `faces_by_side`.
pub(crate) const FACE_POINTS: [[usize; 4]; 6] = [
    [0, 1, 3, 2],
    [5, 4, 6, 7],
    [4, 0, 2, 6],
    [1, 5, 7, 3],
    [4, 5, 1, 0],
    [2, 3, 7, 6],
];

/// The eight corners of a box; bits 0, 1 and 2 of the index pick the far side in x, y and z.
pub(crate) fn box_points(b: &SkinBox) -> [Vec3; 8] {
    let lo = b.origin - Vec3::splat(b.inflate);
    let hi = b.origin + b.size + Vec3::splat(b.inflate);
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        )
    })
}

pub(crate) fn box_uvs(b: &SkinBox) -> [[f32; 4]; 6] {
    let [u, v] = b.uv;
    let (w, h, d) = (b.size.x, b.size.y, b.size.z);
    let mut uvs = [
        [u + d, v + d, u + d + w, v + d + h],
        [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
        [u, v + d, u + d, v + d + h],
        [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
        [u + d, v, u + d + w, v + d],
        [u + d + w, v + d, u + d + 2.0 * w, v],
    ];
    if b.mirror {
        for uv in &mut uvs {
            uv.swap(0, 2);
        }
        uvs.swap(2, 3);
    }
    uvs
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    pub pivot: Vec3,
    pub angles: Vec3,
}

impl Joint {
    const fn at(x: f32, y: f32, z: f32) -> Self {
        Self {
            pivot: Vec3::new(x, y, z),
            angles: Vec3::ZERO,
        }
    }

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_translation(self.pivot * PIXEL)
            * Mat4::from_rotation_z(self.angles.z)
            * Mat4::from_rotation_y(self.angles.y)
            * Mat4::from_rotation_x(self.angles.x)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArmPose {
    #[default]
    Empty,
    Holding,
    Blocking,
    Bow,
}

const SIT_ARM_PITCH: f32 = PI / 5.0;
const SIT_LEG_PITCH: f32 = PI * 2.0 / 5.0;
const SIT_LEG_SPLAY: f32 = PI / 10.0;
const HOLD_LIFT: f32 = PI / 10.0;
const BLOCK_TURN: f32 = -PI / 6.0;
const BOW_YAW: f32 = 0.1;
const BOW_OFFHAND_YAW: f32 = 0.4;
const HAND_SHIFT: Vec3 = Vec3::new(-PIXEL, 7.0 * PIXEL, PIXEL);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerPose {
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub sneaking: bool,
    pub sitting: bool,
    pub arm: ArmPose,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skeleton {
    pub joints: [Joint; 6],
}

impl Skeleton {
    pub fn joint(&self, part: PartKind) -> &Joint {
        &self.joints[part as usize]
    }

    fn joint_mut(&mut self, part: PartKind) -> &mut Joint {
        &mut self.joints[part as usize]
    }
}

impl PlayerPose {
    pub fn skeleton(&self, model: SkinModel) -> Skeleton {
        let shoulder = match model {
            SkinModel::Classic => 2.0,
            SkinModel::Slim => 2.5,
        };
        let mut s = Skeleton {
            joints: [
                Joint::at(0.0, 0.0, 0.0),
                Joint::at(0.0, 0.0, 0.0),
                Joint::at(-5.0, shoulder, 0.0),
                Joint::at(5.0, shoulder, 0.0),
                Joint::at(-1.9, 12.0, LEG_BACK),
                Joint::at(1.9, 12.0, LEG_BACK),
            ],
        };
        let head = s.joint_mut(PartKind::Head);
        head.angles.y = self.head_yaw.to_radians();
        head.angles.x = self.head_pitch.to_radians();
        let head_pitch = head.angles.x;

        let stride = self.limb_swing * LIMB_FREQUENCY;
        let amount = self.limb_amount;
        s.joint_mut(PartKind::RightArm).angles.x = (stride + PI).cos() * amount;
        s.joint_mut(PartKind::LeftArm).angles.x = stride.cos() * amount;
        s.joint_mut(PartKind::RightLeg).angles.x = stride.cos() * LEG_SWING * amount;
        s.joint_mut(PartKind::LeftLeg).angles.x = (stride + PI).cos() * LEG_SWING * amount;

        if self.sitting {
            s.joint_mut(PartKind::RightArm).angles.x -= SIT_ARM_PITCH;
            s.joint_mut(PartKind::LeftArm).angles.x -= SIT_ARM_PITCH;
            let right = s.joint_mut(PartKind::RightLeg);
            right.angles.x = -SIT_LEG_PITCH;
            right.angles.y = SIT_LEG_SPLAY;
            let left = s.joint_mut(PartKind::LeftLeg);
            left.angles.x = -SIT_LEG_PITCH;
            left.angles.y = -SIT_LEG_SPLAY;
        }

        match self.arm {
            ArmPose::Empty => {}
            ArmPose::Holding | ArmPose::Bow => {
                let right = s.joint_mut(PartKind::RightArm);
                right.angles.x = right.angles.x * 0.5 - HOLD_LIFT;
            }
            ArmPose::Blocking => {
                let right = s.joint_mut(PartKind::RightArm);
                right.angles.x = right.angles.x * 0.5 - HOLD_LIFT * 3.0;
                right.angles.y = BLOCK_TURN;
            }
        }

        if self.swing > 0.0 {
            let progress = self.swing.min(1.0);
            let twist = (progress.sqrt() * TAU).sin() * 0.2;
            s.joint_mut(PartKind::Body).angles.y = twist;
            let (sin, cos) = twist.sin_cos();
            let right = s.joint_mut(PartKind::RightArm);
            right.pivot.x = -cos * 5.0;
            right.pivot.z = sin * 5.0;
            right.angles.y += twist;
            let left = s.joint_mut(PartKind::LeftArm);
            left.pivot.x = cos * 5.0;
            left.pivot.z = -sin * 5.0;
            left.angles.y += twist;
            left.angles.x += twist;
            let rest = 1.0 - progress;
            let eased = 1.0 - rest * rest * rest * rest;
            let lift = (eased * PI).sin();
            let arc = (progress * PI).sin();
            let follow = arc * -(head_pitch - 0.7) * 0.75;
            let right = s.joint_mut(PartKind::RightArm);
            right.angles.x -= lift * 1.2 + follow;
            right.angles.y += twist * 2.0;
            right.angles.z += arc * -0.4;
        }

        if self.sneaking {
            s.joint_mut(PartKind::Body).angles.x = 0.5;
            s.joint_mut(PartKind::RightArm).angles.x += 0.4;
            s.joint_mut(PartKind::LeftArm).angles.x += 0.4;
            for leg in [PartKind::RightLeg, PartKind::LeftLeg] {
                let leg = s.joint_mut(leg);
                leg.pivot.y = 9.0;
                leg.pivot.z = 4.0;
            }
            s.joint_mut(PartKind::Head).pivot.y = 1.0;
        }

        if self.arm == ArmPose::Bow {
            let yaw = s.joint(PartKind::Head).angles.y;
            let right = s.joint_mut(PartKind::RightArm);
            right.angles.z = 0.0;
            right.angles.y = -BOW_YAW + yaw;
            right.angles.x = -PI / 2.0 + head_pitch;
            let left = s.joint_mut(PartKind::LeftArm);
            left.angles.z = 0.0;
            left.angles.y = BOW_YAW + yaw + BOW_OFFHAND_YAW;
            left.angles.x = -PI / 2.0 + head_pitch;
        }

        let sway = (self.age * 0.09).cos() * 0.05 + 0.05;
        let bob = (self.age * 0.067).sin() * 0.05;
        let right = s.joint_mut(PartKind::RightArm);
        right.angles.z += sway;
        right.angles.x += bob;
        let left = s.joint_mut(PartKind::LeftArm);
        left.angles.z -= sway;
        left.angles.x -= bob;
        s
    }
}

/// The client puts the legs of players a little behind their body.
const LEG_BACK: f32 = 0.1;

pub fn root_matrix(feet: Vec3, body_yaw: f32, sneaking: bool) -> Mat4 {
    corpse_root_matrix(feet, body_yaw, sneaking, 0.0)
}

pub fn death_tilt(death: f32) -> Mat4 {
    if death > 0.0 {
        let f = (death * 1.6).sqrt().min(1.0);
        Mat4::from_rotation_z((f * 90.0).to_radians())
    } else {
        Mat4::IDENTITY
    }
}

pub const SLEEP_BODY_LENGTH: f32 = 1.8;

pub fn sleep_root_matrix(position: Vec3, head: [f32; 2]) -> Mat4 {
    let head = Vec3::new(head[0], 0.0, head[1]);
    let side = head.cross(Vec3::Y) * MODEL_SCALE;
    let feet = position - head * SLEEP_BODY_LENGTH;
    Mat4::from_translation(feet)
        * Mat4::from_cols(
            side.extend(0.0),
            (-head * MODEL_SCALE).extend(0.0),
            (Vec3::NEG_Y * MODEL_SCALE).extend(0.0),
            Vec4::W,
        )
        * Mat4::from_translation(Vec3::new(0.0, -MODEL_LIFT, 0.0))
}

pub fn corpse_root_matrix(feet: Vec3, body_yaw: f32, sneaking: bool, death: f32) -> Mat4 {
    let mut m = Mat4::from_translation(feet)
        * Mat4::from_rotation_y((180.0 - body_yaw).to_radians())
        * death_tilt(death)
        * Mat4::from_scale(Vec3::new(-MODEL_SCALE, -MODEL_SCALE, MODEL_SCALE))
        * Mat4::from_translation(Vec3::new(0.0, -MODEL_LIFT, 0.0));
    if sneaking {
        m *= Mat4::from_translation(Vec3::new(0.0, SNEAK_MODEL_SHIFT, 0.0));
    }
    m
}

fn display_transform(display: &ItemDisplay) -> Mat4 {
    let [rx, ry, rz] = display.rotation;
    Mat4::from_translation(Vec3::from(display.translation))
        * Mat4::from_rotation_y(ry.to_radians())
        * Mat4::from_rotation_x(rx.to_radians())
        * Mat4::from_rotation_z(rz.to_radians())
        * Mat4::from_scale(Vec3::from(display.scale))
}

pub fn display_matrix(display: &ItemDisplay) -> Mat4 {
    display_transform(&ItemDisplay {
        translation: display.translation.map(|offset| offset * 2.0),
        ..*display
    }) * Mat4::from_translation(Vec3::splat(-0.5))
}

const OLD_HELD_SCALE: f32 = 1.18;
const OLD_HELD_SHIFT: Vec3 = Vec3::new(0.0, -2.0 * PIXEL, 3.0 * PIXEL);
const OLD_HELD_TILT_DEGREES: f32 = -10.0;

pub fn old_held_matrix() -> Mat4 {
    Mat4::from_translation(OLD_HELD_SHIFT)
        * Mat4::from_rotation_x(OLD_HELD_TILT_DEGREES.to_radians())
        * Mat4::from_scale(Vec3::splat(OLD_HELD_SCALE))
}

pub fn hand_matrix(root: Mat4, skeleton: &Skeleton, model: SkinModel) -> Mat4 {
    let mut arm = *skeleton.joint(PartKind::RightArm);
    if model == SkinModel::Slim {
        arm.pivot.x += 1.0;
    }
    hand_from_arm(root * arm.matrix())
}

pub fn hand_from_arm(arm: Mat4) -> Mat4 {
    arm * Mat4::from_translation(HAND_SHIFT)
}

pub fn render_feet(position: Vec3, sneaking: bool) -> Vec3 {
    if sneaking {
        position - Vec3::new(0.0, SNEAK_DROP, 0.0)
    } else {
        position
    }
}

pub fn name_tag_anchor(position: Vec3, sneaking: bool) -> Vec3 {
    render_feet(position, sneaking) + Vec3::new(0.0, PLAYER_HEIGHT + NAME_TAG_LIFT, 0.0)
}

pub const CAPE_BOX: SkinBox = skin_box(
    PartKind::Body,
    [0.0, 0.0],
    [-5.0, 0.0, -1.0],
    [10.0, 16.0, 1.0],
    0.0,
);
const CAPE_BACK_OFFSET: f32 = 0.125;
const CAPE_SNEAK_PIVOT: f32 = 2.0;
pub const CAPE_SEGMENTS: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CapeSwing {
    pub lift: f32,
    pub side: f32,
}

impl CapeSwing {
    pub const REST: Self = Self {
        lift: 6.0,
        side: 0.0,
    };

    fn bend(self) -> Mat4 {
        Mat4::from_rotation_x(self.lift.to_radians())
            * Mat4::from_rotation_z(self.side.to_radians())
            * Mat4::from_rotation_y((-self.side).to_radians())
    }
}

pub type CapeShape = [CapeSwing; CAPE_SEGMENTS];

pub fn cape_rows(root: Mat4, shape: &CapeShape, sneaking: bool) -> [Mat4; CAPE_SEGMENTS + 1] {
    let pivot = if sneaking { CAPE_SNEAK_PIVOT } else { 0.0 };
    let step = Vec3::new(0.0, CAPE_BOX.size.y / CAPE_SEGMENTS as f32 * PIXEL, 0.0);
    let mut at = Vec3::new(0.0, 0.0, CAPE_BACK_OFFSET)
        + shape[0]
            .bend()
            .transform_vector3(Vec3::new(0.0, pivot * PIXEL, 0.0));
    std::array::from_fn(|row| {
        let above = shape[row.saturating_sub(1)];
        let below = shape[row.min(CAPE_SEGMENTS - 1)];
        let joint = CapeSwing {
            lift: (above.lift + below.lift) / 2.0,
            side: (above.side + below.side) / 2.0,
        };
        let m = root * Mat4::from_translation(at) * joint.bend() * Mat4::from_rotation_y(PI);
        at += below.bend().transform_vector3(step);
        m
    })
}

pub const INVENTORY_MODEL_SCALE: f32 = 30.0;
pub(crate) const INVENTORY_DEPTH: f32 = 50.0;
const INVENTORY_LIGHT_TURN: f32 = 135.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryLook {
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub tilt: f32,
}

impl InventoryLook {
    pub fn new(mouse_dx: f32, mouse_dy: f32) -> Self {
        let turn = (mouse_dx / 40.0).atan();
        let nod = (mouse_dy / 40.0).atan();
        Self {
            body_yaw: turn * 20.0,
            head_yaw: turn * 40.0 - turn * 20.0,
            head_pitch: -nod * 20.0,
            tilt: -nod * 20.0,
        }
    }
}

pub fn inventory_matrix(x: f32, y: f32, scale: f32, look: InventoryLook) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, INVENTORY_DEPTH))
        * Mat4::from_scale(Vec3::new(-scale, scale, scale))
        * Mat4::from_rotation_z(PI)
        * Mat4::from_rotation_x(look.tilt.to_radians())
}

pub fn inventory_light() -> glam::Mat3 {
    glam::Mat3::from_rotation_y((-INVENTORY_LIGHT_TURN).to_radians())
        * glam::Mat3::from_diagonal(Vec3::new(1.0, -1.0, 1.0))
}

const LIGHT_AMBIENT: f32 = 0.4;
const LIGHT_DIFFUSE: f32 = 0.6;

pub fn entity_shade(normal: Vec3) -> f32 {
    entity_light(normal.normalize_or_zero()).min(1.0)
}

/// The two lamps before the client cuts the lit colour off at white.
pub fn entity_light(normal: Vec3) -> f32 {
    entity_lights(normal).0
}

/// `entity_light` of a normal and of its opposite.
pub(crate) fn entity_lights(normal: Vec3) -> (f32, f32) {
    let lights = [
        Vec3::new(0.2, 1.0, -0.7).normalize(),
        Vec3::new(-0.2, 1.0, 0.7).normalize(),
    ];
    let dots = lights.map(|l| normal.dot(l));
    let light = |sign: f32| {
        let diffuse: f32 = dots.iter().map(|d| (sign * d).max(0.0)).sum();
        LIGHT_AMBIENT + LIGHT_DIFFUSE * diffuse
    };
    (light(1.0), light(-1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn a_held_display_doubles_the_offset_in_block_units() {
        let display = ItemDisplay {
            rotation: [0.0, -135.0, 25.0],
            translation: [0.0, 0.25, 0.125],
            scale: [1.7, 1.7, 1.7],
        };
        let held = display_matrix(&display);
        let span = held.transform_point3(Vec3::ONE) - held.transform_point3(Vec3::ZERO);
        let plain = display_transform(&display);
        let full = plain.transform_point3(Vec3::ONE) - plain.transform_point3(Vec3::ZERO);
        assert!(close(span, full), "{span} {full}");
        assert!(close(
            held.transform_point3(Vec3::splat(0.5)),
            Vec3::new(0.0, 0.5, 0.25)
        ));
    }

    #[test]
    fn every_face_shows_its_texture_unmirrored_from_outside() {
        for model in [SkinModel::Classic, SkinModel::Slim] {
            for b in skin_boxes(model) {
                let center = b.origin + b.size / 2.0;
                for face in box_faces(&b) {
                    let [tl, tr, _, bl] = face.corners;
                    let into = (tr - tl).cross(bl - tl);
                    let mid = face.corners.iter().copied().sum::<Vec3>() / 4.0;
                    assert!(into.dot(mid - center) < 0.0, "{b:?} {face:?}");
                    assert!(face.normal.dot(mid - center) > 0.0);
                }
            }
        }
    }

    #[test]
    fn uv_rects_match_box_sizes_and_stay_on_the_skin() {
        for model in [SkinModel::Classic, SkinModel::Slim] {
            for b in skin_boxes(model) {
                let faces = faces_by_side(&b);
                let width = |f: &Face| f.uv[2] - f.uv[0];
                let height = |f: &Face| f.uv[3] - f.uv[1];
                assert_eq!((width(&faces[0]), height(&faces[0])), (b.size.x, b.size.y));
                assert_eq!((width(&faces[2]), height(&faces[2])), (b.size.z, b.size.y));
                assert_eq!((width(&faces[4]), height(&faces[4])), (b.size.x, b.size.z));
                for face in faces {
                    assert!(face.uv.iter().all(|c| (0.0..=64.0).contains(c)), "{b:?}");
                }
            }
        }
        let classic = skin_boxes(SkinModel::Classic);
        assert_eq!(faces_by_side(&classic[0])[0].uv, [8.0, 8.0, 16.0, 16.0]);
        assert_eq!(faces_by_side(&classic[6])[0].uv, [40.0, 8.0, 48.0, 16.0]);
        assert_eq!(faces_by_side(&classic[2])[0].uv, [44.0, 20.0, 48.0, 32.0]);
        let slim = skin_boxes(SkinModel::Slim);
        assert_eq!(faces_by_side(&slim[3])[0].uv, [36.0, 52.0, 39.0, 64.0]);
        assert_eq!(faces_by_side(&slim[3])[1].uv, [43.0, 52.0, 46.0, 64.0]);
    }

    #[test]
    fn standing_model_spans_feet_to_head_top() {
        let pose = PlayerPose::default();
        let skeleton = pose.skeleton(SkinModel::Classic);
        let root = root_matrix(Vec3::ZERO, 0.0, false);
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for b in skin_boxes(SkinModel::Classic).iter().filter(|b| !b.outer) {
            let m = root * skeleton.joint(b.part).matrix();
            for face in box_faces(b) {
                for c in face.corners {
                    let p = m.transform_point3(c * PIXEL);
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        assert!(min.y.abs() < 0.01, "{min}");
        assert!((max.y - 2.0 * MODEL_SCALE).abs() < 0.02, "{max}");
        assert!(max.x > 0.5 * MODEL_SCALE - 0.01 && max.x < 0.6, "{max}");
    }

    #[test]
    fn yaw_zero_faces_south_with_right_arm_west() {
        let root = root_matrix(Vec3::ZERO, 0.0, false);
        let face = root.transform_point3(Vec3::new(0.0, -4.0, -4.0) * PIXEL);
        assert!(face.z > 0.2, "{face}");
        let right = root.transform_point3(Vec3::new(-5.0, 2.0, 0.0) * PIXEL);
        assert!(right.x < -0.2, "{right}");
        let east = root_matrix(Vec3::ZERO, -90.0, false);
        let face = east.transform_point3(Vec3::new(0.0, -4.0, -4.0) * PIXEL);
        assert!(face.x > 0.2, "{face}");
        let normal = root.transform_vector3(Vec3::NEG_Z).normalize();
        assert!(close(normal, Vec3::Z));
    }

    #[test]
    fn head_follows_yaw_and_pitch() {
        let pose = PlayerPose {
            head_pitch: 90.0,
            ..PlayerPose::default()
        };
        let head = pose.skeleton(SkinModel::Classic).joints[0].matrix();
        let nose = head.transform_point3(Vec3::new(0.0, -4.0, -4.0) * PIXEL);
        assert!(nose.y > 0.2 && nose.z < 0.0, "{nose}");
        let pose = PlayerPose {
            head_yaw: 90.0,
            ..PlayerPose::default()
        };
        let head = pose.skeleton(SkinModel::Classic).joints[0].matrix();
        let root = root_matrix(Vec3::ZERO, 0.0, false);
        let nose = (root * head).transform_point3(Vec3::new(0.0, -4.0, -4.0) * PIXEL);
        assert!(nose.x < -0.2, "{nose}");
    }

    #[test]
    fn the_old_held_item_sits_lower_and_further_forward_and_a_little_bigger() {
        let m = old_held_matrix();
        let origin = m.transform_point3(Vec3::ZERO);
        assert!(origin.y < 0.0 && origin.z > 0.0, "{origin}");
        let tip = m.transform_vector3(Vec3::Y).length();
        assert!((tip - OLD_HELD_SCALE).abs() < 1e-5, "{tip}");
    }

    #[test]
    fn a_sitting_rider_holds_the_legs_forward_and_apart_and_ignores_the_walk() {
        let pose = PlayerPose {
            sitting: true,
            limb_swing: 1.3,
            limb_amount: 1.0,
            ..PlayerPose::default()
        };
        let s = pose.skeleton(SkinModel::Classic);
        let right = s.joint(PartKind::RightLeg).angles;
        let left = s.joint(PartKind::LeftLeg).angles;
        assert!((right.x.to_degrees() + 72.0).abs() < 1e-3);
        assert!((left.x.to_degrees() + 72.0).abs() < 1e-3);
        assert!((right.y.to_degrees() - 18.0).abs() < 1e-3);
        assert!((left.y.to_degrees() + 18.0).abs() < 1e-3);
        let walk = PlayerPose {
            limb_swing: 1.3,
            limb_amount: 1.0,
            ..PlayerPose::default()
        }
        .skeleton(SkinModel::Classic);
        let pitch = |s: &Skeleton, part| s.joint(part).angles.x;
        let lift = pitch(&s, PartKind::LeftArm) - pitch(&walk, PartKind::LeftArm);
        assert!((lift.to_degrees() + 36.0).abs() < 1e-3, "{lift}");
    }

    #[test]
    fn walking_swings_limbs_in_opposite_phase() {
        let pose = PlayerPose {
            limb_swing: 1.0,
            limb_amount: 1.0,
            ..PlayerPose::default()
        };
        let s = pose.skeleton(SkinModel::Classic);
        let angle = |p: PartKind| s.joint(p).angles.x;
        let leg = (LIMB_FREQUENCY).cos() * LEG_SWING;
        assert!((angle(PartKind::RightLeg) - leg).abs() < 1e-5);
        assert!((angle(PartKind::LeftLeg) + leg).abs() < 1e-5);
        assert!(angle(PartKind::RightArm) < 0.0 && angle(PartKind::LeftArm) > 0.0);
        assert!(angle(PartKind::RightArm).signum() != angle(PartKind::RightLeg).signum());
        let still = PlayerPose::default().skeleton(SkinModel::Classic);
        assert_eq!(still.joint(PartKind::RightLeg).angles.x, 0.0);
        assert!((still.joint(PartKind::RightArm).angles.z - 0.1).abs() < 1e-6);
        assert!((still.joint(PartKind::LeftArm).angles.z + 0.1).abs() < 1e-6);
    }

    #[test]
    fn a_dying_player_tips_over_to_the_side() {
        let top = Vec3::new(0.0, 1.8, 0.0);
        let head = |death| corpse_root_matrix(Vec3::ZERO, 0.0, false, death);
        let standing = head(0.0).transform_point3(Vec3::ZERO);
        assert!(close(
            standing,
            root_matrix(Vec3::ZERO, 0.0, false).transform_point3(Vec3::ZERO)
        ));
        let early = death_tilt(0.1).transform_point3(top);
        let lying = death_tilt(1.0).transform_point3(top);
        assert!(early.y > 1.0 && early.x.abs() > 0.1);
        assert!(lying.y.abs() < 1e-4 && (lying.x.abs() - 1.8).abs() < 1e-4);
        assert!(close(death_tilt(0.625).transform_point3(top), lying));
    }

    #[test]
    fn sneaking_bends_body_and_moves_legs_back() {
        let pose = PlayerPose {
            sneaking: true,
            ..PlayerPose::default()
        };
        let s = pose.skeleton(SkinModel::Slim);
        assert_eq!(s.joint(PartKind::Body).angles.x, 0.5);
        assert_eq!(s.joint(PartKind::RightLeg).pivot, Vec3::new(-1.9, 9.0, 4.0));
        assert_eq!(s.joint(PartKind::Head).pivot.y, 1.0);
        assert_eq!(s.joint(PartKind::RightArm).pivot, Vec3::new(-5.0, 2.5, 0.0));
        assert!((s.joint(PartKind::LeftArm).angles.x - 0.4).abs() < 1e-6);
        let feet = render_feet(Vec3::new(0.0, 64.0, 0.0), true);
        assert_eq!(feet.y, 64.0 - SNEAK_DROP);
        let anchor = name_tag_anchor(Vec3::new(0.0, 64.0, 0.0), false);
        assert!((anchor.y - 66.3).abs() < 1e-4);
        let low = root_matrix(Vec3::ZERO, 0.0, true).transform_point3(Vec3::ZERO);
        let high = root_matrix(Vec3::ZERO, 0.0, false).transform_point3(Vec3::ZERO);
        assert!((high.y - low.y - SNEAK_MODEL_SHIFT * MODEL_SCALE).abs() < 1e-5);
    }

    #[test]
    fn attack_swing_raises_the_right_arm_and_ends_at_rest() {
        let rest = PlayerPose::default().skeleton(SkinModel::Classic);
        let mid = PlayerPose {
            swing: 0.5,
            ..PlayerPose::default()
        }
        .skeleton(SkinModel::Classic);
        let rest_arm = rest.joint(PartKind::RightArm).angles.x;
        assert!(mid.joint(PartKind::RightArm).angles.x < rest_arm - 0.5);
        assert!(mid.joint(PartKind::Body).angles.y.abs() < 0.2 + 1e-6);
        let end = PlayerPose {
            swing: 1.0,
            ..PlayerPose::default()
        }
        .skeleton(SkinModel::Classic);
        assert!(end.joint(PartKind::Body).angles.y.abs() < 1e-5);
        assert!(close(
            end.joint(PartKind::RightArm).pivot,
            Vec3::new(-5.0, 2.0, 0.0)
        ));
    }

    #[test]
    fn a_resting_cape_hangs_down_behind_the_back() {
        let root = root_matrix(Vec3::ZERO, 0.0, false);
        let rows = cape_rows(root, &[CapeSwing::REST; CAPE_SEGMENTS], false);
        let top = rows[0].transform_point3(Vec3::ZERO);
        let bottom = rows[CAPE_SEGMENTS].transform_point3(Vec3::ZERO);
        assert!(top.z < 0.0 && bottom.z < top.z, "{top} {bottom}");
        assert!(bottom.y < top.y - 0.8, "{top} {bottom}");
    }

    #[test]
    fn a_bent_cape_keeps_its_length() {
        let shape: CapeShape = std::array::from_fn(|i| CapeSwing {
            lift: 10.0 * i as f32,
            side: 4.0 * i as f32,
        });
        let rows = cape_rows(Mat4::IDENTITY, &shape, false);
        let length: f32 = rows
            .windows(2)
            .map(|pair| {
                pair[0]
                    .transform_point3(Vec3::ZERO)
                    .distance(pair[1].transform_point3(Vec3::ZERO))
            })
            .sum();
        assert!((length - 16.0 * PIXEL).abs() < 1e-4, "{length}");
    }

    #[test]
    fn the_inventory_model_turns_toward_the_mouse() {
        let centered = InventoryLook::new(0.0, 0.0);
        assert_eq!(centered.body_yaw, 0.0);
        assert_eq!(centered.tilt, 0.0);
        let left = InventoryLook::new(40.0, -40.0);
        let quarter = std::f32::consts::FRAC_PI_4;
        assert!((left.body_yaw - quarter * 20.0).abs() < 1e-5);
        assert!((left.head_yaw - quarter * 20.0).abs() < 1e-5);
        assert!((left.head_pitch - quarter * 20.0).abs() < 1e-5);
        let top = inventory_light() * Vec3::NEG_Y;
        assert!(close(top, Vec3::Y));
        assert_eq!(entity_shade(top), 1.0);
    }

    #[test]
    fn a_held_sword_points_forward_from_the_right_hand() {
        let pose = PlayerPose {
            arm: ArmPose::Holding,
            ..PlayerPose::default()
        };
        let skeleton = pose.skeleton(SkinModel::Classic);
        let root = root_matrix(Vec3::ZERO, 180.0, false);
        let display = ItemDisplay {
            rotation: [0.0, 90.0, -35.0],
            translation: [0.0, 1.25 / 16.0, -3.5 / 16.0],
            scale: [0.85; 3],
        };
        let hand = hand_matrix(root, &skeleton, SkinModel::Classic);
        let m = hand * display_matrix(&display);
        let reach = m.transform_point3(Vec3::splat(0.5)) - hand.transform_point3(Vec3::ZERO);
        let vanilla = Vec3::new(0.0, 2.5, -7.0).length() * PIXEL * MODEL_SCALE;
        assert!((reach.length() - vanilla).abs() < 1e-4, "{reach}");
        let hilt = m.transform_point3(Vec3::new(0.0, 0.0, 0.5));
        let tip = m.transform_point3(Vec3::new(1.0, 1.0, 0.5));
        assert!(tip.z < hilt.z - 0.8, "{hilt} {tip}");
        assert!(tip.y > hilt.y, "{hilt} {tip}");
        assert!(hilt.x > 0.3 && hilt.y > 0.6 && hilt.y < 1.2, "{hilt}");
    }

    #[test]
    fn holding_lifts_the_right_arm_and_blocking_turns_it_in() {
        let angles = |arm: ArmPose| {
            PlayerPose {
                arm,
                ..PlayerPose::default()
            }
            .skeleton(SkinModel::Classic)
            .joint(PartKind::RightArm)
            .angles
        };
        assert!((angles(ArmPose::Holding).x + PI / 10.0).abs() < 1e-5);
        let blocking = angles(ArmPose::Blocking);
        assert!((blocking.x + 3.0 * PI / 10.0).abs() < 1e-5);
        assert!((blocking.y + PI / 6.0).abs() < 1e-5);
        assert_eq!(angles(ArmPose::Empty).x, 0.0);
        let bow = PlayerPose {
            arm: ArmPose::Bow,
            head_pitch: 20.0,
            ..PlayerPose::default()
        }
        .skeleton(SkinModel::Classic);
        let right = bow.joint(PartKind::RightArm).angles;
        let left = bow.joint(PartKind::LeftArm).angles;
        assert!((right.x - (-PI / 2.0 + 20f32.to_radians())).abs() < 1e-5);
        assert!((left.x - right.x).abs() < 0.2);
        assert!(left.y > right.y);
    }

    #[test]
    fn mirrored_armour_boxes_flip_the_texture_and_swap_the_sides() {
        let right = armour_boxes(0)[0];
        let left = armour_boxes(0)[1];
        assert!(!right.mirror && left.mirror);
        let r = faces_by_side(&right);
        let l = faces_by_side(&left);
        assert_eq!(l[0].uv, [r[0].uv[2], r[0].uv[1], r[0].uv[0], r[0].uv[3]]);
        assert_eq!(l[2].uv, [r[3].uv[2], r[3].uv[1], r[3].uv[0], r[3].uv[3]]);
        assert_eq!(l[3].uv, [r[2].uv[2], r[2].uv[1], r[2].uv[0], r[2].uv[3]]);
        for face in l {
            assert!(face.uv.iter().all(|c| (0.0..=64.0).contains(c)));
        }
    }

    #[test]
    fn armour_boxes_are_inflated_and_leggings_use_the_second_layer() {
        for slot in 0..ARMOUR_SLOTS {
            for b in armour_boxes(slot) {
                let wanted = if slot == 1 {
                    ARMOUR_LEGGINGS
                } else {
                    ARMOUR_OUTER
                };
                let over = if b.uv == [32.0, 0.0] { HEAD_OUTER } else { 0.0 };
                assert_eq!(b.inflate, wanted + over);
                let faces = faces_by_side(b);
                let (width, height) = (
                    (faces[0].uv[2] - faces[0].uv[0]).abs(),
                    faces[0].uv[3] - faces[0].uv[1],
                );
                assert_eq!((width, height), (b.size.x, b.size.y));
            }
            assert_eq!(armour_layer(slot), u8::from(slot == 1));
        }
        assert!(armour_boxes(4).is_empty());
        assert_eq!(armour_boxes(3)[0].part, PartKind::Head);
        assert_eq!(armour_boxes(2).len(), 3);
    }

    #[test]
    fn shading_is_brightest_on_top_and_clamped() {
        assert_eq!(entity_shade(Vec3::Y), 1.0);
        assert!((entity_shade(Vec3::NEG_Y) - LIGHT_AMBIENT).abs() < 1e-6);
        let side = entity_shade(Vec3::X);
        assert!(side > LIGHT_AMBIENT && side < 1.0);
        assert_eq!(entity_shade(Vec3::ZERO), LIGHT_AMBIENT);
    }
}
