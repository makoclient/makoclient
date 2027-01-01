//! Where mobs appear by themselves: herds of new land, the spawn cycle, the light it asks for, and
//! the animals put aside while nobody is near.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::RemoveEntities;
use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass};

use super::collision::{EPSILON, clip, is_solid, is_water, solid_at, water_at};
use super::{Difficulty, Husbandry, Mob, MobKind, MobOutput, Mobs, PlayerRef, World, spawn_lists};
use crate::v774::save::MAX_SAVED_MOBS;

pub(super) const SPAWN_MIN_DISTANCE: f64 = 24.0;
const SPAWN_MAX_DISTANCE: f64 = 56.0;
pub(super) const DESPAWN_FAR: f64 = 128.0;
pub(super) const DESPAWN_NEAR: f64 = 32.0;
pub(super) const DESPAWN_CHANCE: f64 = 1.0 / 800.0;
const ANIMAL_LIGHT: i32 = 9;
const HOSTILE_CAP: usize = 70;
pub(super) const PASSIVE_CAP: usize = 10;
pub(super) const IDLE_BEFORE_DESPAWN: u32 = 600;
pub(super) const SPAWN_EVERY: u64 = 20;
const PACK_ATTEMPTS: usize = 4;
/// Herds a new chunk gets at most.
const HERDS_IN_A_CHUNK: usize = 8;
const CHUNKS_PER_TICK: usize = 2;
const MAX_MOBS: usize = 400;
/// Animals stay in the world at least this many chunks around a player, farther than anybody makes
/// one out.
const ANIMALS_STAY: i32 = 10;
/// With this many in a world, no more come with new land. The rest of the file is for those the
/// players breed and for monsters.
const MOST_KEPT: usize = MAX_SAVED_MOBS - 1024;

/// The light a lamp gives off; 0 for everything else.
fn emission(blocks: &BlockRegistry, state: u32) -> i32 {
    match blocks.short_name(state) {
        Some("torch" | "wall_torch" | "lantern" | "campfire" | "fire") => 14,
        Some(
            "glowstone"
            | "sea_lantern"
            | "lava"
            | "jack_o_lantern"
            | "shroomlight"
            | "redstone_lamp"
            | "ochre_froglight"
            | "verdant_froglight"
            | "pearlescent_froglight",
        ) => 15,
        Some("soul_torch" | "soul_wall_torch" | "soul_lantern") => 10,
        _ => 0,
    }
}

impl Mobs {
    /// All of the world, also those that nobody is near.
    fn kept(&self) -> usize {
        self.list.len() + self.parked.values().map(Vec::len).sum::<usize>()
    }

    /// Whether one more monster, or one more animal, has room. Neither takes the room of the other.
    pub(super) fn has_room(&self, hostile: bool) -> bool {
        let most = if hostile {
            MAX_MOBS
        } else {
            MAX_MOBS - HOSTILE_CAP
        };
        let same = self.list.iter().filter(|mob| mob.kind.hostile() == hostile);
        same.count() < most
    }

    /// Puts the animals that are far from everybody aside and takes back those of chunks that
    /// somebody comes near again. They are kept for good, and would fill the world otherwise.
    pub(in crate::v774) fn park_far(&mut self, players: &[PlayerRef], out: &mut MobOutput) {
        let chunk_of = |at: [f64; 3]| {
            let chunk = |v: f64| (v.floor() as i32) >> 4;
            (chunk(at[0]), chunk(at[2]))
        };
        let centres: Vec<((i32, i32), i32)> = players
            .iter()
            .map(|player| {
                let stay = (player.radius + 1).max(ANIMALS_STAY);
                (chunk_of(player.position), stay)
            })
            .collect();
        let near = |(x, z): (i32, i32), more: i32| {
            centres
                .iter()
                .any(|&((cx, cz), stay)| (x - cx).abs().max((z - cz).abs()) <= stay + more)
        };
        let back: Vec<(i32, i32)> = self
            .parked
            .keys()
            .copied()
            .filter(|&c| near(c, 0))
            .collect();
        for mut mob in back.iter().filter_map(|c| self.parked.remove(c)).flatten() {
            // Players see it here for the first time, so its next move goes on from here.
            mob.sent_position = mob.position;
            out.broadcast.extend(mob.spawn_payloads(&self.entity_ids));
            self.list.push(mob);
        }
        let mut entity_ids = Vec::new();
        let mut index = 0;
        while let Some(mob) = self.list.get(index) {
            let chunk = chunk_of(mob.position);
            // One chunk more, or a player at the border would have them come and go.
            if near(chunk, 1) || !mob.can_wait() {
                index += 1;
                continue;
            }
            entity_ids.push(mob.id);
            let mob = self.list.swap_remove(index);
            self.parked.entry(chunk).or_default().push(mob);
        }
        if !entity_ids.is_empty() {
            out.broadcast
                .extend(RemoveEntities { entity_ids }.encode().ok());
        }
    }

