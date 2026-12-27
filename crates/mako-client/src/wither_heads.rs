//! Where the two side heads of a wither look.

use mako_world::{Entities, Entity, EntityKind};

use crate::animation::wrap_degrees;
use crate::creature::Stance;
use crate::eased::Eased;

/// Yaw and pitch of each.
pub type SideHeads = [[Eased; 2]; 2];

const WITHER_TARGETS: usize = 18;
const SIDE_HEAD_OUT: f64 = 1.3;
const SIDE_HEAD_UP: f64 = 2.2;
const HEAD_YAW_STEP: f32 = 10.0;
const HEAD_PITCH_STEP: f32 = 40.0;
const EYE_SHARE: f64 = 0.85;

fn step_angle(from: f32, to: f32, most: f32) -> f32 {
    from + wrap_degrees(to - from).clamp(-most, most)
}

pub fn turn(heads: &mut SideHeads, entity: &Entity, entities: &Entities, stance: &Stance) {
    for (side, head) in heads.iter_mut().enumerate() {
        let [yaw, pitch] = head;
        let target = entities.get(entity.meta_int(WITHER_TARGETS + side));
        let Some(target) = target else {
            pitch.set(pitch.now);
            yaw.set(step_angle(yaw.now, stance.body_yaw, HEAD_YAW_STEP));
            continue;
        };
        let around = f64::from(stance.body_yaw + 180.0 * side as f32).to_radians();
        let (x, y, z) = target.pos.to_blocks();
        let height = match target.kind {
            EntityKind::Mob { kind } => {
                mako_world::mob_size(kind).map_or(1.0, |size| f64::from(size.height))
            }
            _ => 1.8,
        };
        let dx = x - (stance.pos[0] + around.cos() * SIDE_HEAD_OUT);
        let dy = y + height * EYE_SHARE - (stance.pos[1] + SIDE_HEAD_UP);
        let dz = z - (stance.pos[2] + around.sin() * SIDE_HEAD_OUT);
        let to_yaw = dz.atan2(dx).to_degrees() as f32 - 90.0;
        let to_pitch = -dy.atan2(dx.hypot(dz)).to_degrees() as f32;
        pitch.set(step_angle(pitch.now, to_pitch, HEAD_PITCH_STEP));
        yaw.set(step_angle(yaw.now, to_yaw, HEAD_YAW_STEP));
    }
}
