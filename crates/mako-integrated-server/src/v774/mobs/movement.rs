//! One tick of walking, falling, swimming and climbing, the way around obstacles and the turn of
//! the head.

use mako_world_v774::AIR;

use super::collision::{slipperiness, walk, water_at};
use super::{Intent, Mob, MobKind, Mobs, World};
use crate::v774::mob_path::{self as path, Shapes};

const GRAVITY: f64 = 0.08;
const AIR_DRAG: f64 = 0.98;
const FRICTION_AIR: f64 = 0.91;
const JUMP_POWER: f64 = 0.42;
const WATER_DRAG: f64 = 0.8;
const WATER_GRAVITY: f64 = 0.02;
const WATER_SWIM_UP: f64 = 0.04;
const STRAFE_SPEED: f64 = 0.25;
/// Ticks a mob pushes against something before it asks for a path.
const STUCK_TICKS: u32 = 6;
/// Climbing a ladder: the player's clamp (0.15) and the upward push when walking into a wall
/// (0.2), both proven for the player by the climb traces.
const CLIMB_SPEED: f64 = 0.15;
const CLIMB_UP: f64 = 0.2;
const PATH_COOLDOWN: u32 = 40;
const PATH_GOAL_DRIFT: f64 = 3.0;
const WAYPOINT_REACHED: f64 = 0.45;

pub(super) fn yaw_to(dx: f64, dz: f64) -> f32 {
    (-dx).atan2(dz).to_degrees() as f32
}