    pub(super) fn sky_exposed(ctx: &mut World, x: i32, y: i32, z: i32) -> bool {
        let blocks = ctx.blocks;
        !ctx.world.any_from(x, y.saturating_add(1), z, &|state| {
            state != AIR
                && blocks.render_class(state) != BlockRenderClass::Cutout
                && !is_water(blocks, state)
                && is_solid(blocks, state)
        })
    }

    /// Animals that appear with a newly loaded chunk: one in ten chunks gets a herd.
    pub(super) fn populate_chunks(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        let mut budget = CHUNKS_PER_TICK;
        for player in players {
            let (pcx, pcz) = (
                (player.position[0].floor() as i32) >> 4,
                (player.position[2].floor() as i32) >> 4,
            );
            let radius = player.radius.clamp(2, 8);
            for ring in 0..=radius {
                for dx in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dz.abs()) != ring {
                            continue;
                        }
                        let chunk = (pcx + dx, pcz + dz);
                        if self.populated.contains(&chunk) {
                            continue;
                        }
                        if budget == 0 || !self.has_room(false) || self.kept() >= MOST_KEPT {
                            // The chunk gets its turn later.
                            return;
                        }
                        budget -= 1;
                        self.populated.insert(chunk);
                        let corner = ctx.world.biome_at(chunk.0 * 16, chunk.1 * 16);
                        let chance = self.lists.herd_chance(corner);
                        for _ in 0..HERDS_IN_A_CHUNK {
                            if self.rng().unit() >= chance {
                                break;
                            }
                            self.populate(ctx, chunk, corner, players, out);
                        }
                    }
                }
            }
        }
    }

    fn populate(
        &mut self,
        ctx: &mut World,
        chunk: (i32, i32),
        biome: u8,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        let Some(herd) = self.pick(biome, false) else {
            return;
        };
        let x = f64::from(chunk.0 * 16) + 2.0 + self.rng().unit() * 12.0;
        let z = f64::from(chunk.1 * 16) + 2.0 + self.rng().unit() * 12.0;
        let Some(y) = self.surface(ctx, x, z, ctx.world.surface_y() + 64, 128) else {
            return;
        };
        self.spawn_pack(ctx, herd, [x, f64::from(y), z], players, false, out);
    }

    /// Draws a mob of the biome's list and how many of it appear together, from least to most.
    fn pick(&mut self, biome: u8, monsters: bool) -> Option<(MobKind, (u32, u32))> {
        let roll = self.rng().unit();
        let entry = spawn_lists::draw(self.lists.of(biome, monsters), roll)?;
        Some((entry.kind?, entry.pack))
    }

    /// The lowest standable cell above the ground when scanning down from `from_y`: the block
    /// below is solid, the two cells above it are free of blocks and water.
    pub(super) fn surface(
        &mut self,
        ctx: &mut World,
        x: f64,
        z: f64,
        from_y: i32,
        depth: i32,
    ) -> Option<i32> {
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let min_y = ctx.world.dimension().min_y;
        let mut y = from_y;
        for _ in 0..depth {
            if y <= min_y + 1 {
                return None;
            }
            if solid_at(ctx.world, ctx.blocks, bx, y - 1, bz)
                && !solid_at(ctx.world, ctx.blocks, bx, y, bz)
                && !solid_at(ctx.world, ctx.blocks, bx, y + 1, bz)
                && !water_at(ctx.world, ctx.blocks, bx, y, bz)
            {
                return Some(y);
            }
            y -= 1;
        }
        None
    }

    /// Light from blocks near a cell, as far as torches and the like reach (level 14 or 15 light
    /// is over 7 within 7 or 8 blocks).
    pub(super) fn lit(ctx: &mut World, x: i32, y: i32, z: i32, least: i32) -> bool {
        let reach = (15 - least).max(0);
        let blocks = ctx.blocks;
        // Most places have no lamp anywhere near; the sections' palettes say so without
        // visiting thousands of cells.
        let lamp = |state: u32| state != AIR && emission(blocks, state) >= least;
        if !ctx.world.may_hold_near([x, y, z], reach, &lamp) {
            return false;
        }
        for dx in -reach..=reach {
            let across = reach - dx.abs();
            for dy in -across..=across {
                let along = across - dy.abs();
                for dz in -along..=along {
                    let distance = dx.abs() + dy.abs() + dz.abs();
                    let Some(state) = ctx.world.block(x + dx, y + dy, z + dz) else {
                        continue;
                    };
                    if state == AIR {
                        continue;
                    }
                    if emission(blocks, state) - distance >= least {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Sky light in a cell, 0 to 15. Open sky needs no light run.
    pub(super) fn sky_light(ctx: &mut World, x: i32, y: i32, z: i32) -> i32 {
        if Self::sky_exposed(ctx, x, y - 1, z) {
            return 15;
        }
        i32::from(ctx.world.sky_light(x, y, z))
    }

    /// Light above 12 where a monster stands: open sky by day, or a strong lamp.
    pub(super) fn brightly_lit(ctx: &mut World, position: [f64; 3], sunny: bool) -> bool {
        let [x, y, z] = position.map(|v| v.floor() as i32);
        sunny && Self::sky_exposed(ctx, x, y - 1, z) || Self::lit(ctx, x, y, z, 13)
    }

    /// Whether `kind` may spawn at the feet position `at`.
    pub(super) fn can_spawn(
        &mut self,
        ctx: &mut World,
        kind: MobKind,
        at: [f64; 3],
        time_of_day: Option<i64>,
    ) -> bool {
        let (x, y, z) = (
            at[0].floor() as i32,
            at[1].floor() as i32,
            at[2].floor() as i32,
        );
        let Some(below) = ctx.world.block(x, y - 1, z) else {
            return false;
        };
        let (width, height) = kind.size();
        if clip(
            ctx.world,
            ctx.blocks,
            ctx.physics,
            at,
            (width, height),
            1,
            0.01,
        ) < 0.01 - EPSILON
        {
            return false;
        }
        if kind.hostile() {
            let Some(time) = time_of_day else {
                return false;
            };
            if is_water(ctx.blocks, below) {
                return false;
            }
            // Two random thresholds (behaviour notes): the raw sky light, then the sky light
            // as the hour dims it. Any block light at all forbids a monster.
            let sky = Self::sky_light(ctx, x, y, z);
            if sky > (self.rng().unit() * 32.0) as i32 || Self::lit(ctx, x, y, z, 1) {
                return false;
            }
            let dimmed = sky - spawn_lists::darkening(time, self.sky);
            dimmed <= (self.rng().unit() * 8.0) as i32
        } else {
            ctx.blocks.short_name(below) == Some("grass_block")
                && (Self::sky_light(ctx, x, y, z) >= ANIMAL_LIGHT
                    || Self::lit(ctx, x, y, z, ANIMAL_LIGHT))
        }
    }

    fn spawn_pack(
        &mut self,
        ctx: &mut World,
        (kind, (low, high)): (MobKind, (u32, u32)),
        origin: [f64; 3],
        players: &[PlayerRef],
        hostile_rules: bool,
        out: &mut MobOutput,
    ) -> usize {
        let want = low + (self.rng().unit() * f64::from(high - low + 1)) as u32;
        let want = want.min(high) as usize;
        let mut spawned = 0;
        for attempt in 0..want * 3 {
            if spawned >= want || !self.has_room(kind.hostile()) {
                break;
            }
            let spread = if attempt == 0 { 0.0 } else { 5.0 };
            let x = origin[0] + self.rng().spread(spread);
            let z = origin[2] + self.rng().spread(spread);
            let Some(y) = self.surface(ctx, x, z, origin[1] as i32 + 4, 12) else {
                continue;
            };
            let at = [x, f64::from(y), z];
            if players.iter().any(|player| {
                let dx = player.position[0] - at[0];
                let dz = player.position[2] - at[2];
                (dx * dx + dz * dz).sqrt() < SPAWN_MIN_DISTANCE && hostile_rules
            }) {
                continue;
            }
            let time = hostile_rules.then_some(self.spawn_time);
            if !self.can_spawn(ctx, kind, at, time) {
                continue;
            }
            let yaw = self.rng().unit() as f32 * 360.0;
            let colour = if kind == MobKind::Sheep {
                Husbandry::wild_colour(self.rng().unit())
            } else {
                0
            };
            let baby = match kind {
                MobKind::Zombie => Husbandry::wild_baby(self.rng().unit()),
                _ => !kind.hostile() && spawned > 0 && Husbandry::wild_baby(self.rng().unit()),
            };
            let farm = Husbandry::wild(colour, baby);
            out.broadcast
                .extend(self.spawn_with(kind, at, yaw, farm, false));
            if kind == MobKind::Zombie && baby {
                self.maybe_ride(out);
            }
            spawned += 1;
        }
        spawned
    }

    /// The periodic spawn cycle: monsters in the dark and animals on grass, within a ring around
    /// each player and under the mob caps.
    pub(super) fn spawn_cycle(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        time_of_day: i64,
        out: &mut MobOutput,
    ) {
        self.spawn_time = time_of_day;
        for player in players {
            let near = |mob: &Mob| {
                let dx = mob.position[0] - player.position[0];
                let dz = mob.position[2] - player.position[2];
                (dx * dx + dz * dz).sqrt() <= DESPAWN_FAR
            };
            let hostile = self
                .list
                .iter()
                .filter(|m| m.kind.hostile() && near(m))
                .count();
            let passive = self
                .list
                .iter()
                .filter(|m| !m.kind.hostile() && near(m))
                .count();
            if hostile < HOSTILE_CAP
                && self.has_room(true)
                && self.difficulty != Difficulty::Peaceful
            {
                for _ in 0..PACK_ATTEMPTS {
                    let angle = self.rng().unit() * std::f64::consts::TAU;
                    let distance = SPAWN_MIN_DISTANCE
                        + self.rng().unit() * (SPAWN_MAX_DISTANCE - SPAWN_MIN_DISTANCE);
                    let x = player.position[0] + angle.cos() * distance;
                    let z = player.position[2] + angle.sin() * distance;
                    let top = if self.rng().unit() < 0.3 {
                        player.position[1] as i32 + (self.rng().spread(10.0)) as i32
                    } else {
                        player.position[1] as i32 + 24
                    };
                    let Some(y) = self.surface(ctx, x, z, top, 48) else {
                        continue;
                    };
                    let biome = ctx.world.biome_at(x.floor() as i32, z.floor() as i32);
                    let Some(monsters) = self.pick(biome, true) else {
                        continue;
                    };
                    let at = [x, f64::from(y), z];
                    if self.spawn_pack(ctx, monsters, at, players, true, out) > 0 {
                        break;
                    }
                }
            }
            if self.ticks.is_multiple_of(SPAWN_EVERY * 20)
                && passive < PASSIVE_CAP
                && self.has_room(false)
            {
                let angle = self.rng().unit() * std::f64::consts::TAU;
                let distance = 16.0 + self.rng().unit() * 32.0;
                let x = player.position[0] + angle.cos() * distance;
                let z = player.position[2] + angle.sin() * distance;
                if let Some(y) = self.surface(ctx, x, z, player.position[1] as i32 + 24, 48) {
                    let biome = ctx.world.biome_at(x.floor() as i32, z.floor() as i32);
                    if let Some(herd) = self.pick(biome, false) {
                        let at = [x, f64::from(y), z];
                        self.spawn_pack(ctx, herd, at, players, false, out);
                    }
                }
            }
        }
    }
}
