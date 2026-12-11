use std::marker::PhantomData;

use mako_world::{ColumnPos, World};

use crate::aabb::Aabb;
use crate::attribute::{Attribute, Modifier, OP_MULTIPLY, SPRINT_UUID};
use crate::liquid;
use crate::math::{cos, floor_double, sin, sqrt_float, wrap_degrees};
use crate::rules::{BlockEffect, Ruleset, V189};
use crate::shapes::{self, Kind};

const WALK_SPEED: f32 = 0.1;
const SPEED_IN_AIR: f32 = 0.02;
const SPRINT_MODIFIER: f64 = 0.30000001192092896;
const PUSH_SIDE: f64 = 0.35;
const PUSH_HEIGHT: f64 = 0.5;
const PUSH_SPEED: f32 = 0.1;
const WATER_JUMP: f64 = 0.03999999910593033;
const LIQUID_HOP: f64 = 0.30000001192092896;
const LIQUID_HOP_LIFT: f64 = 0.6000000238418579;
const PI_F32: f32 = std::f32::consts::PI;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Input {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    pub using_item: bool,
}

const EFFECT_JUMP_BOOST: u8 = 8;
const EFFECT_BLINDNESS: u8 = 15;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effects {
    pub jump_boost: i16,
    pub blindness: bool,
}

