//! Experience orbs.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, RemoveEntities, SpawnEntity, TeleportEntity,
};
use mako_protocol::v774::hud::clientbound::TakeItemEntity;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};

use super::collision::slide;
use super::{
    MobOutput, Mobs, PLAYER_HEIGHT, PlayerRef, SYNC_INTERVAL, UUID_PREFIX, VOID_DEPTH, World,
};
use crate::v774::game_data::EntityIds;
use crate::v774::save::{MAX_SAVED_ORBS, SavedOrbV774};
use crate::v774::server::{MAX_QUANTIZED_DELTA, quantized};

const ORB_VALUE_INDEX: u8 = 8;
pub(super) const MAX_ORBS: usize = MAX_SAVED_ORBS;

/// An experience orb on the ground that flies to a nearby player.
#[derive(Debug, Clone)]
pub(super) struct Orb {
    pub(super) id: i32,
    pub(super) position: [f64; 3],
    pub(super) velocity: [f64; 3],
    pub(super) value: i32,
    pub(super) age: u32,
    pub(super) sent: [f64; 3],
}

const ORB_SIZE: (f64, f64) = (0.5, 0.5);
pub(in crate::v774) const ORB_LIFETIME: u32 = 6000;
const ORB_PULL_RANGE: f64 = 8.0;
const ORB_PICKUP_RANGE: f64 = 1.0;

impl Orb {
    fn uuid(&self) -> u128 {
        UUID_PREFIX | (1u128 << 40) | self.id as u128
    }

    pub(super) fn spawn_payloads(&self, ids: &EntityIds) -> Vec<Vec<u8>> {
        let spawn = (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: ids.experience_orb,
            position: self.sent,
            velocity: LpVec3(self.velocity),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        })
        .encode()
        .ok();
        let data = (SetEntityData {
            entity_id: self.id,
            entries: vec![EntityDataEntry {
                index: ORB_VALUE_INDEX,
                value: EntityDataValue::Int(self.value),
            }],
        })
        .encode()
        .ok();
        spawn.into_iter().chain(data).collect()
    }
}

impl Mobs {
    /// Drops experience as one orb (a dead player's points) and returns its packets.
    pub fn spawn_orb(&mut self, position: [f64; 3], value: i32) -> Vec<Vec<u8>> {
        if value <= 0 || self.orbs.len() >= MAX_ORBS {
            return Vec::new();
        }
        let orb = Orb {
            id: self.allocate(),
            position,
            velocity: [0.0, 0.1, 0.0],
            value,
            age: 0,
            sent: position,
        };
        let payloads = orb.spawn_payloads(&self.entity_ids);
        self.orbs.push(orb);
        payloads
    }

    /// The orbs that the next tick would keep, the oldest first. When there are too many, those are
    /// left out.
    pub(super) fn saved_orbs(&self) -> Vec<SavedOrbV774> {
        let all = self.orbs.iter().map(|orb| SavedOrbV774 {
            position: orb.position,
            velocity: orb.velocity,
            value: orb.value,
            age: orb.age,
        });
        let mut orbs: Vec<_> = all.filter(SavedOrbV774::is_valid).collect();
        if orbs.len() > MAX_SAVED_ORBS {
            orbs.sort_by_key(|orb| orb.age);
            orbs.truncate(MAX_SAVED_ORBS);
            orbs.reverse();
        }
        orbs
    }

    pub(super) fn restore_orbs(&mut self, saved: &[SavedOrbV774]) {
        for orb in saved {
            let orb = Orb {
                id: self.allocate(),
                position: orb.position,
                velocity: orb.velocity,
                value: orb.value,
                age: orb.age,
                sent: orb.position,
            };
            self.orbs.push(orb);
        }
    }

    pub(super) fn tick_orbs(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        let mut gone = Vec::new();
        let mut collected: Vec<(i32, u64, i32, i32)> = Vec::new();
        for orb in &mut self.orbs {
            orb.age += 1;
            let near = players
                .iter()
                .map(|player| {
                    let dx = player.position[0] - orb.position[0];
                    let dy = player.position[1] + PLAYER_HEIGHT / 2.0 - orb.position[1];
                    let dz = player.position[2] - orb.position[2];
                    (player, (dx * dx + dy * dy + dz * dz).sqrt(), [dx, dy, dz])
                })
                .filter(|(player, ..)| player.targetable)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((player, distance, delta)) = near {
                if distance < ORB_PICKUP_RANGE {
                    collected.push((orb.id, player.peer, player.entity_id, orb.value));
                    gone.push(orb.id);
                    continue;
                }
                if distance < ORB_PULL_RANGE {
                    let pull = (1.0 - distance / ORB_PULL_RANGE).powi(2) * 0.1;
                    for (v, d) in orb.velocity.iter_mut().zip(delta) {
                        *v += d / distance * pull;
                    }
                }
            }
            orb.velocity[1] -= 0.03;
            let moved = slide(
                ctx.world,
                ctx.blocks,
                ctx.physics,
                orb.position,
                ORB_SIZE,
                orb.velocity,
            );
            orb.position = moved.position;
            for axis in 0..3 {
                if moved.hit[axis] {
                    orb.velocity[axis] = 0.0;
                }
            }
            let friction = if moved.hit[1] { 0.6 * 0.98 } else { 0.98 };
            orb.velocity[0] *= friction;
            orb.velocity[2] *= friction;
            orb.velocity[1] *= 0.98;
            if orb.age >= ORB_LIFETIME
                || orb.position[1] < f64::from(ctx.world.dimension().min_y) - VOID_DEPTH
            {
                gone.push(orb.id);
                continue;
            }
            let before = quantized(orb.sent);
            let after = quantized(orb.position);
            if before != after && orb.age.is_multiple_of(SYNC_INTERVAL as u32) {
                let overflow = after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
                let payload = if overflow {
                    (TeleportEntity {
                        entity_id: orb.id,
                        position: orb.position,
                        motion: orb.velocity,
                        yaw: 0.0,
                        pitch: 0.0,
                        relative: 0,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                } else {
                    (MoveEntityPos {
                        entity_id: orb.id,
                        dx: (after[0] - before[0]) as i16,
                        dy: (after[1] - before[1]) as i16,
                        dz: (after[2] - before[2]) as i16,
                        on_ground: moved.hit[1],
                    })
                    .encode()
                    .ok()
                };
                orb.sent = orb.position;
                out.broadcast.extend(payload);
            }
        }
        for (id, peer, collector, value) in collected {
            out.broadcast.extend(
                (TakeItemEntity {
                    item_entity_id: id,
                    collector_id: collector,
                    amount: 1,
                })
                .encode()
                .ok(),
            );
            out.experience.push((peer, value));
        }
        if !gone.is_empty() {
            self.orbs.retain(|orb| !gone.contains(&orb.id));
            out.broadcast
                .extend((RemoveEntities { entity_ids: gone }).encode().ok());
        }
    }
}
