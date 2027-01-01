//! The models of the Cosmetics and Store pages: the own player in what is picked there, and hats alone on their tiles.

use glam::{Mat4, Vec3};
use mako_render::player_model::{InventoryLook, inventory_matrix};
use mako_render::v774::{EntityMeshV774, MobPose, Wearer, body_parts, mob_model};
use mako_world_v774::World;

use super::cosmetics::{Outfit, hat_cells};
use super::{EntitiesV774Client, PreviewHands};
use crate::v774_mod_menu::{HatPicture, LockerStand};

/// The height of a player in blocks, as the 1.8.9 page counts it.
const PLAYER_BLOCKS: f32 = 2.0;
const PICTURE_TILT: f32 = 24.0;
const PIXEL: f32 = 1.0 / 16.0;
const ALL_LAYERS: u8 = 0x7f;

impl EntitiesV774Client {
    /// Rebuilds `mesh`, which stands at the feet of `stand`.
    pub fn fill_locker(
        &mut self,
        world: &World,
        uuid: u128,
        stand: &LockerStand,
        mesh: &mut EntityMeshV774,
    ) {
        let before = self.cosmetics.dress(Outfit {
            cape: stand.cape,
            hat: stand.hat.clone(),
            allowed: true,
            hidden: false,
        });
        let look = turned(stand.yaw, 0.0);
        let matrix = inventory_matrix(0.0, 0.0, stand.height / PLAYER_BLOCKS, look);
        let hands = PreviewHands {
            selected: 0,
            left_handed: false,
            hidden: false,
            layers: ALL_LAYERS,
            bare: true,
        };
        if stand.player {
            self.fill_inventory_player(world, uuid, hands, look, matrix, mesh);
        } else {
            mesh.clear();
            mesh.set_gui_lamps(true);
        }
        for picture in &stand.pictures {
            self.draw_picture(picture, stand.feet, mesh);
        }
        self.cosmetics.dress(before);
    }

    fn draw_picture(&mut self, picture: &HatPicture, feet: (f32, f32), mesh: &mut EntityMeshV774) {
        let Some(worn) = self.cosmetics.hats.slots.worn_by(&picture.item, 0) else {
            return;
        };
        let Some(model) = mob_model("minecraft:player") else {
            return;
        };
        let look = turned(picture.yaw, PICTURE_TILT);
        let pose = MobPose {
            body_yaw: look.body_yaw,
            ..MobPose::default()
        };
        model.quads_and_parts(&pose, &mut self.quads, &mut self.part_mats.0);
        let (low, high) = worn.model.bounds();
        let span = ((high - low) * PIXEL).max_element().max(0.05);
        let matrix = inventory_matrix(0.0, 0.0, picture.height / span, look);
        let [head, ..] = body_parts(model, &self.part_mats.0, matrix);
        let centre = head.transform_point3((low + high) * 0.5 * PIXEL);
        let shift = Vec3::new(
            picture.centre.0 - feet.0 - centre.x,
            picture.centre.1 - feet.1 - centre.y,
            0.0,
        );
        let wearer = Wearer {
            parts: [Mat4::from_translation(shift) * head; 6],
            brightness: 1.0,
            eye: Vec3::ZERO,
        };
        mesh.push_cosmetic(&worn, &wearer, hat_cells(), &mut self.armour_quads);
    }
}

fn turned(yaw: f32, tilt: f32) -> InventoryLook {
    InventoryLook {
        body_yaw: yaw,
        head_yaw: 0.0,
        head_pitch: 0.0,
        tilt,
    }
}
