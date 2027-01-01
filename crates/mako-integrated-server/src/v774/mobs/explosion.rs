//! A creeper's fuse and its blast: the blocks it breaks and whom it hurts.

use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::AIR;

use super::packets::CREEPER_SWELL_INDEX;
use super::sounds::{SOURCE_HOSTILE, sound_payload};
use super::{
    DAMAGE_EXPLOSION, Mob, MobKind, MobOutput, Mobs, PLAYER_HEIGHT, PlayerHit, PlayerRef, World,
};
use crate::v774::items::ItemDrop;
use crate::v774::mob_sounds as snd;

/// Fuse length and swell trigger distance of a creeper, from the Wiki.
const CREEPER_FUSE: i32 = 30;
const CREEPER_TRIGGER: f64 = 3.0;
const CREEPER_CANCEL: f64 = 7.0;
const CREEPER_POWER: f64 = 3.0;

/// One explosion, for the Explosion packet.
#[derive(Debug, Clone, Copy)]
pub struct Blast {
    pub center: [f64; 3],
    pub radius: f32,
    pub block_count: i32,
}

/// Knockback of a blast on a player: from the blast to the eyes, scaled by the impact.
pub fn blast_knockback(eye: [f64; 3], center: [f64; 3], impact: f64) -> [f64; 3] {
    let d = [eye[0] - center[0], eye[1] - center[1], eye[2] - center[2]];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-4);
    [
        d[0] / length * impact,
        d[1] / length * impact,
        d[2] / length * impact,
    ]
}

