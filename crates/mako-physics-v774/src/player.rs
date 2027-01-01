use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::{
    ClientTickEnd, INPUT_BACKWARD, INPUT_FORWARD, INPUT_JUMP, INPUT_LEFT, INPUT_RIGHT, INPUT_SHIFT,
    INPUT_SPRINT, MOVEMENT_HORIZONTAL_COLLISION, MOVEMENT_ON_GROUND, MovePlayerPos,
    MovePlayerPosRot, MovePlayerRot, MovePlayerStatusOnly, PlayerInput,
};

use crate::aabb::Aabb;
use crate::attributes::{Abilities, PlayerAttributes, PlayerEffects, in_range};
use crate::collision::{
    BlockKind, CollisionWorld, collide_swept, floor_within, has_collision, with_boxes,
};
use crate::footing;
use crate::item_use::UseEffects;
use crate::math::{
    cos, cos_wide, floor_double, sin, sin_wide, sqrt_float, view_vector, wrap_degrees_f32,
};
use crate::pistons::Pushed;
use crate::pose::Pose;

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;
const VELOCITY_CUTOFF: f64 = 0.003;
/// How far a body has to be in a block of water or lava to be in the liquid.
const FLUID_MARGIN: f64 = 0.001;
/// A move shorter than this (squared) leaves the player where they are: in `current_past_wet` a
/// step of 1.02e-7 still counts and one of 6.9e-8 does not.
pub(crate) const MIN_MOVE_SQ: f64 = 1.0e-7;
const MAX_POS_HEARTBEAT: i32 = 20;
const MIN_POS_DELTA_SQ: f64 = 4.0e-8;
pub const SPRINT_SPEED_MODIFIER: f64 = 0.30000001192092896;
const SNEAK_EDGE_STEP: f64 = 0.05;
/// The farthest move, in blocks, that a sneaking player is held back from an edge on.
const MAX_EDGE_MOVE: f64 = 1024.0;
pub const SPIN_ATTACK_TICKS: u8 = 20;
/// How hard water pushes along its flow.
const WATER_PUSH: f64 = 0.014;
/// Ticks of freezing that fill the body.
const FREEZE_TICKS: i32 = 140;
/// How hard flowing lava pushes in a dimension that is not ultra warm (the Minecraft Wiki).
const LAVA_PUSH: f64 = 0.0023333333333333335;
/// How hard flowing lava pushes in an ultra warm dimension, the Nether (the Minecraft Wiki;
/// `1.21.11-dimension-lava` traces).
const LAVA_PUSH_ULTRAWARM: f64 = 0.007;
/// The weakest push a nearly still player gets from water that flows at all (one step above
/// 0.0045, as the real client computes it).
const MIN_WATER_PUSH: f64 = 0.0045000000000000005;
/// Ticks after a jump press in which another press toggles the flight.
const FLY_TOGGLE_TICKS: u8 = 7;
const RIPTIDE_HOP: f64 = 1.1999999f32 as f64;
// A float 0.15 widened to double, as the ladder recording pins.
const CLIMB_SPEED: f64 = 0.15f32 as f64;
/// While gliding, a fall slower than this keeps the fall distance at 1 or less.
const GLIDE_FALL_CLAMP_SPEED: f64 = -0.5;
const GLIDE_DRAG_XZ: f64 = 0.99f32 as f64;
const GLIDE_DRAG_Y: f64 = 0.98f32 as f64;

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
    pub id: i32,
    pub x: f64,
    pub z: f64,
    pub bounds: Aabb,
}

// A float 0.05 widened to double: the recordings match it to the last bit.
const PUSH_STRENGTH: f64 = 0.05f32 as f64;
/// The default of the Sprint Window option.
const SPRINT_WINDOW: u8 = 7;
/// How far from the middle of the body, in body widths, it looks for blocks it is stuck in.
/// At `scale` 0.5 to 2 the reach grows with the body (`1.21.11-push-out-scale`).
const PUSH_OUT_REACH: f64 = 0.35;
const PUSH_OUT_SPEED: f64 = 0.1;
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
    /// The glide started this tick: send Player Command "start flying with elytra" first.
    pub start_gliding: bool,
    /// The index in the spin targets of the entity a Riptide spin hit this tick.
    pub spin_hit: Option<usize>,
}

/// An entity a spin attack can touch: its box, and whether it is a living entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpinTarget {
    pub bounds: Aabb,
    pub living: bool,
}

/// What a rider sends in a tick: the keys when they change, then its look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RideOutput {
    pub input_packet: Option<PlayerInput>,
    pub look: MovePlayerRot,
    pub client_tick_end: ClientTickEnd,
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
            // A fresh client has sent no keys yet: the first packet follows the first key press
            // (no Player Input in the 1.21.11 join and respawn captures).
            inputs: Some(0),
        }
    }
}

/// How high above the bed's block a sleeper is put.
const SLEEPING_HEIGHT: f64 = 0.6875;
/// How much of the fall a bed gives back (the float 0.66).
const BED_BOUNCE: f64 = 0.66f32 as f64;

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub prev_horizontal_collision: bool,
    /// The last horizontal collision still let the player move the way the keys point
    /// (within about 8 degrees), so it does not stop a sprint.
    pub minor_horizontal_collision: bool,
    /// The keys held in the last move as (strafe, forward), for telling a minor collision.
    move_input: (f32, f32),
    pub vertical_collision: bool,
    pub pose: Pose,
    /// The sprint flag, which the server's entity data overwrites.
    pub sprinting: bool,
    /// A dead player's keys still go out, but they move nothing.
    pub dead: bool,
    /// The movement speed holds the sprint bonus. The client adds and removes it when it starts
    /// and stops a sprint itself; the server's attributes replace it, its sprint flag does not.
    pub sprint_speed: bool,
    /// Ticks a second press of the forward key still starts a sprint, and what a press sets them
    /// to (the Sprint Window option).
    sprint_tap: u8,
    pub sprint_window: u8,
    forward_was_down: bool,
    pub crouching: bool,
    /// Whether this tick throws sprint dust, decided by the flags the last tick left.
    pub kicks_up_dust: bool,
    /// The spectator game mode: always flying.
    pub spectator: bool,
    /// The player list has this player as a spectator: through every block and fluid. The real
    /// client takes this from the list, not from the game mode (`54_mode_event_alone`).
    pub no_clip: bool,
    pub swimming: bool,
    pub fall_flying: bool,
    /// A worn glider (elytra) that still has durability, from the equipment.
    pub has_glider: bool,
    /// Leather boots on the feet: powder snow holds the player up and lets them climb out.
    pub wears_leather_boots: bool,
    /// Any piece of leather armour on the body: it keeps the freeze counter at 0.
    pub wears_leather_armour: bool,
    /// The sneak key was down at the start of this tick (powder snow lets go of a sneaking walker).
    descending: bool,
    /// The creative flight toggle fired this tick and used up the jump press.
    pub flight_toggled: bool,
    /// Touching the ground ended a flight this tick: send the abilities packet.
    pub flight_landed: bool,
    /// The side of a honey block slowed this tick's fall.
    pub honey_slide: bool,
    /// Ticks left in which a second jump press toggles the flight, and whether jump was
    /// down at the last tick.
    fly_timer: u8,
    fly_jump_down: bool,
    /// The server's spin attack flag (living flags bit 4), which picks the pose.
    pub spin_attack: bool,
    /// The local spin attack counter, 20 at a Riptide release.
    pub spin_ticks: u8,
    pub in_water: bool,
    /// The velocity the last move used (after this tick's acceleration, before friction and
    /// gravity): what the splash and swim sounds measure.
    pub move_velocity: [f64; 3],
    /// The velocity after this tick's fluid pushes and before its input: what the view bob reads
    /// (the order that fits the recorded traces, `view_bob_1211`).
    pub start_motion: [f64; 3],
    /// The eyes were under water at the last refresh; the swim start reads it one tick late.
    pub eyes_in_water: bool,
    eyes_seen: bool,
    pub in_lava: bool,
    /// The dimension's `ultrawarm` property from the server's dimension type registry: lava
    /// flows faster there, as in the Nether. Set when the player joins or respawns.
    pub ultrawarm: bool,
    /// How far the lava reaches above the feet, from the scan at the start of the tick.
    pub lava_height: f64,
    /// How far the water reaches above the feet (the highest block of the water the box touches).
    pub water_height: f64,
    /// The block the player stands on while on the ground, the one closest to the feet among
    /// those the box rests on. Friction and block speed read it, not the block under the centre.
    pub main_support: Option<[i32; 3]>,
    /// What the blocks the last move touched leave of the next one: a web, a berry bush or powder
    /// snow still slows the move that leaves it (`exit_web_walk`), wherever the server put the
    /// player meanwhile (`1.21.11-push-out` `types`).
    stuck: Option<[f64; 3]>,
    pub in_powder_snow: bool,
    /// Whether the last tick began in powder snow: the climb out of it lags the stuck test by
    /// one tick (`powder_walk_boots`).
    powder_last_tick: bool,
    /// What pistons did at the last time of the client's clock they moved the player.
    pub(crate) pushed: Pushed,
    /// The client's freeze counter (`ticks_frozen`, entity data 7): it counts up in powder snow
    /// and the server's value replaces it. Only the server drains it: every decrease in the
    /// recordings came with a packet.
    pub ticks_frozen: i32,
    /// Whether the body touched powder snow where the last tick ended.
    powder_touched: bool,
    pub on_climbable: bool,
    pub fall_distance: f64,
    pub jump_cooldown: u8,
    pub food_level: i32,
    pub attributes: PlayerAttributes,
    pub effects: PlayerEffects,
    pub abilities: Abilities,
    /// The `use_effects` of the item in use; read while `Input::using_item`.
    pub use_effects: UseEffects,
    pub sent: SentState,
    /// The camera sits in another entity, whose eyes are this high. The body then goes on with
    /// the last push of the keys, which fades, and the last state of the jump key. The keys still
    /// start and end a sprint or a flight and are told to the server, but no movement is
    /// reported (`scenarios/1.21.11-network/camera*.json`).
    pub watched_eye: Option<f32>,
    /// The jump key in the last tick that read the keys.
    kept_jump: bool,
    jump_was_down: bool,
    sneak_was_down: bool,
    /// How far the last move went up or down, after collisions.
    move_dy: f64,
    /// The camera's eye height, which eases toward the pose's eye height instead of jumping,
    /// and its value one tick earlier (for blending by the frame's partial tick).
    camera_eye: f32,
    camera_eye_old: f32,
    /// The scale attribute the camera saw: it ticks before the packets of the same tick, so a
    /// new scale reaches the eye height one tick later than the box (`scale_2_walk`).
    camera_scale: f64,
}

