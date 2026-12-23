//! The arrows that stick in a 1.8.9 player.

use glam::{Mat4, Vec3};
use mako_world::SkinModel;

use crate::biome_colors::JavaRandom;
use crate::entities::{EntityMesh, PlayerInstance, layer_bit};
use crate::player_draw::{EAR, shift};
use crate::player_model::{CAPE_BOX, PIXEL, Skeleton, skin_boxes};

/// What an arrow can stick in: the model parts of the client in their order, with those that the player model
/// replaces but never forgets.
fn arrow_targets(player: &PlayerInstance, skeleton: &Skeleton) -> Vec<(Mat4, Vec3, Vec3)> {
    let boxes = skin_boxes(player.model);
    let own = |index: usize| {
        let b = &boxes[index];
        let hidden = b.outer && player.layers & layer_bit(b.part) == 0;
        let place = if hidden {
            Mat4::IDENTITY
        } else {
            skeleton.joint(b.part).matrix()
        };
        (place, b.origin, b.size)
    };
    let limb = |pivot: [f32; 3], origin: [f32; 3]| {
        let place = Mat4::from_translation(Vec3::from(pivot) * PIXEL);
        (place, Vec3::from(origin), Vec3::new(4.0, 12.0, 4.0))
    };
    let cloak = if player.pose.sneaking { 2.0 } else { 0.0 };
    let slim = player.model == SkinModel::Slim;
    let right_arm = if slim {
        limb([-5.0, 2.0, 0.0], [-3.0, -2.0, -2.0])
    } else {
        own(2)
    };
    let mut targets = vec![
        own(0),
        own(6),
        own(1),
        right_arm,
        limb([5.0, 2.0, 0.0], [-1.0, -2.0, -2.0]),
        own(4),
        limb([1.9, 12.0, 0.0], [-2.0, 0.0, -2.0]),
        (Mat4::IDENTITY, EAR.origin, EAR.size),
        (
            shift(0.0, cloak * PIXEL, 0.0),
            CAPE_BOX.origin,
            CAPE_BOX.size,
        ),
        own(3),
    ];
    if slim {
        targets.push(own(2));
    }
    targets.extend([9, 8, 5, 11, 10, 7].map(own));
    targets
}

impl EntityMesh {
    pub(crate) fn arrows_in(&mut self, player: &PlayerInstance, skeleton: &Skeleton, root: Mat4) {
        if player.extras.arrows == 0 {
            return;
        }
        let targets = arrow_targets(player, skeleton);
        let mut random = JavaRandom::new(i64::from(player.extras.id));
        for _ in 0..player.extras.arrows {
            let (place, origin, size) = targets[random.next_int(targets.len() as i32) as usize];
            // The client draws one of the boxes of the part as well, and all have one.
            random.next_int(1);
            let at = Vec3::from_array(std::array::from_fn(|_| random.next_float()));
            let m = root * place * Mat4::from_translation((origin + size * at) * PIXEL);
            let dir = Vec3::ONE - at * 2.0;
            let yaw = dir.x.atan2(dir.z).to_degrees();
            let pitch = dir.y.atan2(dir.x.hypot(dir.z)).to_degrees();
            self.arrow_in(m, [yaw, pitch, 0.0], false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_draw::PlayerExtras;
    use crate::player_model::{ARMOUR_SLOTS, PlayerPose};

    fn hit(arrows: u8, id: i32) -> EntityMesh {
        let mut mesh = EntityMesh::default();
        let player = PlayerInstance {
            position: Vec3::ZERO,
            body_yaw: 0.0,
            pose: PlayerPose::default(),
            model: SkinModel::Classic,
            textured: true,
            hurt: false,
            death: 0.0,
            skin: None,
            cape: None,
            layers: 0,
            local: false,
            armour: [None; ARMOUR_SLOTS],
            extras: PlayerExtras {
                id,
                arrows,
                ..PlayerExtras::default()
            },
        };
        mesh.player(&player);
        mesh
    }

    #[test]
    fn arrows_stick_where_the_entity_decides() {
        let quads = |arrows| hit(arrows, 7).quad_count();
        assert_eq!(quads(6) - quads(0), 6 * 6);
        let places = |id| hit(6, id).positions().collect::<Vec<_>>();
        assert_eq!(places(7), places(7));
        assert_ne!(places(7), places(8));
    }
}
