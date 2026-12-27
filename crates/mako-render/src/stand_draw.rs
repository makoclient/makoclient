//! Draws 1.8.9 armour stands.

use glam::{Mat3, Mat4, Vec3};
use mako_assets::MobTexture;
use mako_world::SkinModel;

use crate::entities::{
    Armour, EntityMesh, HEAD_ITEM_LIFT, HURT_TINT, HeadItem, HeldItem, crown_matrix,
};
use crate::mob_model::{cube_box, texture_origin};
use crate::mob_parts::ARMOR_STAND;
use crate::player_model::{
    ARMOUR_OUTER, ARMOUR_SLOTS, Joint, MODEL_LIFT, PartKind, PlayerPose, display_matrix,
    hand_matrix,
};

const LEFT_ARM: usize = 3;
const RIGHT_ARM: usize = 2;
const PLATE: usize = 9;
/// Head, body, right arm, left arm, right leg, left leg, two bars and the hip by their place in the pose.
const POSED: [usize; 9] = [0, 1, 3, 2, 5, 4, 1, 1, 1];
/// Armour on a stand hangs from other joints than on a player.
const HEAD_JOINT: f32 = 1.0;
const LEG_JOINT: f32 = 11.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInstance {
    pub position: Vec3,
    pub yaw: f32,
    pub pose: [[f32; 3]; 6],
    pub small: bool,
    pub arms: bool,
    pub base: bool,
    pub visible: bool,
    pub armour: [Option<Armour>; ARMOUR_SLOTS],
    pub hurt: bool,
    /// Ticks since it appeared, which move the shine of its armour.
    pub age: f32,
}

/// How a small model has its head, its body, and what it holds and carries on the head.
struct Small {
    head: Mat4,
    body: Mat4,
    hand: Mat4,
    crown: Mat4,
}

impl Small {
    fn of(small: bool) -> Self {
        let sized = |size: f32, lift: f32| {
            Mat4::from_scale(Vec3::splat(size)) * Mat4::from_translation(Vec3::Y * lift)
        };
        if !small {
            return Self {
                head: Mat4::IDENTITY,
                body: Mat4::IDENTITY,
                hand: Mat4::IDENTITY,
                crown: Mat4::IDENTITY,
            };
        }
        Self {
            head: sized(0.75, 1.0),
            body: sized(0.5, 1.5),
            hand: Mat4::from_translation(Vec3::Y * 0.625)
                * Mat4::from_rotation_x(20f32.to_radians())
                * Mat4::from_scale(Vec3::splat(0.5)),
            crown: sized(0.7, 1.0),
        }
    }
}

impl EntityMesh {
    pub fn armor_stand(
        &mut self,
        stand: &StandInstance,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
        lamp: [f32; 3],
    ) {
        let root = Mat4::from_translation(stand.position)
            * Mat4::from_rotation_y((180.0 - stand.yaw).to_radians())
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
            * Mat4::from_translation(Vec3::NEG_Y * MODEL_LIFT);
        let small = Small::of(stand.small);
        let angles = stand.pose.map(|part| Vec3::from(part.map(f32::to_radians)));
        let hurt = if stand.hurt { HURT_TINT } else { 0.0 };
        self.living_in(lamp, |mesh| {
            if stand.visible {
                mesh.stand_body(stand, root, &small, &angles, hurt);
            } else if mesh.sees_invisible {
                mesh.as_ghost(|mesh| mesh.stand_body(stand, root, &small, &angles, hurt));
            }
            let mut skeleton = PlayerPose::default().skeleton(SkinModel::Classic);
            for (joint, part) in skeleton.joints.iter_mut().zip(POSED) {
                joint.angles = angles[part];
            }
            let hand = hand_matrix(root * small.hand, &skeleton, SkinModel::Classic);
            skeleton.joints[PartKind::Head as usize].pivot.y = HEAD_JOINT;
            let head = root * small.crown * skeleton.joint(PartKind::Head).matrix();
            for leg in [PartKind::RightLeg, PartKind::LeftLeg] {
                let pivot = &mut skeleton.joints[leg as usize].pivot;
                *pivot = Vec3::new(pivot.x, LEG_JOINT, 0.0);
            }
            mesh.armour_set(
                &stand.armour,
                |b| {
                    let hat = b.inflate > ARMOUR_OUTER;
                    let part = if b.part == PartKind::Head && !hat {
                        small.head
                    } else {
                        small.body
                    };
                    root * part * skeleton.joint(b.part).matrix()
                },
                Mat3::IDENTITY,
                (0.0, stand.age),
            );
            if let Some(held) = held {
                let m = hand * display_matrix(&held.model.third_person);
                mesh.held_item(m, held, Mat3::IDENTITY, 0.0);
            }
            if let Some(crown) = crown {
                let m = head * crown_matrix(crown, HEAD_ITEM_LIFT);
                mesh.held_item(m, &crown.held, Mat3::IDENTITY, hurt);
            }
        });
    }

    fn stand_body(
        &mut self,
        stand: &StandInstance,
        root: Mat4,
        small: &Small,
        angles: &[Vec3; 6],
        hurt: f32,
    ) {
        let origin = texture_origin(MobTexture::ArmorStand);
        for (i, part) in ARMOR_STAND.iter().enumerate() {
            if (i == PLATE && !stand.base) || (matches!(i, RIGHT_ARM | LEFT_ARM) && !stand.arms) {
                continue;
            }
            let joint = Joint {
                pivot: Vec3::from(part.pivot),
                // The plate stays square to the world.
                angles: POSED
                    .get(i)
                    .map_or(Vec3::new(0.0, -stand.yaw.to_radians(), 0.0), |part| {
                        angles[*part]
                    }),
            };
            let size = if i == 0 { small.head } else { small.body };
            let m = root * size * joint.matrix();
            for cube in part.cubes {
                self.skin_box(
                    &cube_box(cube),
                    m,
                    Mat3::IDENTITY,
                    origin,
                    [1.0; 4],
                    [1.0, hurt],
                );
            }
        }
    }
}
