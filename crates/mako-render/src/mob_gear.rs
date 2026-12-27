//! What 1.8.9 mobs wear, hold and carry.

use glam::{Mat3, Mat4, Vec3};

use crate::ARMOUR_SLOTS;
use crate::entities::{Armour, EntityMesh, HEAD_ITEM_LIFT, HeadItem, HeldItem, crown_matrix};
use crate::mob_draw::flash;
use crate::mob_model::{MobInstance, MobKind, holds_items};
use crate::mob_parts::*;
use crate::mob_rig::{Pose, Rig};
use crate::player_model::{ARMOUR_OUTER, PIXEL, PartKind, SkinBox, display_matrix, hand_from_arm};

const SNOWMAN_PUMPKIN_LIFT: f32 = 0.343_75;
/// How much higher the tall head of a zombie villager carries a block or a skull.
const TALL_HEAD: [f32; 2] = [0.1875, 0.125];
const TALL_HELMET: f32 = -2.0 * PIXEL;

/// How a witch holds an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Block,
    Bow,
    Rod,
    Tool,
    Flat,
}

fn shift(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

fn turn(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_rotation_x(x.to_radians())
        * Mat4::from_rotation_y(y.to_radians())
        * Mat4::from_rotation_z(z.to_radians())
}

fn scale(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_scale(Vec3::new(x, y, z))
}

impl Grip {
    fn matrix(self) -> Mat4 {
        let tool = shift(0.0625, 0.0625, 0.0) * scale(0.625, -0.625, 0.625);
        let held = match self {
            Self::Block => {
                shift(0.0, 0.0625, -0.25) * turn(30.0, -5.0, 0.0) * scale(0.375, -0.375, 0.375)
            }
            Self::Bow => {
                shift(0.0, 0.125, -0.125)
                    * turn(0.0, -45.0, 0.0)
                    * scale(0.625, -0.625, 0.625)
                    * turn(-100.0, -20.0, 0.0)
            }
            Self::Rod => turn(0.0, 0.0, 180.0) * shift(0.0, -0.0625, 0.0) * tool,
            Self::Tool => tool,
            Self::Flat => {
                shift(0.1875, 0.1875, 0.0)
                    * scale(0.875, 0.875, 0.875)
                    * turn(0.0, 0.0, -20.0)
                    * turn(-60.0, 0.0, -30.0)
            }
        };
        held * turn(-15.0, 0.0, 40.0)
    }
}

impl EntityMesh {
    /// The client gives every block model that it draws at an entity a quarter turn.
    fn mob_block(&mut self, m: Mat4, block: &HeldItem<'_>, p: &MobInstance, extra: f32) {
        self.held_lit(m * turn(0.0, 90.0, 0.0), block, p.light, extra);
    }

    pub fn mob_carried(&mut self, p: &MobInstance, block: &HeldItem<'_>) {
        let m = Pose::new(p, None, None).root
            * shift(0.0, 0.6875, -0.75)
            * turn(20.0, 45.0, 0.0)
            * shift(0.25, 0.1875, 0.25)
            * scale(-0.5, -0.5, 0.5);
        self.living = true;
        self.mob_block(m, block, p, 0.0);
        self.living = false;
    }

    pub fn mob_held(&mut self, p: &MobInstance, held: &HeldItem<'_>, grip: Grip) {
        let pose = Pose::new(p, None, None);
        let hand = if p.kind == MobKind::Witch {
            let mut nose = pose.rig.joints[VILLAGER_NOSE];
            nose.pivot = WITCH[VILLAGER_NOSE].pivot.into();
            pose.root * nose.matrix() * shift(-0.0625, 0.53125, 0.21875) * grip.matrix()
        } else if holds_items(p.kind) {
            let baby = if p.look.baby {
                shift(0.0, 0.625, 0.0) * turn(20.0, 0.0, 0.0) * scale(0.5, 0.5, 0.5)
            } else {
                Mat4::IDENTITY
            };
            hand_from_arm(pose.root * baby * pose.rig.matrix(BIPED_RIGHT_ARM))
        } else {
            return;
        };
        self.living = true;
        let m = if p.kind == MobKind::Witch && grip == Grip::Block {
            hand * turn(0.0, 180.0, 0.0) * shift(-0.5, -0.5, -0.5)
        } else {
            hand * display_matrix(&held.model.third_person)
        };
        self.held_lit(m, held, p.light, 0.0);
        self.living = false;
    }

    pub fn mob_rose(&mut self, p: &MobInstance, rose: &HeldItem<'_>) {
        if p.kind != MobKind::IronGolem || p.rose <= 0.0 {
            return;
        }
        let pose = Pose::new(p, None, None);
        let arm = pose.rig.joints[GOLEM_RIGHT_ARM].angles.x.to_degrees();
        let m = pose.root
            * turn(5.0 + arm, 0.0, 0.0)
            * turn(90.0, 0.0, 0.0)
            * shift(-0.9375, -0.625, -0.9375)
            * scale(0.5, -0.5, 0.5);
        self.living = true;
        self.mob_block(m, rose, p, 0.0);
        self.living = false;
    }

    pub fn mob_mushrooms(&mut self, p: &MobInstance, mushroom: &HeldItem<'_>) {
        if p.kind != MobKind::Mooshroom || p.look.baby {
            return;
        }
        let pose = Pose::new(p, None, None);
        let up = scale(1.0, -1.0, 1.0);
        let centre = shift(-0.5, -0.5, 0.5);
        let back = pose.root * up * shift(0.2, 0.35, 0.5) * turn(0.0, 42.0, 0.0);
        let second = back * shift(0.1, 0.0, -0.6) * turn(0.0, 42.0, 0.0);
        let head = pose.part(QUAD_HEAD) * up * shift(0.0, 0.7, -0.2) * turn(0.0, 12.0, 0.0);
        // The matrices mirror, so this leaves the insides, which is what the client shows here.
        for m in [back, second, head] {
            self.mob_block(m * centre, mushroom, p, flash(p));
        }
    }

    /// After an item is drawn, the client forgets to bring normals back to their length, so that
    /// the armour of a small mob is brighter.
    pub fn mob_armour(
        &mut self,
        p: &MobInstance,
        armour: &[Option<Armour>; ARMOUR_SLOTS],
        after_item: bool,
    ) {
        if !holds_items(p.kind) {
            return;
        }
        let pose = Pose::new(p, None, None);
        // Armour has the limbs of a zombie, on skeletons as well.
        let mut rig = Rig::new(&ZOMBIE);
        for (joint, own) in rig.joints.iter_mut().zip(&pose.rig.joints) {
            joint.angles = own.angles;
        }
        for arm in [BIPED_RIGHT_ARM, BIPED_LEFT_ARM] {
            rig.joints[arm].pivot = pose.rig.joints[arm].pivot;
        }
        let joint = |b: &SkinBox| {
            let at = rig.matrix(b.part as usize);
            match b.part {
                PartKind::Head if b.inflate > ARMOUR_OUTER => pose.body * at,
                PartKind::Head if p.look.villager => pose.head * at * shift(0.0, TALL_HELMET, 0.0),
                PartKind::Head => pose.head * at,
                _ => pose.body * at,
            }
        };
        let hurt = if self.armour_hurt {
            flash(p).max(0.0)
        } else {
            0.0
        };
        self.raw_normals = after_item;
        self.living_in(p.light, |mesh| {
            mesh.armour_set(armour, joint, Mat3::IDENTITY, (hurt, p.age));
        });
        self.raw_normals = false;
    }

    pub fn mob_crown(&mut self, p: &MobInstance, crown: &HeadItem<'_>) {
        let (head, lift) = match p.kind {
            MobKind::Snowman => (SNOWMAN_HEAD, SNOWMAN_PUMPKIN_LIFT),
            kind if holds_items(kind) => (BIPED_HEAD, HEAD_ITEM_LIFT),
            _ => return,
        };
        let pose = Pose::new(p, None, None);
        let (baby, raise) = if p.look.villager {
            (Mat4::IDENTITY, TALL_HEAD[usize::from(crown.skull)])
        } else if p.look.baby {
            (scale(0.7, 0.7, 0.7) * shift(0.0, 1.0, 0.0), 0.0)
        } else {
            (Mat4::IDENTITY, 0.0)
        };
        let m = pose.root
            * baby
            * pose.rig.matrix(head)
            * crown_matrix(crown, lift)
            * shift(0.0, raise, 0.0);
        self.living = true;
        self.held_lit(m, &crown.held, p.light, flash(p));
        self.living = false;
    }
}
