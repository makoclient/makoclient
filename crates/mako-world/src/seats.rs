//! Where the 1.8.9 client seats riders.

use crate::entities::{Entity, EntityKind, OBJECT_ARMOR_STAND};
use crate::sizes::mob_size;

const DROPPED_ITEM_SEAT: f64 = 0.25 * 0.75;
const OBJECT_BOAT: u8 = 1;
const SKELETON: u8 = 51;
const SPIDER: u8 = 52;
const ZOMBIE: u8 = 54;
const PIGMAN: u8 = 57;
const CAVE_SPIDER: u8 = 59;
const SILVERFISH: u8 = 60;
const CHICKEN: u8 = 93;
const LEGS: f64 = -0.35;

/// Height of the seat over the feet of a grown vehicle.
pub fn mounted_offset(object_kind: Option<u8>, mob_kind: Option<u8>) -> f64 {
    match (object_kind, mob_kind) {
        (Some(OBJECT_BOAT), _) => -0.3,
        // A dropped item (0.25 tall) seats its rider at 0.75 of its height like any entity without
        // a seat of its own, fitted to AstralMC's join check: the real client stands the rider
        // 0.1625 below the item (0.1875 - 0.35, the passenger offset).
        (Some(2), _) => DROPPED_ITEM_SEAT,
        (_, Some(kind)) => mob_size(kind).map_or(0.0, |size| f64::from(size.height) * share(kind)),
        _ => 0.0,
    }
}

fn share(mob: u8) -> f64 {
    match mob {
        SPIDER | CAVE_SPIDER | CHICKEN => 0.5,
        _ => 0.75,
    }
}

fn seat_height(vehicle: &Entity) -> f64 {
    match vehicle.kind {
        EntityKind::Mob { kind } => vehicle
            .mob_box(kind)
            .map_or(0.0, |size| f64::from(size.height) * share(kind)),
        EntityKind::Player { .. } => 1.8 * 0.75,
        EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            ..
        } => vehicle.stand_height().map_or(0.0, f64::from) * 0.75,
        EntityKind::Object { kind, .. } => mounted_offset(Some(kind), None),
        _ => 0.0,
    }
}

fn rider_height(rider: &Entity) -> f64 {
    match rider.kind {
        EntityKind::Player { .. } | EntityKind::Mob { kind: SKELETON } => LEGS,
        EntityKind::Mob {
            kind: ZOMBIE | PIGMAN,
        } if !rider.is_baby() => LEGS,
        EntityKind::Mob { kind: SILVERFISH } => 0.2,
        _ => 0.0,
    }
}

/// The feet of `rider` on `vehicle`.
pub(crate) fn seat(vehicle: &Entity, rider: &Entity) -> [f64; 3] {
    let [x, y, z] = vehicle.smooth.pos;
    let y = y + seat_height(vehicle) + rider_height(rider);
    let (sin, cos) = f64::from(vehicle.smooth.yaw).to_radians().sin_cos();
    match vehicle.kind {
        EntityKind::Object {
            kind: OBJECT_BOAT, ..
        } => [x + cos * 0.4, y, z + sin * 0.4],
        EntityKind::Mob { kind: CHICKEN } => [x + sin * 0.1, y, z - cos * 0.1],
        _ => [x, y, z],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Entities, FixedPos};

    #[test]
    fn a_rider_stays_on_its_vehicle_without_packets_of_its_own() {
        let mut entities = Entities::default();
        let at = FixedPos { x: 0, y: 0, z: 0 };
        for (id, kind, vehicle) in [
            (1, EntityKind::Mob { kind: SPIDER }, None),
            (2, EntityKind::Mob { kind: SKELETON }, Some(1)),
            (3, EntityKind::Player { uuid: 3 }, Some(2)),
        ] {
            let mut entity = Entity::new(kind, at, 0, 0);
            entity.vehicle = vehicle;
            entities.spawn(id, entity);
        }
        entities.move_relative(1, [96, 0, 0], true);
        for _ in 0..3 {
            entities.tick_smoothing();
        }
        let at = |id| entities.get(id).unwrap().smooth.pos;
        assert_eq!(at(1), [3.0, 0.0, 0.0]);
        assert_eq!(at(2)[0], 3.0);
        assert!((at(2)[1] - (0.45 - 0.35)).abs() < 1e-6, "{:?}", at(2));
        assert_eq!(at(3)[0], 3.0);
        assert!(at(3)[1] > at(2)[1] + 0.9);
    }
}
