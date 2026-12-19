//! Mobs the local player rides and steers in 1.21.11: saddled horses, donkeys, mules and
//! camels (keys and a charged jump), pigs with a carrot on a stick and striders with a warped
//! fungus on a stick (always forward, the rider's look turns them, the item boosts them).
//!
//! The mount moves on the client like a boat does: it ticks before its rider, reads the rider's
//! keys from the tick before, and its new place goes to the server in Move Vehicle. Every
//! number below is fitted to the real client's recordings in
//! `crates/mako-difftest/traces/1.21.11-ride-mobs` and `1.21.11-ride-mobs-more`
//! (`tests/riding_mobs_1211.rs`); where the Minecraft Wiki has the same number (horse jump
//! `0.4 + 0.4 * power / 90`, the jump bar charge, the strider's lava floor at half a block) it
//! agrees.

use mako_protocol::v774::play::serverbound::MoveVehicle;

use crate::aabb::Aabb;
use crate::collision::{BlockKind, BlockPhysics, CollisionWorld, collide_swept};
use crate::math::{cos, floor_double, sin};
use crate::player::{Input, water_depth};
use crate::projectile::{FLOW_PUSH, water_touch};

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;
const GRAVITY: f64 = 0.08;
/// A float 0.91 widened to double, like the player's drag.
const AIR_DRAG: f32 = 0.91;
/// The block friction `0.21600002 / friction^3` is relative to.
const FRICTION_CUBE_BASE: f32 = 0.21600002;
const FLYING_SPEED_FACTOR: f32 = 0.1;
/// A horse that runs forward while it jumps gets this much push along its heading per unit of
/// jump scale.
const JUMP_PUSH: f32 = 0.4;
/// Camel dash: horizontal push `22.2222 * scale * speed`, vertical `1.4285 * scale * jump`.
const DASH_HORIZONTAL: f32 = 22.2222;
const DASH_VERTICAL: f32 = 1.4285;
/// Ticks until a camel can dash again.
pub const DASH_COOLDOWN_TICKS: u32 = 55;
const PIG_SPEED_FACTOR: f64 = 0.225;
const STRIDER_SPEED_FACTOR: f64 = 0.55;
const STRIDER_COLD_SPEED_FACTOR: f64 = 0.35;
/// How far above its feet a lava cell holds a strider up.
const LAVA_FLOOR: f64 = 0.5;
const MIN_MOTION: f64 = 0.003;
/// How deep a swimming mob stands in the water before it is pushed up, and the push (a float
/// 0.04).
const WATER_SWIM_THRESHOLD: f64 = 0.4;
const WATER_SWIM_PUSH: f64 = 0.03999999910593033;

/// The entity data index of the boost time of a pig and of a strider.
pub const BOOST_DATA_INDEX: u8 = 17;
/// The entity data index of a strider's "cold" flag (on land it is slower).
pub const STRIDER_COLD_INDEX: u8 = 18;

/// The Player Command action for a charged riding jump (Minecraft Wiki, Java Edition protocol:
/// "Start jump with horse").
pub const COMMAND_START_RIDING_JUMP: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountKind {
    /// Horse, donkey, mule, skeleton horse and zombie horse.
    Horse,
    Camel,
    Pig,
    Strider,
}

impl MountKind {
    pub fn of(entity_type: &str) -> Option<Self> {
        let name = entity_type
            .strip_prefix("minecraft:")
            .unwrap_or(entity_type);
        Some(match name {
            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => Self::Horse,
            "camel" => Self::Camel,
            "pig" => Self::Pig,
            "strider" => Self::Strider,
            _ => return None,
        })
    }

