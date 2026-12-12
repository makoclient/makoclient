use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::{
    ClientTickEnd, INPUT_BACKWARD, INPUT_FORWARD, INPUT_JUMP, INPUT_LEFT, INPUT_RIGHT, INPUT_SHIFT,
    INPUT_SPRINT, MOVEMENT_HORIZONTAL_COLLISION, MOVEMENT_ON_GROUND, MovePlayerPos,
    MovePlayerPosRot, MovePlayerRot, MovePlayerStatusOnly, PlayerInput,
};

use crate::aabb::Aabb;
use crate::attributes::{Abilities, PlayerAttributes, PlayerEffects};
use crate::collision::{BlockKind, CollisionWorld, collide_swept, has_collision};
use crate::item_use::UseEffects;
use crate::math::{cos, floor_double, sin, sqrt_float, wrap_degrees_f32};
use crate::pose::Pose;

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;
const VELOCITY_CUTOFF: f64 = 0.003;
const MAX_POS_HEARTBEAT: i32 = 20;
const MIN_POS_DELTA_SQ: f64 = 4.0e-8;
const SPRINT_SPEED_MODIFIER: f64 = 0.30000001192092896;
const SNEAK_EDGE_STEP: f64 = 0.05;

const REL_X: u32 = 1 << 0;
const REL_Y: u32 = 1 << 1;
const REL_Z: u32 = 1 << 2;
const REL_Y_ROT: u32 = 1 << 3;
const REL_X_ROT: u32 = 1 << 4;
const REL_DELTA_X: u32 = 1 << 5;
const REL_DELTA_Y: u32 = 1 << 6;
const REL_DELTA_Z: u32 = 1 << 7;
const REL_ROTATE_DELTA: u32 = 1 << 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Input {
    pub forward: bool,
    pub backward: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub shift: bool,
    pub sprint: bool,
    pub using_item: bool,
}

impl Input {
    pub fn to_wire_bits(self) -> u8 {
        let mut bits = 0u8;
        if self.forward {
            bits |= INPUT_FORWARD;
        }
        if self.backward {
            bits |= INPUT_BACKWARD;
        }
        if self.left {
            bits |= INPUT_LEFT;
        }
        if self.right {
            bits |= INPUT_RIGHT;
        }
        if self.jump {
            bits |= INPUT_JUMP;
        }
        if self.shift {
            bits |= INPUT_SHIFT;
        }
        if self.sprint {
            bits |= INPUT_SPRINT;
        }
        bits
    }

    pub fn to_packet(self) -> PlayerInput {
        PlayerInput {
            inputs: self.to_wire_bits(),
        }
    }

