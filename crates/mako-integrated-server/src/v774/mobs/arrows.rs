//! Arrows: the shot, the flight and the hit.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, RemoveEntities, SpawnEntity, TeleportEntity,
};

use super::collision::solid_at;
use super::sounds::{SOURCE_HOSTILE, SOURCE_NEUTRAL, sound_payload};
use super::{
    DAMAGE_MOB_PROJECTILE, Mob, MobKind, MobOutput, Mobs, PLAYER_HEIGHT, PLAYER_WIDTH, PlayerHit,
    PlayerRef, SYNC_INTERVAL, UUID_PREFIX, World,
};
use crate::v774::game_data::EntityIds;
use crate::v774::mob_sounds as snd;
use crate::v774::server::{MAX_QUANTIZED_DELTA, quantized};

const MAX_ARROWS: usize = 128;

/// An arrow in flight.
#[derive(Debug, Clone)]
pub(super) struct Arrow {
    id: i32,
    owner: i32,
    shooter: MobKind,
    position: [f64; 3],
    velocity: [f64; 3],
    /// Damage per block of speed.
    power: f64,
    age: u32,
    sent: [f64; 3],
}

const ARROW_NOISE: f64 = 0.017_227_5;
const ARROW_GRAVITY: f64 = 0.05;
const ARROW_DRAG: f64 = 0.99;
const ARROW_LIFETIME: u32 = 200;
const ARROW_SPEED: f64 = 1.6;

impl Arrow {
    fn uuid(&self) -> u128 {
        UUID_PREFIX | (2u128 << 40) | self.id as u128
    }

    pub(super) fn spawn_payloads(&self, ids: &EntityIds) -> Vec<Vec<u8>> {
        (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: ids.arrow,
            position: self.sent,
            velocity: LpVec3(self.velocity),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: self.owner,
        })
        .encode()
        .ok()
        .into_iter()
        .collect()
    }
}

impl Mobs {
    pub(super) fn shoot(&mut self, mob: &Mob, aim: [f64; 3], out: &mut MobOutput) {
        if self.arrows.len() >= MAX_ARROWS {
            return;
        }
        let from = [
            mob.position[0],
            mob.position[1] + mob.eye_height() - 0.1,
            mob.position[2],
        ];
        let mut direction = [aim[0] - from[0], aim[1] - from[1], aim[2] - from[2]];
        let flat = (direction[0].powi(2) + direction[2].powi(2)).sqrt();
        // Aim a little above the target to make up for the drop.
        direction[1] += flat * 0.2;
        let length = (direction[0].powi(2) + direction[1].powi(2) + direction[2].powi(2)).sqrt();
        if length < 1.0e-6 {
            return;
        }
        let level = f64::from(self.difficulty.index());
        let noise = ARROW_NOISE * (14.0 - 4.0 * level);
        let rng = self.rng();
        let jitter = [
            rng.triangle(noise),
            rng.triangle(noise),
            rng.triangle(noise),
        ];
        let velocity =
            std::array::from_fn(|axis| (direction[axis] / length + jitter[axis]) * ARROW_SPEED);
        let power = 2.0 + 0.11 * level + rng.triangle(0.574);
        let id = self.allocate();
        let arrow = Arrow {
            id,
            owner: mob.id,
            shooter: mob.kind,
            position: from,
            velocity,
            power,
            age: 0,
            sent: from,
        };
        out.broadcast.extend(arrow.spawn_payloads(&self.entity_ids));
        let pitch = 1.0 / (self.rng().unit() as f32 * 0.4 + 0.8);
        let seed = (self.rng().unit() * 9.0e15) as i64;
        out.broadcast.extend(sound_payload(
            snd::SKELETON_SHOOT,
            SOURCE_HOSTILE,
            mob.position,
            1.0,
            pitch,
            seed,
        ));
        self.arrows.push(arrow);
    }

    pub(super) fn tick_arrows(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        let mut gone = Vec::new();
        for arrow in &mut self.arrows {
            arrow.age += 1;
            let next = [
                arrow.position[0] + arrow.velocity[0],
                arrow.position[1] + arrow.velocity[1],
                arrow.position[2] + arrow.velocity[2],
            ];
            let mut hit = false;
            let mut hit_block = false;
            // Look along the flight in short steps so a fast arrow cannot skip a thin target.
            'flight: for step in 1..=4 {
                let t = f64::from(step) / 4.0;
                let at = [
                    arrow.position[0] + arrow.velocity[0] * t,
                    arrow.position[1] + arrow.velocity[1] * t,
                    arrow.position[2] + arrow.velocity[2] * t,
                ];
                if solid_at(
                    ctx.world,
                    ctx.blocks,
                    at[0].floor() as i32,
                    at[1].floor() as i32,
                    at[2].floor() as i32,
                ) {
                    hit = true;
                    hit_block = true;
                    break 'flight;
                }
                for player in players.iter().filter(|p| p.targetable) {
                    let half = PLAYER_WIDTH / 2.0 + 0.1;
                    if (at[0] - player.position[0]).abs() <= half
                        && (at[2] - player.position[2]).abs() <= half
                        && at[1] >= player.position[1] - 0.1
                        && at[1] <= player.position[1] + PLAYER_HEIGHT + 0.1
                    {
                        let speed = (arrow.velocity[0].powi(2)
                            + arrow.velocity[1].powi(2)
                            + arrow.velocity[2].powi(2))
                        .sqrt();
                        out.hits.push(PlayerHit {
                            entity_id: player.entity_id,
                            amount: (speed * arrow.power).ceil() as f32,
                            from: arrow.position,
                            attacker: Some((arrow.owner, arrow.shooter)),
                            damage_type: DAMAGE_MOB_PROJECTILE,
                            knockback: 0.0,
                        });
                        hit = true;
                        break 'flight;
                    }
                }
            }
            if hit || arrow.age >= ARROW_LIFETIME {
                if hit_block {
                    out.broadcast.extend(sound_payload(
                        snd::ARROW_HIT,
                        SOURCE_NEUTRAL,
                        arrow.position,
                        1.0,
                        1.2,
                        i64::from(arrow.id),
                    ));
                }
                gone.push(arrow.id);
                continue;
            }
            arrow.position = next;
            arrow.velocity = [
                arrow.velocity[0] * ARROW_DRAG,
                arrow.velocity[1] * ARROW_DRAG - ARROW_GRAVITY,
                arrow.velocity[2] * ARROW_DRAG,
            ];
            if arrow.age.is_multiple_of(SYNC_INTERVAL as u32) {
                let before = quantized(arrow.sent);
                let after = quantized(arrow.position);
                let overflow = after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
                let payload = if overflow {
                    (TeleportEntity {
                        entity_id: arrow.id,
                        position: arrow.position,
                        motion: arrow.velocity,
                        yaw: 0.0,
                        pitch: 0.0,
                        relative: 0,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                } else {
                    (MoveEntityPos {
                        entity_id: arrow.id,
                        dx: (after[0] - before[0]) as i16,
                        dy: (after[1] - before[1]) as i16,
                        dz: (after[2] - before[2]) as i16,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                };
                arrow.sent = arrow.position;
                out.broadcast.extend(payload);
            }
        }
        if !gone.is_empty() {
            self.arrows.retain(|arrow| !gone.contains(&arrow.id));
            out.broadcast
                .extend((RemoveEntities { entity_ids: gone }).encode().ok());
        }
    }
}