impl Effects {
    pub fn of(active: &mako_world::Effects) -> Self {
        let level = |id: u8| {
            active
                .get(id)
                .map_or(0, |effect| i16::from(effect.amplifier) + 1)
        };
        Self {
            jump_boost: level(EFFECT_JUMP_BOOST),
            blindness: active.get(EFFECT_BLINDNESS).is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Abilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub allow_flying: bool,
    pub creative_mode: bool,
    pub fly_speed: f32,
    pub walk_speed: f32,
}

impl Default for Abilities {
    fn default() -> Self {
        Self {
            invulnerable: false,
            flying: false,
            allow_flying: false,
            creative_mode: false,
            fly_speed: 0.05,
            walk_speed: WALK_SPEED,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityAction {
    StartSneaking,
    StopSneaking,
    StartSprinting,
    StopSprinting,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MovePacket {
    Ground {
        on_ground: bool,
    },
    Look {
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
    Position {
        x: f64,
        y: f64,
        z: f64,
        on_ground: bool,
    },
    PositionLook {
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SentState {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub ticks_since_position: i32,
    pub sprinting: bool,
    pub sneaking: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickOutput {
    pub steer: Option<crate::ride::Steer>,
    pub horse_jump: Option<i32>,
    pub sprint_action: Option<EntityAction>,
    pub sneak_action: Option<EntityAction>,
    pub abilities: Option<Abilities>,
    pub packet: MovePacket,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ServerGlide {
    target: [f64; 3],
    yaw: f64,
    pitch: f64,
    steps: u8,
}

const GLIDE_STEPS: u8 = 3;

#[derive(Debug, Clone)]
pub struct Player<R: Ruleset = V189> {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub motion_x: f64,
    pub motion_y: f64,
    pub motion_z: f64,
    pub yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
    pub prev_x: f64,
    pub prev_y: f64,
    pub prev_z: f64,
    server_pos: Option<[i32; 3]>,
    server_glide: Option<ServerGlide>,
    pub bb: Aabb,
    pub on_ground: bool,
    pub collided_horizontally: bool,
    pub collided_vertically: bool,
    pub sprinting: bool,
    pub sneaking: bool,
    pub in_water: bool,
    pub fall_distance: f32,
    pub food_level: i32,
    pub effects: Effects,
    pub abilities: Abilities,
    pub spectator: bool,
    pub sensitivity: f32,
    pub movement_speed: Attribute,
    pub horse_jump: crate::ride::HorseJump,
    in_web: bool,
    pub(crate) jump_input: bool,
    fly_toggle_timer: i32,
    send_abilities: bool,
    pub(crate) move_strafe: f32,
    pub(crate) move_forward: f32,
    jump_ticks: i32,
    sprint_toggle_timer: i32,
    jump_movement_factor: f32,
    fly_boost: f32,
    ai_move_speed: f32,
    last_x: f64,
    last_y: f64,
    last_z: f64,
    last_yaw: f32,
    last_pitch: f32,
    position_update_ticks: i32,
    server_sprint: bool,
    server_sneak: bool,
    boxes: Vec<Aabb>,
    scratch: Vec<Aabb>,
    pub move_entry_motion: [f64; 3],
    pub move_step_motion: [f64; 3],
    rules: PhantomData<R>,
}

fn collect<R: Ruleset>(world: &World, bb: &Aabb, out: &mut Vec<Aabb>) {
    out.clear();
    let i = floor_double(bb.min_x);
    let j = floor_double(bb.max_x + 1.0);
    let k = floor_double(bb.min_y);
    let l = floor_double(bb.max_y + 1.0);
    let i1 = floor_double(bb.min_z);
    let j1 = floor_double(bb.max_z + 1.0);
    for x in i..j {
        for z in i1..j1 {
            for y in (k - 1)..l {
                let state = world.block(x, y, z);
                if !state.is_air() {
                    R::collision_boxes(world, x, y, z, state, bb, out);
                }
            }
        }
    }
}

fn blocked<R: Ruleset>(world: &World, bb: &Aabb, scratch: &mut Vec<Aabb>) -> bool {
    collect::<R>(world, bb, scratch);
    !scratch.is_empty()
}

fn edge_step(v: &mut f64, limit: f64) {
    if *v < limit && *v >= -limit {
        *v = 0.0;
    } else if *v > 0.0 {
        *v -= limit;
    } else {
        *v += limit;
    }
}

impl<R: Ruleset> Player<R> {
    pub fn with_rules(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        let mut p = Self {
            x,
            y,
            z,
            motion_x: 0.0,
            motion_y: 0.0,
            motion_z: 0.0,
            yaw,
            head_yaw: yaw,
            pitch,
            prev_x: x,
            prev_y: y,
            prev_z: z,
            bb: Aabb::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            on_ground: false,
            collided_horizontally: false,
            collided_vertically: false,
            sprinting: false,
            sneaking: false,
            in_water: false,
            fall_distance: 0.0,
            food_level: 20,
            effects: Effects::default(),
            abilities: Abilities::default(),
            spectator: false,
            sensitivity: 0.5,
            movement_speed: Attribute::movement_speed(),
            in_web: false,
            jump_input: false,
            horse_jump: crate::ride::HorseJump::default(),
            fly_toggle_timer: 0,
            send_abilities: false,
            move_strafe: 0.0,
            move_forward: 0.0,
            jump_ticks: 0,
            server_pos: None,
            server_glide: None,
            sprint_toggle_timer: 0,
            jump_movement_factor: SPEED_IN_AIR,
            fly_boost: 1.0,
            ai_move_speed: WALK_SPEED,
            last_x: 0.0,
            last_y: 0.0,
            last_z: 0.0,
            last_yaw: 0.0,
            last_pitch: 0.0,
            position_update_ticks: 0,
            server_sprint: false,
            server_sneak: false,
            boxes: Vec::new(),
            scratch: Vec::new(),
            move_entry_motion: [0.0; 3],
            move_step_motion: [0.0; 3],
            rules: PhantomData,
        };
        p.set_position(x, y, z);
        p
    }

    pub fn respawned(&self) -> Self {
        let mut p = Self::with_rules(0.0, 0.0, 0.0, 0.0, 0.0);
        p.sensitivity = self.sensitivity;
        p.sprinting = self.sprinting;
        p
    }

    /// Entity Teleport for the player's own entity id: like the real 1.8.9 client, the player
    /// glides to the new position and rotation over three ticks while it keeps moving.
    pub fn server_teleport(&mut self, pos: [i32; 3], yaw: i8, pitch: i8) {
        self.server_pos = Some(pos);
        let mut target = pos.map(|v| f64::from(v) / 32.0);
        if (self.x - target[0]).abs() < 0.03125
            && (self.y - target[1]).abs() < 0.015625
            && (self.z - target[2]).abs() < 0.03125
        {
            target = [self.x, self.y, self.z];
        }
        self.server_glide = Some(ServerGlide {
            target,
            yaw: f64::from((i32::from(yaw) * 360) as f32 / 256.0),
            pitch: f64::from((i32::from(pitch) * 360) as f32 / 256.0),
            steps: GLIDE_STEPS,
        });
    }

    /// Entity Relative Move for the player's own entity id: the delta adds to the last
    /// position the server sent for this entity, then the player glides there.
    pub fn server_move_relative(&mut self, delta: [i8; 3]) {
        let base = self.server_pos.unwrap_or([
            floor_double(self.x * 32.0),
            floor_double(self.y * 32.0),
            floor_double(self.z * 32.0),
        ]);
        let pos = [0, 1, 2].map(|i| base[i].wrapping_add(i32::from(delta[i])));
        self.server_pos = Some(pos);
        self.server_glide = Some(ServerGlide {
            target: pos.map(|v| f64::from(v) / 32.0),
            yaw: f64::from(self.yaw),
            pitch: f64::from(self.pitch),
            steps: GLIDE_STEPS,
        });
    }

    fn glide_step(&mut self) {
        let Some(glide) = self.server_glide.as_mut() else {
            return;
        };
        let steps = f64::from(glide.steps);
        let x = self.x + (glide.target[0] - self.x) / steps;
        let y = self.y + (glide.target[1] - self.y) / steps;
        let z = self.z + (glide.target[2] - self.z) / steps;
        let yaw =
            (f64::from(self.yaw) + wrap_degrees(glide.yaw - f64::from(self.yaw)) / steps) as f32;
        let pitch = (f64::from(self.pitch) + (glide.pitch - f64::from(self.pitch)) / steps) as f32;
        glide.steps -= 1;
        if glide.steps == 0 {
            self.server_glide = None;
        }
        self.set_position(x, y, z);
        self.yaw = yaw % 360.0;
        self.pitch = pitch % 360.0;
    }

    pub fn set_position(&mut self, x: f64, y: f64, z: f64) {
        let half = f64::from(R::WIDTH / 2.0f32);
        let height = f64::from(R::HEIGHT);
        self.x = x;
        self.y = y;
        self.z = z;
        self.bb = Aabb::new(x - half, y, z - half, x + half, y + height, z + half);
    }

    pub fn set_rotation(&mut self, yaw: f32, pitch: f32) {
        self.yaw = yaw;
        self.pitch = pitch;
    }

    pub fn turn(&mut self, delta_x: f64, delta_y: f64) {
        let scale = crate::cinematic::mouse_scale(self.sensitivity);
        self.turn_scaled(delta_x as f32 * scale, delta_y as f32 * scale);
    }

    pub fn turn_scaled(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (f64::from(self.yaw) + f64::from(yaw) * 0.15) as f32;
        self.pitch = (f64::from(self.pitch) - f64::from(pitch) * 0.15) as f32;
        self.pitch = self.pitch.clamp(-90.0, 90.0);
    }

    pub fn jump_movement_factor(&self) -> f32 {
        self.jump_movement_factor
    }

    pub fn ai_move_speed(&self) -> f32 {
        self.ai_move_speed
    }

    pub fn eye_height(&self) -> f32 {
        R::eye_height(self.sneaking)
    }

    pub fn eye_position(&self) -> [f64; 3] {
        [self.x, self.y + f64::from(self.eye_height()), self.z]
    }

    pub fn attack(&mut self, target_is_player: bool) {
        if target_is_player && self.sprinting {
            self.motion_x *= 0.6;
            self.motion_z *= 0.6;
            self.set_sprinting(false);
        }
    }

    pub fn interpolated_position(&self, alpha: f64) -> (f64, f64, f64) {
        (
            self.prev_x + (self.x - self.prev_x) * alpha,
            self.prev_y + (self.y - self.prev_y) * alpha,
            self.prev_z + (self.z - self.prev_z) * alpha,
        )
    }

    pub fn apply_server_position(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
        relative_flags: u8,
    ) {
        if relative_flags & 0x01 == 0 {
            self.motion_x = 0.0;
        }
        if relative_flags & 0x02 == 0 {
            self.motion_y = 0.0;
        }
        if relative_flags & 0x04 == 0 {
            self.motion_z = 0.0;
        }
        self.set_position(x, y, z);
        self.prev_x = x;
        self.prev_y = y;
        self.prev_z = z;
        self.yaw = yaw;
        self.pitch = pitch;
    }

    pub fn set_sent_state(&mut self, sent: SentState) {
        self.last_x = sent.x;
        self.last_y = sent.y;
        self.last_z = sent.z;
        self.last_yaw = sent.yaw;
        self.last_pitch = sent.pitch;
        self.position_update_ticks = sent.ticks_since_position;
        self.server_sprint = sent.sprinting;
        self.server_sneak = sent.sneaking;
    }

    pub fn set_gamemode(&mut self, gamemode: u8) {
        let mode = gamemode & 7;
        let creative = mode == 1;
        let spectator = mode == 3;
        self.spectator = spectator;
        self.abilities.allow_flying = creative || spectator;
        self.abilities.creative_mode = creative;
        self.abilities.invulnerable = creative || spectator;
        if !creative {
            self.abilities.flying = spectator;
        }
    }

    pub fn set_fly_boost(&mut self, multiplier: f32) {
        self.fly_boost = multiplier;
    }

    pub fn set_flying(&mut self, flying: bool) {
        self.abilities.flying = flying && self.abilities.allow_flying;
    }

    pub fn tick(&mut self, world: &World, input: &Input) -> TickOutput {
        self.horse_jump.dismount();
        self.effects = Effects::of(&world.effects);
        if self.spectator {
            self.on_ground = false;
        }
        self.head_yaw = self.yaw;
        self.prev_x = self.x;
        self.prev_y = self.y;
        self.prev_z = self.z;
        self.handle_water_movement(world);
        self.living_update(world, input);
        self.walking_update()
    }

    pub fn touching_water(&self, world: &World) -> bool {
        let probe = self
            .bb
            .expand(0.0, -0.4000000059604645, 0.0)
            .contract(0.001, 0.001, 0.001);
        liquid::water_acceleration(world, &probe).0
    }

    pub(crate) fn handle_water_movement(&mut self, world: &World) {
        let probe = self
            .bb
            .expand(0.0, -0.4000000059604645, 0.0)
            .contract(0.001, 0.001, 0.001);
        let (wet, push) = liquid::water_acceleration(world, &probe);
        self.motion_x += push[0];
        self.motion_y += push[1];
        self.motion_z += push[2];
        if wet {
            self.fall_distance = 0.0;
        }
        self.in_water = wet;
    }

    fn push_out_of_blocks(&mut self, world: &World) {
        let side = f64::from(R::WIDTH) * PUSH_SIDE;
        let y = floor_double(self.bb.min_y + PUSH_HEIGHT);
        let closed = |x: i32, z: i32| {
            shapes::pushes_players_out(world.block(x, y, z).id())
                || shapes::pushes_players_out(world.block(x, y + 1, z).id())
        };
        for (px, pz) in [(-side, side), (-side, -side), (side, -side), (side, side)] {
            let (x, z) = (self.x + px, self.z + pz);
            let (cx, cz) = (floor_double(x), floor_double(z));
            if !closed(cx, cz) {
                continue;
            }
            let (fx, fz) = (x - f64::from(cx), z - f64::from(cz));
            let ways = [
                (fx, [-1.0f32, 0.0], (cx - 1, cz)),
                (1.0 - fx, [1.0, 0.0], (cx + 1, cz)),
                (fz, [0.0, -1.0], (cx, cz - 1)),
                (1.0 - fz, [0.0, 1.0], (cx, cz + 1)),
            ];
            let mut best = None;
            let mut nearest = f64::MAX;
            for (distance, way, (nx, nz)) in ways {
                if distance < nearest && !closed(nx, nz) {
                    nearest = distance;
                    best = Some(way);
                }
            }
            match best {
                Some([way, _]) if way != 0.0 => self.motion_x = f64::from(PUSH_SPEED * way),
                Some([_, way]) => self.motion_z = f64::from(PUSH_SPEED * way),
                None => {}
            }
        }
    }

    fn in_lava(&self, world: &World) -> bool {
        let probe = self.bb.expand(
            -0.10000000149011612,
            -0.4000000059604645,
            -0.10000000149011612,
        );
        liquid::lava_in(world, &probe)
    }

    pub(crate) fn living_update(&mut self, world: &World, input: &Input) {
        if self.sprint_toggle_timer > 0 {
            self.sprint_toggle_timer -= 1;
        }
        if self.fly_toggle_timer > 0 {
            self.fly_toggle_timer -= 1;
        }
        let was_sneaking = self.sneaking;
        let was_forward = self.move_forward >= 0.8f32;

        self.move_strafe = 0.0;
        self.move_forward = 0.0;
        if input.forward {
            self.move_forward += 1.0;
        }
        if input.back {
            self.move_forward -= 1.0;
        }
        if input.left {
            self.move_strafe += 1.0;
        }
        if input.right {
            self.move_strafe -= 1.0;
        }
        let was_jump = self.jump_input;
        self.jump_input = input.jump;
        self.sneaking = input.sneak;
        if self.sneaking {
            self.move_strafe *= 0.3f32;
            self.move_forward *= 0.3f32;
        }
        if input.using_item {
            self.move_strafe *= 0.2f32;
            self.move_forward *= 0.2f32;
            self.sprint_toggle_timer = 0;
        }

        if R::VERSION == crate::Version::V1_8_9 && !self.spectator {
            self.push_out_of_blocks(world);
        }

        let can_sprint = self.food_level > 6 || self.abilities.allow_flying;
        let threshold = 0.8f32;
        if self.on_ground
            && !was_sneaking
            && !was_forward
            && self.move_forward >= threshold
            && !self.sprinting
            && can_sprint
            && !input.using_item
            && !self.effects.blindness
        {
            if self.sprint_toggle_timer <= 0 && !input.sprint {
                self.sprint_toggle_timer = 7;
            } else {
                self.set_sprinting(true);
            }
        }
        if !self.sprinting
            && self.move_forward >= threshold
            && can_sprint
            && !input.using_item
            && !self.effects.blindness
            && input.sprint
        {
            self.set_sprinting(true);
        }
        if self.sprinting
            && (self.move_forward < threshold || self.collided_horizontally || !can_sprint)
        {
            self.set_sprinting(false);
        }

        if self.abilities.allow_flying && !self.spectator && self.jump_input && !was_jump {
            if self.fly_toggle_timer == 0 {
                self.fly_toggle_timer = 7;
            } else {
                self.fly_toggle_timer = 0;
                self.set_flying(!self.abilities.flying);
                self.send_abilities = true;
            }
        }

        if self.abilities.flying {
            let lift = f64::from(self.abilities.fly_speed * 3.0f32);
            if self.sneaking {
                self.motion_y -= lift;
            }
            if self.jump_input {
                self.motion_y += lift;
            }
        }

        if self.jump_ticks > 0 {
            self.jump_ticks -= 1;
        }
        self.glide_step();
        if self.motion_x.abs() < R::MOMENTUM_THRESHOLD {
            self.motion_x = 0.0;
        }
        if self.motion_y.abs() < R::MOMENTUM_THRESHOLD {
            self.motion_y = 0.0;
        }
        if self.motion_z.abs() < R::MOMENTUM_THRESHOLD {
            self.motion_z = 0.0;
        }

        if self.jump_input {
            if self.in_water || self.in_lava(world) {
                self.motion_y += WATER_JUMP;
            } else if self.on_ground && self.jump_ticks == 0 {
                self.jump();
                self.jump_ticks = R::JUMP_DELAY;
            }
        } else {
            self.jump_ticks = 0;
        }

        self.ai_move_speed = self.speed_attribute() as f32;
        let strafe = self.move_strafe * 0.98f32;
        let forward = self.move_forward * 0.98f32;
        self.move_with_heading(world, strafe, forward);

        self.jump_movement_factor = SPEED_IN_AIR;
        if self.sprinting {
            self.jump_movement_factor =
                (f64::from(self.jump_movement_factor) + f64::from(SPEED_IN_AIR) * 0.3) as f32;
        }
        if self.abilities.flying && self.on_ground && !self.spectator {
            self.abilities.flying = false;
            self.send_abilities = true;
        }
    }

    fn speed_attribute(&self) -> f64 {
        self.movement_speed.value()
    }

    pub fn set_sprinting(&mut self, sprinting: bool) {
        self.sprinting = sprinting;
        self.movement_speed.remove(SPRINT_UUID);
        if sprinting {
            self.movement_speed.apply(Modifier {
                uuid: SPRINT_UUID,
                amount: SPRINT_MODIFIER,
                operation: OP_MULTIPLY,
            });
        }
    }

    fn jump(&mut self) {
        self.motion_y = f64::from(0.42f32);
        if self.effects.jump_boost != 0 {
            self.motion_y += f64::from(f32::from(self.effects.jump_boost) * 0.1f32);
        }
        if self.sprinting {
            let f = self.yaw * 0.017453292f32;
            self.motion_x -= f64::from(sin(f) * 0.2f32);
            self.motion_z += f64::from(cos(f) * 0.2f32);
        }
    }

    fn move_with_heading(&mut self, world: &World, strafe: f32, forward: f32) {
        if self.abilities.flying {
            let saved_y = self.motion_y;
            let saved = self.jump_movement_factor;
            let boost = if self.abilities.creative_mode || self.spectator {
                self.fly_boost
            } else {
                1.0f32
            };
            let factor = if self.sprinting {
                2.0f32 * boost
            } else {
                1.0f32
            };
            self.jump_movement_factor = self.abilities.fly_speed * factor;
            self.travel(world, strafe, forward);
            self.motion_y = saved_y * 0.6;
            self.jump_movement_factor = saved;
        } else {
            self.travel(world, strafe, forward);
        }
    }

    fn ground_slipperiness(&self, world: &World) -> f32 {
        let id = world
            .block(
                floor_double(self.x),
                floor_double(self.bb.min_y) - 1,
                floor_double(self.z),
            )
            .id();
        R::slipperiness(id)
    }

    pub fn in_web(&self) -> bool {
        self.in_web
    }

    pub fn is_on_ladder(&self, world: &World) -> bool {
        if self.spectator {
            return false;
        }
        let id = world
            .block(
                floor_double(self.x),
                floor_double(self.bb.min_y),
                floor_double(self.z),
            )
            .id();
        R::is_climbable(id)
    }

    fn travel(&mut self, world: &World, strafe: f32, forward: f32) {
        let flying = self.abilities.flying;
        if !self.in_water || flying {
            if !self.in_lava(world) || flying {
                let mut f4 = 0.91f32;
                if self.on_ground {
                    f4 = self.ground_slipperiness(world) * 0.91f32;
                }
                let f = 0.16277136f32 / (f4 * f4 * f4);
                let f5 = if self.on_ground {
                    self.ai_move_speed * f
                } else {
                    self.jump_movement_factor
                };
                self.move_flying(strafe, forward, f5);
                f4 = 0.91f32;
                if self.on_ground {
                    f4 = self.ground_slipperiness(world) * 0.91f32;
                }
                if self.is_on_ladder(world) {
                    let limit = f64::from(0.15f32);
                    self.motion_x = self.motion_x.clamp(-limit, limit);
                    self.motion_z = self.motion_z.clamp(-limit, limit);
                    self.fall_distance = 0.0;
                    if self.motion_y < -0.15 {
                        self.motion_y = -0.15;
                    }
                    if self.sneaking && self.motion_y < 0.0 {
                        self.motion_y = 0.0;
                    }
                }
                self.move_entity(world, self.motion_x, self.motion_y, self.motion_z);
                if self.collided_horizontally && self.is_on_ladder(world) {
                    self.motion_y = 0.2;
                }
                if world
                    .column(ColumnPos {
                        x: (self.x as i32) >> 4,
                        z: (self.z as i32) >> 4,
                    })
                    .is_none()
                {
                    self.motion_y = if self.y > 0.0 { -0.1 } else { 0.0 };
                } else {
                    self.motion_y -= 0.08;
                }
                self.motion_y *= f64::from(0.98f32);
                self.motion_x *= f64::from(f4);
                self.motion_z *= f64::from(f4);
            } else {
                let start_y = self.y;
                self.move_flying(strafe, forward, 0.02f32);
                self.move_entity(world, self.motion_x, self.motion_y, self.motion_z);
                self.motion_x *= 0.5;
                self.motion_y *= 0.5;
                self.motion_z *= 0.5;
                self.motion_y -= 0.02;
                self.liquid_hop(world, start_y);
            }
        } else {
            let start_y = self.y;
            let drag = 0.8f32;
            self.move_flying(strafe, forward, 0.02f32);
            self.move_entity(world, self.motion_x, self.motion_y, self.motion_z);
            self.motion_x *= f64::from(drag);
            self.motion_y *= 0.800000011920929;
            self.motion_z *= f64::from(drag);
            self.motion_y -= 0.02;
            self.liquid_hop(world, start_y);
        }
    }

    fn liquid_hop(&mut self, world: &World, start_y: f64) {
        if !self.collided_horizontally {
            return;
        }
        let probe = self.bb.offset(
            self.motion_x,
            self.motion_y + LIQUID_HOP_LIFT - self.y + start_y,
            self.motion_z,
        );
        if !blocked::<R>(world, &probe, &mut self.scratch) && !liquid::liquid_in(world, &probe) {
            self.motion_y = LIQUID_HOP;
        }
    }

    fn move_flying(&mut self, mut strafe: f32, mut forward: f32, friction: f32) {
        let mut f = strafe * strafe + forward * forward;
        if f >= 1.0E-4f32 {
            f = sqrt_float(f);
            if f < 1.0f32 {
                f = 1.0f32;
            }
            f = friction / f;
            strafe *= f;
            forward *= f;
            let s = sin(self.yaw * PI_F32 / 180.0f32);
            let c = cos(self.yaw * PI_F32 / 180.0f32);
            self.motion_x += f64::from(strafe * c - forward * s);
            self.motion_z += f64::from(forward * c + strafe * s);
        }
    }

    fn move_entity(&mut self, world: &World, mut vx: f64, mut vy: f64, mut vz: f64) {
        if self.spectator {
            self.bb = self.bb.offset(vx, vy, vz);
            self.x = (self.bb.min_x + self.bb.max_x) / 2.0;
            self.y = self.bb.min_y;
            self.z = (self.bb.min_z + self.bb.max_z) / 2.0;
            return;
        }
        let mut list = std::mem::take(&mut self.boxes);
        let mut other = std::mem::take(&mut self.scratch);

        if self.in_web {
            self.in_web = false;
            vx *= 0.25;
            vy *= f64::from(0.05f32);
            vz *= 0.25;
            self.motion_x = 0.0;
            self.motion_y = 0.0;
            self.motion_z = 0.0;
        }
        self.move_entry_motion = [self.motion_x, self.motion_y, self.motion_z];
        let mut d6 = vx;
        let d7 = vy;
        let mut d8 = vz;
        let edge_protect = self.on_ground && self.sneaking;
        if edge_protect {
            let step = 0.05;
            while vx != 0.0 && !blocked::<R>(world, &self.bb.offset(vx, -1.0, 0.0), &mut other) {
                edge_step(&mut vx, step);
                d6 = vx;
            }
            while vz != 0.0 && !blocked::<R>(world, &self.bb.offset(0.0, -1.0, vz), &mut other) {
                edge_step(&mut vz, step);
                d8 = vz;
            }
            while vx != 0.0
                && vz != 0.0
                && !blocked::<R>(world, &self.bb.offset(vx, -1.0, vz), &mut other)
            {
                edge_step(&mut vx, step);
                d6 = vx;
                edge_step(&mut vz, step);
                d8 = vz;
            }
        }

        collect::<R>(world, &self.bb.add_coord(vx, vy, vz), &mut list);
        let original = self.bb;
        let mut bb = self.bb;
        for b in &list {
            vy = b.calculate_y_offset(&bb, vy);
        }
        bb = bb.offset(0.0, vy, 0.0);
        let can_step = self.on_ground || (d7 != vy && d7 < 0.0);
        for b in &list {
            vx = b.calculate_x_offset(&bb, vx);
        }
        bb = bb.offset(vx, 0.0, 0.0);
        for b in &list {
            vz = b.calculate_z_offset(&bb, vz);
        }
        bb = bb.offset(0.0, 0.0, vz);

        if f64::from(R::STEP_HEIGHT) > 0.0 && can_step && (d6 != vx || d8 != vz) {
            let (d11, d12, d13) = (vx, vy, vz);
            let moved = bb;
            bb = original;
            vy = f64::from(R::STEP_HEIGHT);
            collect::<R>(world, &bb.add_coord(d6, vy, d8), &mut other);
            let mut a4 = bb;
            let a5 = a4.add_coord(d6, 0.0, d8);
            let mut d14 = vy;
            for b in &other {
                d14 = b.calculate_y_offset(&a5, d14);
            }
            a4 = a4.offset(0.0, d14, 0.0);
            let mut d15 = d6;
            for b in &other {
                d15 = b.calculate_x_offset(&a4, d15);
            }
            a4 = a4.offset(d15, 0.0, 0.0);
            let mut d16 = d8;
            for b in &other {
                d16 = b.calculate_z_offset(&a4, d16);
            }
            a4 = a4.offset(0.0, 0.0, d16);

            let mut a14 = bb;
            let mut d17 = vy;
            for b in &other {
                d17 = b.calculate_y_offset(&a14, d17);
            }
            a14 = a14.offset(0.0, d17, 0.0);
            let mut d18 = d6;
            for b in &other {
                d18 = b.calculate_x_offset(&a14, d18);
            }
            a14 = a14.offset(d18, 0.0, 0.0);
            let mut d19 = d8;
            for b in &other {
                d19 = b.calculate_z_offset(&a14, d19);
            }
            a14 = a14.offset(0.0, 0.0, d19);

            let d20 = d15 * d15 + d16 * d16;
            let d21 = d18 * d18 + d19 * d19;
            if d20 > d21 {
                vx = d15;
                vz = d16;
                vy = -d14;
                bb = a4;
            } else {
                vx = d18;
                vz = d19;
                vy = -d17;
                bb = a14;
            }
            for b in &other {
                vy = b.calculate_y_offset(&bb, vy);
            }
            bb = bb.offset(0.0, vy, 0.0);
            if d11 * d11 + d13 * d13 >= vx * vx + vz * vz {
                vx = d11;
                vy = d12;
                vz = d13;
                bb = moved;
            }
        }

        self.bb = bb;
        self.x = (bb.min_x + bb.max_x) / 2.0;
        self.y = bb.min_y;
        self.z = (bb.min_z + bb.max_z) / 2.0;
        self.collided_horizontally = d6 != vx || d8 != vz;
        self.collided_vertically = d7 != vy;
        self.on_ground = self.collided_vertically && d7 < 0.0;

        if !self.in_water {
            self.handle_water_movement(world);
        }

        let bx = floor_double(self.x);
        let by = floor_double(self.y - 0.20000000298023224);
        let bz = floor_double(self.z);
        let mut below = world.block(bx, by, bz).id();
        if below == 0 {
            let lower = world.block(bx, by - 1, bz).id();
            if matches!(
                shapes::kind(lower),
                Kind::Fence | Kind::Wall | Kind::FenceGate
            ) {
                below = lower;
            }
        }
        if self.on_ground {
            self.fall_distance = 0.0;
        } else if vy < 0.0 {
            self.fall_distance = (f64::from(self.fall_distance) - vy) as f32;
        }
        if d6 != vx {
            self.motion_x = 0.0;
        }
        if d8 != vz {
            self.motion_z = 0.0;
        }
        if d7 != vy {
            if below == 165 && !self.sneaking {
                if self.motion_y < 0.0 {
                    self.motion_y = -self.motion_y;
                }
            } else {
                self.motion_y = 0.0;
            }
        }
        self.move_step_motion = [self.motion_x, self.motion_y, self.motion_z];
        if !edge_protect && self.on_ground && R::block_effect(below) == BlockEffect::Slime {
            self.block_effect(BlockEffect::Slime);
        }
        self.block_collisions(world);

        self.boxes = list;
        self.scratch = other;
    }

    fn block_effect(&mut self, effect: BlockEffect) {
        match effect {
            BlockEffect::None => {}
            BlockEffect::Web => self.in_web = true,
            BlockEffect::SoulSand => {
                self.motion_x *= 0.4;
                self.motion_z *= 0.4;
            }
            BlockEffect::Slime => {
                if self.motion_y.abs() < 0.1 && !self.sneaking {
                    let d = 0.4 + self.motion_y.abs() * 0.2;
                    self.motion_x *= d;
                    self.motion_z *= d;
                }
            }
        }
    }

    fn block_collisions(&mut self, world: &World) {
        let bb = self.bb;
        let x0 = floor_double(bb.min_x + 0.001);
        let y0 = floor_double(bb.min_y + 0.001);
        let z0 = floor_double(bb.min_z + 0.001);
        let x1 = floor_double(bb.max_x - 0.001);
        let y1 = floor_double(bb.max_y - 0.001);
        let z1 = floor_double(bb.max_z - 0.001);
        for x in x0..=x1 {
            for y in y0..=y1 {
                for z in z0..=z1 {
                    let id = world.block(x, y, z).id();
                    let effect = R::block_effect(id);
                    if effect != BlockEffect::Slime {
                        self.block_effect(effect);
                    }
                }
            }
        }
    }

    fn walking_update(&mut self) -> TickOutput {
        let mut sprint_action = None;
        if self.sprinting != self.server_sprint {
            sprint_action = Some(if self.sprinting {
                EntityAction::StartSprinting
            } else {
                EntityAction::StopSprinting
            });
            self.server_sprint = self.sprinting;
        }
        let mut sneak_action = None;
        if self.sneaking != self.server_sneak {
            sneak_action = Some(if self.sneaking {
                EntityAction::StartSneaking
            } else {
                EntityAction::StopSneaking
            });
            self.server_sneak = self.sneaking;
        }
        let mut abilities = None;
        if self.send_abilities {
            self.send_abilities = false;
            abilities = Some(self.abilities);
        }

        let dx = self.x - self.last_x;
        let dy = self.bb.min_y - self.last_y;
        let dz = self.z - self.last_z;
        let dyaw = f64::from(self.yaw - self.last_yaw);
        let dpitch = f64::from(self.pitch - self.last_pitch);
        let moved = dx * dx + dy * dy + dz * dz > 9.0E-4 || self.position_update_ticks >= 20;
        let looked = dyaw != 0.0 || dpitch != 0.0;
        let on_ground = self.on_ground;
        let (x, y, z, yaw, pitch) = (self.x, self.bb.min_y, self.z, self.yaw, self.pitch);
        let packet = match (moved, looked) {
            (true, true) => MovePacket::PositionLook {
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            },
            (true, false) => MovePacket::Position { x, y, z, on_ground },
            (false, true) => MovePacket::Look {
                yaw,
                pitch,
                on_ground,
            },
            (false, false) => MovePacket::Ground { on_ground },
        };
        self.position_update_ticks += 1;
        if moved {
            self.last_x = x;
            self.last_y = y;
            self.last_z = z;
            self.position_update_ticks = 0;
        }
        if looked {
            self.last_yaw = yaw;
            self.last_pitch = pitch;
        }
        TickOutput {
            steer: None,
            horse_jump: None,
            sprint_action,
            sneak_action,
            abilities,
            packet,
        }
    }
}

impl Player<V189> {
    pub fn new(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        Self::with_rules(x, y, z, yaw, pitch)
    }
}
