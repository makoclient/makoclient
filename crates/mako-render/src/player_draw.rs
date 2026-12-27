//! Draws a 1.8.9 player with everything on them, in the order of the client.

use glam::{Mat3, Mat4, Vec3};
use mako_world::SkinModel;

use crate::entities::{
    ALEX_ORIGIN, Armour, EntityMesh, EntityVertex, HD_CAPE_SCALE, HEAD_ITEM_LIFT, HURT_TINT,
    HeadItem, HeldItem, LEATHER_DEFAULT, Layer, PLAIN_COLOR, PlayerInstance, STEVE_ORIGIN,
    WORN_GLINT, armour_index, crown_matrix, hd_cape_index, hd_cape_origin, lamp_bytes, layer_bit,
    slot_origin, unpack,
};
use crate::player_model::{
    ARMOUR_SLOTS, PIXEL, PartKind, SNEAK_MODEL_SHIFT, Skeleton, SkinBox, armour_boxes,
    armour_layer, cape_rows, display_matrix, hand_matrix, old_held_matrix, skin_box, skin_boxes,
};

const SNEAK_HELD_DROP: f32 = 0.203_125;
pub(crate) const EAR: SkinBox = skin_box(
    PartKind::Head,
    [24.0, 0.0],
    [-3.0, -6.0, -1.0],
    [6.0, 6.0, 1.0],
    0.0,
);
const EAR_SIZE: f32 = 4.0 / 3.0;
const EAR_AT: f32 = 0.375;
const ARMOUR_SHEET: [f32; 2] = [64.0, 32.0];
const ARMOUR_SHINE: f32 = 0.76;
/// How far the two layers of the shine on armour move in a tick.
const SHINE_SPEEDS: [f32; 2] = [0.02, 0.08];

/// What few players have.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayerExtras {
    /// The entity, which decides where arrows stick.
    pub id: i32,
    pub arrows: u8,
    /// A spectator, of whom other spectators see the head only.
    pub head_only: bool,
    /// The ears of the player "deadmau5".
    pub ears: bool,
}