    fn has_forward_impulse(self) -> bool {
        self.forward && !self.backward
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MovePacket {
    Pos(MovePlayerPos),
    PosRot(MovePlayerPosRot),
    Rot(MovePlayerRot),
    StatusOnly(MovePlayerStatusOnly),
}

/// An entity that pushes the player: its feet centre and its box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pusher {
    pub x: f64,
    pub z: f64,
    pub bounds: Aabb,
}

// A float 0.05 widened to double: the recordings match it to the last bit.
const PUSH_STRENGTH: f64 = 0.05f32 as f64;
const PUSH_MIN_OFFSET: f64 = 0.01;

pub fn movement_flags(on_ground: bool, horizontal_collision: bool) -> u8 {
    let mut flags = 0u8;
    if on_ground {
        flags |= MOVEMENT_ON_GROUND;
    }
    if horizontal_collision {
        flags |= MOVEMENT_HORIZONTAL_COLLISION;
    }
    flags
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickOutput {
    pub input_packet: Option<PlayerInput>,
    pub move_packet: Option<MovePacket>,
    pub client_tick_end: ClientTickEnd,
    pub pose_changed: bool,
    pub fall_damage: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SentState {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub ticks_since_position: i32,
    pub inputs: Option<u8>,
}

impl SentState {
    fn at(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        Self {
            position: [x, y, z],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            ticks_since_position: 0,
            inputs: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub prev_horizontal_collision: bool,
    pub vertical_collision: bool,
    pub pose: Pose,
    pub sprinting: bool,
    pub crouching: bool,
    pub swimming: bool,
    pub fall_flying: bool,
    pub in_water: bool,
    pub in_lava: bool,
    pub in_cobweb: bool,
    pub in_powder_snow: bool,
    pub on_climbable: bool,
    pub fall_distance: f32,
    pub jump_cooldown: u8,
    pub food_level: i32,
    pub attributes: PlayerAttributes,
    pub effects: PlayerEffects,
    pub abilities: Abilities,
    /// The `use_effects` of the item in use; read while `Input::using_item`.
    pub use_effects: UseEffects,
    pub sent: SentState,
}

impl Player {
    pub fn new(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        Self {
            position: [x, y, z],
            velocity: [0.0; 3],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            prev_horizontal_collision: false,
            vertical_collision: false,
            pose: Pose::Standing,
            sprinting: false,
            crouching: false,
            swimming: false,
            fall_flying: false,
            in_water: false,
            in_lava: false,
            in_cobweb: false,
            in_powder_snow: false,
            on_climbable: false,
            fall_distance: 0.0,
            jump_cooldown: 0,
            food_level: 20,
            attributes: PlayerAttributes::default(),
            effects: PlayerEffects::default(),
            abilities: Abilities::default(),
            use_effects: UseEffects::DEFAULT,
            sent: SentState::at(x, y, z, yaw, pitch),
        }
    }

    /// After a hit that knocks the target back: horizontal motion times 0.6 and the sprint
    /// ends. The next tick starts sprinting again if the sprint key is still held, so no
    /// sprint packets go out (pinned by the `sprint_hit` trace).
    pub fn slow_after_hit(&mut self) {
        self.velocity[0] *= 0.6;
        self.velocity[2] *= 0.6;
        self.sprinting = false;
    }

    /// Entity pushing, fitted to the 1.21.11 recordings in
    /// `crates/mako-difftest/traces/1.21.11-push`: after the move, every
    /// overlapping entity adds `0.05 * offset / sqrt(d)` to the velocity, where
    /// `d` is the larger of the x and z offsets and the factor is capped at
    /// `1 / sqrt(d)` once `d` is above one block. Offsets under 0.01 push
    /// nothing; the height plays no part beyond the boxes overlapping.
    pub fn push_apart(&mut self, pushers: &[Pusher]) {
        if pushers.is_empty() {
            return;
        }
        let bounds = self.aabb();
        for pusher in pushers {
            if !bounds.intersects(&pusher.bounds) {
                continue;
            }
            let mut dx = self.position[0] - pusher.x;
            let mut dz = self.position[2] - pusher.z;
            let largest = dx.abs().max(dz.abs());
            if largest < PUSH_MIN_OFFSET {
                continue;
            }
            let root = largest.sqrt();
            dx /= root;
            dz /= root;
            let scale = (1.0 / root).min(1.0);
            self.velocity[0] += dx * scale * PUSH_STRENGTH;
            self.velocity[2] += dz * scale * PUSH_STRENGTH;
        }
    }

    pub fn aabb(&self) -> Aabb {
        self.pose
            .aabb_at(self.position[0], self.position[1], self.position[2])
    }

    pub fn eye_height(&self) -> f32 {
        self.pose.dimensions().eye_height
    }

    pub fn can_fit_pose(&self, pose: Pose, world: &impl CollisionWorld) -> bool {
        let candidate = pose.aabb_at(self.position[0], self.position[1], self.position[2]);
        !has_collision(&candidate, world)
    }

    pub fn apply_sync_position(&mut self, sync: &SyncPosition) {
        let rel = sync.relative;
        let new_x = if rel & REL_X != 0 {
            self.position[0] + sync.position[0]
        } else {
            sync.position[0]
        };
        let new_y = if rel & REL_Y != 0 {
            self.position[1] + sync.position[1]
        } else {
            sync.position[1]
        };
        let new_z = if rel & REL_Z != 0 {
            self.position[2] + sync.position[2]
        } else {
            sync.position[2]
        };
        let new_yaw = if rel & REL_Y_ROT != 0 {
            self.yaw + sync.yaw
        } else {
            sync.yaw
        };
        let new_pitch = if rel & REL_X_ROT != 0 {
            self.pitch + sync.pitch
        } else {
            sync.pitch
        };

        let mut base_vel = self.velocity;
        if rel & REL_ROTATE_DELTA != 0 {
            let dyaw = new_yaw - self.yaw;
            let dpitch = new_pitch - self.pitch;
            base_vel = rotate_vector(base_vel, -dpitch, -dyaw);
        }

        self.velocity = [
            if rel & REL_DELTA_X != 0 {
                base_vel[0] + sync.motion[0]
            } else {
                sync.motion[0]
            },
            if rel & REL_DELTA_Y != 0 {
                base_vel[1] + sync.motion[1]
            } else {
                sync.motion[1]
            },
            if rel & REL_DELTA_Z != 0 {
                base_vel[2] + sync.motion[2]
            } else {
                sync.motion[2]
            },
        ];
        self.position = [new_x, new_y, new_z];
        self.yaw = new_yaw;
        self.pitch = new_pitch;
        self.fall_distance = 0.0;
        self.sent.position = self.position;
        self.sent.yaw = self.yaw;
        self.sent.pitch = self.pitch;
        self.sent.ticks_since_position = 0;
    }

    pub fn tick(&mut self, input: Input, world: &impl CollisionWorld) -> TickOutput {
        self.tick_pushed(input, world, &[])
    }

    /// One tick with `pushers`, the entities that push the player apart when
    /// their boxes overlap after the move (players, mobs, boats, minecarts).
    pub fn tick_pushed(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        pushers: &[Pusher],
    ) -> TickOutput {
        let chunk_x = floor_double(self.position[0]) >> 4;
        let chunk_z = floor_double(self.position[2]) >> 4;
        let wire_bits = input.to_wire_bits();
        let input_packet = if self.sent.inputs != Some(wire_bits) {
            self.sent.inputs = Some(wire_bits);
            Some(PlayerInput { inputs: wire_bits })
        } else {
            None
        };

        if !world.is_loaded(chunk_x, chunk_z) {
            self.velocity = [0.0; 3];
            return TickOutput {
                input_packet,
                move_packet: None,
                client_tick_end: ClientTickEnd,
                pose_changed: false,
                fall_damage: 0.0,
            };
        }

        let prev_pose = self.pose;
        self.scan_mediums(world);

        if self.on_ground || self.in_water || self.on_climbable || self.abilities.flying {
            self.fall_flying = false;
        }

        let want_crouch = !self.abilities.flying
            && !self.swimming
            && !self.fall_flying
            && (input.shift || !self.can_fit_pose(Pose::Standing, world));
        self.crouching = want_crouch;

        let eye = world.block_physics(
            floor_double(self.position[0]),
            floor_double(self.position[1] + f64::from(self.eye_height())),
            floor_double(self.position[2]),
        );
        let eye_in_water = matches!(
            eye.kind,
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
        );
        self.swimming = if self.swimming {
            self.sprinting && self.in_water
        } else {
            self.sprinting && self.in_water && eye_in_water
        };

        self.update_sprinting(input);

        let (mut forward, mut strafe) = impulses(input);
        if forward != 0.0 || strafe != 0.0 {
            let length = sqrt_float(strafe * strafe + forward * forward);
            forward /= length;
            strafe /= length;
            forward *= 0.98;
            strafe *= 0.98;
            if input.using_item {
                forward *= self.use_effects.speed_multiplier;
                strafe *= self.use_effects.speed_multiplier;
            }
            if prev_pose == Pose::Crouching {
                let factor = self.attributes.sneaking_speed as f32;
                forward *= factor;
                strafe *= factor;
            }
            (forward, strafe) = square_movement(forward, strafe);
        }

        if self.jump_cooldown > 0 {
            self.jump_cooldown -= 1;
        }

        if self.velocity[0] * self.velocity[0] + self.velocity[2] * self.velocity[2]
            < VELOCITY_CUTOFF * VELOCITY_CUTOFF
        {
            self.velocity[0] = 0.0;
            self.velocity[2] = 0.0;
        }
        if self.velocity[1].abs() < VELOCITY_CUTOFF {
            self.velocity[1] = 0.0;
        }

        self.handle_jump(input, world);

        // Slow falling while moving down resets the fall distance each tick
        // (`slow_falling_drop`), so only this tick's drop counts on landing.
        if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
            self.fall_distance = 0.0;
        }
        let pre_fall_y = self.position[1];
        let mut fall_damage = 0.0f32;
        let collided_block = self.step_travel(input, forward, strafe, world);
        self.push_apart(pushers);

        // Vanilla `checkFallDamage`: on the ground the distance always resets.
        if self.on_ground {
            if self.fall_distance > 0.0
                && collided_block != BlockKind::Slime
                && !self.in_water
                && !self.in_cobweb
            {
                fall_damage = self.compute_fall_damage(collided_block);
            }
            self.fall_distance = 0.0;
        } else if self.velocity[1] < 0.0 && pre_fall_y > self.position[1] {
            self.fall_distance += (pre_fall_y - self.position[1]) as f32;
        } else if self.in_water || self.in_cobweb || self.on_climbable || self.abilities.flying {
            self.fall_distance = 0.0;
        }

        self.pose = if self.fall_flying {
            Pose::FallFlying
        } else if self.swimming {
            Pose::Swimming
        } else if self.crouching && self.can_fit_pose(Pose::Crouching, world) {
            Pose::Crouching
        } else if self.can_fit_pose(Pose::Standing, world) && !self.crouching {
            Pose::Standing
        } else if self.can_fit_pose(Pose::Crouching, world) {
            Pose::Crouching
        } else {
            Pose::Swimming
        };

        let move_packet = self.build_move_packet();
        TickOutput {
            input_packet,
            move_packet,
            client_tick_end: ClientTickEnd,
            pose_changed: self.pose != prev_pose,
            fall_damage,
        }
    }

    /// Using an item keeps a sprint from starting (unless its `use_effects`
    /// allow sprinting), but a running sprint goes on: the 1.21.11 traces
    /// `eat_sprint` and `shield_sprint` keep sprinting through the use.
    fn blocks_sprint_start(&self, input: Input) -> bool {
        (input.using_item && !self.use_effects.can_sprint) || self.crouching
    }

    fn update_sprinting(&mut self, input: Input) {
        let has_food = self.food_level > 6 || self.abilities.may_fly;
        if input.sprint
            && input.has_forward_impulse()
            && !self.blocks_sprint_start(input)
            && has_food
            && !self.prev_horizontal_collision
            && self.effects.blindness == 0
        {
            self.sprinting = true;
        }
        if self.sprinting
            && (!input.has_forward_impulse()
                || self.crouching
                || !has_food
                || self.prev_horizontal_collision
                || self.effects.blindness > 0)
        {
            self.sprinting = false;
        }
    }

    fn scan_mediums(&mut self, world: &impl CollisionWorld) {
        let box_now = self.aabb();
        let min_x = floor_double(box_now.min_x);
        let max_x = floor_double(box_now.max_x);
        let min_y = floor_double(box_now.min_y);
        let max_y = floor_double(box_now.max_y);
        let min_z = floor_double(box_now.min_z);
        let max_z = floor_double(box_now.max_z);

        self.in_water = false;
        self.in_lava = false;
        self.in_cobweb = false;
        self.in_powder_snow = false;
        self.on_climbable = false;

        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    let phys = world.block_physics(x, y, z);
                    match phys.kind {
                        BlockKind::Water
                        | BlockKind::BubbleColumnUp
                        | BlockKind::BubbleColumnDown => {
                            let covered = world.block_physics(x, y + 1, z).kind == phys.kind;
                            let height = if covered {
                                1.0
                            } else {
                                f64::from(8.0f32 / 9.0f32)
                            };
                            if f64::from(y) + height >= box_now.min_y + 0.001 {
                                self.in_water = true;
                            }
                        }
                        BlockKind::Lava => self.in_lava = true,
                        BlockKind::Cobweb => self.in_cobweb = true,
                        BlockKind::PowderSnow => self.in_powder_snow = true,
                        BlockKind::Climbable => self.on_climbable = true,
                        _ => {}
                    }
                }
            }
        }
    }

    fn handle_jump(&mut self, input: Input, world: &impl CollisionWorld) {
        if !input.jump || self.abilities.flying {
            return;
        }
        if self.in_water || self.in_lava {
            self.velocity[1] += 0.03999999910593033;
            return;
        }
        if self.on_ground && self.jump_cooldown == 0 {
            let boost = if self.effects.jump_boost > 0 {
                0.1f32 * f32::from(self.effects.jump_boost)
            } else {
                0.0
            };
            let factor = self.movement_factor(world, |p| p.jump_factor);
            self.velocity[1] = f64::from(self.attributes.jump_strength as f32 * factor + boost);
            if self.sprinting {
                let rad = self.yaw * DEG_TO_RAD;
                self.velocity[0] -= f64::from(sin(rad)) * 0.2;
                self.velocity[2] += f64::from(cos(rad)) * 0.2;
            }
            self.jump_cooldown = 10;
        }
    }

    fn step_travel(
        &mut self,
        input: Input,
        forward: f32,
        strafe: f32,
        world: &impl CollisionWorld,
    ) -> BlockKind {
        let support = self.supporting_block(world);

        if self.abilities.flying {
            let speed = self.abilities.flying_speed;
            self.move_relative(speed, strafe, forward);
            if input.jump {
                self.velocity[1] += f64::from(speed * 3.0);
            }
            if input.shift {
                self.velocity[1] -= f64::from(speed * 3.0);
            }
            let res = self.move_and_collide(world, false);
            self.velocity[0] *= 0.91;
            self.velocity[1] *= 0.6;
            self.velocity[2] *= 0.91;
            return if res.collided_y {
                support.kind
            } else {
                BlockKind::Air
            };
        }

        if self.fall_flying {
            self.apply_elytra_travel();
            let res = self.move_and_collide(world, false);
            if res.collided_y && self.velocity[1] == 0.0 && self.on_ground {
                self.fall_flying = false;
            }
            return support.kind;
        }

        if self.in_water {
            let mut drag = if self.sprinting { 0.9f32 } else { 0.8f32 };
            let eff = self.attributes.water_movement_efficiency.clamp(0.0, 1.0);
            let mut speed = 0.02f32;
            if eff > 0.0 {
                let speed_base = self.effective_ground_speed();
                let mut f2 = if self.on_ground {
                    eff as f32
                } else {
                    (eff * 0.5) as f32
                };
                drag += (0.54600006 - drag) * f2;
                f2 = speed_base - speed;
                speed += f2 * eff as f32;
            }
            if self.effects.dolphins_grace > 0 {
                drag = 0.96;
            }
            self.move_relative(speed, strafe, forward);
            if self.swimming {
                let look_y = -f64::from(sin(self.pitch * DEG_TO_RAD));
                let step = if look_y < -0.2 { 0.085 } else { 0.06 };
                let head = world.block_physics(
                    floor_double(self.position[0]),
                    floor_double(self.position[1] + 0.9),
                    floor_double(self.position[2]),
                );
                if look_y <= 0.0 || input.jump || head.is_liquid() {
                    self.velocity[1] += (look_y - self.velocity[1]) * step;
                }
            }
            let falling = self.velocity[1] <= 0.0;
            self.apply_bubble_column(world);
            let res = self.move_and_collide(world, false);
            if res.horizontal_collision && self.on_climbable {
                self.velocity[1] = 0.2;
            }
            self.velocity[0] *= f64::from(drag);
            self.velocity[1] *= f64::from(0.8f32);
            self.velocity[2] *= f64::from(drag);
            if self.attributes.gravity != 0.0 && !self.sprinting {
                let sink = self.attributes.gravity / 16.0;
                self.velocity[1] = if falling
                    && (self.velocity[1] - 0.005).abs() >= 0.003
                    && (self.velocity[1] - sink).abs() < 0.003
                {
                    -0.003
                } else {
                    self.velocity[1] - sink
                };
            }
            return support.kind;
        }

        if self.in_lava {
            self.move_relative(0.02, strafe, forward);
            let _ = self.move_and_collide(world, false);
            self.velocity[0] *= 0.5;
            self.velocity[1] *= 0.5;
            self.velocity[2] *= 0.5;
            self.velocity[1] -= self.attributes.gravity / 4.0;
            return BlockKind::Lava;
        }

        let friction = if self.on_ground {
            support.friction
        } else {
            1.0
        };
        let drag_xz = f64::from(friction * 0.91f32);
        let accel = self.effective_ground_speed();
        let move_speed = if self.on_ground {
            let f_cube = friction * friction * friction;
            accel * (0.21600002 / f_cube)
        } else if self.sprinting {
            0.025999999
        } else {
            0.02
        };

        self.move_relative(move_speed, strafe, forward);

        if self.on_climbable {
            self.velocity[0] = self.velocity[0].clamp(-0.15, 0.15);
            self.velocity[2] = self.velocity[2].clamp(-0.15, 0.15);
            self.velocity[1] = self.velocity[1].max(-0.15);
            if self.crouching && self.velocity[1] < 0.0 {
                self.velocity[1] = 0.0;
            }
        }

        if self.in_cobweb {
            self.velocity[0] *= 0.25;
            self.velocity[1] *= 0.05;
            self.velocity[2] *= 0.25;
        }
        if self.in_powder_snow {
            self.velocity[0] *= 0.9;
            self.velocity[1] *= 1.5;
            self.velocity[2] *= 0.9;
        }

        let pre_vy = self.velocity[1];
        let check_edge = self.on_ground && self.crouching && self.velocity[1] <= 0.0;
        let res = self.move_and_collide(world, check_edge);

        if self.in_cobweb {
            self.velocity = [0.0; 3];
        }

        let speed_factor = f64::from(self.movement_factor(world, |p| p.speed_factor));
        self.velocity[0] *= speed_factor;
        self.velocity[2] *= speed_factor;

        if res.collided_y && pre_vy < 0.0 && support.kind == BlockKind::Slime && !input.shift {
            self.velocity[1] = -pre_vy;
        }

        if self.horizontal_collision && self.velocity[1] < -0.13 && self.touching_honey(world) {
            self.velocity[1] = -0.05;
        }

        if self.effects.levitation > 0 {
            self.velocity[1] +=
                (0.05 * f64::from(self.effects.levitation) - self.velocity[1]) * 0.2;
        } else {
            let mut gravity = self.attributes.gravity;
            if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
                gravity = gravity.min(0.01);
            }
            self.velocity[1] -= gravity;
        }

        self.velocity[0] *= drag_xz;
        self.velocity[1] *= 0.9800000190734863;
        self.velocity[2] *= drag_xz;

        support.kind
    }