const STANDING_EYE_HEIGHT: f32 = 1.62;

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
            minor_horizontal_collision: false,
            move_input: (0.0, 0.0),
            vertical_collision: false,
            pose: Pose::Standing,
            sprinting: false,
            dead: false,
            sprint_speed: false,
            sprint_tap: 0,
            sprint_window: SPRINT_WINDOW,
            forward_was_down: false,
            crouching: false,
            kicks_up_dust: false,
            swimming: false,
            fall_flying: false,
            has_glider: false,
            wears_leather_boots: false,
            wears_leather_armour: false,
            descending: false,
            flight_toggled: false,
            flight_landed: false,
            honey_slide: false,
            spectator: false,
            no_clip: false,
            fly_timer: 0,
            fly_jump_down: false,
            spin_attack: false,
            spin_ticks: 0,
            in_water: false,
            move_velocity: [0.0; 3],
            start_motion: [0.0; 3],
            eyes_in_water: false,
            eyes_seen: false,
            in_lava: false,
            ultrawarm: false,
            lava_height: 0.0,
            water_height: 0.0,
            main_support: None,
            stuck: None,
            in_powder_snow: false,
            powder_last_tick: false,
            pushed: Pushed::default(),
            ticks_frozen: 0,
            powder_touched: false,
            on_climbable: false,
            fall_distance: 0.0,
            jump_cooldown: 0,
            food_level: 20,
            attributes: PlayerAttributes::default(),
            effects: PlayerEffects::default(),
            abilities: Abilities::default(),
            use_effects: UseEffects::DEFAULT,
            sent: SentState::at(x, y, z, yaw, pitch),
            watched_eye: None,
            kept_jump: false,
            jump_was_down: false,
            sneak_was_down: false,
            move_dy: 0.0,
            camera_eye: STANDING_EYE_HEIGHT,
            camera_eye_old: STANDING_EYE_HEIGHT,
            camera_scale: 1.0,
        }
    }

    /// After a hit that knocks the target back: horizontal motion times 0.6 and the sprint
    /// ends. The next tick starts sprinting again if the sprint key is still held, so no
    /// sprint packets go out (pinned by the `sprint_hit` trace).
    pub fn slow_after_hit(&mut self) {
        self.velocity[0] *= 0.6;
        self.velocity[2] *= 0.6;
        self.set_sprinting(false);
    }

    /// The client starts or ends a sprint itself.
    pub fn set_sprinting(&mut self, sprinting: bool) {
        self.sprinting = sprinting;
        self.sprint_speed = sprinting;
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
            if let Some([x, z]) = self.push_from(&bounds, pusher) {
                self.velocity[0] += x;
                self.velocity[2] += z;
            }
        }
    }

    /// Nothing pushes a player on a ladder, unless it flies there (`on_ladder_beside_bee` and
    /// `flying_on_ladder_beside_bee` in `1.21.11-push-teams`).
    pub fn can_be_pushed(&self, world: &impl CollisionWorld) -> bool {
        self.abilities.flying || !self.feet_climbable(world)
    }

    /// What `pusher` adds to the velocity on x and z of the player in `bounds`.
    pub fn push_from(&self, bounds: &Aabb, pusher: &Pusher) -> Option<[f64; 2]> {
        if !bounds.intersects(&pusher.bounds) {
            return None;
        }
        let dx = self.position[0] - pusher.x;
        let dz = self.position[2] - pusher.z;
        let largest = dx.abs().max(dz.abs());
        if largest < PUSH_MIN_OFFSET {
            return None;
        }
        let root = largest.sqrt();
        let scale = (1.0 / root).min(1.0);
        Some([dx, dz].map(|part| part / root * scale * PUSH_STRENGTH))
    }

    pub fn aabb(&self) -> Aabb {
        self.pose_aabb(self.pose)
    }

    /// The box the player would have in `pose` where they stand: the pose table times the
    /// scale attribute.
    fn pose_aabb(&self, pose: Pose) -> Aabb {
        let dims = pose.scaled_dimensions(self.attributes.scale as f32);
        Aabb::from_feet(
            self.position[0],
            self.position[1],
            self.position[2],
            dims.width,
            dims.height,
        )
    }

    pub fn eye_height(&self) -> f32 {
        self.pose
            .scaled_dimensions(self.attributes.scale as f32)
            .eye_height
    }

    /// The camera's eye height after the last tick: it moves half of the gap to the pose's eye
    /// height every tick (`ease_camera_eye`).
    pub fn camera_eye_height(&self) -> f32 {
        self.camera_eye
    }

    /// The camera's eye height one tick before `camera_eye_height`.
    pub fn camera_eye_height_old(&self) -> f32 {
        self.camera_eye_old
    }

    /// The camera's eye height blended by the frame's partial tick (0 = last tick, 1 = now).
    pub fn camera_eye_height_at(&self, partial: f32) -> f32 {
        self.camera_eye_old + (self.camera_eye - self.camera_eye_old) * partial
    }

    /// One camera tick: the eye height moves half of the remaining gap toward the pose's.
    pub fn ease_camera_eye(&mut self) {
        let own = self
            .pose
            .scaled_dimensions(self.camera_scale as f32)
            .eye_height;
        let target = self.watched_eye.unwrap_or(own);
        self.camera_eye_old = self.camera_eye;
        self.camera_eye += (target - self.camera_eye) * 0.5;
        self.camera_scale = self.attributes.scale;
    }

    /// The push of the last tick, forward and strafe, which fades while the camera is elsewhere. A
    /// rider keeps it, too: it decides the wall flag of the look packets (`boat_*` in
    /// `scenarios/1.21.11-network/camera_moving.json`).
    fn kept_push(&self) -> (f32, f32) {
        let (strafe, forward) = self.move_input;
        (forward * 0.98, strafe * 0.98)
    }

    fn input_packet(&mut self, input: Input) -> Option<PlayerInput> {
        let inputs = input.to_wire_bits();
        (self.sent.inputs.replace(inputs) != Some(inputs)).then_some(PlayerInput { inputs })
    }

    /// Sets the camera's eye height and its value a tick earlier (a replay starts from the
    /// recorded camera, which may still be easing from an earlier pose).
    pub fn set_camera_eye(&mut self, now: f32, old: f32) {
        self.camera_eye = now;
        self.camera_eye_old = old;
    }

    /// Puts the camera straight on the pose's eye height (a new player or a teleport).
    pub fn snap_camera_eye(&mut self) {
        self.camera_scale = self.attributes.scale;
        self.camera_eye = self.eye_height();
        self.camera_eye_old = self.camera_eye;
    }

    pub fn can_fit_pose(&self, pose: Pose, world: &impl CollisionWorld) -> bool {
        let candidate = self.pose_aabb(pose);
        !has_collision(&candidate, world)
    }

    /// The wanted pose, or the lower one there is room for.
    fn fitting_pose(&self, wanted: Pose, world: &impl CollisionWorld) -> Pose {
        if self.can_fit_pose(wanted, world) {
            wanted
        } else if self.can_fit_pose(Pose::Crouching, world) {
            Pose::Crouching
        } else {
            Pose::Swimming
        }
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
            // The motion turns with the look (`teleport_flags` in `scenarios/1.21.11-network`).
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
        // The last sent position stays: the next move compares against it, so the tick after
        // a teleport sends a position even when the player stood still (`server_boat_dismount`
        // in the 1.21.11-ride traces, where the server pulls the player back every few ticks).

        // The yaw is taken as it comes, the pitch only as far as a head turns (`teleport_flags`).
        self.pitch = self.pitch.clamp(-90.0, 90.0);
    }

    /// A tick on a vehicle that already moved this tick. The rider sends its keys when they
    /// change, still walks from zero motion as if on foot from where it sat (that sets its
    /// motion and its ground and wall flags), sends its look with those flags, and then sits
    /// at `seat`. A floating boat keeps its rider out of the water (`kept_dry`). The position
    /// heartbeat waits until it gets off.
    pub fn ride(
        &mut self,
        input: Input,
        seat: [f64; 3],
        kept_dry: bool,
        world: &impl CollisionWorld,
    ) -> RideOutput {
        let input_packet = self.input_packet(input);

        self.velocity = [0.0; 3];
        self.set_sprinting(false);
        self.swimming = false;
        self.fall_flying = false;
        self.crouching = false;
        self.kicks_up_dust = false;
        self.pose = Pose::Standing;
        self.scan_mediums(world);
        if kept_dry {
            self.in_water = false;
        }
        self.push_out_of_blocks(world);
        let (mut forward, mut strafe) = impulses(input);
        if self.watched_eye.is_some() {
            (forward, strafe) = self.kept_push();
        } else if forward != 0.0 || strafe != 0.0 {
            let length = sqrt_float(strafe * strafe + forward * forward);
            forward = forward / length * 0.98;
            strafe = strafe / length * 0.98;
            if input.using_item {
                forward *= self.use_effects.speed_multiplier;
                strafe *= self.use_effects.speed_multiplier;
            }
            (forward, strafe) = square_movement(forward, strafe);
        }
        let start_box = self.aabb();
        self.step_travel(input, forward, strafe, world);
        self.apply_bubble_columns(world, &start_box);
        self.position = seat;
        self.fall_distance = 0.0;

        let look = MovePlayerRot {
            yaw: self.yaw,
            pitch: self.pitch,
            flags: movement_flags(self.on_ground, self.horizontal_collision),
        };
        // The rider's turns do not count as sent: the first walking tick after getting off
        // reports them again (`1.21.11-ride-finish` `donkey_bare`).
        self.sent.on_ground = self.on_ground;
        self.sent.horizontal_collision = self.horizontal_collision;
        RideOutput {
            input_packet,
            look,
            client_tick_end: ClientTickEnd,
        }
    }

    /// Two jump presses within seven ticks toggle the flight of a player who may fly (the
    /// game's double jump). Runs at the start of a walking tick, before the move.
    fn update_flight_toggle(&mut self, input: Input) {
        self.flight_toggled = false;
        self.fly_timer = self.fly_timer.saturating_sub(1);
        let pressed = input.jump && !self.fly_jump_down;
        self.fly_jump_down = input.jump;
        if self.abilities.may_fly && pressed && !self.swimming {
            if self.fly_timer == 0 {
                self.fly_timer = FLY_TOGGLE_TICKS;
            } else {
                self.abilities.flying = !self.abilities.flying;
                self.fly_timer = 0;
                self.flight_toggled = true;
            }
        }
    }

    pub fn tick(&mut self, input: Input, world: &impl CollisionWorld) -> TickOutput {
        self.tick_pushed(input, world, &[], &[])
    }

    /// One tick with `pushers`, the entities that push the player apart when
    /// their boxes overlap after the move (players, mobs, boats, minecarts), and
    /// `spin_targets`, the entities a running spin attack can touch.
    pub fn tick_pushed(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        pushers: &[Pusher],
        spin_targets: &[SpinTarget],
    ) -> TickOutput {
        if self.spectator {
            self.abilities.flying = true;
        }
        if self.no_clip {
            self.on_ground = false;
            let tick = self.tick_in(input, &Void(world), pushers, spin_targets);
            self.fall_distance = 0.0;
            tick
        } else {
            self.tick_in(input, world, pushers, spin_targets)
        }
    }

    fn tick_in(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        pushers: &[Pusher],
        spin_targets: &[SpinTarget],
    ) -> TickOutput {
        // The game ticks the camera before the player: it eases toward the pose of the last tick.
        self.ease_camera_eye();
        let input_packet = self.input_packet(input);
        let keys = input;
        let input = if self.dead { Input::default() } else { input };
        let watching = self.watched_eye.is_some();
        self.honey_slide = false;
        self.descending = input.shift;
        if !self.spectator {
            self.update_flight_toggle(input);
        }

        let prev_pose = self.pose;
        self.powder_last_tick = self.in_powder_snow;
        self.scan_mediums(world);
        // Nothing is known yet about a player who was just put into the world.
        if !self.eyes_seen {
            let body = self.aabb();
            self.stuck = self.grip_after(&body, world);
        }
        self.push_by_water(world);
        let lava_push = if self.ultrawarm {
            LAVA_PUSH_ULTRAWARM
        } else {
            LAVA_PUSH
        };
        self.push_by_fluid(world, true, lava_push);
        self.start_motion = self.velocity;
        self.push_out_of_blocks(world);
        // Lava halves the fall distance each tick the player starts in it (`lava_swim_up`).
        if self.in_lava {
            self.fall_distance *= 0.5;
        }

        let eyes_before = self.eyes_in_water;
        let first_tick = !self.eyes_seen;
        self.refresh_eyes_in_water(world);
        self.eyes_seen = true;
        let under_water = self.in_water
            && if first_tick {
                self.eyes_in_water
            } else {
                eyes_before
            };
        self.swimming = if self.abilities.flying {
            false
        } else if self.swimming {
            self.sprinting && self.in_water
        } else {
            self.sprinting && under_water && self.feet_in_water(world)
        };

        self.kicks_up_dust =
            self.sprinting && !self.crouching && !self.no_clip && !self.in_water && !self.in_lava;
        self.crouching = !self.abilities.flying
            && !self.swimming
            && !self.fall_flying
            && self.can_fit_pose(Pose::Crouching, world)
            && (self.sneak_was_down || !self.can_fit_pose(Pose::Standing, world));
        self.sneak_was_down = input.shift;

        // A sprint outlives its player while forward is held (`103_toggled_sprint_immediate_respawn`).
        self.update_sprinting(keys, under_water);

        let jump_pressed = input.jump && !self.jump_was_down;
        self.jump_was_down = input.jump;
        let start_gliding = jump_pressed && !self.flight_toggled && self.can_start_gliding();
        if start_gliding {
            self.fall_flying = true;
        }

        let (mut forward, mut strafe) = impulses(input);
        if watching {
            (forward, strafe) = self.kept_push();
        } else if forward != 0.0 || strafe != 0.0 {
            let length = sqrt_float(strafe * strafe + forward * forward);
            forward /= length;
            strafe /= length;
            forward *= 0.98;
            strafe *= 0.98;
            if input.using_item {
                forward *= self.use_effects.speed_multiplier;
                strafe *= self.use_effects.speed_multiplier;
            }
            // A swimmer who becomes a spectator is still lying in the first tick, but flies at full
            // speed (`switch_water_swim`).
            let crawling = self.pose == Pose::Swimming && !self.in_water && !self.no_clip;
            if self.crouching || crawling {
                let factor = self.attributes.sneaking_speed as f32;
                forward *= factor;
                strafe *= factor;
            }
            (forward, strafe) = square_movement(forward, strafe);
        }

        if self.jump_cooldown > 0 {
            self.jump_cooldown -= 1;
        }

        // The sneak pull comes before the cut of small motion (`bubble_under_wet`).
        if self.in_water && input.shift && !self.abilities.flying {
            self.velocity[1] -= 0.03999999910593033;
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

        if !watching {
            self.kept_jump = input.jump;
        }
        let input = Input {
            jump: self.kept_jump,
            ..input
        };
        if watching && self.flight_toggled && self.abilities.flying && self.on_ground {
            self.jump_off(world);
        }
        self.handle_jump(input.jump, world);

        // Slow falling resets the fall distance each tick (`slow_falling_drop`), so only this
        // tick's drop counts on landing, also when a jump in lava turns the fall round
        // (`slow_fall_lava`). Levitation does too (`1.21.11-random-routes` `fuzz_127_90`).
        if self.effects.levitation > 0 || self.effects.slow_falling > 0 {
            self.fall_distance = 0.0;
        }
        let mut fall_damage = 0.0f32;
        let start_box = self.aabb();
        let collided_block = self.step_travel(input, forward, strafe, world);
        // What the player touched acts once they have moved and the drag has slowed them.
        self.slow_on_slime(input.shift, world);
        self.slide_down_honey(&start_box, world);
        self.apply_bubble_columns(world, &start_box);
        let spin_hit = self.spin_attack_check(&start_box, spin_targets);
        if self.can_be_pushed(world) {
            self.push_apart(pushers);
        }
        self.update_frozen(world, &start_box);
        self.stuck = self.grip_after(&start_box, world);

        // A web, bush or powder snow the move went through ends the fall on that tick
        // (`cobweb_landing`, `powder_boots_wall`, `skip_web`).
        let in_web = self.stuck.is_some();
        // Vanilla `checkFallDamage`: on the ground the distance always resets.
        if self.on_ground {
            if self.fall_distance > 0.0
                && collided_block != BlockKind::Slime
                && !self.in_water
                && !in_web
            {
                fall_damage = self.compute_fall_damage(collided_block);
            }
            self.fall_distance = 0.0;
        } else if self.in_water || in_web || self.honey_slide {
            self.fall_distance = 0.0;
        } else if self.move_dy < 0.0 {
            if self.touching_water(world) {
                self.fall_distance = 0.0;
            } else {
                self.fall_distance -= f64::from(self.move_dy as f32);
            }
        }

        // Touching the ground ends a flight once the player has moved, before the pose is set.
        self.flight_landed = self.on_ground && self.abilities.flying && !self.spectator;
        if self.flight_landed {
            self.abilities.flying = false;
        }

        if self.pose != Pose::Sleeping && self.can_fit_pose(Pose::Swimming, world) {
            let wanted = if self.swimming {
                Pose::Swimming
            } else if self.fall_flying {
                Pose::FallFlying
            } else if self.spin_attack {
                Pose::SpinAttack
            } else if input.shift && !self.abilities.flying {
                Pose::Crouching
            } else {
                Pose::Standing
            };
            self.pose = self.fitting_pose(wanted, world);
        }

        let move_packet = if watching {
            None
        } else {
            self.build_move_packet()
        };
        TickOutput {
            input_packet,
            move_packet,
            client_tick_end: ClientTickEnd,
            pose_changed: self.pose != prev_pose,
            fall_damage,
            start_gliding,
            spin_hit,
        }
    }

    /// Using an item keeps a sprint from starting (unless its `use_effects`
    /// allow sprinting), but a running sprint goes on: the 1.21.11 traces
    /// `eat_sprint` and `shield_sprint` keep sprinting through the use.
    fn blocks_sprint_start(&self, input: Input, under_water: bool) -> bool {
        (input.using_item && !self.use_effects.can_sprint)
            || ((self.crouching || (self.pose == Pose::Swimming && !self.in_water)) && !under_water)
    }

    fn update_sprinting(&mut self, input: Input, under_water: bool) {
        let has_food = self.food_level > 6 || self.abilities.may_fly;
        let shallow = self.in_water && !under_water && !self.abilities.flying;
        let wall = self.horizontal_collision && !self.minor_horizontal_collision && !self.swimming;
        let blocked = self.blocks_sprint_start(input, under_water);
        let tapped = self.tap_forward(input, blocked);
        if !self.sprinting
            && (input.sprint || tapped)
            && input.has_forward_impulse()
            && !blocked
            && has_food
            && !wall
            && !shallow
            // Nobody starts to sprint while gliding (`glide_sprint_key`), but for a dive
            // (`glide_into_water_sprint`).
            && (!self.fall_flying || under_water)
            && self.effects.blindness == 0
        {
            self.set_sprinting(true);
        }
        if !self.sprinting {
            return;
        }
        let stop = if self.swimming {
            !has_food
                || self.effects.blindness > 0
                || !self.in_water
                || (!input.has_forward_impulse() && !self.on_ground && !input.shift)
        } else {
            !input.has_forward_impulse()
                || !has_food
                || wall
                || self.effects.blindness > 0
                || shallow
        };
        if stop {
            self.set_sprinting(false);
        }
    }

    /// Whether the forward key went down a second time within the sprint window. Walking back,
    /// sneaking and using an item in between start the count over (`1.21.11-double-tap`).
    pub fn tap_forward(&mut self, input: Input, blocked: bool) -> bool {
        let forward = input.has_forward_impulse();
        let pressed = forward && !self.forward_was_down;
        self.forward_was_down = forward;
        self.sprint_tap = self.sprint_tap.saturating_sub(1);
        if blocked || input.backward {
            self.sprint_tap = 0;
        }
        if !pressed || blocked {
            return false;
        }
        let tapped = self.sprint_tap > 0;
        self.sprint_tap = if tapped { 0 } else { self.sprint_window };
        tapped
    }

    fn refresh_eyes_in_water(&mut self, world: &impl CollisionWorld) {
        let eye_y = self.position[1] + f64::from(self.eye_height());
        let (x, y, z) = (
            floor_double(self.position[0]),
            floor_double(eye_y),
            floor_double(self.position[2]),
        );
        self.eyes_in_water = f64::from(y as f32 + fluid_height(world, x, y, z)) > eye_y
            && !world.fluid_state(x, y, z).is_empty();
    }

    fn feet_in_scaffolding(&self, world: &impl CollisionWorld) -> bool {
        let [x, y, z] = self.position.map(floor_double);
        matches!(
            world.block_physics(x, y, z).kind,
            BlockKind::Scaffolding { .. }
        )
    }

    fn feet_climbable(&self, world: &impl CollisionWorld) -> bool {
        let [x, y, z] = self.position.map(floor_double);
        let here = world.block_physics(x, y, z);
        // An open trapdoor right above a ladder that faces the same way is climbed like it
        // (`trapdoor_same`); one that faces elsewhere, or sits on another trapdoor, is not
        // (`trapdoor_other`, `trapdoor_two`).
        here.kind.is_climbable()
            || here
                .ladder_top
                .is_some_and(|ladder| world.block_physics(x, y - 1, z).kind == ladder)
    }

    /// The server's freeze counter (entity data 7) replaces the client's.
    pub fn set_ticks_frozen(&mut self, ticks: i32) {
        self.ticks_frozen = ticks;
    }

    /// Notes whether the body already touches powder snow (a player placed into the world or
    /// a replay that starts mid-scenario), so the first tick counts it like the later ones.
    pub fn prime_powder_contact(&mut self, world: &impl CollisionWorld) {
        let now = self.aabb();
        self.powder_touched = powder_contact(world, &now, &now).0;
    }

    /// How far the body has frozen, 0 to 1 (140 ticks is all the way).
    pub fn percent_frozen(&self) -> f32 {
        self.ticks_frozen.clamp(0, FREEZE_TICKS) as f32 / FREEZE_TICKS as f32
    }

    /// One tick of the freeze counter after the move (`freeze_stand`, `freeze_walk_out`,
    /// `powder_route_bare` against the real client): it counts 1 when the body touched powder
    /// snow where the last tick ended and 1 more when the move took the body into a powder snow
    /// block it was not in before. Leather armour stops both. It tops out at 140.
    fn update_frozen(&mut self, world: &impl CollisionWorld, start: &Aabb) {
        let touched_before = self.powder_touched;
        let (touched, entered) = powder_contact(world, start, &self.aabb());
        self.powder_touched = touched;
        let mut ticks = self.ticks_frozen;
        if !self.wears_leather_armour {
            ticks += i32::from(touched_before) + i32::from(entered);
            ticks = ticks.min(FREEZE_TICKS.max(self.ticks_frozen));
        }
        self.ticks_frozen = ticks;
    }

    fn feet_in_powder_snow(&self, world: &impl CollisionWorld) -> bool {
        world
            .block_physics(
                floor_double(self.position[0]),
                floor_double(self.position[1]),
                floor_double(self.position[2]),
            )
            .kind
            == BlockKind::PowderSnow
    }

    fn feet_in_water(&self, world: &impl CollisionWorld) -> bool {
        world.has_water(
            floor_double(self.position[0]),
            floor_double(self.position[1]),
            floor_double(self.position[2]),
        )
    }

    fn scan_mediums(&mut self, world: &impl CollisionWorld) {
        let box_now = self.aabb();
        // A body that only leans on a block does not stand in what is inside it
        // (`wet_roots_east`, `wet_ceiling`).
        let min_x = floor_double(box_now.min_x + FLUID_MARGIN);
        let max_x = floor_double(box_now.max_x - FLUID_MARGIN);
        let min_y = floor_double(box_now.min_y + FLUID_MARGIN);
        let max_y = floor_double(box_now.max_y - FLUID_MARGIN);
        let min_z = floor_double(box_now.min_z + FLUID_MARGIN);
        let max_z = floor_double(box_now.max_z - FLUID_MARGIN);

        self.in_water = false;
        self.in_lava = false;
        self.lava_height = 0.0;
        // Only the block the feet are in lets the player climb, not every block the box touches.
        self.on_climbable = self.feet_climbable(world);
        // Powder snow holds a living entity only where its feet are (`powder_walk`).
        self.in_powder_snow = self.feet_in_powder_snow(world);

        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    if world.has_water(x, y, z) && water_reaches(world, x, y, z, box_now.min_y) {
                        self.in_water = true;
                    }
                    if world.block_physics(x, y, z).kind == BlockKind::Lava {
                        let top = f64::from(y)
                            + if world.block_physics(x, y + 1, z).kind == BlockKind::Lava {
                                1.0
                            } else {
                                f64::from(f32::from(world.lava_state(x, y, z).amount) / 9.0f32)
                            };
                        let feet = box_now.min_y + 0.001;
                        if top >= feet {
                            self.in_lava = true;
                            self.lava_height = self.lava_height.max(top - feet);
                        }
                    }
                }
            }
        }
    }

    /// What the move from `start` to here leaves of the next one.
    fn grip_after(&self, start: &Aabb, world: &impl CollisionWorld) -> Option<[f64; 3]> {
        let weaving = self.effects.weaving > 0;
        footing::grip(&self.aabb(), start, self.position, weaving, world)
    }

    /// Whether water touches the player's box where it is now.
    fn touching_water(&self, world: &impl CollisionWorld) -> bool {
        let bounds = self.aabb();
        let range =
            |lo: f64, hi: f64| floor_double(lo + FLUID_MARGIN)..=floor_double(hi - FLUID_MARGIN);
        for y in range(bounds.min_y, bounds.max_y) {
            for z in range(bounds.min_z, bounds.max_z) {
                for x in range(bounds.min_x, bounds.max_x) {
                    if world.has_water(x, y, z) && water_reaches(world, x, y, z, bounds.min_y) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Water carries the player along (a current moves a swimmer, not a flier): the flow of
    /// each water block the box touches, weaker in shallow water, averaged. It acts at the
    /// start of each tick and, for a player who came into the water during the move, once more
    /// where the move ended.
    /// A body stuck in blocks is pushed out sideways at 0.1 blocks a tick. Four points around
    /// the feet look for it, one after the other; each that is in a block column no body fits in
    /// takes the nearest side without one, and a later point overrides an earlier one on the same
    /// axis (fitted to the 410 places of `1.21.11-push-out`). A block that ends below the feet is
    /// in nobody's way: whoever stands on soul sand, mud, farmland or a path is as high as its
    /// cell, but not in it (`1.21.11-push-out-low`).
    fn push_out_of_blocks(&mut self, world: &impl CollisionWorld) {
        if self.no_clip {
            return;
        }
        let bounds = self.aabb();
        let reach = (bounds.max_x - bounds.min_x) * PUSH_OUT_REACH;
        let cells = floor_double(bounds.min_y + 1.0e-7)..=floor_double(bounds.max_y - 1.0e-7);
        let in_the_way = |x: i32, y: i32, z: i32| {
            with_boxes(|boxes| {
                world.block_boxes(x, y, z, boxes);
                boxes
                    .iter()
                    .any(|b| b.max_y > bounds.min_y + 1.0e-7 && b.min_y < bounds.max_y - 1.0e-7)
            })
        };
        let stuck = |x: i32, z: i32| {
            cells
                .clone()
                .any(|y| world.suffocates(x, y, z) && in_the_way(x, y, z))
        };
        for (side_x, side_z) in [(-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (1.0, 1.0)] {
            let x = self.position[0] + side_x * reach;
            let z = self.position[2] + side_z * reach;
            let (cell_x, cell_z) = (floor_double(x), floor_double(z));
            if !stuck(cell_x, cell_z) {
                continue;
            }
            let (in_x, in_z) = (x - f64::from(cell_x), z - f64::from(cell_z));
            let mut nearest = f64::MAX;
            let mut out = None;
            for (dx, dz, distance) in [
                (-1, 0, in_x),
                (1, 0, 1.0 - in_x),
                (0, -1, in_z),
                (0, 1, 1.0 - in_z),
            ] {
                if distance < nearest && !stuck(cell_x + dx, cell_z + dz) {
                    nearest = distance;
                    out = Some((dx, dz));
                }
            }
            match out {
                Some((0, dz)) => self.velocity[2] = PUSH_OUT_SPEED * f64::from(dz),
                Some((dx, _)) => self.velocity[0] = PUSH_OUT_SPEED * f64::from(dx),
                None => {}
            }
        }
    }

    fn push_by_water(&mut self, world: &impl CollisionWorld) {
        self.water_height = self.push_by_fluid(world, false, WATER_PUSH);
    }

    /// The flow push of whichever fluid `world` calls its fluid; returns how deep the fluid
    /// stands over the feet.
    fn push_by_fluid(&mut self, world: &impl CollisionWorld, lava: bool, strength: f64) -> f64 {
        let bounds = self.aabb();
        let (min_x, max_x) = (
            floor_double(bounds.min_x + 0.001),
            (bounds.max_x - 0.001).ceil() as i32,
        );
        let (min_y, max_y) = (
            floor_double(bounds.min_y + 0.001),
            (bounds.max_y - 0.001).ceil() as i32,
        );
        let (min_z, max_z) = (
            floor_double(bounds.min_z + 0.001),
            (bounds.max_z - 0.001).ceil() as i32,
        );
        let feet = bounds.min_y + 0.001;
        let mut height = 0.0f64;
        let mut push = [0.0f64; 3];
        let mut count = 0u32;
        for x in min_x..max_x {
            for y in min_y..max_y {
                for z in min_z..max_z {
                    if fluid_in(world, lava, x, y, z).is_empty() {
                        continue;
                    }
                    let top = f64::from(y as f32 + fluid_height_of(world, lava, x, y, z));
                    if top < feet {
                        continue;
                    }
                    height = height.max(top - feet);
                    if self.abilities.flying {
                        continue;
                    }
                    let mut flow = water_flow(world, lava, x, y, z);
                    if height < 0.4 {
                        for axis in &mut flow {
                            *axis *= height;
                        }
                    }
                    for axis in 0..3 {
                        push[axis] += flow[axis];
                    }
                    count += 1;
                }
            }
        }
        let length = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if length <= 0.0 {
            return height;
        }
        let share = 1.0 / f64::from(count);
        let mut push = push.map(|axis| axis * share * strength);
        let push_length = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if self.velocity[0].abs() < 0.003
            && self.velocity[2].abs() < 0.003
            && push_length < MIN_WATER_PUSH
        {
            push = push.map(|axis| axis / push_length * MIN_WATER_PUSH);
        }
        for (velocity, delta) in self.velocity.iter_mut().zip(push) {
            *velocity += delta;
        }
        height
    }

    fn handle_jump(&mut self, jump: bool, world: &impl CollisionWorld) {
        // Only a held key waits for the next jump: one tick without it, and the next press jumps
        // as soon as there is ground (`1.21.11-edge-air`, `tap_still`).
        if !jump {
            self.jump_cooldown = 0;
        }
        if !jump || self.abilities.flying {
            return;
        }
        // Standing on the bottom of shallow liquid still jumps; deeper liquid (or no ground)
        // swims up.
        let threshold = if self.eye_height() < 0.4 { 0.0 } else { 0.4 };
        let in_water = self.in_water && self.water_height > 0.0;
        let height = if self.in_lava {
            self.lava_height
        } else {
            self.water_height
        };
        if (in_water || self.in_lava) && (!self.on_ground || height > threshold) {
            self.velocity[1] += 0.03999999910593033;
            return;
        }
        if (self.on_ground || in_water) && self.jump_cooldown == 0 {
            self.jump_off(world);
            // Also after a jump without power (`jump_strength_limits`).
            self.jump_cooldown = 10;
        }
    }

    fn jump_off(&mut self, world: &impl CollisionWorld) {
        let boost = if self.effects.jump_boost > 0 {
            0.1f32 * f32::from(self.effects.jump_boost)
        } else {
            0.0
        };
        let factor = self.movement_factor(world, |p| p.jump_factor);
        let power = self.attributes.jump_strength as f32 * factor + boost;
        // No jump power, no jump: the player stays on the ground (`jump_strength_zero`).
        if power <= 1.0e-5 {
            return;
        }
        // A jump never takes from a motion that is faster already: a bounce off slime
        // (`slime_hold_jump`) or a blast from below (`blast_with_jump`).
        self.velocity[1] = self.velocity[1].max(f64::from(power));
        if self.sprinting {
            let rad = self.yaw * DEG_TO_RAD;
            self.velocity[0] -= f64::from(sin(rad)) * 0.2;
            self.velocity[2] += f64::from(cos(rad)) * 0.2;
        }
    }

    fn step_travel(
        &mut self,
        input: Input,
        forward: f32,
        strafe: f32,
        world: &impl CollisionWorld,
    ) -> BlockKind {
        self.move_input = (strafe, forward);
        let support = self.supporting_block(world);

        if self.abilities.flying {
            // Flying doubles the speed while sprinting. The vertical keys add to the
            // velocity first; the vertical velocity then keeps 60 % of that sum whatever
            // the move hit (a ceiling does not stop it). The fall distance restarts each
            // tick, so only this tick's drop is counted.
            let speed = if self.sprinting {
                self.abilities.flying_speed * 2.0
            } else {
                self.abilities.flying_speed
            };
            self.fall_distance = 0.0;
            let steered = self.watched_eye.is_none();
            if input.jump && steered {
                self.velocity[1] += f64::from(self.abilities.flying_speed * 3.0);
            }
            if input.shift && steered {
                self.velocity[1] -= f64::from(self.abilities.flying_speed * 3.0);
            }
            let kept_y = self.velocity[1] * 0.6;
            // Until the server ends the glide, a new spectator goes on gliding (`switch_elytra`).
            if self.no_clip && self.fall_flying {
                self.apply_elytra_travel();
                let _ = self.move_and_collide(world, false);
                self.velocity[1] = kept_y;
                return BlockKind::Air;
            }
            // A flyer still standing on the ground walks on it (`1.21.11-spectator-unlisted`).
            let (speed, friction) = if self.on_ground {
                let slip = self.block_below(world).friction;
                let ground = self.effective_ground_speed() * (0.21600002 / (slip * slip * slip));
                (ground, f64::from(slip * 0.91f32))
            } else {
                (speed, f64::from(0.91f32))
            };
            self.move_relative(speed, strafe, forward);
            let res = self.move_and_collide(world, false);
            self.velocity[0] *= friction;
            self.velocity[1] = kept_y;
            self.velocity[2] *= friction;
            return if res.collided_y {
                support.kind
            } else {
                BlockKind::Air
            };
        }

        if self.in_water {
            let mut drag = if self.sprinting { 0.9f32 } else { 0.8f32 };
            let eff = self.attributes.water_movement_efficiency.clamp(0.0, 1.0);
            let mut speed = 0.02f32;
            if eff > 0.0 {
                // Off the ground half of it counts, for the drag and for the push of the keys
                // (`strider3_sprint_swim`).
                let share = if self.on_ground {
                    eff as f32
                } else {
                    eff as f32 * 0.5
                };
                drag += (0.54600006 - drag) * share;
                speed += (self.effective_ground_speed() - speed) * share;
            }
            if self.effects.dolphins_grace > 0 {
                drag = 0.96;
            }
            self.move_relative(speed, strafe, forward);
            if self.swimming {
                let look_y = -f64::from(sin(self.pitch * DEG_TO_RAD));
                let step = if look_y < -0.2 { 0.085 } else { 0.06 };
                let [hx, hy, hz] = [
                    floor_double(self.position[0]),
                    floor_double(self.position[1] + 0.9),
                    floor_double(self.position[2]),
                ];
                if look_y <= 0.0
                    || input.jump
                    || world.has_water(hx, hy, hz)
                    || world.block_physics(hx, hy, hz).is_liquid()
                {
                    self.velocity[1] += (look_y - self.velocity[1]) * step;
                }
            }
            let falling = self.velocity[1] <= 0.0;
            let gravity = self.falling_gravity();
            let res = self.move_and_collide(world, false);
            self.slow_by_floor(world);
            if res.horizontal_collision && self.feet_climbable(world) {
                self.velocity[1] = 0.2;
            }
            self.velocity[0] *= f64::from(drag);
            self.velocity[1] *= f64::from(0.8f32);
            self.velocity[2] *= f64::from(drag);
            if gravity != 0.0 && !self.sprinting {
                let sink = gravity / 16.0;
                self.velocity[1] = if falling
                    && (self.velocity[1] - 0.005).abs() >= 0.003
                    && (self.velocity[1] - sink).abs() < 0.003
                {
                    -0.003
                } else {
                    self.velocity[1] - sink
                };
            }
            if res.horizontal_collision && self.can_hop_out_of_fluid(world) {
                self.velocity[1] = 0.30000001192092896;
            }
            return support.kind;
        }

        if self.in_lava {
            let falling = self.velocity[1] <= 0.0;
            let gravity = self.falling_gravity();
            self.move_relative(0.02, strafe, forward);
            let res = self.move_and_collide(world, false);
            self.slow_by_floor(world);
            let threshold = if self.eye_height() < 0.4 { 0.0 } else { 0.4 };
            if self.lava_height <= threshold {
                self.velocity[0] *= 0.5;
                self.velocity[1] *= f64::from(0.8f32);
                self.velocity[2] *= 0.5;
                if gravity != 0.0 && !self.sprinting {
                    let sink = gravity / 16.0;
                    self.velocity[1] = if falling
                        && (self.velocity[1] - 0.005).abs() >= 0.003
                        && (self.velocity[1] - sink).abs() < 0.003
                    {
                        -0.003
                    } else {
                        self.velocity[1] - sink
                    };
                }
            } else {
                self.velocity[0] *= 0.5;
                self.velocity[1] *= 0.5;
                self.velocity[2] *= 0.5;
            }
            self.velocity[1] -= gravity / 4.0;
            if res.horizontal_collision && self.can_hop_out_of_fluid(world) {
                self.velocity[1] = 0.30000001192092896;
            }
            return BlockKind::Lava;
        }

        if self.fall_flying {
            if self.velocity[1] > GLIDE_FALL_CLAMP_SPEED && self.fall_distance > 1.0 {
                self.fall_distance = 1.0;
            }
            self.apply_elytra_travel();
            let _ = self.move_and_collide(world, false);
            return support.kind;
        }

        let friction = if self.on_ground {
            self.block_below(world).friction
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
            self.fall_distance = 0.0;
            self.velocity[0] = self.velocity[0].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            self.velocity[2] = self.velocity[2].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            self.velocity[1] = self.velocity[1].max(-CLIMB_SPEED);
            // Sneaking holds on to a ladder, but climbs down scaffolding (`scaffold_sneak_down`).
            if input.shift && self.velocity[1] < 0.0 && !self.feet_in_scaffolding(world) {
                self.velocity[1] = 0.0;
            }
        }

        let check_edge = input.shift && self.velocity[1] <= 0.0 && self.edge_holds(world);
        let res = self.move_and_collide(world, check_edge);
        // The hop at a ladder is no rise yet: Slow Falling still counts (`mix_2_03`, `mix_2_20`).
        let gravity = self.falling_gravity();

        // Leather boots climb out of powder snow like a ladder (`powder_walk_boots`).
        if (res.horizontal_collision || input.jump)
            && (self.feet_climbable(world)
                || (self.wears_leather_boots && (self.powder_last_tick || self.in_powder_snow)))
        {
            self.velocity[1] = 0.2;
        }

        self.slow_by_floor(world);

        if self.effects.levitation > 0 {
            self.velocity[1] +=
                (0.05 * f64::from(self.effects.levitation) - self.velocity[1]) * 0.2;
        } else {
            self.velocity[1] -= gravity;
        }

        self.velocity[0] *= drag_xz;
        self.velocity[1] *= 0.9800000190734863;
        self.velocity[2] *= drag_xz;
        support.kind
    }

    /// Slow Falling weakens gravity for whoever does not rise, in the air, in water and in lava
    /// (`slow_falling_drop`, `slow_fall_water`, `slow_fall_lava`).
    fn falling_gravity(&self) -> f64 {
        if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
            self.attributes.gravity.min(0.01)
        } else {
            self.attributes.gravity
        }
    }

    fn effective_ground_speed(&self) -> f32 {
        let mut base = self.attributes.movement_speed;
        if self.sprint_speed {
            // The bonus is a modifier like the others, so the limit counts for the sum.
            base = in_range("movement_speed", base * (1.0 + SPRINT_SPEED_MODIFIER));
        }
        // Speed and slowness arrive as `movement_speed` modifiers in Update
        // Attributes (`effect.speed`, `effect.slowness`), already in `base`.
        base as f32
    }

    fn apply_elytra_travel(&mut self) {
        let look = view_vector(self.yaw, self.pitch);
        let pitch_rad = self.pitch * DEG_TO_RAD;
        let cos_pitch = libm::cos(f64::from(pitch_rad));
        let cos_sq = cos_pitch * cos_pitch;
        let horiz_look = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let horiz_vel =
            (self.velocity[0] * self.velocity[0] + self.velocity[2] * self.velocity[2]).sqrt();
        let mut gravity = self.attributes.gravity;
        if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
            gravity = gravity.min(0.01);
        }
        self.velocity[1] += gravity * (-1.0 + cos_sq * 0.75);
        if self.velocity[1] < 0.0 && horiz_look > 0.0 {
            let dive = self.velocity[1] * -0.1 * cos_sq;
            self.velocity[0] += look[0] * dive / horiz_look;
            self.velocity[1] += dive;
            self.velocity[2] += look[2] * dive / horiz_look;
        }
        if pitch_rad < 0.0 && horiz_look > 0.0 {
            let climb = horiz_vel * -f64::from(sin(pitch_rad)) * 0.04;
            self.velocity[0] -= look[0] * climb / horiz_look;
            self.velocity[1] += climb * 3.2;
            self.velocity[2] -= look[2] * climb / horiz_look;
        }
        if horiz_look > 0.0 {
            self.velocity[0] += (look[0] / horiz_look * horiz_vel - self.velocity[0]) * 0.1;
            self.velocity[2] += (look[2] / horiz_look * horiz_vel - self.velocity[2]) * 0.1;
        }
        self.velocity[0] *= GLIDE_DRAG_XZ;
        self.velocity[1] *= GLIDE_DRAG_Y;
        self.velocity[2] *= GLIDE_DRAG_XZ;
    }

    /// A Riptide release: adds the launch to the velocity, starts the 20 tick spin and, from
    /// the ground, hops up first.
    pub fn start_riptide(&mut self, level: u8, world: &impl CollisionWorld) {
        let strength = 1.5f32 + 0.75f32 * f32::from(level.saturating_sub(1));
        let yaw = self.yaw * DEG_TO_RAD;
        let pitch = self.pitch * DEG_TO_RAD;
        let x = -sin_wide(yaw) * cos_wide(pitch);
        let y = -sin_wide(pitch);
        let z = cos_wide(yaw) * cos_wide(pitch);
        let scale = strength / sqrt_float(x * x + y * y + z * z);
        self.velocity[0] += f64::from(x * scale);
        self.velocity[1] += f64::from(y * scale);
        self.velocity[2] += f64::from(z * scale);
        self.spin_ticks = SPIN_ATTACK_TICKS;
        if self.on_ground {
            let velocity = self.velocity;
            let (previous, collision) = (self.prev_horizontal_collision, self.horizontal_collision);
            self.velocity = [0.0, RIPTIDE_HOP, 0.0];
            let hop = self.move_and_collide(world, false);
            self.velocity = velocity;
            if hop.collided_y {
                self.velocity[1] = 0.0;
            }
            self.prev_horizontal_collision = previous;
            self.horizontal_collision = collision;
        }
    }

    /// The spin attack's part of a tick, after the move: the box swept from `start` to now
    /// touches a living entity (it bounces the player back and ends the spin) or nothing but a
    /// wall (it ends the spin). Returns the index of the entity hit.
    fn spin_attack_check(&mut self, start: &Aabb, targets: &[SpinTarget]) -> Option<usize> {
        if self.spin_ticks == 0 {
            return None;
        }
        self.spin_ticks -= 1;
        let swept = start.union(&self.aabb());
        let mut touched = false;
        for (index, target) in targets.iter().enumerate() {
            if !swept.intersects(&target.bounds) {
                continue;
            }
            touched = true;
            if target.living {
                self.spin_ticks = 0;
                for axis in &mut self.velocity {
                    *axis *= -0.2;
                }
                return Some(index);
            }
        }
        if !touched && self.horizontal_collision {
            self.spin_ticks = 0;
        }
        None
    }

    fn can_start_gliding(&self) -> bool {
        !self.fall_flying
            && !self.on_climbable
            && !self.in_water
            && !self.on_ground
            && !self.abilities.flying
            && self.effects.levitation == 0
            && self.has_glider
    }

    /// A firework rocket flying with the player pushes it along its look direction.
    pub fn apply_rocket_boost(&mut self) {
        if !self.fall_flying {
            return;
        }
        let look = view_vector(self.yaw, self.pitch);
        for (velocity, look_axis) in self.velocity.iter_mut().zip(look) {
            *velocity += look_axis * 0.1 + (look_axis * 1.5 - *velocity) * 0.5;
        }
    }

    /// After the tick's move, every bubble column block the box overlaps where it ended
    /// pushes the player: up or down, harder where air is above the block.
    fn apply_bubble_columns(&mut self, world: &impl CollisionWorld, start: &Aabb) {
        self.velocity[1] = footing::pushed_by_columns(self.velocity[1], &self.aabb(), start, world);
    }

    /// Whether the box moved on by the leftover velocity and 0.6 above where this tick's move
    /// ended is free of blocks and of any liquid, the ledge hop out of the water.
    fn can_hop_out_of_fluid(&self, world: &impl CollisionWorld) -> bool {
        let shifted = self.aabb().offset(
            self.velocity[0],
            self.velocity[1] + 0.6000000238418579 - self.move_dy,
            self.velocity[2],
        );
        if has_collision(&shifted, world) {
            return false;
        }
        for y in floor_double(shifted.min_y)..=floor_double(shifted.max_y) {
            for z in floor_double(shifted.min_z)..=floor_double(shifted.max_z) {
                for x in floor_double(shifted.min_x)..=floor_double(shifted.max_x) {
                    if world.has_water(x, y, z) || world.block_physics(x, y, z).is_liquid() {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Walking on slime slows the player by how little they move vertically, from the motion that is
    /// left at the end of the tick (`slime_walk`), under water too (`mix_1_14`).
    fn slow_on_slime(&mut self, shift: bool, world: &impl CollisionWorld) {
        if !self.on_ground || shift || self.abilities.flying || self.velocity[1].abs() >= 0.1 {
            return;
        }
        let [x, y, z] = self.block_below_pos(world);
        if world.block_physics(x, y, z).kind == BlockKind::Slime {
            let factor = 0.4 + self.velocity[1].abs() * 0.2;
            self.velocity[0] *= factor;
            self.velocity[2] *= factor;
        }
    }

    /// A falling player pressed against the side of a honey block slides at 0.05 a tick, and a
    /// faster fall takes its sideways motion with it (`honey_wall`). The blocks are the ones the
    /// move touched from its start on (`mix_1_05`, `mix_2_15`). How fast the fall was is worked out
    /// back from the motion after gravity and drag, always with the usual gravity: with Slow Falling
    /// a fall of 0.1 does not slide yet (`mix_2_24`).
    fn slide_down_honey(&mut self, start: &Aabb, world: &impl CollisionWorld) {
        const GRAVITY: f64 = 0.08;
        const DRAG: f64 = 0.9800000190734863;
        if self.on_ground || self.velocity[1] / DRAG + GRAVITY >= -GRAVITY {
            return;
        }
        let reach = 0.4375
            + f64::from(
                self.pose
                    .scaled_dimensions(self.attributes.scale as f32)
                    .width,
            ) / 2.0;
        let feet = self.position;
        let mut slides = false;
        footing::crossed(&self.aabb(), start, |x, y, z| {
            slides |= world.block_physics(x, y, z).kind == BlockKind::Honey
                && feet[1] <= f64::from(y) + 0.9375 - 1.0e-7
                && ((f64::from(x) + 0.5 - feet[0]).abs() + 1.0e-7 > reach
                    || (f64::from(z) + 0.5 - feet[2]).abs() + 1.0e-7 > reach);
        });
        if slides {
            let fall = self.velocity[1] / DRAG + GRAVITY;
            if fall < -0.13 {
                self.velocity[0] *= -0.05 / fall;
                self.velocity[2] *= -0.05 / fall;
            }
            self.velocity[1] = (-0.05 - GRAVITY) * DRAG;
            self.honey_slide = true;
        }
    }

    /// The speed factor of the floor, before any drag. Water and lava do not stop it
    /// (`water_honey`, `lava_honey`), gliding does (`glide_honey`). `movement_efficiency` takes
    /// its share of the slowing away: 0.4 becomes 0.46, 0.55, 0.7, 0.94 and 1 at 0.1, 0.25, 0.5,
    /// 0.9 and 1 (`efficiency_soul_sand`, `efficiency_honey`).
    fn slow_by_floor(&mut self, world: &impl CollisionWorld) {
        let floor = self.movement_factor(world, |p| p.speed_factor);
        let factor = f64::from(floor + self.attributes.movement_efficiency as f32 * (1.0 - floor));
        self.velocity[0] *= factor;
        self.velocity[2] *= factor;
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
        let in_water = matches!(
            here.kind,
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
        );
        if factor != 1.0 || in_water {
            return factor;
        }
        let [bx, by, bz] = self.block_below_pos(world);
        pick(world.block_physics(bx, by, bz))
    }

    /// The block whose friction and speed factor move the player: the one under the block
    /// the player rests on, or under the feet in the air.
    fn block_below(&self, world: &impl CollisionWorld) -> crate::collision::BlockPhysics {
        let [x, y, z] = self.block_below_pos(world);
        world.block_physics(x, y, z)
    }

    fn block_below_pos(&self, world: &impl CollisionWorld) -> [i32; 3] {
        footing::block_below(self.main_support, self.position, world)
    }

    fn update_main_support(&mut self, world: &impl CollisionWorld, dx: f64, dz: f64) {
        self.main_support = footing::support(
            None,
            (&self.aabb(), self.position),
            (self.on_ground, true),
            [dx, dz],
            world,
        );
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
        if below.kind.is_fence_or_wall() {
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

    /// Moves the player by `by` and leaves their motion as it is, unless they bump into something.
    /// What holds the player does not slow this, but takes the motion as in a move of their own
    /// (`push_web`).
    pub(crate) fn shove(&mut self, by: [f64; 3], world: &impl CollisionWorld) {
        let start = self.aabb();
        if self.stuck.take().is_some() && !self.abilities.flying {
            self.velocity = [0.0; 3];
        }
        let motion = std::mem::replace(&mut self.velocity, by);
        let moved = self.move_and_collide(world, false);
        self.velocity = motion;
        let stopped = [moved.collided_x, moved.collided_y, moved.collided_z];
        for (axis, stopped) in stopped.into_iter().enumerate() {
            if stopped {
                self.velocity[axis] = 0.0;
            }
        }
        self.stuck = self.grip_after(&start, world);
    }

    /// What stops a move up or down decides what is left of the motion, after the move: from above,
    /// `support` still names the air the player fell through (`slime_landing`). It is the block 0.2
    /// below the feet: a slab on slime does not spring, a trapdoor does (`cover_slime`). Slime and
    /// beds only turn a fall round. Who rises off them keeps the motion under a ceiling and up a
    /// step (`bed_ceiling`, `slime_step_on_slime`). A glide ends in a bounce too
    /// (`glide_onto_slime`), and so does a dive (`slime_in_water`, `slime_in_lava`).
    fn spring_back(
        &mut self,
        res: &crate::collision::CollisionResult,
        speed: f64,
        world: &impl CollisionWorld,
    ) {
        if !res.collided_y || self.descending {
            return;
        }
        let [x, y, z] = footing::block_under(self.main_support, self.position, 0.2, world);
        let spring = match world.block_physics(x, y, z).kind {
            BlockKind::Slime => 1.0,
            BlockKind::Bed(_) => BED_BOUNCE,
            _ => return,
        };
        self.velocity[1] = if speed < 0.0 { -speed * spring } else { speed };
    }

    fn move_and_collide(
        &mut self,
        world: &impl CollisionWorld,
        check_sneak_edge: bool,
    ) -> crate::collision::CollisionResult {
        // Nothing holds a flying player.
        let grip = self.stuck.take().filter(|_| !self.abilities.flying);
        if let Some(grip) = grip {
            for (axis, left) in self.velocity.iter_mut().zip(grip) {
                *axis *= left;
            }
        }
        let (mut dx, dy, mut dz) = (self.velocity[0], self.velocity[1], self.velocity[2]);
        self.move_velocity = self.velocity;
        let start = self.aabb();
        let view = WalkerView {
            inner: world,
            feet_y: self.position[1],
            falling: self.fall_distance > 2.5,
            walker: self.wears_leather_boots && !self.descending,
            descending: self.descending,
        };
        let world = &view;
        if check_sneak_edge {
            (dx, dz) = self.back_off_from_edge(dx, dz, world);
        }
        let res = collide_swept(
            &start,
            dx,
            dy,
            dz,
            self.attributes.step_height,
            self.on_ground,
            world,
        );
        let moved = res.dx * res.dx + res.dy * res.dy + res.dz * res.dz;
        // Only a move something cut short can be too short to count: sinking out of a web by
        // 2.5e-4 does (`web_over_water`).
        if moved > MIN_MOVE_SQ || dx * dx + dy * dy + dz * dz - moved < MIN_MOVE_SQ {
            self.position[0] += res.dx;
            self.position[1] += res.dy;
            self.position[2] += res.dz;
        }
        self.move_dy = res.dy;
        self.prev_horizontal_collision = self.horizontal_collision;
        self.horizontal_collision = res.horizontal_collision;
        self.minor_horizontal_collision =
            res.horizontal_collision && self.collision_is_minor(res.dx, res.dz);
        self.vertical_collision = res.collided_y;
        self.on_ground = res.collided_y && dy < 0.0;
        self.update_main_support(world, res.dx, res.dz);
        if res.collided_x {
            self.velocity[0] = 0.0;
        }
        if res.collided_y {
            self.velocity[1] = 0.0;
        }
        if res.collided_z {
            self.velocity[2] = 0.0;
        }
        // Stuck in a block, a move leaves no motion behind (`cobweb_landing`, `powder_fall`,
        // `bush_fall`), also in a glide or in water (`glide_web_wall`, `web_over_water`), and does
        // not spring off slime (`web_on_slime`).
        if grip.is_some() {
            self.velocity = [0.0; 3];
        } else {
            self.spring_back(&res, dy, world);
        }
        // A player who was out of the water and ends the move in it is pushed there too,
        // before the travel's friction (`flow_jump`, `flow_shallow_jump`).
        if !self.in_water {
            self.push_by_water(world);
        }
        res
    }

    /// A collision is minor when the player still moved, and moved within about 8 degrees
    /// of where the held keys point: brushing a wall or climbing a step, not pushing into it.
    fn collision_is_minor(&self, dx: f64, dz: f64) -> bool {
        // Single precision limits, as the real client compares them.
        const MIN_LENGTH_SQ: f64 = 1.0e-5f32 as f64;
        const MAX_ANGLE: f64 = 0.139_626_34f32 as f64;
        let moved_sq = dx * dx + dz * dz;
        if moved_sq < MIN_LENGTH_SQ {
            return false;
        }
        let rad = self.yaw * DEG_TO_RAD;
        let (s, c) = (f64::from(sin(rad)), f64::from(cos(rad)));
        let (strafe, forward) = (f64::from(self.move_input.0), f64::from(self.move_input.1));
        let g = strafe * c - forward * s;
        let h = forward * c + strafe * s;
        let wanted_sq = g * g + h * h;
        if wanted_sq < MIN_LENGTH_SQ {
            return false;
        }
        libm::acos((g * dx + h * dz) / (wanted_sq * moved_sq).sqrt()) < MAX_ANGLE
    }

    /// Whether the feet, moved by `dx`, `dz`, have a floor at most `depth` below them. Only what
    /// is under the feet holds the player: a wall beside the body at foot level does not
    /// (`1.21.11-sneak-edge`).
    fn floor_under(&self, dx: f64, dz: f64, depth: f64, world: &impl CollisionWorld) -> bool {
        floor_within(&self.aabb().offset(dx, 0.0, dz), depth, world)
    }

    /// How deep a step down is, in single precision (`1.21.11-edge-fine` `beyond_half`: a floor
    /// 0.6 below the feet is a step away).
    fn step_depth(&self) -> f64 {
        f64::from(self.attributes.step_height as f32)
    }

    /// Whether an edge holds a sneaking player: on the ground, and in the air as long as the whole
    /// fall, from its start down to a floor under the feet, is no deeper than a step
    /// (`1.21.11-edge-air`: 169 moves held and 45 not, with step heights of 0.3, 0.6 and 1). The
    /// limit is sharp: 1e-7 beyond it still holds, 5e-7 does not (`1.21.11-edge-tiny`).
    fn edge_holds(&self, world: &impl CollisionWorld) -> bool {
        self.on_ground || {
            let left = self.step_depth() - self.fall_distance;
            left > 0.0 && self.floor_under(0.0, 0.0, left, world)
        }
    }

    fn back_off_from_edge(
        &self,
        mut dx: f64,
        mut dz: f64,
        world: &impl CollisionWorld,
    ) -> (f64, f64) {
        // The walk back below takes a step of 0.05 at a time.
        if !(dx.abs() <= MAX_EDGE_MOVE && dz.abs() <= MAX_EDGE_MOVE) {
            return (dx, dz);
        }
        let step = self.step_depth();
        while dx != 0.0 && !self.floor_under(dx, 0.0, step, world) {
            if dx.abs() <= SNEAK_EDGE_STEP {
                dx = 0.0;
            } else if dx > 0.0 {
                dx -= SNEAK_EDGE_STEP;
            } else {
                dx += SNEAK_EDGE_STEP;
            }
        }
        while dz != 0.0 && !self.floor_under(0.0, dz, step, world) {
            if dz.abs() <= SNEAK_EDGE_STEP {
                dz = 0.0;
            } else if dz > 0.0 {
                dz -= SNEAK_EDGE_STEP;
            } else {
                dz += SNEAK_EDGE_STEP;
            }
        }
        while dx != 0.0 && dz != 0.0 && !self.floor_under(dx, dz, step, world) {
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
        let excess = self.fall_distance - self.attributes.safe_fall_distance;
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

    /// The server put the player into the bed at `bed`: the real client moves there, looks
    /// level to the south whichever way the bed faces and keeps falling until the mattress
    /// holds it (`1.21.11-survival-loop`, `21_bed_sleep` and `40` to `42`).
    pub fn lie_down(&mut self, bed: [i32; 3]) {
        self.position = [
            f64::from(bed[0]) + 0.5,
            f64::from(bed[1]) + SLEEPING_HEIGHT,
            f64::from(bed[2]) + 0.5,
        ];
        self.velocity[0] = 0.0;
        self.velocity[2] = 0.0;
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.pose = Pose::Sleeping;
    }

    pub fn get_up(&mut self) {
        if self.pose == Pose::Sleeping {
            self.pose = Pose::Standing;
        }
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

/// Whether `now` touches powder snow, and whether it touches a powder snow block that `before`
/// did not (boxes shrunk by 1e-5 like the real client's inside-block check).
fn powder_contact(world: &impl CollisionWorld, before: &Aabb, now: &Aabb) -> (bool, bool) {
    const EPS: f64 = 1.0e-5;
    let range = |lo: f64, hi: f64| (floor_double(lo + EPS), floor_double(hi - EPS));
    let (bx0, bx1) = range(before.min_x, before.max_x);
    let (by0, by1) = range(before.min_y, before.max_y);
    let (bz0, bz1) = range(before.min_z, before.max_z);
    let (x0, x1) = range(now.min_x, now.max_x);
    let (y0, y1) = range(now.min_y, now.max_y);
    let (z0, z1) = range(now.min_z, now.max_z);
    let (mut touched, mut entered) = (false, false);
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                if world.block_physics(x, y, z).kind != BlockKind::PowderSnow {
                    continue;
                }
                touched = true;
                let was_in = (bx0..=bx1).contains(&x)
                    && (by0..=by1).contains(&y)
                    && (bz0..=bz1).contains(&z);
                entered |= !was_in;
            }
        }
    }
    (touched, entered)
}

/// Whether the water in block `(x, y, z)` reaches up to a box whose bottom is at `min_y`.
/// The height of the water in a block: a full block when water sits above it, else the
/// block's own level.
/// How far the water reaches over the feet of `bounds` (0 when the box touches none): the
/// highest water surface among the blocks the box overlaps, less the feet plus a thousandth.
pub(crate) fn water_depth(world: &impl CollisionWorld, bounds: &Aabb) -> f64 {
    let feet = bounds.min_y + 0.001;
    let (min_x, max_x) = (
        floor_double(bounds.min_x + 0.001),
        (bounds.max_x - 0.001).ceil() as i32,
    );
    let (min_y, max_y) = (floor_double(feet), (bounds.max_y - 0.001).ceil() as i32);
    let (min_z, max_z) = (
        floor_double(bounds.min_z + 0.001),
        (bounds.max_z - 0.001).ceil() as i32,
    );
    let mut depth = 0.0f64;
    for x in min_x..max_x {
        for y in min_y..max_y {
            for z in min_z..max_z {
                if world.fluid_state(x, y, z).is_empty() {
                    continue;
                }
                let top = f64::from(y as f32 + fluid_height(world, x, y, z));
                if top >= feet {
                    depth = depth.max(top - feet);
                }
            }
        }
    }
    depth
}

fn fluid_height(world: &impl CollisionWorld, x: i32, y: i32, z: i32) -> f32 {
    fluid_height_of(world, false, x, y, z)
}

/// The fluid in a block: the water, or the lava when `lava` is set.
pub(crate) fn fluid_in(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> crate::collision::FluidState {
    if lava {
        world.lava_state(x, y, z)
    } else {
        world.fluid_state(x, y, z)
    }
}

pub(crate) fn fluid_height_of(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> f32 {
    let fluid = fluid_in(world, lava, x, y, z);
    if fluid.is_empty() {
        0.0
    } else if fluid_in(world, lava, x, y + 1, z).is_empty() {
        fluid.own_height()
    } else {
        1.0
    }
}

/// Whether the water in the block reaches up to `min_y` (a hair above the feet).
fn water_reaches(world: &impl CollisionWorld, x: i32, y: i32, z: i32, min_y: f64) -> bool {
    f64::from(y as f32 + fluid_height(world, x, y, z)) >= min_y + 0.001
}

/// Whether the block is a wall of the water's channel.
fn blocks_motion(world: &impl CollisionWorld, x: i32, y: i32, z: i32) -> bool {
    world.block_physics(x, y, z).stops_water()
}

/// Whether the block shows a full, sturdy face to water beside it.
fn solid_face(world: &impl CollisionWorld, lava: bool, x: i32, y: i32, z: i32) -> bool {
    fluid_in(world, lava, x, y, z).is_empty()
        && matches!(
            world.block_physics(x, y, z).kind,
            BlockKind::Solid
                | BlockKind::PackedIce
                | BlockKind::BlueIce
                | BlockKind::Slime
                | BlockKind::SoulSoil
                | BlockKind::Mud
        )
}

const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// The unit vector water in the block flows along: towards lower neighbours, down a drop and,
/// for falling water against a wall, straight down.
pub(crate) fn water_flow(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> [f64; 3] {
    let own = fluid_in(world, lava, x, y, z);
    let (mut fx, mut fz) = (0.0f64, 0.0f64);
    for (dx, dz) in HORIZONTAL {
        let beside = fluid_in(world, lava, x + dx, y, z + dz);
        let mut height = beside.own_height();
        let mut diff = 0.0f32;
        if height == 0.0 {
            if !blocks_motion(world, x + dx, y, z + dz) {
                let below = fluid_in(world, lava, x + dx, y - 1, z + dz);
                height = below.own_height();
                if height > 0.0 {
                    diff = own.own_height() - (height - 0.8888889f32);
                }
            }
        } else {
            diff = own.own_height() - height;
        }
        if diff != 0.0 {
            fx += f64::from(dx) * f64::from(diff);
            fz += f64::from(dz) * f64::from(diff);
        }
    }
    let mut flow = [fx, 0.0, fz];
    if own.falling
        && HORIZONTAL.iter().any(|&(dx, dz)| {
            solid_face(world, lava, x + dx, y, z + dz)
                || solid_face(world, lava, x + dx, y + 1, z + dz)
        })
    {
        let length = (fx * fx + fz * fz).sqrt();
        if length > 0.0 {
            flow = [fx / length, 0.0, fz / length];
        }
        flow[1] -= 6.0;
    }
    let length = (flow[0] * flow[0] + flow[1] * flow[1] + flow[2] * flow[2]).sqrt();
    if length < 1.0e-5 {
        [0.0; 3]
    } else {
        [flow[0] / length, flow[1] / length, flow[2] / length]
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

/// The forward and strafe impulses a mount reads from the rider's keys: scaled to 0.98 and kept
/// inside the unit square when two keys are held (the same numbers the rider walks with).
pub fn move_impulses(input: Input) -> (f32, f32) {
    let (mut forward, mut strafe) = impulses(input);
    if forward != 0.0 || strafe != 0.0 {
        let length = sqrt_float(strafe * strafe + forward * forward);
        forward = forward / length * 0.98;
        strafe = strafe / length * 0.98;
        (forward, strafe) = square_movement(forward, strafe);
    }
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
    let x2 = v[0] * cy + z1 * sy;
    let z2 = z1 * cy - v[0] * sy;
    [x2, y1, z2]
}

/// The world a spectator moves in: loaded where the real one is, and empty, without the wall of
/// the world border too (`spectator` in `1.21.11-border`).
struct Void<'a, W: CollisionWorld>(&'a W);

impl<W: CollisionWorld> CollisionWorld for Void<'_, W> {
    fn block_physics(&self, _: i32, _: i32, _: i32) -> crate::collision::BlockPhysics {
        crate::collision::BlockPhysics::AIR
    }

    fn block_boxes(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) {}

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.0.is_loaded(chunk_x, chunk_z)
    }
}

/// The world as seen by one walker, for the blocks whose collision depends on who meets them.
///
/// Powder snow has none, except that a falling body (fall distance above 2.5) lands on its top
/// 0.9 and a walker in leather boots stands on a full block when its feet are above that block and
/// it is not sneaking (`powder_fall_far`, `powder_walk_boots`). Scaffolding holds up whoever is
/// above it and not sneaking, and an overhanging piece also has a floor (`scaffold_overhang`).
struct WalkerView<'a, W: CollisionWorld> {
    inner: &'a W,
    feet_y: f64,
    falling: bool,
    walker: bool,
    descending: bool,
}

impl<W: CollisionWorld> CollisionWorld for WalkerView<'_, W> {
    fn border_walls(&self, body: &Aabb, motion: [f64; 3], out: &mut Vec<Aabb>) {
        self.inner.border_walls(body, motion, out);
    }

    fn block_physics(&self, x: i32, y: i32, z: i32) -> crate::collision::BlockPhysics {
        self.inner.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
        let above = |height: f64| self.feet_y > by + height - f64::from(1.0e-5f32);
        let slab = |from: f64, to: f64| Aabb::new(bx, by + from, bz, bx + 1.0, by + to, bz + 1.0);
        let physics = self.inner.block_physics(x, y, z);
        match physics.kind {
            BlockKind::PowderSnow => {}
            BlockKind::Scaffolding { floor } => {
                if above(1.0) && !self.descending {
                    out.push(slab(0.875, 1.0));
                } else if floor && above(0.0) {
                    out.push(slab(0.0, 0.125));
                }
                return;
            }
            _ => {
                self.inner.boxes_of(physics, x, y, z, out);
                return;
            }
        }
        if self.falling {
            out.push(slab(0.0, f64::from(0.9f32)));
        } else if self.walker && above(1.0) {
            out.push(slab(0.0, 1.0));
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.inner.pick_boxes(x, y, z, out);
    }

    fn suffocates(&self, x: i32, y: i32, z: i32) -> bool {
        self.inner.suffocates(x, y, z)
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.inner.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> crate::collision::FluidState {
        self.inner.fluid_state(x, y, z)
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> crate::collision::FluidState {
        self.inner.lava_state(x, y, z)
    }

    fn dig_world(&self) -> Option<crate::collision::WorldCollider<'_>> {
        self.inner.dig_world()
    }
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
    fn the_sprint_window_is_the_ticks_between_two_presses() {
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let second_press = |window: u8, gap: u32| {
            let mut p = Player::new(0.5, 64.0, 0.5, 0.0, 0.0);
            p.sprint_window = window;
            assert!(!p.tap_forward(forward, false));
            for _ in 1..gap {
                assert!(!p.tap_forward(Input::default(), false));
            }
            p.tap_forward(forward, false)
        };
        assert!(second_press(7, 6) && !second_press(7, 7));
        assert!(second_press(4, 3) && !second_press(4, 4));
        assert!(!second_press(0, 2));
    }

    /// `sprint` in `1.21.11-attribute-values`: with a base of 5000 the real client's speed is 1024.
    #[test]
    fn sprinting_is_not_faster_than_the_limit_of_the_speed() {
        let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
        player.sprint_speed = true;
        for (base, speed) in [
            (0.1, 0.13),
            (700.0, 910.0),
            (900.0, 1024.0),
            (1024.0, 1024.0),
        ] {
            player.attributes.movement_speed = base;
            assert!(
                (player.effective_ground_speed() - speed).abs() < 1e-4,
                "{base}"
            );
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

    /// A blast takes the block below the player and pushes him in the same tick. The real client
    /// stays at the height of the rim and slides on; every position is one it sent to our Grim test
    /// server (run 52346191908, eight times the same).
    #[test]
    fn a_blast_that_takes_the_floor_leaves_the_player_on_the_rim() {
        let mut world = TestWorld::default();
        for x in -104..=-98 {
            for z in -106..=-98 {
                world.blocks.insert((x, 99, z), BlockPhysics::SOLID);
            }
        }
        let mut p = Player::new(-100.5, 100.0, -100.5, 0.0, 0.0);
        for _ in 0..20 {
            let _ = p.tick(Input::default(), &world);
        }
        assert!(p.on_ground);
        world.blocks.remove(&(-101, 99, -101));
        for (v, push) in
            p.velocity
                .iter_mut()
                .zip([0.0, -0.313_925_474_144_222_17, -0.448_064_906_255_737_47])
        {
            *v += push;
        }
        for z in [
            -100.948_064_906_255_74,
            -101.192_708_373_487_35,
            -101.326_283_722_110_94,
            -101.399_215_870_930_69,
            -101.439_036_828_811_58,
            -101.460_779_074_339_97,
            -101.472_650_341_777_34,
            -101.479_132_054_551_02,
            -101.482_671_070_136_5,
        ] {
            let _ = p.tick(Input::default(), &world);
            assert_eq!(p.position, [-100.5, 100.0, z]);
            assert!(p.on_ground);
        }
    }

    #[test]
    fn a_push_of_any_size_ends_within_the_tick() {
        let world = TestWorld::flat(0, 4);
        let sneak = Input {
            shift: true,
            ..Input::default()
        };
        for push in [f64::NAN, f64::INFINITY, -1.0e30, 1.0e12, 1.0e6] {
            for velocity in [[push, 0.0, 0.0], [0.0, push, 0.0], [push; 3]] {
                let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
                p.on_ground = true;
                let _ = p.tick(sneak, &world);
                p.velocity = velocity;
                let _ = p.tick(sneak, &world);
                let _ = p.tick(sneak, &world);
                assert!(p.position.iter().all(|v| v.is_finite()), "{push}");
            }
        }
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
        assert!(p.velocity[1] > 0.0);
        p.tick(Input::default(), &world);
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

    #[test]
    fn gliding_cannot_start_on_climbable_but_continues_through_it() {
        let mut world = TestWorld::flat(0, 8);
        world.blocks.insert(
            (0, 10, 0),
            BlockPhysics {
                kind: BlockKind::Climbable,
                ..BlockPhysics::AIR
            },
        );
        let jump = Input {
            jump: true,
            ..Input::default()
        };

        let mut on_vine = Player::new(0.5, 10.0, 0.5, 0.0, 0.0);
        on_vine.has_glider = true;
        on_vine.tick(jump, &world);
        assert!(!on_vine.fall_flying);

        let mut gliding = Player::new(0.5, 10.0, 0.5, 0.0, 0.0);
        gliding.has_glider = true;
        gliding.fall_flying = true;
        gliding.pose = Pose::FallFlying;
        gliding.tick(Input::default(), &world);
        assert!(gliding.fall_flying);
        assert_eq!(gliding.pose, Pose::FallFlying);
    }
}
