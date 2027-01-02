//! The packets that show a mob, its movement and its data to the players.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, MoveEntityPosRot, MoveEntityRot, RotateHead, SetEntityMotion, SpawnEntity,
    TeleportEntity,
};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};

use super::{Mob, MobKind, UUID_PREFIX};
use crate::v774::game_data::EntityIds;
use crate::v774::server::{MAX_QUANTIZED_DELTA, angle_byte, quantized};

const HEALTH_INDEX: u8 = 9;
pub(super) const FLAGS_INDEX: u8 = 0;
pub(super) const CREEPER_SWELL_INDEX: u8 = 16;
pub(super) const FLAG_ON_FIRE: i8 = 1;
pub(super) const LIVING_FLAGS_INDEX: u8 = 8;
const LIVING_USING_ITEM: i8 = 1;
pub(super) const MOB_FLAGS_INDEX: u8 = 15;
pub(super) const SPIDER_FLAGS_INDEX: u8 = 16;
const SPIDER_CLIMBING: i8 = 1;
pub(super) const MOB_AGGRESSIVE: i8 = 4;

impl Mob {
    pub fn uuid(&self) -> u128 {
        UUID_PREFIX | self.id as u128
    }

    fn flags(&self) -> i8 {
        if self.burning > 0 { FLAG_ON_FIRE } else { 0 }
    }

    fn living_flags(&self) -> i8 {
        if self.bow.drawing.is_some() {
            LIVING_USING_ITEM
        } else {
            0
        }
    }

    fn mob_flags(&self) -> i8 {
        if self.aggressive { MOB_AGGRESSIVE } else { 0 }
    }

    pub(super) fn equipment_payload(&self) -> Option<Vec<u8>> {
        self.gear.as_ref()?.payload(self.id)
    }

    /// A spider pushing into a wall goes up it.
    pub(super) fn climbing(&self) -> i8 {
        if self.kind == MobKind::Spider && self.blocked && !self.is_dead() {
            SPIDER_CLIMBING
        } else {
            0
        }
    }

    /// Data entries for the flags that changed since they were last sent.
    pub(super) fn changed_entries(&mut self) -> Vec<EntityDataEntry> {
        let mut entries = Vec::new();
        let mut note = |index, value: i8, sent: &mut i8| {
            if value != *sent {
                *sent = value;
                entries.push(EntityDataEntry {
                    index,
                    value: EntityDataValue::Byte(value),
                });
            }
        };
        let (fire, living, mob) = (self.flags(), self.living_flags(), self.mob_flags());
        note(FLAGS_INDEX, fire, &mut self.sent_flags);
        note(LIVING_FLAGS_INDEX, living, &mut self.sent_living_flags);
        note(MOB_FLAGS_INDEX, mob, &mut self.sent_mob_flags);
        let climbing = self.climbing();
        note(SPIDER_FLAGS_INDEX, climbing, &mut self.sent_climbing);
        entries
    }

    pub(super) fn health_entry(&self) -> EntityDataEntry {
        EntityDataEntry {
            index: HEALTH_INDEX,
            value: EntityDataValue::Float(self.health),
        }
    }

    /// The entries that differ from the defaults: what a real server sends at spawn.
    fn spawn_entries(&self) -> Vec<EntityDataEntry> {
        let mut entries = Vec::new();
        if self.flags() != 0 {
            entries.push(EntityDataEntry {
                index: FLAGS_INDEX,
                value: EntityDataValue::Byte(self.flags()),
            });
        }
        if self.living_flags() != 0 {
            entries.push(EntityDataEntry {
                index: LIVING_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.living_flags()),
            });
        }
        entries.push(self.health_entry());
        self.farm_entries(&mut entries);
        if self.mob_flags() != 0 {
            entries.push(EntityDataEntry {
                index: MOB_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.mob_flags()),
            });
        }
        if self.climbing() != 0 {
            entries.push(EntityDataEntry {
                index: SPIDER_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.climbing()),
            });
        }
        if self.kind == MobKind::Creeper && self.swelling {
            entries.push(EntityDataEntry {
                index: CREEPER_SWELL_INDEX,
                value: EntityDataValue::Int(1),
            });
        }
        entries
    }

    pub(super) fn data_payload(&self, entries: Vec<EntityDataEntry>) -> Option<Vec<u8>> {
        (SetEntityData {
            entity_id: self.id,
            entries,
        })
        .encode()
        .ok()
    }

    /// The packets that show this mob to a client that has not seen it.
    pub(super) fn spawn_payloads(&self, ids: &EntityIds) -> Vec<Vec<u8>> {
        let spawn = (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: ids.mob(self.kind),
            // The next move counts from here, for somebody who joins as well.
            position: self.sent_position,
            velocity: LpVec3([0.0; 3]),
            pitch: angle_byte(self.pitch),
            yaw: angle_byte(self.yaw),
            head_yaw: angle_byte(self.head_yaw),
            data: 0,
        })
        .encode()
        .ok();
        spawn
            .into_iter()
            .chain(self.data_payload(self.spawn_entries()))
            .chain(self.equipment_payload())
            .collect()
    }

    /// Position, rotation and head packets for what changed since the last sync.
    pub(super) fn sync_payloads(&mut self) -> Vec<Vec<u8>> {
        let before = quantized(self.sent_position);
        let after = quantized(self.position);
        let yaw = angle_byte(self.yaw);
        let pitch = angle_byte(self.pitch);
        let head = angle_byte(self.head_yaw);
        let moved = before != after;
        let rotated = yaw != self.sent_yaw || pitch != self.sent_pitch;
        let mut payloads = Vec::new();
        // The real server sends the velocity first whenever it changed since the last one it sent
        // (traces/1.21.11-mobs-ai: on about two thirds of the move ticks of a walking mob).
        let change: f64 = self
            .velocity
            .iter()
            .zip(self.sent_velocity)
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        if change > 1.0e-7 {
            self.sent_velocity = self.velocity;
            payloads.extend(self.motion_payload());
        }
        let overflow = moved
            && after
                .iter()
                .zip(before)
                .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
        if overflow {
            payloads.extend(
                (TeleportEntity {
                    entity_id: self.id,
                    position: self.position,
                    motion: self.velocity,
                    yaw: self.yaw,
                    pitch: self.pitch,
                    relative: 0,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
            );
        } else {
            let delta: Vec<i16> = after
                .iter()
                .zip(before)
                .map(|(a, b)| (a - b) as i16)
                .collect();
            let packet = match (moved, rotated) {
                (true, true) => (MoveEntityPosRot {
                    entity_id: self.id,
                    dx: delta[0],
                    dy: delta[1],
                    dz: delta[2],
                    yaw,
                    pitch,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (true, false) => (MoveEntityPos {
                    entity_id: self.id,
                    dx: delta[0],
                    dy: delta[1],
                    dz: delta[2],
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (false, true) => (MoveEntityRot {
                    entity_id: self.id,
                    yaw,
                    pitch,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (false, false) => None,
            };
            payloads.extend(packet);
        }
        if head != self.sent_head {
            payloads.extend(
                (RotateHead {
                    entity_id: self.id,
                    head_yaw: head,
                })
                .encode()
                .ok(),
            );
        }
        if moved {
            self.sent_position = self.position;
        }
        self.sent_yaw = yaw;
        self.sent_pitch = pitch;
        self.sent_head = head;
        payloads
    }

    pub(super) fn motion_payload(&self) -> Option<Vec<u8>> {
        (SetEntityMotion {
            entity_id: self.id,
            velocity: LpVec3(self.velocity),
        })
        .encode()
        .ok()
    }
}