    /// The item the rider has to hold for the mob to follow them, if any.
    pub fn steering_item(self) -> Option<&'static str> {
        match self {
            Self::Pig => Some("minecraft:carrot_on_a_stick"),
            Self::Strider => Some("minecraft:warped_fungus_on_a_stick"),
            _ => None,
        }
    }

    /// Whether the rider charges a jump (and the jump bar replaces the experience bar).
    pub fn jumps(self) -> bool {
        matches!(self, Self::Horse | Self::Camel)
    }

    /// Where the rider's feet sit above the mob's feet, from the real client (the player's
    /// feet are `attachment - 0.6` above the mount's); the camel seats the rider half a block
    /// forward.
    pub fn seat(self, entity_type: &str) -> (f64, f64) {
        let name = entity_type
            .strip_prefix("minecraft:")
            .unwrap_or(entity_type);
        // The real client keeps these as floats, so the rider's height has their rounding.
        let (up, forward) = match (self, name) {
            (Self::Horse, "donkey") => (1.1125f32, 0.0),
            (Self::Horse, "mule") => (1.2125, 0.0),
            (Self::Horse, _) => (1.44375, 0.0),
            (Self::Camel, _) => (2.0, 0.5),
            (Self::Pig, _) => (0.86875, 0.0),
            (Self::Strider, _) => (1.7, 0.0),
        };
        (f64::from(up), forward)
    }
}

/// The attribute values a mob has when the server sends none: the real client's own entity
/// defaults, read from the recordings (`ride_horse_*`, `ride_donkey_*`, `ride_mule_walk`,
/// `ride_camel_*`, `ride_pig_*`, `ride_strider_*`: movement speed, jump strength and the health
/// in entity data 9, which is the full health of a fresh client side mob). A real server only
/// sends the attributes it changed (a saddled horse arrived with the movement speed alone).
/// `None` for a mob not measured (skeleton and zombie horses).
pub fn default_stats(entity_type: &str) -> Option<(MountStats, f32)> {
    let name = entity_type
        .strip_prefix("minecraft:")
        .unwrap_or(entity_type);
    let (speed, jump, step, health) = match name {
        "horse" => (0.225, 0.7, 1.0, 53.0),
        "donkey" => (0.175, 0.5, 1.0, 53.0),
        "mule" => (0.175, 0.5, 1.0, 53.0),
        "camel" => (0.09, 0.42, 1.5, 32.0),
        "pig" => (0.25, 0.42, 0.6, 10.0),
        "strider" => (0.175, 0.42, 0.6, 20.0),
        _ => return None,
    };
    Some((
        MountStats {
            speed,
            jump_strength: jump,
            step_height: step,
        },
        health,
    ))
}

/// The attribute values the mount moves with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MountStats {
    pub speed: f64,
    pub jump_strength: f64,
    pub step_height: f64,
}

/// What the rider's keys say, from the tick before: the impulses after the 0.98 scaling and the
/// square-movement correction.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RiderKeys {
    pub forward: f32,
    pub strafe: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Boost {
    time: i32,
    total: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub kind: MountKind,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub width: f32,
    pub height: f32,
    pub stats: MountStats,
    /// The jump scale the rider's last charged jump asked for; it waits for the mount to be
    /// on the ground.
    pending_jump: f32,
    jumping: bool,
    /// Ticks until the camel can dash again.
    pub dash_cooldown: u32,
    boost: Option<Boost>,
    cold: bool,
    keys: RiderKeys,
    boxes: Vec<Aabb>,
}

impl Mount {
    pub fn new(
        kind: MountKind,
        position: [f64; 3],
        velocity: [f64; 3],
        yaw: f32,
        pitch: f32,
        size: (f32, f32),
        stats: MountStats,
    ) -> Self {
        Self {
            kind,
            position,
            velocity,
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            width: size.0,
            height: size.1,
            stats,
            pending_jump: 0.0,
            jumping: false,
            dash_cooldown: 0,
            boost: None,
            cold: false,
            keys: RiderKeys::default(),
            boxes: Vec::new(),
        }
    }

    pub fn aabb(&self) -> Aabb {
        let [x, y, z] = self.position;
        Aabb::from_feet(x, y, z, self.width, self.height)
    }

    /// The rider's keys, read when the mount ticks next.
    pub fn set_keys(&mut self, keys: RiderKeys) {
        self.keys = keys;
    }

    pub fn move_packet(&self) -> MoveVehicle {
        MoveVehicle {
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
            on_ground: self.on_ground,
        }
    }