pub(crate) fn shift(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

impl EntityMesh {
    pub(crate) fn model(
        &mut self,
        player: &PlayerInstance,
        root: Mat4,
        light: Mat3,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        self.living = true;
        let sneaking = player.pose.sneaking;
        let body = if sneaking {
            root * shift(0.0, SNEAK_MODEL_SHIFT, 0.0)
        } else {
            root
        };
        let skeleton = player.pose.skeleton(player.model);
        let hurt = if player.hurt { HURT_TINT } else { 0.0 };
        if self.ghost {
            self.as_ghost(|mesh| mesh.skin(player, &skeleton, body, light, hurt));
        } else {
            self.skin(player, &skeleton, body, light, hurt);
        }
        if !player.extras.head_only {
            let armour_hurt = if self.armour_hurt { hurt } else { 0.0 };
            // Armour sits on wide arms, whatever the skin.
            let wide = player.pose.skeleton(SkinModel::Classic);
            self.armour_set(
                &self.armour_beside_worn(player.armour, crown.is_some()),
                |b| body * wide.joint(b.part).matrix(),
                light,
                (armour_hurt, player.pose.age),
            );
            self.worn_models(player, &skeleton, body, light, crown.is_some(), hurt);
            if let Some(held) = held {
                self.in_hand(
                    held,
                    hand_matrix(root, &skeleton, player.model),
                    sneaking,
                    light,
                );
            }
            self.arrows_in(player, &skeleton, root);
            if player.extras.ears {
                self.ears(player, &skeleton, root, light, hurt);
            }
            // The client forgets to bring normals back to their length after an item or an arrow.
            self.raw_normals = held.is_some() || player.extras.arrows > 0;
            self.cape_of(player, root, light);
            self.raw_normals = false;
            if let Some(crown) = crown {
                let head = body * skeleton.joint(PartKind::Head).matrix();
                let m = head * crown_matrix(crown, HEAD_ITEM_LIFT);
                self.held_item(m, &crown.held, light, hurt);
            }
        }
        self.living = false;
    }

    fn skin(
        &mut self,
        player: &PlayerInstance,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        hurt: f32,
    ) {
        let origin = match (player.skin, player.model) {
            (Some(slot), _) => slot_origin(slot),
            (None, SkinModel::Classic) => STEVE_ORIGIN,
            (None, SkinModel::Slim) => ALEX_ORIGIN,
        };
        let textured = player.textured || player.skin.is_some();
        let extra = [if textured { 1.0 } else { 0.0 }, hurt];
        let base = if textured { [1.0; 4] } else { PLAIN_COLOR };
        let head_only = player.extras.head_only;
        let mesh = player
            .skin
            .filter(|_| textured && self.mesh_here && !head_only)
            .and_then(|slot| self.skin_mesh_of(slot, player.model));
        for b in skin_boxes(player.model) {
            let shown = if head_only {
                b.part == PartKind::Head
            } else {
                !b.outer
                    || player.layers & layer_bit(b.part) != 0
                        && !mesh.as_ref().is_some_and(|m| m.covers(b.part))
            };
            if shown && (textured || !b.outer) {
                let m = root * skeleton.joint(b.part).matrix();
                self.skin_box(&b, m, light, origin, base, extra);
            }
        }
        if let Some(mesh) = &mesh {
            self.skin_mesh(
                mesh,
                player.layers,
                skeleton,
                root,
                light,
                origin,
                base,
                extra,
            );
        }
    }

    fn in_hand(&mut self, held: &HeldItem<'_>, hand: Mat4, sneaking: bool, light: Mat3) {
        let adjust = if self.old_held {
            old_held_matrix()
        } else {
            Mat4::IDENTITY
        };
        let sneak = if sneaking { SNEAK_HELD_DROP } else { 0.0 };
        let m = hand * shift(0.0, sneak, 0.0) * adjust * display_matrix(&held.model.third_person);
        self.held_item(m, held, light, 0.0);
    }

    fn ears(
        &mut self,
        player: &PlayerInstance,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        hurt: f32,
    ) {
        let origin = player.skin.map_or(STEVE_ORIGIN, slot_origin);
        let turn = Mat4::from_rotation_y(player.pose.head_yaw.to_radians())
            * Mat4::from_rotation_x(player.pose.head_pitch.to_radians());
        let mut head = *skeleton.joint(PartKind::Head);
        head.pivot = Vec3::ZERO;
        for side in [-EAR_AT, EAR_AT] {
            let m = root
                * turn
                * shift(side, -EAR_AT, 0.0)
                * turn.inverse()
                * Mat4::from_scale(Vec3::splat(EAR_SIZE))
                * head.matrix();
            self.skin_box(&EAR, m, light, origin, [1.0; 4], [1.0, hurt]);
        }
    }

    fn cape_of(&mut self, player: &PlayerInstance, root: Mat4, light: Mat3) {
        let Some(cape) = player.cape else { return };
        let rows = cape_rows(root, &cape.shape, player.pose.sneaking);
        let sheet = if let Some(index) = hd_cape_index(cape.slot) {
            self.hd_capes |= 1 << index;
            (hd_cape_origin(index), HD_CAPE_SCALE as f32)
        } else {
            (slot_origin(cape.slot), 1.0)
        };
        self.cape_cloth(&rows, light, sheet);
    }

    /// `age`: ticks the wearer has lived, which moves the shine.
    pub(crate) fn armour_set(
        &mut self,
        armour: &[Option<Armour>; ARMOUR_SLOTS],
        joint: impl Fn(&SkinBox) -> Mat4,
        light: Mat3,
        (hurt, age): (f32, f32),
    ) {
        let worn = [1.0, hurt];
        for (slot, piece) in armour.iter().enumerate().rev() {
            let Some(piece) = piece else { continue };
            let Some((main, overlay)) = armour_index(piece.material, armour_layer(slot)) else {
                continue;
            };
            let color = if overlay.is_some() {
                unpack(piece.dye.unwrap_or(LEATHER_DEFAULT))
            } else {
                [1.0; 4]
            };
            for b in armour_boxes(slot) {
                let m = joint(b);
                self.skin_box(b, m, light, main, color, worn);
                if let Some(overlay) = overlay {
                    self.skin_box(b, m, light, overlay, [1.0; 4], worn);
                }
                if piece.enchanted {
                    self.armour_glint(b, m, age);
                }
            }
        }
    }

    fn armour_glint(&mut self, b: &SkinBox, m: Mat4, age: f32) {
        let [r, g, blue] = self
            .glint_tint
            .map(|c| (c * ARMOUR_SHINE * 255.0).round() / 255.0);
        let lamp = lamp_bytes(self.lamp);
        let [first, second] = SHINE_SPEEDS.map(|speed| age * self.glint_speed * speed);
        let batch = &mut self.batches[Layer::Glint as usize];
        for face in crate::player_model::box_faces(b) {
            let [u0, v0, u1, v1] = face.uv;
            let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
            for (corner, [u, v]) in face.corners.iter().zip(uv) {
                let [u, v] = [u / ARMOUR_SHEET[0], v / ARMOUR_SHEET[1]];
                batch.vertices.push(EntityVertex {
                    pos: m.transform_point3(*corner * PIXEL).to_array(),
                    uv: [u, v + first],
                    color: [r, g, blue, WORN_GLINT],
                    extra: [u, v + second],
                    lamp,
                });
            }
        }
    }
}
