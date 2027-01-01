//! One tick of all mobs, and of one of them.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::{EntityEvent, RemoveEntities};

use super::collision::water_at;
use super::sounds::{AMBIENT_QUIET, STRIDE, SoundEvent};
use super::spawning::{
    DESPAWN_CHANCE, DESPAWN_FAR, DESPAWN_NEAR, IDLE_BEFORE_DESPAWN, SPAWN_EVERY,
};
use super::{
    DAMAGE_FALL, DAMAGE_ON_FIRE, Difficulty, EVENT_POOF, Gear, Intent, Mob, MobKind, MobOutput,
    Mobs, PendingLoot, PlayerRef, SYNC_INTERVAL, VOID_DEPTH, World, shade,
};
use crate::v774::items::Rng;

/// Ticks a dead mob lies on its side before it is removed.
const DEATH_TICKS: u32 = 20;

impl Mobs {
    pub(super) fn nearest_player(
        players: &[PlayerRef],
        position: [f64; 3],
    ) -> Option<(&PlayerRef, f64)> {
        players
            .iter()
            .map(|player| {
                let dx = player.position[0] - position[0];
                let dz = player.position[2] - position[2];
                (player, (dx * dx + dz * dz).sqrt())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Runs one tick.
    pub fn tick(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        time_of_day: i64,
        out: &mut MobOutput,
    ) {
        self.ticks += 1;
        if players.is_empty() {
            return;
        }
        self.park_far(players, out);
        let first_hit = out.hits.len();
        let peaceful = self.difficulty == Difficulty::Peaceful;
        let reach = players
            .iter()
            .map(|p| f64::from(p.radius.max(2) + 1) * 16.0)
            .fold(0.0, f64::max);
        if !self.no_spawning {
            self.populate_chunks(ctx, players, out);
        }
        if !self.no_spawning && self.ticks.is_multiple_of(SPAWN_EVERY) {
            self.spawn_cycle(ctx, players, time_of_day, out);
        }
        let sunny = shade::sun_burns(time_of_day, self.sky);
        let mut dead_ids = Vec::new();
        let mut index = 0;
        while index < self.list.len() {
            let mut mob = std::mem::replace(
                &mut self.list[index],
                Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
            );
            let near = Self::nearest_player(players, mob.position);
            // Animals never leave by distance; their chunks are not populated a second time.
            let leaves = mob.kind.hostile() || mob.jockey.ridden;
            let far = leaves
                && !mob.persistent
                && near.is_none_or(|(_, distance)| distance > DESPAWN_FAR);
            let near_distance = near.map_or(f64::MAX, |(_, d)| d);
            let mut remove = false;
            if (far || (peaceful && mob.kind.hostile())) && !mob.is_dead() {
                remove = true;
            } else if near_distance <= reach || mob.is_dead() {
                remove = self.step_mob(&mut mob, ctx, players, time_of_day, out);
            }
            if !remove && leaves && !mob.persistent {
                if near_distance <= DESPAWN_NEAR {
                    mob.idle = 0;
                } else {
                    mob.idle = mob.idle.saturating_add(1);
                    // In bright light the counter runs three times as fast, checked once a second.
                    if (self.ticks + mob.id as u64).is_multiple_of(SPAWN_EVERY)
                        && Self::brightly_lit(ctx, mob.position, sunny)
                    {
                        mob.idle = mob.idle.saturating_add(2 * SPAWN_EVERY as u32);
                    }
                    remove = mob.idle > IDLE_BEFORE_DESPAWN && self.rng().unit() < DESPAWN_CHANCE;
                }
            }
            if remove {
                dead_ids.push(mob.id);
                self.list.swap_remove(index);
                // `swap_remove` moved the last element into `index`; it is visited next.
                continue;
            }
            if (self.ticks + mob.id as u64).is_multiple_of(SYNC_INTERVAL) {
                out.broadcast.extend(mob.sync_payloads());
            }
            self.list[index] = mob;
            index += 1;
        }
        self.seat_riders(out);
        if !dead_ids.is_empty()
            && let Ok(payload) = (RemoveEntities {
                entity_ids: dead_ids,
            })
            .encode()
        {
            out.broadcast.push(payload);
        }
        self.breed(out);
        self.tick_arrows(ctx, players, out);
        self.tick_orbs(ctx, players, out);
        self.flush_loot(ctx.items, out);
        for hit in &mut out.hits[first_hit..] {
            hit.amount = self.difficulty.scale(hit.amount);
        }
    }

    /// One tick of one mob. Returns true when the mob is gone.
    fn step_mob(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        time_of_day: i64,
        out: &mut MobOutput,
    ) -> bool {
        let sunny = shade::sun_burns(time_of_day, self.sky);
        if mob.gear.is_none() {
            // Its own draw, so that what it wears does not change what it does later.
            let mut rng = Rng::new((mob.id as u64).rotate_left(40) ^ self.ticks);
            let gear = Gear::roll(mob.kind, self.difficulty, time_of_day, ctx.items, &mut rng);
            mob.gear = Some(gear);
            out.broadcast.extend(mob.equipment_payload());
        }
        self.take_seat(mob);
        mob.age += 1;
        mob.hurt_time = mob.hurt_time.saturating_sub(1);
        if mob.is_dead() {
            mob.death_time += 1;
            if mob.jockey.steed.is_none() {
                Self::physics(mob, ctx, Intent::default());
            }
            if mob.death_time >= DEATH_TICKS {
                if let Ok(payload) = (EntityEvent {
                    entity_id: mob.id,
                    status: EVENT_POOF,
                })
                .encode()
                {
                    out.broadcast.push(payload);
                }
                return true;
            }
            return false;
        }
        // Falling out of the world.
        if mob.position[1] < f64::from(ctx.world.dimension().min_y) - VOID_DEPTH {
            return true;
        }
        let x = mob.position[0].floor() as i32;
        let z = mob.position[2].floor() as i32;
        let in_water = water_at(ctx.world, ctx.blocks, x, mob.position[1].floor() as i32, z);
        self.burn(mob, ctx, sunny, in_water, out);
        if mob.burning > 0 {
            let hurts = mob.burning.is_multiple_of(20);
            mob.burning -= 1;
            if hurts {
                self.damage_mob(mob, 1.0, DAMAGE_ON_FIRE, None, None, out);
                if mob.is_dead() {
                    return false;
                }
            }
        }
        let mut intent = self.think(mob, ctx, players, sunny, out);
        if let Some(name) = mob.farm_tick(ctx, out) {
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count: 1,
                position: mob.position,
            });
        }
        if mob.is_eating() && !mob.is_panicking() {
            intent.walk_to = None;
            intent.hold = true;
        } else {
            self.farm_intent(mob, ctx, players, &mut intent);
        }
        let rides = self.lead(mob, &mut intent);
        if !rides {
            Self::steer(mob, ctx, &mut intent);
            Self::stay_in_shade(mob, ctx, sunny, &mut intent);
        }
        let changed = mob.changed_entries();
        if !changed.is_empty() {
            out.broadcast.extend(mob.data_payload(changed));
        }
        if mob.is_dead() {
            return false;
        }
        let before = mob.position;
        let pushing = intent.walk_to.is_some();
        if rides {
            Self::look(mob, intent);
        } else {
            Self::physics(mob, ctx, intent);
        }
        if mob.kind == MobKind::Zombie
            && self.difficulty == Difficulty::Hard
            && mob.id.rem_euclid(10) == 0
        {
            Self::break_door(mob, ctx, pushing, out);
        } else {
            mob.door_ticks = 0;
        }
        if mob.on_ground {
            mob.step_distance += (mob.position[0] - before[0]).hypot(mob.position[2] - before[2]);
            if mob.step_distance >= STRIDE {
                mob.step_distance -= STRIDE;
                mob.play(SoundEvent::Step, out);
            }
        } else {
            mob.step_distance = 0.0;
        }
        if (mob.rng.unit() * 1000.0) as i32 <= mob.ambient_time {
            mob.ambient_time = AMBIENT_QUIET;
            mob.play(SoundEvent::Ambient, out);
        }
        mob.ambient_time += 1;
        if mob.landed_fall > 0.0 {
            let amount = (mob.landed_fall - 3.0).ceil() as f32;
            mob.landed_fall = 0.0;
            self.damage_mob(mob, amount, DAMAGE_FALL, None, None, out);
            if mob.is_dead() {
                return false;
            }
        }
        self.tick_creeper(mob, ctx, players, out);
        mob.discard
    }
}