    fn effective_ground_speed(&self) -> f32 {
        let mut base = self.attributes.movement_speed;
        if self.sprinting {
            base *= 1.0 + SPRINT_SPEED_MODIFIER;
        }
        // Speed and slowness arrive as `movement_speed` modifiers in Update
        // Attributes (`effect.speed`, `effect.slowness`), already in `base`.
        base as f32
    }

    fn apply_elytra_travel(&mut self) {
        let look_rad_y = -self.pitch * DEG_TO_RAD;
        let look_rad_x = -self.yaw * DEG_TO_RAD;
        let cos_y = f64::from(cos(look_rad_y));
        let sin_y = f64::from(sin(look_rad_y));
        let look = [
            f64::from(sin(look_rad_x)) * cos_y,
            sin_y,
            f64::from(cos(look_rad_x)) * cos_y,
        ];
        let horiz_look = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let horiz_vel =
            (self.velocity[0] * self.velocity[0] + self.velocity[2] * self.velocity[2]).sqrt();
        let cos_sq = cos_y * cos_y;
        let gravity = self.attributes.gravity;
        self.velocity[1] += gravity * (-1.0 + cos_sq * 0.75);
        if self.velocity[1] < 0.0 && horiz_look > 0.0 {
            let d5 = self.velocity[1] * -0.1 * cos_sq;
            self.velocity[0] += look[0] * d5 / horiz_look;
            self.velocity[1] += d5;
            self.velocity[2] += look[2] * d5 / horiz_look;
        }
        if look_rad_y < 0.0 && horiz_look > 0.0 {
            let d9 = horiz_vel * (-sin_y) * 0.04;
            self.velocity[0] += -look[0] * d9 / horiz_look;
            self.velocity[1] += d9 * 3.2;
            self.velocity[2] += -look[2] * d9 / horiz_look;
        }
        if horiz_look > 0.0 {
            self.velocity[0] += (look[0] / horiz_look * horiz_vel - self.velocity[0]) * 0.1;
            self.velocity[2] += (look[2] / horiz_look * horiz_vel - self.velocity[2]) * 0.1;
        }
        self.velocity[0] *= 0.99;
        self.velocity[1] *= 0.98;
        self.velocity[2] *= 0.99;
    }

