//! What a mob wants: hunting, shooting, wandering and looking around.

use mako_protocol::packet::Packet;
use mako_protocol::v774::hud::clientbound::Animate;
use mako_world_v774::AIR;

use super::collision::{clear_line, solid_at, water_at};
use super::movement::{approach, yaw_to};
use super::{
    DAMAGE_MOB_ATTACK, Difficulty, Goal, Intent, Mob, MobKind, MobOutput, Mobs, PLAYER_EYE,
    PLAYER_HEIGHT, PLAYER_WIDTH, PlayerHit, PlayerRef, World,
};

/// Ticks after spawning before a hunter picks a target.
pub(super) const TARGET_DELAY: u32 = 22;
/// A skeleton with a bow draws on its second tick (traces/1.21.11-mobs-ai2).
const BOW_TARGET_DELAY: u32 = 2;
/// Ticks a zombie or creeper walks at its target before it raises its arms.
const ARMS_DELAY: u32 = 4;
const BOW_DRAW: u32 = 20;
/// Ticks a hunter keeps after a target it cannot see, and longer after one that hit it.
const MEMORY: u32 = 60;
const GRUDGE_MEMORY: u32 = 300;
/// How far past its own box a mob's swing reaches, to each side.
const MELEE_REACH: f64 = 0.828;
/// Block light a spider takes for daylight, and how often it looks.
const SPIDER_BRIGHT: i32 = 12;
const SPIDER_LOOK_EVERY: u32 = 10;
const SPIDER_GIVE_UP: f64 = 1.0 / 200.0;
const LEAP_NEAR: f64 = 2.0;
const LEAP_FAR: f64 = 4.0;
const LEAP_CHANCE: f64 = 1.0 / 6.0;
const BOW_WAIT: i32 = 40;
const BOW_WAIT_HARD: i32 = 20;
const BOW_MEMORY: i32 = 60;
const STRAFE_INPUT: f64 = 0.5;
/// Ticks a zombie takes to break a door: "approximately 10 seconds", whatever the door's type
/// (Minecraft Wiki, Zombie, "Breaking doors"). Only on Hard, only wooden and copper doors, and
/// only for up to 10 % of zombies (every tenth id here).
const DOOR_BREAK_TICKS: u32 = 200;
const MELEE_COOLDOWN: u32 = 20;
const MELEE_STOP_DISTANCE: f64 = 1.3;
/// A zombie that has caught up begins anew, at the earliest this long after the last time, and is
/// ready to hit at once: after the first blow the second comes 10 or 11 ticks later, all others 20
/// (12 zombies in `1.21.11-mobs-ai`, `-ai2`, `-ai3` and `1.21.11-mob-gear-3/a_weapons`).
const CHASE_AGAIN: u64 = 20;
const QUICKEST_BLOW: u32 = 10;
const SKELETON_RANGE: f64 = 15.0;

impl Mobs {
    /// A zombie on Hard that keeps walking into a wooden door breaks it after a while (iron doors
    /// hold; the Wiki lists wooden and copper doors). Both halves go. The Wiki names no drop for
    /// a door a zombie breaks, so nothing drops (Minecraft Wiki, Zombie, "Breaking doors").
    pub(super) fn break_door(mob: &mut Mob, ctx: &mut World, pushing: bool, out: &mut MobOutput) {
        if !pushing || !mob.blocked {
            mob.door_ticks = 0;
            return;
        }
        let radians = f64::from(mob.yaw).to_radians();
        let y = mob.position[1].floor() as i32;
        let is_wooden_door = |ctx: &mut World, [x, z]: [i32; 2], y: i32| {
            ctx.world.block(x, y, z).is_some_and(|state| {
                state != AIR
                    && ctx
                        .blocks
                        .short_name(state)
                        .is_some_and(|name| name.ends_with("_door") && name != "iron_door")
            })
        };
        // A door on the far edge of its cell stops a zombie that already stands in that cell.
        let found = [0.6, 0.0].into_iter().find_map(|reach| {
            let column = [
                (mob.position[0] - radians.sin() * reach).floor() as i32,
                (mob.position[2] + radians.cos() * reach).floor() as i32,
            ];
            [y, y + 1]
                .into_iter()
                .find(|&at| is_wooden_door(ctx, column, at))
                .map(|base| (column, base))
        });
        let Some((column, base)) = found else {
            mob.door_ticks = 0;
            return;
        };
        mob.door_ticks += 1;
        if mob.door_ticks < DOOR_BREAK_TICKS {
            return;
        }
        mob.door_ticks = 0;
        for at in [base - 1, base, base + 1] {
            if is_wooden_door(ctx, column, at) {
                out.blocks.push(([column[0], at, column[1]], AIR));
            }
        }
    }