    /// The rider let go of a charged jump (`power` is the percentage sent to the server).
    pub fn rider_jumped(&mut self, power: i32) {
        let power = power.max(0);
        self.pending_jump = if power >= 90 {
            1.0
        } else {
            0.4 + 0.4 * power as f32 / 90.0
        };
    }

    /// Whether the rider's jump would do anything now: a camel that dashed has to rest.
    pub fn can_jump(&self) -> bool {
        match self.kind {
            MountKind::Camel => self.dash_cooldown == 0,
            MountKind::Horse => true,
            _ => false,
        }
    }

    /// The server's boost time for a pig or a strider (entity data 17).
    pub fn boost(&mut self, total: i32) {
        self.boost = Some(Boost { time: 0, total });
    }

    /// The strider's cold flag (entity data 18).
    pub fn set_cold(&mut self, cold: bool) {
        self.cold = cold;
    }

    /// The speed the mob walks with: its attribute for horses, scaled for the item-steered ones.
    fn ridden_speed(&self) -> f64 {
        let speed = self.stats.speed;
        let factor = match self.kind {
            MountKind::Horse | MountKind::Camel => return f64::from(speed as f32),
            MountKind::Pig => PIG_SPEED_FACTOR,
            MountKind::Strider if self.cold => STRIDER_COLD_SPEED_FACTOR,
            MountKind::Strider => STRIDER_SPEED_FACTOR,
        };
        match self.boost_factor() {
            // Without a boost the speed is a single precision product; with one it is
            // computed in double precision (`server_pig_boost`, `ride_pig_stick`).
            None => f64::from(speed as f32 * factor as f32),
            Some(boost) => speed * factor * f64::from(boost),
        }
    }

    fn boost_factor(&self) -> Option<f32> {
        self.boost.map(|Boost { time, total }| {
            (1.0 + 1.15 * f64::from(sin(time as f32 / total as f32 * std::f32::consts::PI))) as f32
        })
    }

    fn input(&self) -> (f32, f32) {
        match self.kind {
            MountKind::Horse | MountKind::Camel => {
                let mut forward = self.keys.forward;
                if forward <= 0.0 {
                    forward *= 0.25;
                }
                (self.keys.strafe * 0.5, forward)
            }
            MountKind::Pig | MountKind::Strider => (0.0, 1.0),
        }
    }

    /// One tick. `yaw` and `pitch` are the rider's look; the mount turns to it at once and
    /// holds half the pitch.
    pub fn tick(&mut self, world: &impl CollisionWorld, yaw: f32, pitch: f32) {
        let (strafe, forward) = self.input();
        // A slow drift stops dead: each part of the motion below 0.003 is dropped before the
        // mob moves (`ride_horse_walk`: the slide after the keys are let go ends at tick 77).
        for part in &mut self.velocity {
            if part.abs() < MIN_MOTION {
                *part = 0.0;
            }
        }
        if let Some(boost) = &mut self.boost {
            let over = boost.time > boost.total;
            boost.time += 1;
            if over {
                self.boost = None;
            }
        }
        self.yaw = yaw;
        self.pitch = pitch * 0.5;
        if matches!(self.kind, MountKind::Horse | MountKind::Camel) && self.on_ground {
            self.jumping = false;
            if self.pending_jump > 0.0 {
                self.run_jump(world, forward);
            }
            self.pending_jump = 0.0;
        }
        self.travel(world, strafe, forward);
        // The rest counts down in the tick of the dash too: 54 after it, 0 in the 54th tick
        // after (`getJumpCooldown` in `1.21.11-ride-camel`).
        self.dash_cooldown = self.dash_cooldown.saturating_sub(1);
    }