impl Mobs {
    /// The creeper's fuse: it swells while a player is within 3 blocks and explodes after 30
    /// ticks; it stops when the player gets beyond 7 blocks.
    pub(super) fn tick_creeper(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        if mob.kind != MobKind::Creeper || mob.is_dead() {
            return;
        }
        let nearest = players
            .iter()
            .filter(|player| player.targetable)
            .map(|player| {
                let dx = player.position[0] - mob.position[0];
                let dy = player.position[1] - mob.position[1];
                let dz = player.position[2] - mob.position[2];
                (player, (dx * dx + dy * dy + dz * dz).sqrt())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let want = match nearest {
            Some((player, distance)) if mob.swelling => {
                distance <= CREEPER_CANCEL && Self::sees(mob, ctx, player.position)
            }
            Some((_, distance)) => distance <= CREEPER_TRIGGER && mob.target.is_some(),
            None => false,
        };
        if want != mob.swelling {
            mob.swelling = want;
            if want {
                out.broadcast.extend(sound_payload(
                    snd::CREEPER_PRIMED,
                    SOURCE_HOSTILE,
                    mob.position,
                    1.0,
                    0.5,
                    mob.id.into(),
                ));
            }
            out.broadcast.extend(mob.data_payload(vec![EntityDataEntry {
                index: CREEPER_SWELL_INDEX,
                value: EntityDataValue::Int(if want { 1 } else { -1 }),
            }]));
        }
        if mob.swelling {
            mob.fuse += 1;
            if mob.fuse > CREEPER_FUSE {
                self.explode(mob, ctx, players, out);
                mob.health = 0.0;
                mob.discard = true;
            }
        } else if mob.fuse > 0 {
            mob.fuse -= 1;
        }
    }

    /// A creeper's blast: rays through the blocks that wear off with their resistance, damage to
    /// players by distance (the Wiki's explosion damage with full exposure).
    fn explode(&mut self, mob: &Mob, ctx: &mut World, players: &[PlayerRef], out: &mut MobOutput) {
        let centre = mob.centre();
        let power = CREEPER_POWER;
        let mut destroyed: Vec<[i32; 3]> = Vec::new();
        let steps = 16;
        for i in 0..steps {
            for j in 0..steps {
                for k in 0..steps {
                    if i != 0
                        && i != steps - 1
                        && j != 0
                        && j != steps - 1
                        && k != 0
                        && k != steps - 1
                    {
                        continue;
                    }
                    let mut direction = [
                        f64::from(i) / f64::from(steps - 1) * 2.0 - 1.0,
                        f64::from(j) / f64::from(steps - 1) * 2.0 - 1.0,
                        f64::from(k) / f64::from(steps - 1) * 2.0 - 1.0,
                    ];
                    let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                    for v in &mut direction {
                        *v /= length;
                    }
                    let mut strength = power as f32 * (0.7 + self.rng().unit() as f32 * 0.6);
                    let mut at = centre;
                    while strength > 0.0 {
                        let cell = [
                            at[0].floor() as i32,
                            at[1].floor() as i32,
                            at[2].floor() as i32,
                        ];
                        if let Some(state) = ctx.world.block(cell[0], cell[1], cell[2])
                            && state != AIR
                        {
                            let resistance = blast_resistance(ctx.blocks.short_name(state));
                            strength -= (resistance + 0.3) * 0.3;
                            if strength > 0.0 && !destroyed.contains(&cell) {
                                destroyed.push(cell);
                            }
                        }
                        strength -= 0.225;
                        for axis in 0..3 {
                            at[axis] += direction[axis] * 0.3;
                        }
                    }
                }
            }
        }
        let block_count = destroyed.len() as i32;
        for cell in destroyed {
            let Some(state) = ctx.world.block(cell[0], cell[1], cell[2]) else {
                continue;
            };
            let short = ctx.blocks.short_name(state).unwrap_or("");
            if short == "tnt" || short == "bedrock" {
                continue;
            }
            // Blocks drop with a chance of one in the blast radius.
            if self.rng().unit() < 1.0 / power
                && let Some((name, count)) = super::super::drops::harvest_drop(short)
                && let Some(item) = ctx.items.index(&name)
            {
                let velocity = [self.rng().spread(0.1), 0.2, self.rng().spread(0.1)];
                out.drops.push(ItemDrop {
                    stack: Slot {
                        count,
                        item_id: i32::from(item),
                        added: Vec::new(),
                        removed: Vec::new(),
                    },
                    position: [
                        f64::from(cell[0]) + 0.5,
                        f64::from(cell[1]) + 0.25,
                        f64::from(cell[2]) + 0.5,
                    ],
                    velocity,
                    pickup_delay: super::super::items::BLOCK_PICKUP_DELAY,
                });
            }
            out.blocks.push((cell, AIR));
        }
        out.blasts.push(Blast {
            center: mob.position,
            radius: power as f32,
            block_count,
        });
        let radius = power * 2.0;
        for player in players.iter().filter(|p| p.targetable) {
            let body = [
                player.position[0],
                player.position[1] + PLAYER_HEIGHT / 2.0,
                player.position[2],
            ];
            let distance = ((body[0] - centre[0]).powi(2)
                + (body[1] - centre[1]).powi(2)
                + (body[2] - centre[2]).powi(2))
            .sqrt();
            if distance >= radius {
                continue;
            }
            let impact = 1.0 - distance / radius;
            let amount = ((impact * impact + impact) / 2.0 * 7.0 * radius + 1.0).floor() as f32;
            out.hits.push(PlayerHit {
                entity_id: player.entity_id,
                amount,
                from: centre,
                attacker: Some((mob.id, mob.kind)),
                damage_type: DAMAGE_EXPLOSION,
                knockback: impact,
            });
        }
        // Other mobs in the blast take damage too.
        let mut blasted = Vec::new();
        for other in &self.list {
            if other.id == mob.id || other.is_dead() {
                continue;
            }
            let c = other.centre();
            let distance = ((c[0] - centre[0]).powi(2)
                + (c[1] - centre[1]).powi(2)
                + (c[2] - centre[2]).powi(2))
            .sqrt();
            if distance < radius {
                let impact = 1.0 - distance / radius;
                blasted.push((
                    other.id,
                    ((impact * impact + impact) / 2.0 * 7.0 * radius + 1.0).floor() as f32,
                ));
            }
        }
        for (id, amount) in blasted {
            if let Some(index) = self.list.iter().position(|m| m.id == id) {
                let mut target = std::mem::replace(
                    &mut self.list[index],
                    Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
                );
                self.damage_mob(
                    &mut target,
                    amount,
                    DAMAGE_EXPLOSION,
                    Some(mob.id),
                    None,
                    out,
                );
                self.list[index] = target;
            }
        }
    }
}

/// Blast resistance of the common blocks, from the Wiki's Explosion page; anything else counts
/// as stone-like softness.
pub(super) fn blast_resistance(name: Option<&str>) -> f32 {
    let Some(name) = name else { return 1.5 };
    match name {
        "water" | "lava" => 100.0,
        "bedrock" | "barrier" => 3_600_000.0,
        "obsidian" | "crying_obsidian" | "ender_chest" | "respawn_anchor" => 1200.0,
        "stone" | "cobblestone" | "deepslate" | "stone_bricks" | "andesite" | "diorite"
        | "granite" | "furnace" | "iron_ore" | "coal_ore" | "gold_ore" | "diamond_ore" => 6.0,
        "dirt" | "grass_block" | "sand" | "gravel" | "clay" | "podzol" | "mycelium"
        | "coarse_dirt" | "farmland" | "dirt_path" | "soul_sand" | "red_sand" => 0.5,
        "short_grass" | "tall_grass" | "fern" | "torch" | "wall_torch" | "poppy" | "dandelion"
        | "fire" => 0.0,
        n if n.ends_with("_leaves") => 0.2,
        n if n.ends_with("_log") || n.ends_with("_planks") || n.ends_with("_wood") => 3.0,
        n if n.ends_with("glass") || n.ends_with("glass_pane") => 0.3,
        n if n.ends_with("_wool") => 0.8,
        _ => 1.5,
    }
}