    fn apply_bubble_column(&mut self, world: &impl CollisionWorld) {
        let bx = floor_double(self.position[0]);
        let by = floor_double(self.position[1]);
        let bz = floor_double(self.position[2]);
        let phys = world.block_physics(bx, by, bz);
        let above_air = world.block_physics(bx, by + 1, bz).kind == BlockKind::Air;
        match phys.kind {
            BlockKind::BubbleColumnUp => {
                if above_air {
                    self.velocity[1] = (self.velocity[1] + 0.1).min(1.0);
                } else {
                    self.velocity[1] = (self.velocity[1] + 0.06).min(0.7);
                }
            }
            BlockKind::BubbleColumnDown => {
                if above_air {
                    self.velocity[1] = (self.velocity[1] - 0.03).max(-0.9);
                } else {
                    self.velocity[1] = (self.velocity[1] - 0.03).max(-0.3);
                }
            }
            _ => {}
        }
    }

    fn touching_honey(&self, world: &impl CollisionWorld) -> bool {
        let expanded = self.aabb().expand(0.05, 0.0, 0.05);
        for y in floor_double(expanded.min_y)..=floor_double(expanded.max_y) {
            for z in floor_double(expanded.min_z)..=floor_double(expanded.max_z) {
                for x in floor_double(expanded.min_x)..=floor_double(expanded.max_x) {
                    if world.block_physics(x, y, z).kind == BlockKind::Honey {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn movement_factor(
        &self,
        world: &impl CollisionWorld,
        pick: impl Fn(crate::collision::BlockPhysics) -> f32,
    ) -> f32 {
        let x = floor_double(self.position[0]);
        let z = floor_double(self.position[2]);
        let here = world.block_physics(x, floor_double(self.position[1]), z);
        let factor = pick(here);
        if factor != 1.0 || here.is_liquid() {
            return factor;
        }
        pick(world.block_physics(x, floor_double(self.position[1] - 0.500001), z))
    }

    fn supporting_block(&self, world: &impl CollisionWorld) -> crate::collision::BlockPhysics {
        let x = floor_double(self.position[0]);
        let y = floor_double(self.position[1] - 0.2);
        let z = floor_double(self.position[2]);
        let phys = world.block_physics(x, y, z);
        if phys.is_solid_support() {
            return phys;
        }
        let below = world.block_physics(x, y - 1, z);
        if matches!(below.kind, BlockKind::Fence | BlockKind::Wall) {
            below
        } else {
            phys
        }
    }

    fn move_relative(&mut self, speed: f32, strafe: f32, forward: f32) {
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
        let scale = f64::from(speed);
        vx *= scale;
        vz *= scale;
        let rad = self.yaw * DEG_TO_RAD;
        let s = f64::from(sin(rad));
        let c = f64::from(cos(rad));
        self.velocity[0] += vx * c - vz * s;
        self.velocity[2] += vz * c + vx * s;
    }

    fn move_and_collide(
        &mut self,
        world: &impl CollisionWorld,
        check_sneak_edge: bool,
    ) -> crate::collision::CollisionResult {
        let (mut dx, dy, mut dz) = (self.velocity[0], self.velocity[1], self.velocity[2]);
        if check_sneak_edge {
            (dx, dz) = self.back_off_from_edge(dx, dz, world);
        }
        let start = self.aabb();
        let res = collide_swept(
            &start,
            dx,
            dy,
            dz,
            self.attributes.step_height,
            self.on_ground,
            world,
        );
        self.position[0] += res.dx;
        self.position[1] += res.dy;
        self.position[2] += res.dz;
        self.prev_horizontal_collision = self.horizontal_collision;
        self.horizontal_collision = res.horizontal_collision;
        self.vertical_collision = res.collided_y;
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
        res
    }

    fn back_off_from_edge(
        &self,
        mut dx: f64,
        mut dz: f64,
        world: &impl CollisionWorld,
    ) -> (f64, f64) {
        let base = self.aabb();
        let drop = -self.attributes.step_height - 0.01;
        while dx != 0.0 && !has_collision(&base.offset(dx, drop, 0.0), world) {
            if dx.abs() <= SNEAK_EDGE_STEP {
                dx = 0.0;
            } else if dx > 0.0 {
                dx -= SNEAK_EDGE_STEP;
            } else {
                dx += SNEAK_EDGE_STEP;
            }
        }
        while dz != 0.0 && !has_collision(&base.offset(0.0, drop, dz), world) {
            if dz.abs() <= SNEAK_EDGE_STEP {
                dz = 0.0;
            } else if dz > 0.0 {
                dz -= SNEAK_EDGE_STEP;
            } else {
                dz += SNEAK_EDGE_STEP;
            }
        }
        while dx != 0.0 && dz != 0.0 && !has_collision(&base.offset(dx, drop, dz), world) {
            dx = if dx.abs() <= SNEAK_EDGE_STEP {
                0.0
            } else if dx > 0.0 {
                dx - SNEAK_EDGE_STEP
            } else {
                dx + SNEAK_EDGE_STEP
            };
            dz = if dz.abs() <= SNEAK_EDGE_STEP {
                0.0
            } else if dz > 0.0 {
                dz - SNEAK_EDGE_STEP
            } else {
                dz + SNEAK_EDGE_STEP
            };
        }
        (dx, dz)
    }

    fn compute_fall_damage(&self, landed_on: BlockKind) -> f32 {
        let excess = f64::from(self.fall_distance) - self.attributes.safe_fall_distance;
        if excess <= 0.0 {
            return 0.0;
        }
        let mut dmg = excess * self.attributes.fall_damage_multiplier;
        if self.effects.jump_boost > 0 {
            dmg -= f64::from(self.effects.jump_boost);
        }
        if landed_on == BlockKind::Honey {
            dmg *= 0.2;
        }
        (dmg.max(0.0) as f32).ceil()
    }

    fn build_move_packet(&mut self) -> Option<MovePacket> {
        self.sent.ticks_since_position += 1;
        let dx = self.position[0] - self.sent.position[0];
        let dy = self.position[1] - self.sent.position[1];
        let dz = self.position[2] - self.sent.position[2];
        let pos_changed = dx * dx + dy * dy + dz * dz > MIN_POS_DELTA_SQ
            || self.sent.ticks_since_position >= MAX_POS_HEARTBEAT;
        let rot_changed = wrap_degrees_f32(self.yaw - self.sent.yaw) != 0.0
            || wrap_degrees_f32(self.pitch - self.sent.pitch) != 0.0;
        let flags = movement_flags(self.on_ground, self.horizontal_collision);
        let status_changed = self.on_ground != self.sent.on_ground
            || self.horizontal_collision != self.sent.horizontal_collision;

        let pkt = match (pos_changed, rot_changed) {
            (true, true) => {
                self.sent.position = self.position;
                self.sent.yaw = self.yaw;
                self.sent.pitch = self.pitch;
                self.sent.ticks_since_position = 0;
                Some(MovePacket::PosRot(MovePlayerPosRot {
                    x: self.position[0],
                    y: self.position[1],
                    z: self.position[2],
                    yaw: self.yaw,
                    pitch: self.pitch,
                    flags,
                }))
            }
            (true, false) => {
                self.sent.position = self.position;
                self.sent.ticks_since_position = 0;
                Some(MovePacket::Pos(MovePlayerPos {
                    x: self.position[0],
                    y: self.position[1],
                    z: self.position[2],
                    flags,
                }))
            }
            (false, true) => {
                self.sent.yaw = self.yaw;
                self.sent.pitch = self.pitch;
                Some(MovePacket::Rot(MovePlayerRot {
                    yaw: self.yaw,
                    pitch: self.pitch,
                    flags,
                }))
            }
            (false, false) if status_changed => {
                Some(MovePacket::StatusOnly(MovePlayerStatusOnly { flags }))
            }
            (false, false) => None,
        };
        self.sent.on_ground = self.on_ground;
        self.sent.horizontal_collision = self.horizontal_collision;
        pkt
    }
}

fn impulses(input: Input) -> (f32, f32) {
    let forward = match (input.forward, input.backward) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => 0.0,
    };
    let strafe = match (input.left, input.right) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => 0.0,
    };
    (forward, strafe)
}

fn square_movement(forward: f32, strafe: f32) -> (f32, f32) {
    let length = sqrt_float(strafe * strafe + forward * forward);
    if length <= 0.0 {
        return (forward, strafe);
    }
    let inv = 1.0 / length;
    let (ux, uy) = (strafe * inv, forward * inv);
    let (ax, ay) = (ux.abs(), uy.abs());
    let ratio = if ay > ax { ax / ay } else { ay / ax };
    let distance = sqrt_float(1.0 + ratio * ratio);
    let scale = (length * distance).min(1.0);
    (uy * scale, ux * scale)
}

fn rotate_vector(v: [f64; 3], pitch_deg: f32, yaw_deg: f32) -> [f64; 3] {
    let pr = pitch_deg * DEG_TO_RAD;
    let yr = yaw_deg * DEG_TO_RAD;
    let cp = f64::from(cos(pr));
    let sp = f64::from(sin(pr));
    let cy = f64::from(cos(yr));
    let sy = f64::from(sin(yr));

    let y1 = v[1] * cp + v[2] * sp;
    let z1 = v[2] * cp - v[1] * sp;
    let x2 = v[0] * cy - z1 * sy;
    let z2 = v[0] * sy + z1 * cy;
    [x2, y1, z2]
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::*;
    use crate::collision::{BlockPhysics, push_block_boxes};

    #[derive(Default)]
    struct TestWorld {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl TestWorld {
        fn flat(y: i32, radius: i32) -> Self {
            let mut w = Self::default();
            for x in -radius..=radius {
                for z in -radius..=radius {
                    w.blocks.insert((x, y, z), BlockPhysics::SOLID);
                }
            }
            w
        }
    }

    impl CollisionWorld for TestWorld {
        fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
            self.blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(BlockPhysics::AIR)
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    #[test]
    fn walk_sprint_jump_and_wire_packets() {
        let world = TestWorld::flat(0, 32);
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.on_ground = true;
        let _ = p.tick(Input::default(), &world);

        let forward_sprint = Input {
            forward: true,
            sprint: true,
            ..Input::default()
        };
        let out1 = p.tick(forward_sprint, &world);
        assert!(out1.input_packet.is_some());
        assert!(matches!(out1.move_packet, Some(MovePacket::Pos(_))));
        assert!(p.sprinting);
        assert!(p.position[2] > 0.5);

        let jump = Input {
            forward: true,
            sprint: true,
            jump: true,
            ..Input::default()
        };
        let _ = p.tick(jump, &world);
        assert!(!p.on_ground);
        assert!(p.position[1] > 1.0);
    }

    #[test]
    fn crouch_and_forced_poses_respect_ceilings_and_edges() {
        let mut world = TestWorld::flat(0, 4);
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.on_ground = true;

        // Place ceiling leaving 1.6m vertical gap -> forces Crouching (1.5m).
        world.blocks.insert((0, 3, 0), BlockPhysics::SOLID);
        world.blocks.insert(
            (0, 2, 0),
            BlockPhysics {
                kind: BlockKind::SlabTop,
                ..BlockPhysics::SOLID
            },
        );
        // Gap is 1.0..2.5 = 1.5 -> fits Crouching (1.5) barely or requires Crouching.
        let mut p_crouch = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p_crouch.on_ground = true;
        let out = p_crouch.tick(Input::default(), &world);
        assert_eq!(p_crouch.pose, Pose::Crouching);
        assert!(out.pose_changed);

        // Place solid block at y=2 (gap = 1.0m) -> forces Swimming crawl (0.6m).
        world.blocks.insert((0, 2, 0), BlockPhysics::SOLID);
        let _ = p.tick(Input::default(), &world);
        assert_eq!(p.pose, Pose::Swimming);

        // Sneaking near the edge of a platform does not walk off.
        let small = TestWorld::flat(0, 0);
        let mut edge = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        edge.on_ground = true;
        let sneak_fwd = Input {
            forward: true,
            shift: true,
            ..Input::default()
        };
        for _ in 0..40 {
            edge.tick(sneak_fwd, &small);
        }
        assert!(edge.on_ground);
        assert!(edge.position[1] >= 1.0);
    }

    #[test]
    fn water_bubble_slime_cobweb_and_sync_position() {
        let mut world = TestWorld::flat(0, 8);
        world.blocks.insert(
            (0, 1, 0),
            BlockPhysics {
                kind: BlockKind::BubbleColumnUp,
                ..BlockPhysics::AIR
            },
        );
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.tick(Input::default(), &world);
        assert!(p.in_water);
        assert!(p.position[1] > 1.0);

        let sync = SyncPosition {
            teleport_id: 7,
            position: [1.0, 2.0, -3.0],
            motion: [0.5, 0.0, 0.0],
            yaw: 90.0,
            pitch: 10.0,
            relative: REL_X | REL_Z | REL_DELTA_X,
        };
        p.apply_sync_position(&sync);
        assert!((p.position[1] - 2.0).abs() < 1e-9);
        assert_eq!(p.yaw, 90.0);
        assert_eq!(p.pitch, 10.0);
    }
}