    fn run_jump(&mut self, world: &impl CollisionWorld, forward: f32) {
        let scale = self.pending_jump;
        let jump_factor = self.jump_factor(world);
        // The real client multiplies these in single precision.
        let jump = self.stats.jump_strength as f32;
        match self.kind {
            MountKind::Camel => {
                if self.dash_cooldown > 0 {
                    return;
                }
                let [lx, _, lz] = crate::math::view_vector(self.yaw, self.pitch);
                let len = lx.hypot(lz);
                let push = f64::from(DASH_HORIZONTAL * scale)
                    * self.stats.speed
                    * f64::from(self.speed_factor(world));
                if len >= 1.0e-5 {
                    self.velocity[0] += lx / len * push;
                    self.velocity[2] += lz / len * push;
                }
                self.velocity[1] += f64::from(DASH_VERTICAL * scale)
                    * self.stats.jump_strength
                    * f64::from(jump_factor);
                self.dash_cooldown = DASH_COOLDOWN_TICKS;
                self.jumping = true;
            }
            _ => {
                self.velocity[1] = f64::from(jump * scale * jump_factor);
                self.jumping = true;
                if forward > 0.0 {
                    let rad = self.yaw * DEG_TO_RAD;
                    self.velocity[0] += f64::from(-JUMP_PUSH * sin(rad) * scale);
                    self.velocity[2] += f64::from(JUMP_PUSH * cos(rad) * scale);
                }
            }
        }
    }

    fn block_below(&self, world: &impl CollisionWorld) -> BlockPhysics {
        let y = floor_double(self.position[1] - 0.500001);
        world.block_physics(
            floor_double(self.position[0]),
            y,
            floor_double(self.position[2]),
        )
    }

    fn jump_factor(&self, world: &impl CollisionWorld) -> f32 {
        let here = world.block_physics(
            floor_double(self.position[0]),
            floor_double(self.position[1]),
            floor_double(self.position[2]),
        );
        if here.jump_factor == 1.0 {
            self.block_below(world).jump_factor
        } else {
            here.jump_factor
        }
    }

    fn speed_factor(&self, world: &impl CollisionWorld) -> f32 {
        let here = world.block_physics(
            floor_double(self.position[0]),
            floor_double(self.position[1]),
            floor_double(self.position[2]),
        );
        if here.speed_factor != 1.0 || here.is_liquid() {
            here.speed_factor
        } else {
            self.block_below(world).speed_factor
        }
    }

    /// A pig climbs a whole block under a rider although its attribute says 0.6
    /// (`ride_pig_block`: it steps from y 4 to 5).
    fn step_height(&self) -> f64 {
        if self.kind == MountKind::Pig {
            self.stats.step_height.max(1.0)
        } else {
            self.stats.step_height
        }
    }

    /// A horse or camel with its legs in water swims the way a mob does: the keys push with a
    /// fixed 0.02, the water slows every axis by 0.8 and sinks it a sixteenth of gravity, and
    /// a mob that stands deeper than 0.4 in the water is pushed up by 0.04 after the move
    /// (the depth from where it stood at the start of the tick). Fitted to `1.21.11-ride-water`.
    fn travel_in_water(
        &mut self,
        world: &impl CollisionWorld,
        depth: f64,
        strafe: f32,
        forward: f32,
    ) {
        // Flowing water under the mob pushes it before the keys do (a 3 wide channel, every
        // mount: the steady speed rises by 0.014 / 0.25).
        let (_, flow) = water_touch(world, &self.aabb());
        for (v, f) in self.velocity.iter_mut().zip(flow) {
            *v += f * FLOW_PUSH;
        }
        self.move_relative(f64::from(0.02f32), strafe, forward);
        let falling = self.velocity[1] <= 0.0;
        let [dx, dy, dz] = self.velocity;
        let start = self.aabb();
        let res = collide_swept(
            &start,
            dx,
            dy,
            dz,
            self.step_height(),
            self.on_ground,
            world,
        );
        self.position[0] += res.dx;
        self.position[1] += res.dy;
        self.position[2] += res.dz;
        self.horizontal_collision = res.horizontal_collision;
        self.on_ground = res.collided_y && dy < 0.0;
        if res.collided_x {
            self.velocity[0] = 0.0;
        }
        if res.collided_y {
            self.velocity[1] = 0.0;
        }
        if res.collided_z {
            self.velocity[2] = 0.0;
        }
        let drag = f64::from(0.8f32);
        self.velocity[0] *= drag;
        self.velocity[1] *= drag;
        self.velocity[2] *= drag;
        let sink = GRAVITY / 16.0;
        self.velocity[1] = if falling
            && (self.velocity[1] - 0.005).abs() >= 0.003
            && (self.velocity[1] - sink).abs() < 0.003
        {
            -0.003
        } else {
            self.velocity[1] - sink
        };
        // Horses and camels float up (the real ones kept bobbing at the surface); a pig or a
        // strider only sinks to the bottom and walks along it (`1.21.11-ride-water-more`).
        if depth > WATER_SWIM_THRESHOLD && matches!(self.kind, MountKind::Horse | MountKind::Camel)
        {
            self.velocity[1] += WATER_SWIM_PUSH;
        }
    }