fn wrap_degrees(angle: f32) -> f32 {
    let wrapped = angle.rem_euclid(360.0);
    if wrapped > 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

/// Turns `from` toward `to` by at most `max` degrees.
pub(super) fn approach(from: f32, to: f32, max: f32) -> f32 {
    from + wrap_degrees(to - from).clamp(-max, max)
}

impl Mobs {
    /// Replaces a straight walk by the waypoints of a path once the mob is stuck against something.
    pub(super) fn steer(mob: &mut Mob, ctx: &mut World, intent: &mut Intent) {
        mob.path_cooldown = mob.path_cooldown.saturating_sub(1);
        let Some((target, fraction)) = intent.walk_to else {
            mob.path.clear();
            mob.stuck = 0;
            return;
        };
        mob.stuck = if mob.blocked { mob.stuck + 1 } else { 0 };
        let moved_goal = (target[0] - mob.path_goal[0]).hypot(target[1] - mob.path_goal[1]);
        if moved_goal > PATH_GOAL_DRIFT {
            mob.path.clear();
        }
        if mob.kind != MobKind::Spider
            && mob.path.is_empty()
            && mob.stuck >= STUCK_TICKS
            && mob.path_cooldown == 0
        {
            let mut shapes = Shapes {
                world: ctx.world,
                blocks: ctx.blocks,
                table: ctx.physics,
            };
            mob.path = path::find(&mut shapes, mob.position, target);
            mob.path_goal = target;
            mob.path_cooldown = PATH_COOLDOWN;
        }
        while let Some(next) = mob.path.first() {
            let close = (next[0] - mob.position[0]).hypot(next[1] - mob.position[2]);
            if close < WAYPOINT_REACHED {
                mob.path.remove(0);
            } else {
                intent.walk_to = Some((*next, fraction));
                break;
            }
        }
    }

    /// Moves the mob one tick in the order the real game uses: the jump and the walking push
    /// first, then the move, then gravity and friction on the speed it keeps.
    pub(super) fn physics(mob: &mut Mob, ctx: &mut World, intent: Intent) {
        let size = mob.size();
        let [x, y, z] = mob.position;
        let (fx, fz) = (x.floor() as i32, z.floor() as i32);
        let in_water = water_at(ctx.world, ctx.blocks, fx, y.floor() as i32, fz)
            || water_at(ctx.world, ctx.blocks, fx, (y + 0.4).floor() as i32, fz);
        let below = ctx
            .world
            .block(fx, (y - 0.001).floor() as i32, fz)
            .unwrap_or(AIR);
        let slip = slipperiness(ctx.blocks, below);
        let friction = if mob.on_ground {
            slip * FRICTION_AIR
        } else {
            FRICTION_AIR
        };
        let dead = mob.is_dead();
        let walking = intent.walk_to.is_some() && !dead;
        if let Some((target, fraction)) = intent.walk_to
            && !dead
        {
            let dx = target[0] - x;
            let dz = target[1] - z;
            if (dx * dx + dz * dz).sqrt() > 1.0e-3 {
                mob.yaw = approach(mob.yaw, yaw_to(dx, dz), 90.0);
                // A mob's speed is both its movement input and the speed that scales it, and the
                // input is cut by 0.98: an acceleration of 0.98 * speed^2 on plain ground
                // (the 0.216 / slip^3 factor is 1 there), which makes a zombie walk about 2.3
                // blocks a second and a cow 1.7.
                let input = mob.speed() * fraction * 0.98;
                let accel = if in_water || !mob.on_ground {
                    0.02 * input
                } else {
                    input * input / 0.98 * (0.216_000_02 / (slip * slip * slip))
                };
                let radians = f64::from(mob.yaw).to_radians();
                mob.velocity[0] += -radians.sin() * accel;
                mob.velocity[2] += radians.cos() * accel;
            }
        } else if let Some([forward, left]) = intent.strafe
            && !dead
        {
            let speed = mob.speed() * STRAFE_SPEED * 0.98;
            let accel = if in_water || !mob.on_ground {
                0.02 * 0.98
            } else {
                speed * (0.216_000_02 / (slip * slip * slip))
            };
            let radians = f64::from(mob.yaw).to_radians();
            let (sin, cos) = radians.sin_cos();
            mob.velocity[0] += (-sin * forward + cos * left) * accel;
            mob.velocity[2] += (cos * forward + sin * left) * accel;
        } else if intent.hold {
            mob.velocity[0] *= 0.5;
            mob.velocity[2] *= 0.5;
        }
        // The jump: onto a ledge the mob walked into, and up out of water.
        if walking && mob.on_ground && mob.blocked && mob.kind != MobKind::Spider {
            mob.velocity[1] = JUMP_POWER;
            mob.on_ground = false;
        }
        // Ladders and vines: the same rules as the player's (clamped sideways and falling speed,
        // pushing into the wall climbs), so a mob walking at a ladder goes up it.
        let on_climbable = !in_water
            && (mob.climbing() != 0
                || ctx
                    .world
                    .block(fx, y.floor() as i32, fz)
                    .is_some_and(|state| {
                        state != AIR && ctx.physics.get(ctx.blocks, state).kind.is_climbable()
                    }));
        if on_climbable {
            mob.fall_distance = 0.0;
            mob.velocity[0] = mob.velocity[0].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            mob.velocity[2] = mob.velocity[2].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            mob.velocity[1] = mob.velocity[1].max(-CLIMB_SPEED);
            if mob.blocked && walking {
                mob.velocity[1] = CLIMB_UP;
            }
        }
        if in_water && mob.rng.unit() < 0.8 {
            mob.velocity[1] += WATER_SWIM_UP;
        }
        let before_y = mob.position[1];
        let delta = mob.velocity;
        let moved = walk(
            ctx.world,
            ctx.blocks,
            ctx.physics,
            mob.position,
            size,
            delta,
            mob.on_ground,
        );
        mob.position = moved.position;
        let landed = moved.hit[1] && delta[1] < 0.0;
        mob.on_ground = landed;
        mob.blocked = moved.hit[0] || moved.hit[2];
        if moved.hit[1] {
            if landed {
                Self::land(mob);
            }
            mob.velocity[1] = 0.0;
        }
        if mob.position[1] < before_y {
            mob.fall_distance += before_y - mob.position[1];
        }
        if in_water {
            mob.fall_distance = 0.0;
        }
        if moved.hit[0] {
            mob.velocity[0] = 0.0;
        }
        if moved.hit[2] {
            mob.velocity[2] = 0.0;
        }
        // Gravity and friction on what is left.
        if in_water {
            mob.velocity[0] *= WATER_DRAG;
            mob.velocity[2] *= WATER_DRAG;
            mob.velocity[1] = mob.velocity[1] * WATER_DRAG - WATER_GRAVITY;
        } else {
            mob.velocity[0] *= friction;
            mob.velocity[2] *= friction;
            mob.velocity[1] = (mob.velocity[1] - GRAVITY) * AIR_DRAG;
            if mob.kind == MobKind::Chicken && mob.velocity[1] < 0.0 && !mob.on_ground {
                mob.velocity[1] *= 0.6;
            }
        }
        Self::look(mob, intent);
    }

    fn land(mob: &mut Mob) {
        if mob.fall_distance > 3.0 && mob.kind != MobKind::Chicken {
            mob.landed_fall = mob.fall_distance;
        }
        mob.fall_distance = 0.0;
    }

    /// Turns the head toward what the mob looks at; the body follows when walking.
    pub(super) fn look(mob: &mut Mob, intent: Intent) {
        if let Some(target) = intent.look_at {
            let eye = [
                mob.position[0],
                mob.position[1] + mob.eye_height(),
                mob.position[2],
            ];
            let dx = target[0] - eye[0];
            let dy = target[1] - eye[1];
            let dz = target[2] - eye[2];
            let flat = (dx * dx + dz * dz).sqrt();
            if flat > 1.0e-3 || dy.abs() > 1.0e-3 {
                let want = yaw_to(dx, dz);
                let turn = if intent.turn > 0.0 { intent.turn } else { 10.0 };
                mob.head_yaw = approach(mob.head_yaw, want, turn);
                let pitch = -(dy.atan2(flat).to_degrees()) as f32;
                mob.pitch = approach(mob.pitch, pitch, 40.0).clamp(-90.0, 90.0);
            }
        } else {
            mob.head_yaw = approach(mob.head_yaw, mob.yaw, 10.0);
            mob.pitch = approach(mob.pitch, 0.0, 10.0);
        }
        // The head may not turn more than 75 degrees from the body. The body points where a mob walks
        // (`1.21.11-mobs-ai`, `1.21.11-mobs-sun`), and follows the head of one that stands.
        let off = wrap_degrees(mob.head_yaw - mob.yaw);
        if off.abs() > 75.0 {
            if intent.walk_to.is_some() {
                mob.head_yaw = mob.yaw + off.signum() * 75.0;
            } else {
                mob.yaw = mob.head_yaw - off.signum() * 75.0;
            }
        }
    }
}