    /// Decides what the mob does: hostile mobs hunt, the others wander and glance at players.
    pub(super) fn think(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        sunny: bool,
        out: &mut MobOutput,
    ) -> Intent {
        let mut intent = Intent::default();
        mob.attack_cooldown = mob.attack_cooldown.saturating_sub(1);
        let aggressive = match mob.kind {
            MobKind::Zombie | MobKind::Skeleton | MobKind::Creeper => true,
            // Spiders hunt in the dark and fight back when hit.
            MobKind::Spider => self.spider_hunts(mob, ctx, sunny),
            _ => false,
        };
        let prey = players
            .iter()
            .filter(|player| player.targetable)
            .map(|player| {
                let dx = player.position[0] - mob.position[0];
                let dy = player.position[1] - mob.position[1];
                let dz = player.position[2] - mob.position[2];
                (player, (dx * dx + dz * dz).sqrt(), dy)
            })
            .filter(|(_, distance, dy)| *distance <= mob.kind.follow_range() && dy.abs() <= 16.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        // A fresh zombie or creeper takes about 20 ticks to notice anyone: they set off 22 to 24
        // ticks after their spawn packet (traces/1.21.11-mobs-ai).
        if let Some((player, ..)) = prey
            && mob.target.is_some()
            && mob.age.is_multiple_of(2)
        {
            mob.unseen = if Self::sees(mob, ctx, player.position) {
                0
            } else {
                mob.unseen + 2
            };
            let memory = if mob.grudge { GRUDGE_MEMORY } else { MEMORY };
            if mob.unseen > memory {
                mob.forget();
            }
        }
        let delay = if mob.kind == MobKind::Skeleton {
            BOW_TARGET_DELAY
        } else {
            TARGET_DELAY
        };
        if let Some(intent) = self.flee_sun(mob, ctx, sunny) {
            return intent;
        }
        let prey = prey.filter(|(player, ..)| {
            mob.target.is_some() || mob.age >= delay && Self::sees(mob, ctx, player.position)
        });
        if aggressive && let Some((player, _, dy)) = prey {
            mob.target = Some(player.entity_id);
            let aim = [
                player.position[0],
                player.position[1] + 1.62,
                player.position[2],
            ];
            intent.look_at = Some(aim);
            match mob.kind {
                MobKind::Skeleton => {
                    self.bow_goal(mob, ctx, player, &mut intent, out);
                }
                MobKind::Creeper => {
                    if mob.swelling {
                        intent.hold = true;
                        mob.chase_ticks = 0;
                        mob.aggressive = false;
                    } else {
                        intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
                        mob.chase_ticks += 1;
                        mob.aggressive = mob.chase_ticks > ARMS_DELAY;
                    }
                }
                _ => {
                    intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
                    let (width, height) = mob.kind.size();
                    let reach = width / 2.0 + MELEE_REACH + PLAYER_WIDTH / 2.0;
                    // The real zombie stops about 1.3 blocks from the player (recording
                    // `1.21.11-mobs-ai3`: 1.26 and 1.31 at the stops) and its walk dies down.
                    let flat = (player.position[0] - mob.position[0])
                        .hypot(player.position[2] - mob.position[2]);
                    let began = *mob.chase_began.get_or_insert(self.ticks);
                    if flat <= MELEE_STOP_DISTANCE {
                        intent.walk_to = None;
                        intent.hold = true;
                        mob.chase_ticks = 0;
                        if mob.kind == MobKind::Zombie
                            && mob.jockey.steed.is_none()
                            && self.ticks - began >= CHASE_AGAIN
                            && mob.attack_cooldown <= MELEE_COOLDOWN - QUICKEST_BLOW
                        {
                            mob.chase_began = Some(self.ticks);
                            mob.attack_cooldown = 0;
                        }
                    } else {
                        mob.chase_ticks += 1;
                        if mob.chase_ticks > ARMS_DELAY && mob.kind == MobKind::Zombie {
                            mob.aggressive = true;
                        }
                    }
                    if mob.kind == MobKind::Spider
                        && mob.on_ground
                        && (LEAP_NEAR..=LEAP_FAR).contains(&flat)
                        && mob.rng.unit() < LEAP_CHANCE
                    {
                        let toward = [
                            (player.position[0] - mob.position[0]) / flat,
                            (player.position[2] - mob.position[2]) / flat,
                        ];
                        mob.velocity[0] = toward[0] * 0.4 + mob.velocity[0] * 0.2;
                        mob.velocity[1] = 0.4;
                        mob.velocity[2] = toward[1] * 0.4 + mob.velocity[2] * 0.2;
                        mob.on_ground = false;
                        out.broadcast.extend(mob.motion_payload());
                    }
                    if (player.position[0] - mob.position[0]).abs() < reach
                        && (player.position[2] - mob.position[2]).abs() < reach
                        && dy < height
                        && dy > -PLAYER_HEIGHT
                        && mob.attack_cooldown == 0
                        && Self::sees(mob, ctx, player.position)
                    {
                        mob.attack_cooldown = MELEE_COOLDOWN;
                        mob.chase_ticks = 0;
                        mob.aggressive = false;
                        out.broadcast.extend(
                            (Animate {
                                entity_id: mob.id,
                                animation: 0,
                            })
                            .encode()
                            .ok(),
                        );
                        out.hits.push(PlayerHit {
                            entity_id: player.entity_id,
                            amount: mob.kind.melee_damage()
                                + mob.gear.as_ref().map_or(0.0, |gear| gear.attack(ctx.items)),
                            from: mob.position,
                            attacker: Some((mob.id, mob.kind)),
                            damage_type: DAMAGE_MOB_ATTACK,
                            knockback: 0.4,
                        });
                    }
                }
            }
            mob.goal = Goal::Idle { ticks: 20 };
            return intent;
        }
        mob.forget();
        mob.aggressive = false;
        mob.chase_ticks = 0;
        mob.chase_began = None;
        mob.bow.drawing = None;
        mob.bow.seen = 0;
        mob.bow.strafing = -1;
        // Glance at a nearby player now and then.
        if mob.look_ticks > 0 {
            mob.look_ticks -= 1;
            intent.look_at = mob.look_target;
        } else if !mob.kind.hostile()
            && mob.rng.unit() < 0.02
            && let Some((player, distance)) = Self::nearest_player(players, mob.position)
            && distance < 6.0
        {
            mob.look_ticks = 40 + (mob.rng.unit() * 40.0) as u32;
            mob.look_target = Some([
                player.position[0],
                player.position[1] + 1.62,
                player.position[2],
            ]);
        } else if mob.rng.unit() < 0.02 {
            let angle = mob.rng.unit() * std::f64::consts::TAU;
            mob.look_ticks = 20 + (mob.rng.unit() * 20.0) as u32;
            mob.look_target = Some([
                mob.position[0] + angle.cos() * 5.0,
                mob.position[1] + mob.eye_height(),
                mob.position[2] + angle.sin() * 5.0,
            ]);
        }
        // Wander.
        match mob.goal {
            Goal::Idle { ticks } => {
                if ticks > 0 {
                    mob.goal = Goal::Idle { ticks: ticks - 1 };
                } else if mob.rng.unit() < 1.0 / 120.0 {
                    let angle = mob.rng.unit() * std::f64::consts::TAU;
                    let radius = 3.0 + mob.rng.unit() * 7.0;
                    let target = [
                        mob.position[0] + angle.cos() * radius,
                        mob.position[2] + angle.sin() * radius,
                    ];
                    if self.safe_ground(mob, ctx, target) {
                        mob.goal = Goal::Wander {
                            target,
                            ticks: 200,
                            speed: 1.0,
                        };
                    }
                }
            }
            Goal::Wander {
                target,
                ticks,
                speed,
            } => {
                let dx = target[0] - mob.position[0];
                let dz = target[1] - mob.position[2];
                if ticks == 0 || dx * dx + dz * dz < 1.0 {
                    mob.goal = Goal::Idle { ticks: 0 };
                } else {
                    mob.goal = Goal::Wander {
                        target,
                        ticks: ticks - 1,
                        speed,
                    };
                    intent.walk_to = Some((target, speed));
                }
            }
        }
        intent
    }

    /// A spider starts on a player only in the dark, and in the light may lose interest; one
    /// that was hit fights on anywhere.
    fn spider_hunts(&mut self, mob: &mut Mob, ctx: &mut World, sunny: bool) -> bool {
        if mob.age % SPIDER_LOOK_EVERY == 1 {
            let [x, y, z] = mob.position.map(|v| v.floor() as i32);
            mob.bright =
                sunny && Self::sky_exposed(ctx, x, y, z) || Self::lit(ctx, x, y, z, SPIDER_BRIGHT);
        }
        if mob.provoked || !mob.bright {
            return true;
        }
        mob.target.is_some() && mob.rng.unit() >= SPIDER_GIVE_UP
    }

    /// Whether a straight line from the mob's eyes to a player's eyes clears every block shape.
    pub(super) fn sees(mob: &Mob, ctx: &mut World, player: [f64; 3]) -> bool {
        let from = [
            mob.position[0],
            mob.position[1] + mob.eye_height(),
            mob.position[2],
        ];
        let to = [player[0], player[1] + PLAYER_EYE, player[2]];
        clear_line(ctx.world, ctx.blocks, ctx.physics, from, to)
    }

    /// The bow goal: walk up, circle while it can see, draw for a second, shoot, wait.
    fn bow_goal(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        player: &PlayerRef,
        intent: &mut Intent,
        out: &mut MobOutput,
    ) {
        let visible = Self::sees(mob, ctx, player.position);
        if visible != (mob.bow.seen > 0) {
            mob.bow.seen = 0;
        }
        mob.bow.seen += if visible { 1 } else { -1 };
        mob.aggressive = true;
        intent.turn = 30.0;
        let dx = player.position[0] - mob.position[0];
        let dy = player.position[1] - mob.position[1];
        let dz = player.position[2] - mob.position[2];
        let squared = dx * dx + dy * dy + dz * dz;
        let range = SKELETON_RANGE * SKELETON_RANGE;
        if squared > range || mob.bow.seen < BOW_DRAW as i32 {
            intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
            mob.bow.strafing = -1;
        } else {
            mob.bow.strafing += 1;
            if mob.bow.strafing >= 20 {
                if mob.rng.unit() < 0.3 {
                    mob.bow.left = !mob.bow.left;
                }
                if mob.rng.unit() < 0.3 {
                    mob.bow.back = !mob.bow.back;
                }
                mob.bow.strafing = 0;
            }
            if squared > range * 0.75 {
                mob.bow.back = false;
            } else if squared < range * 0.25 {
                mob.bow.back = true;
            }
            let mut forward = if mob.bow.back { -1.0 } else { 1.0 } * STRAFE_INPUT;
            let mut left = if mob.bow.left { 1.0 } else { -1.0 } * STRAFE_INPUT;
            mob.yaw = approach(mob.yaw, yaw_to(dx, dz), 30.0);
            let (sin, cos) = f64::from(mob.yaw).to_radians().sin_cos();
            let ahead = [
                mob.position[0] + (-sin * forward + cos * left) * 2.0,
                mob.position[2] + (cos * forward + sin * left) * 2.0,
            ];
            if !self.safe_ground(mob, ctx, ahead) {
                (forward, left) = (STRAFE_INPUT, 0.0);
            }
            intent.strafe = Some([forward, left]);
        }
        if let Some(drawn) = mob.bow.drawing {
            if !visible && mob.bow.seen < -BOW_MEMORY {
                mob.bow.drawing = None;
            } else if visible && drawn + 1 >= BOW_DRAW {
                mob.bow.drawing = None;
                mob.bow.wait = if self.difficulty == Difficulty::Hard {
                    BOW_WAIT_HARD
                } else {
                    BOW_WAIT
                };
                // Arrows go at a third of the player's height.
                let chest = [
                    player.position[0],
                    player.position[1] + PLAYER_HEIGHT / 3.0,
                    player.position[2],
                ];
                self.shoot(mob, chest, out);
            } else {
                mob.bow.drawing = Some(drawn + 1);
            }
        } else {
            mob.bow.wait -= 1;
            if mob.bow.wait <= 0 && mob.bow.seen >= -BOW_MEMORY {
                mob.bow.drawing = Some(0);
            }
        }
    }

    /// Whether the mob may walk toward `target`: no water or lava-like drop at the end.
    fn safe_ground(&mut self, mob: &Mob, ctx: &mut World, target: [f64; 2]) -> bool {
        let x = target[0].floor() as i32;
        let z = target[1].floor() as i32;
        let mut y = mob.position[1].floor() as i32;
        for _ in 0..8 {
            if solid_at(ctx.world, ctx.blocks, x, y - 1, z) {
                return !water_at(ctx.world, ctx.blocks, x, y, z);
            }
            y -= 1;
        }
        false
    }
}