    fn travel(&mut self, world: &impl CollisionWorld, strafe: f32, forward: f32) {
        let depth = water_depth(world, &self.aabb());
        if depth > 0.0 {
            self.travel_in_water(world, depth, strafe, forward);
            return;
        }
        let speed = self.ridden_speed();
        let floor = LavaFloor {
            world,
            feet: self.position[1],
            walks_on_lava: self.kind == MountKind::Strider,
        };
        let friction = if self.on_ground {
            self.block_below(&floor).friction
        } else {
            1.0
        };
        let drag = f64::from(friction * AIR_DRAG);
        // Single precision products unless the speed carries a boost (double precision).
        let scaled = |factor: f32| {
            let single = speed as f32;
            if f64::from(single) == speed {
                f64::from(single * factor)
            } else {
                speed * f64::from(factor)
            }
        };
        let accel = if self.on_ground {
            scaled(FRICTION_CUBE_BASE / (friction * friction * friction))
        } else {
            scaled(FLYING_SPEED_FACTOR)
        };
        self.move_relative(accel, strafe, forward);

        let [dx, dy, dz] = self.velocity;
        let start = self.aabb();
        let res = collide_swept(
            &start,
            dx,
            dy,
            dz,
            self.step_height(),
            self.on_ground,
            &floor,
        );
        self.position[0] += res.dx;
        self.position[1] += res.dy;
        self.position[2] += res.dz;
        self.horizontal_collision = res.horizontal_collision;
        self.on_ground = res.collided_y && dy < 0.0;
        if res.collided_x {
            self.velocity[0] = 0.0;
        }
        if res.collided_y {
            self.velocity[1] = 0.0;
        }
        if res.collided_z {
            self.velocity[2] = 0.0;
        }
        // A mob that was out of the water at the start and ends the move in flowing water is
        // pushed once, after the move and before the tick's drag (`1.21.11-ride-flow`: the
        // horse falling back into the channel on the tick after it left it).
        let (_, flow) = water_touch(world, &self.aabb());
        for (v, f) in self.velocity.iter_mut().zip(flow) {
            *v += f * FLOW_PUSH;
        }
        let factor = f64::from(self.speed_factor(&floor));
        self.velocity[0] *= factor;
        self.velocity[2] *= factor;
        self.velocity[1] -= GRAVITY;
        self.velocity[0] *= drag;
        self.velocity[1] *= 0.9800000190734863;
        self.velocity[2] *= drag;
        if self.kind == MountKind::Strider {
            self.float_on_lava(world);
        }
    }

    /// A strider in lava stands on the half block floor when its feet are above it, and is
    /// pushed up when it sank below.
    fn float_on_lava(&mut self, world: &impl CollisionWorld) {
        let (x, y, z) = (
            floor_double(self.position[0]),
            floor_double(self.position[1]),
            floor_double(self.position[2]),
        );
        if world.block_physics(x, y, z).kind != BlockKind::Lava {
            return;
        }
        if self.position[1] > f64::from(y) + LAVA_FLOOR - 1.0e-5
            && world.block_physics(x, y + 1, z).kind != BlockKind::Lava
        {
            self.on_ground = true;
        } else {
            for part in &mut self.velocity {
                *part *= 0.5;
            }
            self.velocity[1] += 0.05;
        }
    }

    fn move_relative(&mut self, speed: f64, strafe: f32, forward: f32) {
        let (mut vx, mut vz) = (f64::from(strafe), f64::from(forward));
        let sq = vx * vx + vz * vz;
        if sq < 1.0e-7 {
            return;
        }
        if sq > 1.0 {
            let len = sq.sqrt();
            vx /= len;
            vz /= len;
        }
        let scale = speed;
        vx *= scale;
        vz *= scale;
        let rad = self.yaw * DEG_TO_RAD;
        let s = f64::from(sin(rad));
        let c = f64::from(cos(rad));
        self.velocity[0] += vx * c - vz * s;
        self.velocity[2] += vz * c + vx * s;
    }
}

/// The world as a strider sees it: a lava source with no lava above holds it up at half a block,
/// as long as its feet are above that.
struct LavaFloor<'a, W> {
    world: &'a W,
    feet: f64,
    walks_on_lava: bool,
}

impl<W: CollisionWorld> CollisionWorld for LavaFloor<'_, W> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.world.block_boxes(x, y, z, out);
        if self.walks_on_lava
            && self.world.block_physics(x, y, z).kind == BlockKind::Lava
            && self.world.block_physics(x, y + 1, z).kind != BlockKind::Lava
            && self.feet > f64::from(y) + LAVA_FLOOR - 1.0e-5
        {
            out.push(Aabb::new(
                f64::from(x),
                f64::from(y),
                f64::from(z),
                f64::from(x) + 1.0,
                f64::from(y) + LAVA_FLOOR,
                f64::from(z) + 1.0,
            ));
        }
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> crate::collision::FluidState {
        self.world.fluid_state(x, y, z)
    }
}

/// The charge of a held jump key, and the commands it sends: pressing starts the count, each
/// tick held raises the scale (`ticks / 10` up to nine, then `0.8 + 0.2 / (ticks - 9)`), and
/// letting go sends the scale as a percentage and starts a ten tick rest. Fitted to
/// `ride_horse_jump` and `ride_horse_full_jump` (held 2, 5, 10, 11, 15, 30 and 40 ticks sent
/// 10, 40, 90, 100, 84, 81 and 80).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct JumpCharge {
    ticks: i32,
    scale: f32,
    was_jumping: bool,
}

impl JumpCharge {
    /// The bar's fill (0 to 1) while charging and during the rest after a jump.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn charging(&self) -> bool {
        self.was_jumping
    }

    /// One rider tick. Returns the percentage to send when the key was just let go.
    ///
    /// While the mount cannot jump (a camel resting from its dash, or not yet saddled on the
    /// client) the charge is held at its post-release state: the count stays at -10, the bar
    /// at 0, nothing is sent, and a key pressed in that time still counts as held. The tick
    /// the rest ends the count starts from -10 and rises by two (the rest and the held
    /// charge both count): a key held through the end of the rest charges -0.8, -0.6, ... 0.0,
    /// 0.1 ..., a key released at the first free tick sends 0, one released a tick later -80
    /// (`1.21.11-ride-camel`: `ride_camel_cd3`, `cd4`, `cd5`, `cd7`, `hold`, `taps`, `tap1`,
    /// `edge`, the jump bar every tick).
    pub fn tick(&mut self, jump_held: bool, can_jump: bool) -> Option<i32> {
        if !can_jump {
            self.ticks = -10;
            self.scale = 0.0;
            self.was_jumping = jump_held;
            return None;
        }
        let mut sent = None;
        if self.ticks < 0 {
            self.ticks += 1;
            if self.ticks == 0 {
                self.scale = 0.0;
            }
        }
        if self.was_jumping && !jump_held {
            self.ticks = -10;
            sent = Some((self.scale * 100.0).floor() as i32);
        } else if !self.was_jumping && jump_held {
            self.ticks = 0;
            self.scale = 0.0;
        } else if self.was_jumping {
            self.ticks += 1;
            self.scale = if self.ticks < 10 {
                self.ticks as f32 * 0.1
            } else {
                0.8 + 2.0 / (self.ticks - 9) as f32 * 0.1
            };
        }
        self.was_jumping = jump_held;
        sent
    }
}

/// The keys a rider's mount reads: the 0.98 scaling and the square-movement correction a walking
/// player gets, from the keys held.
pub fn rider_keys(input: Input) -> RiderKeys {
    let (forward, strafe) = crate::player::move_impulses(input);
    RiderKeys { forward, strafe }
}
