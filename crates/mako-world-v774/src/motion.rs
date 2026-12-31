//! Client-side motion smoothing for tracked entities: network updates arrive at
//! up to 20 Hz while frames render far faster, so positions and rotations are
//! stepped over three ticks (matching vanilla) and sampled with partial ticks.

use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::slot::{DataComponent, Slot};
use rustc_hash::FxHashMap;
use std::f32::consts::PI;

use crate::entities::{Entity, EntityStore, flagged_item};
use crate::flight::Flight;
use crate::moods::{Mood, MoodKind, Moods};
use crate::rider::Walk;

pub const TICK_SECONDS: f64 = 0.05;

const LERP_STEPS: u32 = 3;
const SWING_TICKS: i32 = 6;
/// The `swing_animation` type of an item that is stabbed with (Minecraft Wiki, "Slot data").
const STAB: i32 = 2;
const HURT_TICKS: i32 = 10;
/// The living-entity health entry of the entity data.
const HEALTH_INDEX: u8 = 9;
const MAX_CATCH_UP_TICKS: u32 = 10;
/// How far the head may turn from the body, and the head turn that counts as a new rest.
pub const HEAD_LIMIT: f32 = 75.0;
/// The head limit of players and mannequins.
pub const AVATAR_HEAD_LIMIT: f32 = 50.0;
/// A player that walks further aside of its look than this walks backwards (`walk_aside_fine`, oracle run
/// 52866243315: at 95.000 degrees its body still faces the walk, at 95.002 the other way, to both sides).
const WALKS_BACKWARDS: f32 = 95.0;
/// Behind a shield the body trails the look by no more than this, once the shield has been up for
/// five ticks (`1.21.11-model-use`, oracle run 52152132563).
const SHIELD_HEAD_LIMIT: f32 = 15.0;
const SHIELD_UP_TICKS: u32 = 5;
/// How far from a boat's heading its rider may look.
const BOAT_LOOK_LIMIT: f32 = 105.0;
const HEAD_STABLE_TURN: f32 = 15.0;
const HEAD_STABLE_TICKS: u32 = 10;
/// The squared horizontal step from which the body counts the entity as moving (single precision).
const BODY_TURN: f32 = 0.3;
const MOVING_SQ_BODY: f32 = 2.5000003e-7;
// A step of 0.05 blocks is no walk yet (`things_carry_zombies` in `1.21.11-carried`).
const MOVING_SQ: f64 = 0.002_500_000_2;
/// The pose entity data index and the swimming pose id.
const POSE_INDEX: u8 = 6;
const POSE_SWIMMING: i32 = 3;
const POSE_FALL_FLYING: i32 = 1;
/// The shared flags entry and its gliding bit.
const FLAGS_INDEX: u8 = 0;
const FLAG_GLIDING: u8 = 0x80;
const POSE_CROUCHING: i32 = 5;
const POSE_SLEEPING: i32 = 2;
const POSE_SPINNING: i32 = 4;
const POSE_DYING: i32 = 7;
/// An armor stand's flags and an interaction entity's height in the entity data.
const STAND_FLAGS_INDEX: u8 = 15;
const STAND_SMALL: u8 = 0x01;
const STAND_MARKER: u8 = 0x10;
const INTERACTION_HEIGHT_INDEX: u8 = 9;
const SLIME_SIZE_INDEX: u8 = 16;
/// Squared: what the server moves further than 64 blocks is there at once (`far_teleports` in
/// `1.21.11-carried`: 63.9 blocks are walked, 64.1 are not).
const FAR_SQ: f64 = 4096.0;
/// Riders sitting on each other are counted no further than this, so a server cannot seat them in a
/// circle without end.
const HIGHEST_STACK: u32 = 64;
/// The part of the way the elytra wings turn toward their pose in a tick, from hanging straight
/// down when the entity appears.
const WING_EASE: f32 = 0.3;
/// The x, y and z turns of the left wing: folded, crouching, and spread by a level glider.
const WINGS_FOLDED: [f32; 3] = [PI / 12.0, 0.0, -PI / 12.0];
const WINGS_CROUCHING: [f32; 3] = [PI / 4.5, PI / 36.0, -PI / 4.0];
const WINGS_GLIDING: [f32; 3] = [PI / 9.0, 0.0, -PI / 2.0];

/// What a dying dragon rises a tick; it no longer goes where the server says
/// (`1.21.11-model-pose-dragon/dragon_die`).
const DYING_RISE: f32 = 0.1;

/// A living entity without health.
pub fn is_dead(entity: &Entity) -> bool {
    matches!(entity.metadata.get(&HEALTH_INDEX), Some(EntityDataValue::Float(health)) if *health <= 0.0)
}

/// The spread of a glider's wings for the step of one tick: full in level and rising flight,
/// folding as it dives (`1.21.11-model-pose/own_glide.json`).
fn wing_spread(step: [f64; 3]) -> f32 {
    let length = step.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length <= 1e-6 || step[1] >= 0.0 {
        return 1.0;
    }
    (1.0 - (-step[1] / length).powf(1.5)) as f32
}
fn blend(from: [f32; 3], to: [f32; 3], part: f32) -> [f32; 3] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

/// How far the swim lean moves each tick (toward 1 while swimming, toward 0 otherwise).
pub const SWIM_LEAN_STEP: f32 = 0.09;

pub fn wrap_degrees(angle: f32) -> f32 {
    // Nearly every angle is within a turn, where the remainder is the angle itself.
    let a = if angle.abs() < 360.0 {
        angle
    } else {
        angle % 360.0
    };
    if a >= 180.0 {
        a - 360.0
    } else if a < -180.0 {
        a + 360.0
    } else {
        a
    }
}

/// Vanilla's `Mth.wrapDegrees(double)`.
fn wrap_degrees_f64(angle: f64) -> f64 {
    let mut a = if angle.abs() < 360.0 {
        angle
    } else {
        angle % 360.0
    };
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

/// One interpolation step toward `to` with `steps` left: the real client moves a double by a
/// fraction `1 / steps` of what is left and stores the result as a float (`interp_1211`).
fn step_angle(from: f32, to: f32, steps: u32) -> f32 {
    let delta = 1.0 / f64::from(steps);
    (f64::from(from) + delta * wrap_degrees_f64(f64::from(to) - f64::from(from))) as f32
}

/// Turns `value` just far enough that it is within `max` degrees of `reference`.
fn rotate_if_necessary(value: f32, reference: f32, max: f32) -> f32 {
    let diff = wrap_degrees(value - reference);
    value - (diff - diff.clamp(-max, max))
}

fn nearest_turn(mut previous: f32, now: f32) -> f32 {
    // A server can send an angle no number of turns reaches.
    const MOST_TURNS: usize = 4096;
    for _ in 0..MOST_TURNS {
        if now - previous < -180.0 {
            previous -= 360.0;
        } else if now - previous >= 180.0 {
            previous += 360.0;
        } else {
            return previous;
        }
    }
    now
}

fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    from + wrap_degrees(to - from) * t
}

/// The share of the way the cape's point closes a tick. Fitted together with the turn for a block to
/// 234 recorded capes of nine mannequins that were moved in all directions: 0.2497; with 0.2 and 0.3
/// the error is more than ten times as big (`1.21.11-model-cape`, oracle run 52167150875).
const CAPE_FOLLOW: f64 = 0.25;
/// Uses kept while nobody asks for them.
const MOST_USED: usize = 4096;
/// Past this the cape's point jumps to the entity.
const CAPE_SNAP: f64 = 10.0;

/// The farthest a relative move packet can take an entity, 32768 steps of 1/4096 block: what goes
/// farther is a new place, not a walk.
const RELATIVE_MOVE: f64 = 8.0;

fn column([x, _, z]: [f64; 3]) -> [f64; 2] {
    [x.floor(), z.floor()]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityPose {
    pub position: [f64; 3],
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    /// The swing uses the off hand (Animate action 3), so the other arm moves.
    pub swing_off_hand: bool,
    /// The swing is a stab.
    pub stabs: bool,
    pub hurt: bool,
    /// Ticks since it died, plus the partial tick; `None` while it lives.
    pub dying: Option<f32>,
    /// The swim lean, 0 (upright) to 1 (fully leant), blended by the partial tick.
    pub swim: f32,
    /// Ticks since the shared flags began to say the entity glides, plus the partial tick;
    /// `None` when they do not.
    pub gliding: Option<f32>,
    /// Ticks since the living flags began to say the entity uses its item, plus the partial
    /// tick; `None` when they do not.
    pub using: Option<f32>,
    /// The step of the last tick, blocks.
    pub velocity: [f32; 3],
    /// The x, y and z turns of the left elytra wing, worn or not; the right one mirrors them.
    pub wings: [f32; 3],
    /// How far the entity is ahead of the point its cape hangs toward, in blocks.
    pub cape_lag: [f32; 3],
}

impl EntityPose {
    /// How far the legs have walked, for a baby or a grown-up.
    pub fn steps(&self, baby: bool) -> f32 {
        self.limb_swing * if baby { BABY_STEPS } else { 1.0 }
    }
}

/// Where something without a head and a body is, and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// What the Entity Event 3 does to the one it names: a mob has no health left from then on, but another
/// player does not die of it alone (`1.21.11-shots-dying/12_only_the_client`, oracle run 52849102119).
pub fn die(name: &str, entity: &mut Entity) {
    if name.trim_start_matches("minecraft:") != "player" && crate::sizes::is_living(name) {
        entity
            .metadata
            .insert(HEALTH_INDEX, EntityDataValue::Float(0.0));
    }
}

/// The tick values behind a pose, with the previous tick's: the entity's own rotation, head and body
/// yaw, as the real client keeps them (`yRot`, `yRotO`, `yHeadRot`, `yBodyRot` and so on).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawMotion {
    pub yaw: f32,
    pub prev_yaw: f32,
    pub pitch: f32,
    pub prev_pitch: f32,
    pub head_yaw: f32,
    pub prev_head_yaw: f32,
    pub body_yaw: f32,
    pub prev_body_yaw: f32,
    pub walk: Walk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionEvent {
    Swing,
    SwingOffHand,
    /// The red flash alone (Hurt Animation).
    Hurt,
    /// A Damage Event: the flash and a kick of the limbs.
    Damage,
}

impl MotionEvent {
    /// The event an Animate action starts (0 swings the main hand, 3 the off hand).
    pub const fn from_animation(animation: u8) -> Option<Self> {
        match animation {
            0 => Some(Self::Swing),
            3 => Some(Self::SwingOffHand),
            _ => None,
        }
    }
}

/// The swing fields of one entity as the real client keeps them (`swinging`, `swingTime`,
/// `swingingArm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwingState {
    pub swinging: bool,
    pub ticks: i32,
    pub off_hand: bool,
}

/// The client's sine table (65536 steps). `mako-physics-v774::math` uses this one too: the real
/// client turns a seat offset with the values it moves the player by, so the positions agree bit for
/// bit.
pub fn sine_table() -> &'static [f32; 65536] {
    static TABLE: std::sync::OnceLock<Box<[f32; 65536]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Box::new([0.0f32; 65536]);
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32;
        }
        table
    })
}

/// Table steps per radian, in double precision (65536 / 2 pi): the angle is widened before the
/// multiply, so a camel turned to exactly 45 degrees lands on the real client's slot.
const TABLE_PER_RADIAN: f64 = 65536.0 / (2.0 * std::f64::consts::PI);

fn table_sin(angle: f32) -> f32 {
    sine_table()[((f64::from(angle) * TABLE_PER_RADIAN) as i64 & 65535) as usize]
}

pub(crate) fn table_cos(angle: f32) -> f32 {
    sine_table()[((f64::from(angle) * TABLE_PER_RADIAN + 16384.0) as i64 & 65535) as usize]
}

/// What differs between entity types in how the real client moves them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionRules {
    /// How far the head may turn from the body.
    pub head_limit: f32,
    /// Whether the swing timer advances. The real client only counts a swing down for the
    /// entities whose per-tick update calls it (players and the hostile mobs); every other living
    /// entity keeps `swingTime` at -1 after an Animate packet and never draws the swing.
    pub ticks_swing: bool,
    /// Where this entity's rider sits, for the vehicle types measured (`ride_matrix`).
    pub seat: Option<Seat>,
    /// Which seat height this entity uses as a rider on a boat, raft or minecart (`rider_class`).
    pub rider: u8,
    /// How far below a living vehicle's attachment point this entity hangs as a rider
    /// (`rider_drop`), scaled for a baby.
    pub rider_drop: f64,
    /// An animal: a chest boat turns its body and head a quarter (`ride_chest_riders`).
    pub animal: bool,
    /// A boat does not turn this one at all (an armor stand, a breeze).
    pub unturned: bool,
    /// Yaw, head and body all take the boat's yaw (an endermite, a silverfish: `ride_chest_riders`).
    pub follows_boat: bool,
    /// How far an animal's head may sit from its body in a chest boat: 15 for a goat, a quarter
    /// turn for the rest (`ride_chest_riders`: the goat's head stands at 165 of a body at 180).
    pub chest_head_limit: f32,
    /// The body never turns and stays at yaw 0 (a shulker, `ride_vehicles`).
    pub body_locked: bool,
    /// The body is always where the entity looks, also under a rider (an armor stand, `displays_ride`).
    pub stands: bool,
    /// It is alive, unlike a display, an item or a click box: only such a rider holds the body of a
    /// standing mob still.
    pub lives: bool,
    /// The entity's own position and angles are exact each tick, not steps toward network
    /// updates: the local player, whose model is drawn where the camera is.
    pub exact: bool,
    /// It is posed from where it flew (the ender dragon, [`crate::flight`]).
    pub flight: bool,
    /// The client moves it on its own between server updates (a dropped item, an experience orb):
    /// [`Motions::advance_with`] asks where it is.
    pub loose: bool,
    /// It counts how far it has crept, hopped, flapped or lain down ([`crate::moods`]).
    pub mood: Option<MoodKind>,
    /// It is where the server says at once and does not walk there ([`crate::sizes::jumps`]).
    pub jumps: bool,
    pub walk: WalkTicks,
    pub stride: Stride,
}

/// How many ticks an entity takes to where the server put it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkTicks {
    Three,
    /// It is there at once, and so is what rides it.
    AtOnce,
    /// As many as a display's entity data says.
    Display,
}

impl WalkTicks {
    fn of(name: &str) -> Self {
        if crate::display::kind_of(name).is_some() {
            Self::Display
        } else if crate::sizes::jumps(name) && name != "minecraft:shulker" {
            Self::AtOnce
        } else {
            // A shulker is drawn sliding to its new place; the crosshair has it there at once.
            Self::Three
        }
    }

    fn ticks(self, entity: &Entity) -> u32 {
        match self {
            Self::Three => LERP_STEPS,
            Self::AtOnce => 0,
            Self::Display => crate::display::position_ticks(entity),
        }
    }
}

/// How much its legs swing for a block a tick, the most they do, and the share of the way to that they
/// go in a tick. Past 1 they only step faster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stride {
    pub rate: f32,
    pub most: f32,
    pub ease: f32,
}

impl Stride {
    const DEFAULT: Self = Self {
        rate: 4.0,
        most: 1.0,
        ease: 0.4,
    };

    /// 4 for 54 kinds of mob, measured at an even pace; the legs of a camel, a frog and a
    /// creaking swing more, and a creaking steps up to three times as fast (`1.21.11-model-mobs` and
    /// `1.21.11-model-walks`, oracle runs 52117287179, 52176242891 and 52181683457).
    fn of(name: &str) -> Self {
        match name {
            "minecraft:camel" | "minecraft:camel_husk" => Self {
                rate: 6.0,
                ease: 0.2,
                ..Self::DEFAULT
            },
            "minecraft:frog" => Self {
                rate: 25.0,
                ..Self::DEFAULT
            },
            "minecraft:creaking" => Self {
                rate: 25.0,
                most: 3.0,
                ..Self::DEFAULT
            },
            _ => Self::DEFAULT,
        }
    }
}

/// A baby takes three steps for one of its parents, in all 32 kinds recorded (the same scenes).
const BABY_STEPS: f32 = 3.0;

impl MotionRules {
    pub const DEFAULT: Self = Self {
        head_limit: HEAD_LIMIT,
        ticks_swing: true,
        seat: None,
        rider: 0,
        rider_drop: 0.0,
        animal: false,
        unturned: false,
        follows_boat: false,
        chest_head_limit: 90.0,
        body_locked: false,
        stands: false,
        lives: true,
        exact: false,
        flight: false,
        loose: false,
        mood: None,
        jumps: false,
        walk: WalkTicks::Three,
        stride: Stride::DEFAULT,
    };
}

/// What a vehicle does to a rider's turning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiderTurn {
    /// The rider keeps its own angles (pig, strider, minecart, ravager).
    Own,
    /// The rider's body turns to the vehicle's yaw (boats).
    Body,
    /// The rider's yaw and body take the vehicle's yaw (horses, camels, llamas).
    Yaw,
    /// Like `Body`, and an animal rider's body and head sit a quarter turn off: in a boat that is full, a
    /// chest boat with one rider and any other with two (`1.21.11-shots-kinds2/boat_two`, oracle run
    /// 52197354986).
    BodyQuarter,
}

/// A rider's seat in a vehicle: the vehicle's attachment height above its feet, and the offset
/// forward (z) and sideways (x) in the vehicle's own frame, turned by its yaw. A rider hangs its
/// own attachment height (`rider_drop`) below the attachment point. Measured in `1.21.11-interp`
/// (`ride_vehicles`, `ride_riders`, `ride_vehicle_riders`, `ride_multi`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub turn: RiderTurn,
    /// The places of the first, second, ... rider (x, z) when the vehicle seats several (a boat
    /// seats two, a camel two, a happy ghast four); the last place serves any more riders.
    pub seats: &'static [[f64; 2]],
    /// How much lower a villager rider sits (a minecart).
    pub villager_extra: f64,
    /// A baby's scale of the sideways and forward places (its height is measured, not scaled).
    pub scale: f64,
    /// The seat goes up and down with the vehicle's walk (a strider).
    pub walks: bool,
    /// It goes down with the vehicle that sits down (a camel).
    pub kneels: bool,
    pub top: Top,
}

/// What says how high the seat of a vehicle is (`1.21.11-carried`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    /// [`Seat::y`].
    Measured,
    /// The pose of a player or a mannequin.
    Pose,
    /// Whether an armor stand is small or a marker.
    Stand,
    /// The size of a slime or a magma cube: [`Seat::y`] is that of the smallest.
    Size,
    /// The height an interaction entity was given.
    Given,
}

impl Top {
    /// How high `vehicle` seats its riders; `measured` is its type's [`Seat::y`].
    fn height(self, measured: f64, vehicle: &Entity) -> f64 {
        let height = match self {
            Self::Measured => return measured,
            Self::Size => {
                let size = match vehicle.metadata.get(&SLIME_SIZE_INDEX) {
                    Some(EntityDataValue::Int(size)) => (*size).clamp(1, 127),
                    _ => 1,
                };
                return f64::from(measured as f32 * size as f32);
            }
            Self::Pose => match vehicle.metadata.get(&POSE_INDEX) {
                Some(EntityDataValue::Pose(POSE_CROUCHING)) => 1.5,
                Some(EntityDataValue::Pose(POSE_FALL_FLYING | POSE_SWIMMING | POSE_SPINNING)) => {
                    0.6
                }
                Some(EntityDataValue::Pose(POSE_SLEEPING | POSE_DYING)) => 0.2,
                _ => 1.8,
            },
            Self::Stand => match vehicle.metadata.get(&STAND_FLAGS_INDEX) {
                Some(EntityDataValue::Byte(flags)) if *flags as u8 & STAND_MARKER != 0 => 0.0,
                Some(EntityDataValue::Byte(flags)) if *flags as u8 & STAND_SMALL != 0 => {
                    STAND_HEIGHT * 0.5
                }
                _ => STAND_HEIGHT,
            },
            // One that was never given a size has none.
            Self::Given => match vehicle.metadata.get(&INTERACTION_HEIGHT_INDEX) {
                Some(EntityDataValue::Float(height)) if height.is_finite() => *height,
                _ => 0.0,
            },
        };
        f64::from(height)
    }
}

const STAND_HEIGHT: f32 = 1.975;

fn seat(y: f64, z: f64, turn: RiderTurn) -> Option<Seat> {
    Some(Seat {
        x: 0.0,
        y,
        z,
        turn,
        seats: &[],
        villager_extra: 0.0,
        scale: 1.0,
        walks: false,
        kneels: false,
        top: Top::Measured,
    })
}

/// A boat's seat: the rider turns with the boat; two riders sit 0.2 forward and 0.6 back.
fn boat_seat(y: f64, z: f64) -> Option<Seat> {
    seat(y, z, RiderTurn::Body).map(|s| Seat {
        seats: if z == 0.0 {
            &[
                [0.0, 0.200_000_002_980_232_24],
                [0.0, -0.600_000_023_841_857_9],
            ]
        } else {
            &[]
        },
        ..s
    })
}

/// Living vehicles: attachment height, forward offset and turning of the rider, each measured
/// with a zombie rider on a vehicle of every mob type (`1.21.11-interp` `ride_vehicles`).
/// Sorted by name.
const MOB_SEATS: &[(&str, f64, f64, RiderTurn)] = &[
    ("minecraft:allay", 0.600000023841858, 0.0, RiderTurn::Own),
    (
        "minecraft:armadillo",
        0.649999976158142,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:armor_stand",
        1.975000023841858,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:axolotl", 0.419999986886978, 0.0, RiderTurn::Own),
    ("minecraft:bat", 0.899999976158142, 0.0, RiderTurn::Own),
    ("minecraft:bee", 0.600000023841858, 0.0, RiderTurn::Own),
    ("minecraft:blaze", 1.799999952316284, 0.0, RiderTurn::Own),
    ("minecraft:bogged", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:breeze", 1.769999980926514, 0.0, RiderTurn::Own),
    ("minecraft:camel", 2.0, 0.5, RiderTurn::Yaw),
    ("minecraft:camel_husk", 2.0, 0.5, RiderTurn::Yaw),
    ("minecraft:cat", 0.512499988079071, 0.0, RiderTurn::Own),
    ("minecraft:cave_spider", 0.5, 0.0, RiderTurn::Own),
    ("minecraft:chicken", 0.7, -0.1, RiderTurn::Body),
    ("minecraft:cod", 0.300000011920929, 0.0, RiderTurn::Own),
    (
        "minecraft:copper_golem",
        0.980000019073486,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:cow", 1.368749976158142, 0.0, RiderTurn::Own),
    ("minecraft:creaking", 2.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:creeper", 1.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:dolphin", 0.600000023841858, 0.0, RiderTurn::Own),
    ("minecraft:donkey", 1.112499952316284, 0.0, RiderTurn::Yaw),
    ("minecraft:drowned", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:elder_guardian",
        2.350625038146973,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:enderman", 2.806250095367432, 0.0, RiderTurn::Own),
    (
        "minecraft:endermite",
        0.237499997019768,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:evoker", 2.0, 0.0, RiderTurn::Own),
    ("minecraft:fox", 0.6375, -0.25, RiderTurn::Own),
    ("minecraft:frog", 0.375, -0.25, RiderTurn::Own),
    ("minecraft:ghast", 4.0625, 0.0, RiderTurn::Own),
    ("minecraft:giant", 12.0, 0.0, RiderTurn::Own),
    (
        "minecraft:glow_squid",
        0.800000011920929,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:goat", 1.112499952316284, 0.0, RiderTurn::Own),
    ("minecraft:guardian", 0.975000023841858, 0.0, RiderTurn::Own),
    ("minecraft:happy_ghast", 4.0, 1.7, RiderTurn::Own),
    ("minecraft:hoglin", 1.493749976158142, 0.0, RiderTurn::Own),
    ("minecraft:horse", 1.443750023841858, 0.0, RiderTurn::Yaw),
    ("minecraft:husk", 2.075000047683716, 0.0, RiderTurn::Own),
    ("minecraft:illusioner", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:iron_golem",
        2.700000047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:llama", 1.37, -0.3, RiderTurn::Yaw),
    (
        "minecraft:magma_cube",
        0.504374980926514,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:mannequin",
        1.799999952316284,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:mooshroom",
        1.368749976158142,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:mule", 1.212499976158142, 0.0, RiderTurn::Yaw),
    ("minecraft:nautilus", 1.137500047683716, 0.0, RiderTurn::Own),
    ("minecraft:ocelot", 0.637499988079071, 0.0, RiderTurn::Own),
    ("minecraft:panda", 1.25, 0.0, RiderTurn::Own),
    ("minecraft:parched", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:parrot", 0.4625000059604645, 0.0, RiderTurn::Own),
    ("minecraft:phantom", 0.3375000059604645, 0.0, RiderTurn::Own),
    ("minecraft:pig", 0.868749976158142, 0.0, RiderTurn::Own),
    ("minecraft:piglin", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:piglin_brute",
        2.012500047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:pillager", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:polar_bear",
        1.399999976158142,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:pufferfish",
        0.3499999940395355,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:rabbit", 0.5, 0.0, RiderTurn::Own),
    ("minecraft:ravager", 2.2625, -0.0625, RiderTurn::Own),
    ("minecraft:salmon", 0.4000000059604645, 0.0, RiderTurn::Own),
    ("minecraft:sheep", 1.237499952316284, 0.0, RiderTurn::Own),
    ("minecraft:shulker", 1.0, 0.0, RiderTurn::Own),
    (
        "minecraft:silverfish",
        0.237499997019768,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:skeleton", 1.990000009536743, 0.0, RiderTurn::Own),
    (
        "minecraft:skeleton_horse",
        1.318750023841858,
        0.0,
        RiderTurn::Yaw,
    ),
    ("minecraft:slime", 0.504374980926514, 0.0, RiderTurn::Own),
    ("minecraft:sniffer", 2.09375, 0.0, RiderTurn::Own),
    (
        "minecraft:snow_golem",
        1.899999976158142,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:spider", 0.764999985694885, 0.0, RiderTurn::Own),
    ("minecraft:squid", 0.800000011920929, 0.0, RiderTurn::Own),
    ("minecraft:stray", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:strider", 1.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:tadpole", 0.300000011920929, 0.0, RiderTurn::Own),
    ("minecraft:trader_llama", 1.37, -0.3, RiderTurn::Yaw),
    (
        "minecraft:tropical_fish",
        0.4000000059604645,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:turtle", 0.55625, -0.25, RiderTurn::Own),
    ("minecraft:vex", 0.737500011920929, 0.0, RiderTurn::Own),
    ("minecraft:villager", 1.950000047683716, 0.0, RiderTurn::Own),
    ("minecraft:vindicator", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:wandering_trader",
        1.950000047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:warden", 3.150000095367432, 0.0, RiderTurn::Own),
    ("minecraft:witch", 2.262500047683716, 0.0, RiderTurn::Own),
    ("minecraft:wither", 3.5, 0.0, RiderTurn::Own),
    (
        "minecraft:wither_skeleton",
        2.400000095367432,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:wolf", 0.81875, -0.0625, RiderTurn::Own),
    ("minecraft:zoglin", 1.493749976158142, 0.0, RiderTurn::Own),
    ("minecraft:zombie", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:zombie_horse",
        1.318750023841858,
        0.0,
        RiderTurn::Yaw,
    ),
    (
        "minecraft:zombie_nautilus",
        1.137500047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:zombie_villager", 2.125, 0.0, RiderTurn::Own),
    ("minecraft:zombified_piglin", 2.0, 0.0, RiderTurn::Own),
];

/// Baby vehicles, which are not their adult's seat scaled (a baby horse sits at 0.8625, not half
/// its adult's 1.44375): attachment height and forward offset with a zombie rider, measured with
/// `Age:-24000,IsBaby:1b` mobs (`1.21.11-interp` `ride_baby_vehicles`). Sorted by name; the types
/// not listed seat a baby like an adult.
const BABY_SEATS: &[(&str, f64, f64)] = &[
    ("minecraft:armadillo", 0.390000001192092, 0.0),
    ("minecraft:axolotl", 0.209999993443489, 0.0),
    ("minecraft:bee", 0.300000011920929, 0.0),
    ("minecraft:camel", 0.900000035762787, 0.22499999403953552),
    (
        "minecraft:camel_husk",
        0.900000035762787,
        0.22499999403953552,
    ),
    ("minecraft:cat", 0.2562499940395355, 0.0),
    ("minecraft:chicken", 0.35, -0.05),
    ("minecraft:cow", 0.684374988079071, 0.0),
    ("minecraft:donkey", 0.671875, 0.0),
    ("minecraft:drowned", 1.006250023841858, 0.0),
    ("minecraft:fox", 0.31875, -0.125),
    ("minecraft:goat", 0.556249976158142, 0.0),
    (
        "minecraft:happy_ghast",
        0.949999988079071,
        0.4037499949336052,
    ),
    ("minecraft:hoglin", 0.746874988079071, 0.0),
    ("minecraft:horse", 0.862500011920929, 0.0),
    ("minecraft:husk", 1.006250023841858, 0.0),
    ("minecraft:llama", 0.528750002384186, -0.15000000596046448),
    ("minecraft:mooshroom", 0.684374988079071, 0.0),
    ("minecraft:mule", 0.721875011920929, 0.0),
    ("minecraft:nautilus", 0.568750023841858, 0.0),
    ("minecraft:ocelot", 0.3187499940395355, 0.0),
    ("minecraft:panda", 0.40625, 0.0),
    ("minecraft:pig", 0.434374988079071, 0.0),
    ("minecraft:piglin", 1.006250023841858, 0.0),
    ("minecraft:polar_bear", 0.699999988079071, 0.0),
    ("minecraft:rabbit", 0.25, 0.0),
    ("minecraft:sheep", 0.618749976158142, 0.0),
    ("minecraft:skeleton_horse", 0.784375011920929, 0.0),
    ("minecraft:sniffer", 1.046875, 0.0),
    ("minecraft:strider", 0.850000023841858, 0.0),
    (
        "minecraft:trader_llama",
        0.528750002384186,
        -0.15000000596046448,
    ),
    ("minecraft:turtle", 0.120000006556511, -0.07500000298023224),
    ("minecraft:villager", 0.975000023841858, 0.0),
    ("minecraft:wolf", 0.409375, -0.03125),
    ("minecraft:zoglin", 0.746874988079071, 0.0),
    ("minecraft:zombie", 1.006250023841858, 0.0),
    ("minecraft:zombie_horse", 0.784375011920929, 0.0),
    ("minecraft:zombie_villager", 1.006250023841858, 0.0),
    ("minecraft:zombified_piglin", 1.0, 0.0),
];

/// A minecart's seat: a villager sits 0.1875 lower than the others.
fn cart_seat() -> Option<Seat> {
    seat(0.1875, 0.0, RiderTurn::Own).map(|s| Seat {
        villager_extra: 0.1875,
        ..s
    })
}

/// The seat of a baby of a vehicle type: its own measured one, else the adult's.
pub fn baby_vehicle_seat(name: &str) -> Option<Seat> {
    let adult = vehicle_seat(name)?;
    Some(
        match BABY_SEATS.binary_search_by(|(key, ..)| (*key).cmp(name)) {
            Ok(index) => Seat {
                y: BABY_SEATS[index].1,
                z: BABY_SEATS[index].2,
                scale: f64::from(crate::sizes::baby_hitbox_scale(name)),
                walks: false,
                ..adult
            },
            Err(_) => Seat {
                scale: f64::from(crate::sizes::baby_hitbox_scale(name)),
                ..adult
            },
        },
    )
}

/// The seat of a vehicle type (registry name). Whoever rides a player, a display, a dropped item or
/// another type without a seat of its own sits on its top (`1.21.11-carried`).
pub fn vehicle_seat(name: &str) -> Option<Seat> {
    match name {
        // Boats of every wood, chest boats (the rider sits 0.15 forward, one rider only) and
        // the bamboo rafts, which sit higher (measured in `1.21.11-shots-vehicles/seat_*`).
        "minecraft:bamboo_raft" => boat_seat(0.5, 0.0),
        "minecraft:bamboo_chest_raft" => boat_seat(0.5, f64::from(0.15f32)),
        _ if name.ends_with("_chest_boat") => boat_seat(0.1875, f64::from(0.15f32)).map(|s| Seat {
            turn: RiderTurn::BodyQuarter,
            ..s
        }),
        _ if name.ends_with("_boat") => boat_seat(0.1875, 0.0),
        "minecraft:minecart" => cart_seat(),
        // The other minecarts seat like the plain one (measured with all six variants).
        _ if name.ends_with("_minecart") => cart_seat(),
        _ => match MOB_SEATS.binary_search_by(|(key, ..)| (*key).cmp(name)) {
            Ok(index) => {
                let (_, attach, z, turn) = MOB_SEATS[index];
                Some(Seat {
                    x: 0.0,
                    y: attach,
                    z,
                    turn,
                    seats: match name {
                        "minecraft:camel" | "minecraft:camel_husk" => {
                            &[[0.0, 0.5], [0.0, -0.699_999_988_079_071]]
                        }
                        "minecraft:happy_ghast" => {
                            &[[0.0, 1.7], [-1.7, 0.0], [0.0, -1.7], [1.7, 0.0]]
                        }
                        _ => &[],
                    },
                    villager_extra: 0.0,
                    scale: 1.0,
                    walks: name == "minecraft:strider",
                    kneels: matches!(name, "minecraft:camel" | "minecraft:camel_husk"),
                    top: match name {
                        "minecraft:mannequin" => Top::Pose,
                        "minecraft:armor_stand" => Top::Stand,
                        "minecraft:slime" | "minecraft:magma_cube" => Top::Size,
                        _ => Top::Measured,
                    },
                })
            }
            Err(_) => {
                let top = f64::from(crate::sizes::entity_size(name)?.height);
                seat(top, 0.0, RiderTurn::Own).map(|s| Seat {
                    top: match name {
                        "minecraft:player" => Top::Pose,
                        "minecraft:interaction" => Top::Given,
                        _ => Top::Measured,
                    },
                    ..s
                })
            }
        },
    }
}

/// Which of the three measured riders a type sits like: a zombie (also any type not measured),
/// a mannequin or a villager.
/// Animals (`ride_chest_riders`: the types a chest boat turns a quarter, measured with every mob).
fn is_animal(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "pig"
            | "zombie_horse"
            | "skeleton_horse"
            | "armadillo"
            | "axolotl"
            | "bee"
            | "chicken"
            | "cow"
            | "mooshroom"
            | "fox"
            | "frog"
            | "llama"
            | "trader_llama"
            | "polar_bear"
            | "sniffer"
            | "turtle"
            | "zombie_nautilus"
            | "nautilus"
            | "camel"
            | "camel_husk"
            | "donkey"
            | "mule"
            | "horse"
            | "goat"
            | "happy_ghast"
            | "hoglin"
            | "ocelot"
            | "cat"
            | "panda"
            | "rabbit"
            | "sheep"
            | "strider"
            | "wolf"
            | "parrot"
    )
}

fn rider_class(name: &str) -> u8 {
    match name {
        "minecraft:mannequin" | "minecraft:player" => 1,
        "minecraft:villager" => 2,
        _ => 0,
    }
}

/// How far below a living vehicle's attachment point a rider of this type hangs (its own
/// attachment height), measured with every mob type on a pig (`1.21.11-interp` `ride_riders`);
/// zero for the types that are not listed.
fn rider_drop(name: &str) -> f64 {
    match name {
        "minecraft:mannequin" | "minecraft:player" => 0.6,
        "minecraft:zombie"
        | "minecraft:husk"
        | "minecraft:drowned"
        | "minecraft:zombie_villager"
        | "minecraft:zombified_piglin"
        | "minecraft:piglin"
        | "minecraft:piglin_brute"
        | "minecraft:skeleton"
        | "minecraft:stray"
        | "minecraft:bogged"
        | "minecraft:parched" => f64::from(0.7f32),
        "minecraft:evoker"
        | "minecraft:illusioner"
        | "minecraft:pillager"
        | "minecraft:vindicator" => f64::from(0.6f32),
        "minecraft:allay" | "minecraft:vex" => f64::from(-0.04f32),
        "minecraft:ghast" | "minecraft:happy_ghast" => -0.5,
        "minecraft:giant" => 3.75,
        "minecraft:phantom" => 0.125,
        "minecraft:spider" => 0.3125,
        "minecraft:wither_skeleton" => 0.875,
        _ => 0.0,
    }
}

/// The rules of an entity type by its registry name.
pub fn motion_rules(name: &str) -> MotionRules {
    motion_rules_aged(name, false)
}

/// The rules of this entity: its type's, for a baby when its baby flag is set.
pub fn motion_rules_for(name: &str, entity: &Entity) -> MotionRules {
    let baby = crate::sizes::baby_metadata_index(name).is_some_and(|index| {
        matches!(
            entity.metadata.get(&index),
            Some(mako_protocol::v774::metadata::EntityDataValue::Boolean(
                true
            ))
        )
    });
    motion_rules_aged(name, baby)
}

/// The rules of an entity type, grown up or a baby (a baby's seat is lower and its rider's
/// attachment is scaled).
pub fn motion_rules_aged(name: &str, baby: bool) -> MotionRules {
    let scale = if baby {
        crate::sizes::baby_hitbox_scale(name)
    } else {
        1.0
    };
    MotionRules {
        head_limit: if matches!(name, "minecraft:player" | "minecraft:mannequin") {
            AVATAR_HEAD_LIMIT
        } else if matches!(
            name,
            "minecraft:happy_ghast" | "minecraft:nautilus" | "minecraft:zombie_nautilus"
        ) {
            // The body is always where it looks (`ride_gaps`: turned 30, 60, 90 by packets;
            // `1.21.11-shots-newmobs/nautilus_*`: no head turn in 984 recorded frames).
            0.0
        } else {
            HEAD_LIMIT
        },
        ticks_swing: !STILL_SWING_TYPES.contains(&name),
        seat: if baby {
            baby_vehicle_seat(name)
        } else {
            vehicle_seat(name)
        },
        rider: rider_class(name),
        rider_drop: rider_drop(name) * f64::from(scale),
        animal: is_animal(name),
        unturned: matches!(name, "minecraft:armor_stand" | "minecraft:breeze"),
        follows_boat: matches!(name, "minecraft:endermite" | "minecraft:silverfish"),
        chest_head_limit: if name == "minecraft:goat" { 15.0 } else { 90.0 },
        body_locked: name == "minecraft:shulker",
        stands: name == "minecraft:armor_stand",
        lives: crate::sizes::is_living(name),
        exact: false,
        flight: name == "minecraft:ender_dragon",
        loose: matches!(name, "minecraft:item" | "minecraft:experience_orb"),
        mood: MoodKind::of(name),
        jumps: crate::sizes::jumps(name),
        walk: WalkTicks::of(name),
        stride: Stride::of(name),
    }
}

/// The limb swing a Damage Event starts, which then dies away like a walk that stopped
/// (`hurt` trace: 0.9, 0.54, 0.324 over the next ticks).
const DAMAGE_LIMB_AMOUNT: f32 = 1.5;

/// Entity types whose swing the real client never counts down (measured: after an Animate
/// packet `swingTime` stays -1; the `swing_types`, `swing_empty_hands` and `swing_rest` traces).
/// Every other living type was measured too and does count down.
const STILL_SWING_TYPES: &[&str] = &[
    "minecraft:allay",
    "minecraft:armadillo",
    "minecraft:armor_stand",
    "minecraft:axolotl",
    "minecraft:bat",
    "minecraft:bee",
    "minecraft:camel",
    "minecraft:camel_husk",
    "minecraft:cat",
    "minecraft:chicken",
    "minecraft:cod",
    "minecraft:copper_golem",
    "minecraft:cow",
    "minecraft:dolphin",
    "minecraft:donkey",
    "minecraft:ender_dragon",
    "minecraft:fox",
    "minecraft:frog",
    "minecraft:ghast",
    "minecraft:glow_squid",
    "minecraft:goat",
    "minecraft:happy_ghast",
    "minecraft:hoglin",
    "minecraft:horse",
    "minecraft:iron_golem",
    "minecraft:llama",
    "minecraft:magma_cube",
    "minecraft:mannequin",
    "minecraft:mooshroom",
    "minecraft:mule",
    "minecraft:nautilus",
    "minecraft:ocelot",
    "minecraft:panda",
    "minecraft:parrot",
    "minecraft:phantom",
    "minecraft:pig",
    "minecraft:polar_bear",
    "minecraft:pufferfish",
    "minecraft:rabbit",
    "minecraft:salmon",
    "minecraft:sheep",
    "minecraft:shulker",
    "minecraft:skeleton_horse",
    "minecraft:slime",
    "minecraft:sniffer",
    "minecraft:snow_golem",
    "minecraft:squid",
    "minecraft:strider",
    "minecraft:tadpole",
    "minecraft:trader_llama",
    "minecraft:tropical_fish",
    "minecraft:turtle",
    "minecraft:villager",
    "minecraft:wandering_trader",
    "minecraft:wolf",
    "minecraft:zombie_horse",
    "minecraft:zombie_nautilus",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    uuid: u128,
    arrival: u64,
    /// It takes no ticks, and is drawn at the end of its last one until the next.
    frozen: bool,
    settled: bool,
    seen: ([f64; 3], f32, f32),
    target: [f64; 3],
    target_yaw: f32,
    target_pitch: f32,
    steps: u32,
    /// The teleports of the entity seen so far, and the ticks left of the walk a new one skips.
    seen_teleports: u32,
    /// The move packets seen so far, and the block column the body was in at the newest one.
    seen_places: u32,
    column: [f64; 2],
    jump_ticks: u32,
    seen_head: f32,
    target_head: f32,
    head_steps: u32,
    /// Steps left of the yaw and pitch lerp (a rider's position lerp stops, its turning does not).
    turn_steps: u32,
    last_stable_head: f32,
    head_stable: u32,
    head_limit: f32,
    pos: [f64; 3],
    prev_pos: [f64; 3],
    yaw: f32,
    prev_yaw: f32,
    pitch: f32,
    prev_pitch: f32,
    head_yaw: f32,
    prev_head_yaw: f32,
    body_yaw: f32,
    prev_body_yaw: f32,
    limb_swing: f32,
    limb_amount: f32,
    prev_limb_amount: f32,
    ticks_swing: bool,
    swinging: bool,
    swing_off_hand: bool,
    swing_ticks: i32,
    /// How long a swing takes, and whether it is a stab.
    swing_length: i32,
    stabs: bool,
    swing: f32,
    prev_swing: f32,
    hurt_time: i32,
    death_time: i32,
    age: u32,
    swim: f32,
    prev_swim: f32,
    gliding: Option<u32>,
    using: Option<u32>,
    /// Whether the item in use is a shield.
    shield: bool,
    wings: [f32; 3],
    prev_wings: [f32; 3],
    /// The point the cape trails toward: it closes on the entity by `CAPE_FOLLOW` a tick.
    cape_chase: [f64; 3],
    prev_cape_lag: [f64; 3],
    cape_lag: [f64; 3],
    /// How far the body of a camel is that sits down or gets up.
    rest: Option<crate::rider::RestingBody>,
    seat: Option<Seat>,
    rider: u8,
    rider_drop: f64,
    animal: bool,
    unturned: bool,
    follows_boat: bool,
    chest_head_limit: f32,
    /// The quarter turn of a chest boat was applied to this rider.
    quartered: bool,
    /// Head and body angles of the last tick it was not riding.
    free_look: [f32; 2],
    body_locked: bool,
    stands: bool,
    lives: bool,
    exact: bool,
    flight: bool,
    stride: Stride,
    loose: bool,
    /// The last tick ended in a swimming pose.
    swam: bool,
    /// The section it is in, and when it came there: the tick and its place among the arrivals.
    section: i64,
    entered: (u64, u64),
    jumps: bool,
    walk: WalkTicks,
    /// A seat put it where it is, and the server has named no other place since: a passenger gets
    /// no position packets.
    seated: bool,
    /// Seated in a vehicle this tick (and the tick before).
    riding: bool,
    was_riding: bool,
    /// The seat turns the body, not the head.
    turned_by_seat: bool,
    /// Somebody who lives rides this entity (set by its rider each tick): its body stays where it was.
    carrying: bool,
    seat_offset: bool,
}

impl Motion {
    pub fn new(entity: &Entity) -> Self {
        // The cape of somebody new hangs toward the middle of the world (the same recording).
        let cape_lag = entity
            .position
            .map(|p| if p.abs() > CAPE_SNAP { 0.0 } else { p });
        Self {
            uuid: entity.uuid,
            arrival: 0,
            frozen: false,
            settled: false,
            seen: (entity.position, entity.yaw, entity.pitch),
            seen_teleports: entity.teleports,
            seen_places: entity.places,
            column: column(entity.position),
            jump_ticks: 0,
            target: entity.position,
            target_yaw: entity.yaw,
            target_pitch: entity.pitch,
            steps: 0,
            seen_head: entity.head_yaw,
            target_head: entity.head_yaw,
            head_steps: 0,
            turn_steps: 0,
            last_stable_head: entity.head_yaw,
            head_stable: 0,
            head_limit: HEAD_LIMIT,
            pos: entity.position,
            prev_pos: entity.position,
            yaw: entity.yaw,
            prev_yaw: entity.yaw,
            pitch: entity.pitch,
            prev_pitch: entity.pitch,
            head_yaw: entity.head_yaw,
            prev_head_yaw: entity.head_yaw,
            // A living entity starts with its body turned where its head looks (the spawn
            // packet's head yaw), whatever its own yaw (a goat, `ride_vehicles`).
            body_yaw: entity.head_yaw,
            prev_body_yaw: entity.head_yaw,
            limb_swing: 0.0,
            limb_amount: 0.0,
            prev_limb_amount: 0.0,
            ticks_swing: true,
            swinging: false,
            swing_off_hand: false,
            swing_ticks: 0,
            swing_length: SWING_TICKS,
            stabs: false,
            swing: 0.0,
            prev_swing: 0.0,
            hurt_time: 0,
            death_time: 0,
            age: 0,
            swam: false,
            swim: 0.0,
            prev_swim: 0.0,
            gliding: None,
            using: None,
            shield: false,
            wings: [0.0; 3],
            prev_wings: [0.0; 3],
            cape_chase: std::array::from_fn(|i| entity.position[i] - cape_lag[i]),
            prev_cape_lag: cape_lag,
            cape_lag,
            rest: None,
            seat: None,
            rider: 0,
            rider_drop: 0.0,
            animal: false,
            unturned: false,
            follows_boat: false,
            chest_head_limit: 90.0,
            quartered: false,
            free_look: [0.0; 2],
            body_locked: false,
            stands: false,
            lives: true,
            exact: false,
            flight: false,
            section: section_number(entity.position),
            entered: (0, 0),
            jumps: false,
            walk: WalkTicks::Three,
            seated: false,
            stride: Stride::DEFAULT,
            loose: false,
            riding: false,
            was_riding: false,
            turned_by_seat: false,
            carrying: false,
            seat_offset: false,
        }
    }

    /// It came into view at `place` and has moved since: it walks there from `place`, as after any
    /// move (`boat_along_0` in `1.21.11-border-rule`).
    fn start_at(&mut self, place: [f64; 3]) {
        self.seen.0 = place;
        self.seen_teleports = 0;
        self.target = place;
        self.pos = place;
        self.prev_pos = place;
    }

    fn apply_rules(&mut self, rules: MotionRules) {
        self.head_limit = rules.head_limit;
        self.ticks_swing = rules.ticks_swing;
        self.seat = rules.seat;
        self.rider = rules.rider;
        self.rider_drop = rules.rider_drop;
        self.animal = rules.animal;
        self.unturned = rules.unturned;
        self.follows_boat = rules.follows_boat;
        self.chest_head_limit = rules.chest_head_limit;
        self.body_locked = rules.body_locked;
        self.stands = rules.stands;
        self.lives = rules.lives;
        if rules.body_locked {
            self.body_yaw = 0.0;
            self.prev_body_yaw = 0.0;
        }
        self.exact = rules.exact;
        self.jumps = rules.jumps;
        self.walk = rules.walk;
        self.stride = rules.stride;
        self.flight = rules.flight;
        self.loose = rules.loose;
    }

    /// Whether this tick it sits in a seat with a sideways or forward offset (which the real client
    /// turns with its own sine table, so positions agree to a few millionths only).
    pub fn rides_offset(&self) -> bool {
        self.riding && self.seat_offset
    }

    /// Sits this entity in `vehicle`'s seat for the tick: the position follows the vehicle's, the
    /// interpolation toward packet positions stops, and the vehicle may turn the rider. `scale` is the
    /// rider's own.
    fn ride(&mut self, id: i32, vehicle: &Motion, seat: Seat, scale: f64) {
        // Those with an even id look to one side, the others to the other.
        let quarter = if id % 2 == 0 { 90.0 } else { 270.0 };
        let angle = -vehicle.yaw * (std::f32::consts::PI / 180.0);
        let (sin, cos) = (f64::from(table_sin(angle)), f64::from(table_cos(angle)));
        let (x, z) = (seat.x, seat.z);
        let villager = if self.rider == 2 {
            seat.villager_extra
        } else {
            0.0
        };
        let lift = if seat.walks {
            vehicle.legs().strider_lift()
        } else {
            0.0
        };
        let y = vehicle.pos[1] + (seat.y + lift) - self.rider_drop * scale - villager;
        self.pos = [
            vehicle.pos[0] + x * cos + z * sin,
            y,
            vehicle.pos[2] + z * cos - x * sin,
        ];
        self.steps = 0;
        self.seated = true;
        self.seat_offset = seat.x != 0.0 || seat.z != 0.0;
        self.turned_by_seat = seat.turn != RiderTurn::Own;
        match seat.turn {
            RiderTurn::Own => {}
            RiderTurn::Body | RiderTurn::BodyQuarter => {
                if seat.turn == RiderTurn::BodyQuarter && self.animal {
                    // The quarter turn comes as it mounts (the head a quarter off the look, the
                    // body off the boat's); the previous angles are those before the mount.
                    if !self.quartered {
                        [self.prev_head_yaw, self.prev_body_yaw] = self.free_look;
                        self.quartered = true;
                    }
                    self.body_yaw = vehicle.yaw + quarter;
                    self.head_yaw = rotate_if_necessary(
                        self.yaw + quarter,
                        self.body_yaw,
                        self.chest_head_limit,
                    );
                } else if seat.turn == RiderTurn::BodyQuarter && self.follows_boat {
                    self.yaw = vehicle.yaw;
                    self.head_yaw = vehicle.yaw;
                    self.body_yaw = vehicle.yaw;
                } else {
                    // A boat does not turn the body of an armor stand or a breeze
                    // (`ride_chest_riders`).
                    if !self.unturned {
                        self.body_yaw = vehicle.yaw;
                    }
                    // The rider may look at most 105 degrees away from the boat: a look further
                    // off is pulled back, moving the previous look with it, and the head goes where
                    // it looks (`ride_gaps`). In this order it rounds like the real client
                    // (`displays_ride`).
                    let off = wrap_degrees(self.yaw - vehicle.yaw);
                    let kept = off.clamp(-BOAT_LOOK_LIMIT, BOAT_LOOK_LIMIT);
                    self.prev_yaw += kept - off;
                    self.yaw = self.yaw + kept - off;
                    self.head_yaw = self.yaw;
                }
            }
            // The rider takes the vehicle's look as it mounts and keeps it after (`ride_gaps`: a
            // donkey turned 30, 60 and 90 degrees under its rider leaves the rider at 0). Its body
            // goes with the vehicle's (`displays_ride`).
            RiderTurn::Yaw => {
                if !self.was_riding {
                    // A turn the server sent before goes on from there (`displays_ride`).
                    let turned = vehicle.yaw - self.prev_yaw;
                    self.yaw += turned;
                    self.target_yaw += turned;
                    self.prev_yaw = vehicle.yaw;
                }
                self.body_yaw = vehicle.body_yaw;
            }
        }
        self.riding = true;
    }

    /// Sits this entity on top of something that turns nobody.
    fn sit_on(&mut self, feet: [f64; 3], height: f64, scale: f64) {
        let [x, y, z] = feet;
        self.pos = [x, y + height - self.rider_drop * scale, z];
        self.steps = 0;
        self.seated = true;
        self.seat_offset = false;
        self.turned_by_seat = false;
        self.riding = true;
    }

    /// Where the entity is after the last tick.
    pub fn position(&self) -> [f64; 3] {
        self.pos
    }

    /// Where the entity is for the crosshair and for pushing.
    pub fn place(&self, entity: &Entity) -> [f64; 3] {
        if self.jumps && !self.is_seated(entity) {
            entity.position
        } else {
            self.pos
        }
    }

    /// Whether it is where a seat put it: the server names no place for a passenger, so
    /// `entity.position` is still where it got on.
    pub fn is_seated(&self, entity: &Entity) -> bool {
        self.seated && entity.position == self.seen.0
    }

    /// Where a display is drawn `t` into the running tick.
    fn placement(&self, t: f32) -> Placement {
        let lerp = |a: f64, b: f64| a + (b - a) * f64::from(t);
        Placement {
            position: std::array::from_fn(|i| lerp(self.prev_pos[i], self.pos[i])),
            yaw: lerp_angle(self.prev_yaw, self.yaw, t),
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
        }
    }

    /// Its place in the order in which the real client goes through its entities: section by
    /// section, and in one section who came there first (`1.21.11-eye-inside`).
    pub fn order(&self) -> (i64, u64, u64) {
        (self.section, self.entered.0, self.entered.1)
    }

    fn change_section(&mut self, tick: u64, arrival: u64) {
        let section = section_number(self.pos);
        if section != self.section {
            self.section = section;
            self.entered = (tick, arrival);
        }
    }

    pub fn event(&mut self, event: MotionEvent) {
        match event {
            MotionEvent::Swing | MotionEvent::SwingOffHand => {
                if !self.swinging
                    || self.swing_ticks >= self.swing_length / 2
                    || self.swing_ticks < 0
                {
                    self.swing_ticks = -1;
                    self.swinging = true;
                    self.swing_off_hand = event == MotionEvent::SwingOffHand;
                }
            }
            MotionEvent::Hurt => self.hurt_time = HURT_TICKS,
            MotionEvent::Damage => {
                self.hurt_time = HURT_TICKS;
                self.limb_amount = DAMAGE_LIMB_AMOUNT;
            }
        }
    }

    pub fn tick(&mut self, entity: &Entity, using: bool) {
        let seen = (entity.position, entity.yaw, entity.pitch);
        if entity.teleports != self.seen_teleports {
            // The real client turns no body toward a teleport (measured: a player moved 6.5 blocks
            // in three steps kept its body 50 degrees behind the head), so the lerp does not count
            // as walking.
            self.seen_teleports = entity.teleports;
            self.jump_ticks = LERP_STEPS;
        }
        if entity.places != self.seen_places {
            self.seen_places = entity.places;
            let far = (0..3).any(|i| (entity.position[i] - self.pos[i]).abs() > RELATIVE_MOVE);
            self.column = column(if far { entity.position } else { self.pos });
        }
        if seen != self.seen {
            // Only turned, it stays where the seat put it.
            self.seated = self.is_seated(entity);
            self.seen = seen;
            self.target = if self.seated {
                self.pos
            } else {
                entity.position
            };
            self.target_yaw = entity.yaw;
            self.target_pitch = entity.pitch;
            self.steps = self.walk.ticks(entity);
            let way: f64 = (0..3).map(|i| (self.target[i] - self.pos[i]).powi(2)).sum();
            if self.steps == 0 || way > FAR_SQ {
                self.steps = 0;
                self.pos = self.target;
                self.yaw = self.target_yaw;
                self.pitch = self.target_pitch;
            }
            self.turn_steps = self.steps;
        }

        if entity.head_yaw != self.seen_head {
            self.seen_head = entity.head_yaw;
            self.target_head = entity.head_yaw;
            self.head_steps = LERP_STEPS;
        }

        self.was_riding = self.riding;
        if !self.riding {
            self.quartered = false;
            self.free_look = [self.head_yaw, self.body_yaw];
        }
        self.riding = false;
        self.prev_pos = self.pos;
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        self.prev_head_yaw = self.head_yaw;
        self.prev_body_yaw = self.body_yaw;
        self.prev_limb_amount = self.limb_amount;
        self.prev_swing = self.swing;
        self.prev_swim = self.swim;
        let flying = matches!(
            entity.metadata.get(&FLAGS_INDEX),
            Some(EntityDataValue::Byte(flags)) if *flags as u8 & FLAG_GLIDING != 0
        );
        self.gliding = flying.then(|| self.gliding.map_or(0, |ticks| ticks.saturating_add(1)));
        // The own client counts the tick of the click, for others the first tick is 0
        // (`1.21.11-model-use`, `1.21.11-mobs3/13_use`).
        let first = u32::from(self.exact);
        self.using = using.then(|| self.using.map_or(first, |ticks| ticks.saturating_add(1)));
        // The swim stroke follows the pose: swimming, or the gliding pose without the gliding
        // flag (a mannequin posed by a command).
        let swimming = match entity.metadata.get(&POSE_INDEX) {
            Some(EntityDataValue::Pose(POSE_SWIMMING)) => true,
            Some(EntityDataValue::Pose(POSE_FALL_FLYING)) => !flying,
            _ => false,
        };
        // The own player leans by the pose its last tick ended with
        // (`1.21.11-model-own/02_own_swim`, Oracle run 52144153204).
        let swam = std::mem::replace(&mut self.swam, swimming);
        let leaning = if self.exact { swam } else { swimming };
        self.swim = if leaning {
            (self.swim + SWIM_LEAN_STEP).min(1.0)
        } else {
            (self.swim - SWIM_LEAN_STEP).max(0.0)
        };

        if self.exact {
            self.pos = entity.position;
            self.yaw = entity.yaw;
            self.pitch = entity.pitch;
            self.head_yaw = entity.head_yaw;
            self.steps = 0;
            self.turn_steps = 0;
            self.head_steps = 0;
        }
        if self.flight && is_dead(entity) {
            self.pos[1] += f64::from(DYING_RISE);
            self.steps = 0;
            self.turn_steps = 0;
        }
        if self.steps > 0 {
            let delta = 1.0 / f64::from(self.steps);
            for (p, t) in self.pos.iter_mut().zip(self.target) {
                *p += (t - *p) * delta;
            }
            self.steps -= 1;
        }
        if self.turn_steps > 0 {
            let delta = 1.0 / f64::from(self.turn_steps);
            self.yaw = step_angle(self.yaw, self.target_yaw, self.turn_steps) % 360.0;
            self.pitch = (f64::from(self.pitch)
                + delta * (f64::from(self.target_pitch) - f64::from(self.pitch)))
                as f32;
            self.pitch %= 360.0;
            self.turn_steps -= 1;
        }
        if self.head_steps > 0 {
            self.head_yaw = step_angle(self.head_yaw, self.target_head, self.head_steps);
            self.head_steps -= 1;
        }

        if self.ticks_swing {
            if self.swinging {
                self.swing_ticks += 1;
                if self.swing_ticks >= self.swing_length {
                    self.swing_ticks = 0;
                    self.swinging = false;
                }
            } else {
                self.swing_ticks = 0;
            }
            self.swing = self.swing_ticks as f32 / self.swing_length as f32;
        }

        let dx = self.pos[0] - self.prev_pos[0];
        let dz = self.pos[2] - self.prev_pos[2];
        let moved_sq = dx * dx + dz * dz;
        let walking = if self.jump_ticks > 0 {
            self.jump_ticks -= 1;
            false
        } else {
            true
        };

        // A mob that stands still leaves its body where it was under a rider that lives (`ride_gaps`),
        // but not under a display (`riders_of_riders`) nor while it walks (`displays_ride`), and a
        // player or a mannequin never does (`players_carry`).
        let held = self.carrying
            && ![0.0, AVATAR_HEAD_LIMIT].contains(&self.head_limit)
            && moved_sq <= f64::from(MOVING_SQ_BODY);
        if self.stands {
            self.prev_body_yaw = self.prev_yaw;
            self.body_yaw = self.yaw;
        } else if !(self.was_riding && self.turned_by_seat) && !held {
            if walking || self.head_limit != AVATAR_HEAD_LIMIT {
                self.turn_body(moved_sq, dx, dz);
            } else {
                self.turn_body(0.0, 0.0, 0.0);
            }
        }
        self.carrying = false;
        // The previous angles are moved by whole turns to sit within half a turn of the
        // new ones, so a blend between them never spins the long way round.
        self.prev_yaw = nearest_turn(self.prev_yaw, self.yaw);
        self.prev_pitch = nearest_turn(self.prev_pitch, self.pitch);
        self.prev_head_yaw = nearest_turn(self.prev_head_yaw, self.head_yaw);
        self.prev_body_yaw = nearest_turn(self.prev_body_yaw, self.body_yaw);

        let wings = if self.gliding.is_some() {
            let spread = wing_spread(std::array::from_fn(|i| self.pos[i] - self.prev_pos[i]));
            blend(WINGS_FOLDED, WINGS_GLIDING, spread)
        } else if matches!(
            entity.metadata.get(&POSE_INDEX),
            Some(EntityDataValue::Pose(POSE_CROUCHING))
        ) {
            WINGS_CROUCHING
        } else {
            WINGS_FOLDED
        };
        // The own model is made when the camera leaves the head: its wings are in place by then.
        if self.exact && self.age == 0 {
            self.wings = wings;
        }
        self.prev_wings = self.wings;
        self.wings = blend(self.wings, wings, WING_EASE);

        let speed = (moved_sq.sqrt() * f64::from(self.stride.rate)) as f32;
        let speed = speed.min(self.stride.most);
        self.limb_amount += (speed - self.limb_amount) * self.stride.ease;
        self.limb_swing += self.limb_amount;
        // The legs of the dead stop where they started (`hurt` trace).
        let dead = is_dead(entity);
        if dead {
            self.limb_amount = 0.0;
            self.prev_limb_amount = 0.0;
            self.limb_swing = 0.0;
        }

        if self.hurt_time > 0 {
            self.hurt_time -= 1;
        }
        // A living entity whose health (entity data 9) is zero or less keeps flashing red while
        // the server lets it lie there: the real client counts its death time up every tick.
        if dead {
            self.death_time = self.death_time.saturating_add(1);
        }
        self.age = self.age.wrapping_add(1);
    }

    /// The body follows the head the way the real client turns it (`interp_1211`): a moving
    /// entity faces where it looks and its head may stray 75 degrees; a standing one keeps its
    /// body until the head has turned 15 degrees from where it last rested, then lets the body
    /// trail 75 degrees behind, and after ten still ticks pulls the body round to the head over
    /// another ten.
    fn turn_body(&mut self, moved_sq: f64, dx: f64, dz: f64) {
        if self.body_locked {
            return;
        }
        if self.head_limit == 0.0 {
            self.body_yaw = self.head_yaw;
            return;
        }
        if self.head_limit == AVATAR_HEAD_LIMIT {
            // Players and mannequins turn the body toward where they walk and let it trail
            // the look by at most 50 degrees (`mannequin_spin`).
            let mut facing = self.body_yaw;
            if moved_sq > MOVING_SQ {
                facing = (dz.atan2(dx).to_degrees() - 90.0) as f32;
                // Walking backwards the body faces the other way along the walk
                // (`mannequin_walk_back`, `_diagonal`).
                if wrap_degrees(facing - self.yaw).abs() > WALKS_BACKWARDS {
                    facing += 180.0;
                }
            }
            if self.swing > 0.0 {
                facing = self.yaw;
            }
            self.body_yaw += wrap_degrees(facing - self.body_yaw) * BODY_TURN;
            let blocks = self.shield && self.using.is_some_and(|ticks| ticks >= SHIELD_UP_TICKS);
            let limit = if blocks {
                SHIELD_HEAD_LIMIT
            } else {
                AVATAR_HEAD_LIMIT
            };
            self.body_yaw = rotate_if_necessary(self.body_yaw, self.yaw, limit);
            return;
        }
        if moved_sq > f64::from(MOVING_SQ_BODY) || self.swing > 0.0 {
            self.body_yaw = self.yaw;
            self.head_yaw = rotate_if_necessary(self.head_yaw, self.body_yaw, self.head_limit);
            self.last_stable_head = self.head_yaw;
            self.head_stable = 0;
        } else if (self.head_yaw - self.last_stable_head).abs() > HEAD_STABLE_TURN {
            self.head_stable = 0;
            self.last_stable_head = self.head_yaw;
            self.body_yaw = rotate_if_necessary(self.body_yaw, self.head_yaw, self.head_limit);
        } else {
            self.head_stable += 1;
            if self.head_stable > HEAD_STABLE_TICKS {
                let ramp = ((self.head_stable - HEAD_STABLE_TICKS) as f32 / 10.0).clamp(0.0, 1.0);
                self.body_yaw = rotate_if_necessary(
                    self.body_yaw,
                    self.head_yaw,
                    self.head_limit * (1.0 - ramp),
                );
            }
        }
    }

    pub fn raw(&self) -> RawMotion {
        RawMotion {
            yaw: self.yaw,
            prev_yaw: self.prev_yaw,
            pitch: self.pitch,
            prev_pitch: self.prev_pitch,
            head_yaw: self.head_yaw,
            prev_head_yaw: self.prev_head_yaw,
            body_yaw: self.body_yaw,
            prev_body_yaw: self.prev_body_yaw,
            walk: self.legs(),
        }
    }

    fn legs(&self) -> Walk {
        Walk {
            far: self.limb_swing,
            hard: self.limb_amount,
        }
    }

    /// The swing fields and the hurt countdown the real client keeps (`swinging`, `swingTime`,
    /// `swingingArm`, `hurtTime`).
    pub fn swing_state(&self) -> SwingState {
        SwingState {
            swinging: self.swinging,
            ticks: self.swing_ticks,
            off_hand: self.swing_off_hand,
        }
    }

    /// How hard the limbs swing and how far through their cycle they are, as of this tick.
    pub fn walk(&self) -> (f32, f32) {
        (self.limb_amount, self.limb_swing)
    }

    pub fn hurt_time(&self) -> i32 {
        self.hurt_time
    }

    /// Ticks since the entity's health went to zero (0 while it lives).
    pub fn death_time(&self) -> i32 {
        self.death_time
    }

    fn follow_cape(&mut self) {
        self.prev_cape_lag = self.cape_lag;
        for ((chase, lag), pos) in self
            .cape_chase
            .iter_mut()
            .zip(&mut self.cape_lag)
            .zip(self.pos)
        {
            if (pos - *chase).abs() > CAPE_SNAP {
                *chase = pos;
            }
            *chase += (pos - *chase) * CAPE_FOLLOW;
            *lag = pos - *chase;
        }
    }

    pub fn sample(&self, t: f32) -> EntityPose {
        let lerp = |a: f64, b: f64| a + (b - a) * f64::from(t);
        let body_yaw = lerp_angle(self.prev_body_yaw, self.body_yaw, t);
        let head_yaw = lerp_angle(self.prev_head_yaw, self.head_yaw, t);
        let mut swing_delta = self.swing - self.prev_swing;
        if swing_delta < 0.0 {
            swing_delta += 1.0;
        }
        let limb_amount =
            (self.prev_limb_amount + (self.limb_amount - self.prev_limb_amount) * t).min(1.0);
        EntityPose {
            position: [
                lerp(self.prev_pos[0], self.pos[0]),
                lerp(self.prev_pos[1], self.pos[1]),
                lerp(self.prev_pos[2], self.pos[2]),
            ],
            body_yaw,
            head_yaw: wrap_degrees(head_yaw - body_yaw),
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
            limb_swing: self.limb_swing - self.limb_amount * (1.0 - t),
            limb_amount,
            age: self.age as f32 + t,
            swing: self.prev_swing + swing_delta * t,
            swing_off_hand: self.swing_off_hand,
            stabs: self.stabs,
            hurt: self.hurt_time > 0 || self.death_time > 0,
            dying: (self.death_time > 0).then_some(self.death_time as f32 + t),
            swim: self.prev_swim + (self.swim - self.prev_swim) * t,
            gliding: self.gliding.map(|ticks| ticks as f32 + t),
            using: self.using.map(|ticks| ticks as f32 + t),
            velocity: std::array::from_fn(|i| (self.pos[i] - self.prev_pos[i]) as f32),
            wings: blend(self.prev_wings, self.wings, t),
            cape_lag: std::array::from_fn(|i| lerp(self.prev_cape_lag[i], self.cape_lag[i]) as f32),
        }
    }
}

/// Whether somebody with `stack` in the main hand stabs, and how many ticks a blow takes then. It is the same
/// for players and mobs: 19 with an iron or golden spear and 15 with one of stone, also an aggressive
/// skeleton's, and 6 with a sword, an axe, a bow, a crossbow or nothing (`1.21.11-shots-mob-spears`, oracle runs
/// 52307558600 and 52315337461; `1.21.11-model-pose/swing_mobs`; the illagers of 52334807539). A piglin strikes
/// for 19 ticks with the empty off hand while the spear is in the other, and a zombie for 6 with the spear in the
/// off hand.
fn swing_of(stack: Option<&Slot>, stabs: &FxHashMap<i32, i32>) -> (bool, i32) {
    let Some(stack) = stack.filter(|stack| !stack.is_empty()) else {
        return (false, SWING_TICKS);
    };
    let own = stack.added.iter().find_map(|component| match component {
        DataComponent::SwingAnimation(swing) => Some((swing.kind == STAB, swing.duration.max(1))),
        _ => None,
    });
    own.or_else(|| Some((true, *stabs.get(&stack.item_id)?)))
        .unwrap_or((false, SWING_TICKS))
}

fn list_riders(rides: &mut Vec<Ride>, vehicle: i32, riders: &[i32]) {
    rides.extend(riders.iter().map(|&passenger| {
        Ride {
            vehicle,
            passenger,
            place: riders
                .iter()
                .position(|rider| *rider == passenger)
                .filter(|_| riders.len() >= 2),
            height: 0,
        }
    }));
}

/// The number of the 16-block section around a place, as the protocol packs it into a long
/// (Minecraft Wiki, Update Section Blocks): x above z above y.
fn section_number(position: [f64; 3]) -> i64 {
    let [x, y, z] = position.map(|v| (v.floor() as i64) >> 4);
    (x & 0x3F_FFFF) << 42 | (z & 0x3F_FFFF) << 20 | y & 0xF_FFFF
}

#[derive(Debug, Default, Clone)]
pub struct Motions {
    accumulator: f64,
    shown_at: Option<f32>,
    /// How many ticks have run.
    ticks: u64,
    frozen: bool,
    motions: FxHashMap<i32, Motion>,
    flights: FxHashMap<i32, Flight>,
    moods: FxHashMap<i32, Moods>,
    /// Who used an item in a tick, and for how many ticks by then; see [`Self::drain_used`].
    used: Vec<(i32, u32)>,
    /// How many ticks a stab takes, by the item id of the spear.
    stabs: FxHashMap<i32, i32>,
    /// The item id of the shield, which turns the body of who holds it up.
    shield: Option<i32>,
    /// Scratch for `seat_riders`: who rides what this tick, and on what.
    rides: Vec<Ride>,
    vehicles: FxHashMap<i32, i32>,
    /// The id of the scale attribute, which makes seats higher and riders sit lower.
    scale: Option<i32>,
    /// The world's game time, with the part of the running tick.
    game_time: f64,
    /// The entities tracked last ([`EntityStore::crowd`]).
    crowd: u64,
}

#[derive(Debug, Clone, Copy)]
struct Ride {
    vehicle: i32,
    passenger: i32,
    /// The passenger's place in the vehicle's list when it has company.
    place: Option<usize>,
    /// How many there are under the vehicle.
    height: u32,
}

impl Motions {
    pub fn clear(&mut self) {
        self.motions.clear();
        self.flights.clear();
        self.moods.clear();
        self.accumulator = 0.0;
        self.crowd = 0;
    }

    /// The items that are stabbed with, and for how many ticks.
    pub fn set_stabs(&mut self, items: impl Iterator<Item = (i32, i32)>) {
        self.stabs.clear();
        self.stabs.extend(items);
    }

    pub fn set_shield(&mut self, item_id: Option<i32>) {
        self.shield = item_id;
    }

    pub fn set_scale_attribute(&mut self, id: Option<i32>) {
        self.scale = id;
    }

    fn scale_of(&self, entity: &Entity) -> f64 {
        // The range of the attribute (Minecraft Wiki, "Attribute").
        self.scale
            .and_then(|id| entity.attributes.get(&id))
            .map(|scale| scale.value())
            .filter(|scale| !scale.is_nan())
            .map_or(1.0, |scale| f64::from(scale.clamp(0.0625, 16.0) as f32))
    }

    pub fn track(&mut self, entities: &EntityStore) {
        self.track_with(entities, |_| HEAD_LIMIT);
    }

    /// Like `track`, with each entity's head limit (players and mannequins turn their heads
    /// 50 degrees from the body, everything else 75).
    pub fn track_with(&mut self, entities: &EntityStore, head_limit: impl Fn(&Entity) -> f32) {
        self.track_rules(entities, |entity| MotionRules {
            head_limit: head_limit(entity),
            ..MotionRules::DEFAULT
        });
    }

    /// Like `track`, with each entity's rules (`motion_rules` by type name).
    pub fn track_rules(&mut self, entities: &EntityStore, rules: impl Fn(&Entity) -> MotionRules) {
        if std::mem::replace(&mut self.crowd, entities.crowd()) == entities.crowd() {
            return;
        }
        self.motions.retain(|id, _| entities.get(*id).is_some());
        self.flights.retain(|id, _| entities.get(*id).is_some());
        self.moods.retain(|id, _| entities.get(*id).is_some());
        for entity in entities.iter() {
            let arrival = entities.arrival(entity.id);
            if self
                .motions
                .get(&entity.id)
                .is_some_and(|motion| motion.uuid == entity.uuid && motion.arrival == arrival)
            {
                continue;
            }
            let rules = rules(entity);
            let mut motion = Motion::new(entity);
            if let Some(place) = entities.first_place(entity.id) {
                motion.start_at(place);
            }
            motion.apply_rules(rules);
            motion.arrival = arrival;
            motion.entered = (self.ticks, arrival);
            self.motions.insert(entity.id, motion);
            if rules.flight {
                self.flights.insert(entity.id, Flight::default());
            } else {
                self.flights.remove(&entity.id);
            }
            match rules.mood {
                Some(kind) => self.moods.insert(entity.id, Moods::new(kind, entity.id)),
                None => self.moods.remove(&entity.id),
            };
        }
    }

    pub fn event(&mut self, id: i32, event: MotionEvent) {
        if let Some(motion) = self.motions.get_mut(&id) {
            motion.event(event);
        }
    }

    /// Tells the guardians and squids whether they are out of the water.
    pub fn set_dry(&mut self, entities: &EntityStore, dry: impl Fn(&Entity) -> bool) {
        for (id, moods) in &mut self.moods {
            if moods.minds_water()
                && let Some(entity) = entities.get(*id)
            {
                moods.set_dry(dry(entity));
            }
        }
    }

    /// An Entity Event, for the animals that begin or end a movement with it.
    pub fn status(&mut self, id: i32, status: i8) {
        if let Some(moods) = self.moods.get_mut(&id) {
            moods.event(status);
        }
    }

    /// While the server's world stands still, only what `runs` says moves on. The rest stays where
    /// its last tick ended.
    pub fn freeze(&mut self, frozen: bool, entities: &EntityStore, runs: impl Fn(&Entity) -> bool) {
        if !frozen && !std::mem::replace(&mut self.frozen, frozen) {
            return;
        }
        self.frozen = frozen;
        for (id, motion) in &mut self.motions {
            motion.frozen = frozen && !entities.get(*id).is_some_and(&runs);
            motion.settled |= motion.frozen;
        }
    }

    /// The entities that used an item in the ticks since the last call, once for every tick, with the
    /// ticks of use at its end. The first tick is 0.
    pub fn drain_used(&mut self) -> std::vec::Drain<'_, (i32, u32)> {
        self.used.drain(..)
    }

    pub fn advance(&mut self, dt: f32, entities: &EntityStore) {
        self.advance_with(dt, entities, |_| None);
    }

    /// Like `advance`. `place` moves one of the entities the client moves on its own by a tick and
    /// says where that brought it, `None` to step toward the server's place like the others.
    pub fn advance_with(
        &mut self,
        dt: f32,
        entities: &EntityStore,
        mut place: impl FnMut(&Entity) -> Option<[f64; 3]>,
    ) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            self.ticks += 1;
            for (id, motion) in &mut self.motions {
                if let Some(entity) = entities.get(*id).filter(|_| !motion.frozen) {
                    motion.settled = false;
                    // Nobody sends the own model's data, its hand and its flags change together.
                    let item = if motion.exact {
                        flagged_item(entity)
                    } else {
                        entities.item_in_use(*id)
                    };
                    motion.shield = self.shield.is_some() && item == self.shield;
                    // The main hand's item tells how a blow goes, even one of the other arm.
                    let stack = entity.equipment.get(&0);
                    (motion.stabs, motion.swing_length) = swing_of(stack, &self.stabs);
                    motion.tick(entity, item.is_some());
                    // What sits on something goes where that goes.
                    if motion.loose
                        && !motion.was_riding
                        && let Some(position) = place(entity)
                    {
                        motion.pos = position;
                        motion.steps = 0;
                    }
                    if let Some(ticks) = motion.using.filter(|_| !motion.exact)
                        && self.used.len() < MOST_USED
                    {
                        self.used.push((*id, ticks));
                    }
                }
            }
            self.seat_riders(entities);
            for (id, flight) in &mut self.flights {
                if let (Some(entity), Some(motion)) = (entities.get(*id), self.motions.get(id))
                    && !motion.frozen
                {
                    flight.tick(entity, motion.prev_yaw, motion.prev_pos[1]);
                }
            }
            for (id, moods) in &mut self.moods {
                let motion = self.motions.get(id);
                if let Some(entity) = entities.get(*id)
                    && !motion.is_some_and(|motion| motion.frozen)
                {
                    let walks = motion
                        .is_some_and(|motion| motion.limb_amount > crate::axolotl::STILL_LEGS);
                    moods.tick(entity, walks);
                }
            }
            let now = self.game_time.floor();
            for (id, motion) in &mut self.motions {
                if motion.frozen {
                    if let Some(body) = &mut motion.rest {
                        body.hold();
                    }
                    continue;
                }
                if motion.seat.is_some_and(|seat| seat.kneels)
                    && let Some(camel) = entities.get(*id)
                {
                    let body = crate::rider::RestingBody::tick(motion.rest, camel, now, self.ticks);
                    motion.rest = Some(body);
                }
                motion.follow_cape();
                motion.change_section(self.ticks, entities.arrival(*id));
            }
        }
    }

    /// After every entity stepped, seats each passenger on its vehicle, from the bottom of a stack to
    /// its top: all of it moves in the same tick (`riders_of_riders`).
    fn seat_riders(&mut self, entities: &EntityStore) {
        self.rides.clear();
        // A rider is where the tick puts it, so it follows the body a tick behind.
        let now = self.game_time.floor();
        for (id, motion) in &self.motions {
            if motion.seat.is_some()
                && !motion.frozen
                && let Some(entity) = entities.get(*id)
            {
                list_riders(&mut self.rides, *id, &entity.passengers);
            }
        }
        self.sort_rides();
        let rides = std::mem::take(&mut self.rides);
        for ride in &rides {
            self.seat_rider(ride, entities, now);
        }
        self.rides = rides;
    }

    /// Puts whoever sits on something after that.
    fn sort_rides(&mut self) {
        self.vehicles.clear();
        let on = self.rides.iter().map(|ride| (ride.passenger, ride.vehicle));
        self.vehicles.extend(on);
        let mut stacked = false;
        for ride in &mut self.rides {
            let mut below = ride.vehicle;
            while let Some(next) = self.vehicles.get(&below)
                && ride.height < HIGHEST_STACK
            {
                below = *next;
                ride.height += 1;
                stacked = true;
            }
        }
        if stacked {
            self.rides.sort_unstable_by_key(|ride| ride.height);
        }
    }

    fn seat_rider(&mut self, ride: &Ride, entities: &EntityStore, now: f64) {
        let &Ride {
            vehicle,
            passenger,
            place,
            ..
        } = ride;
        let (Some(&driver), Some(entity)) = (self.motions.get(&vehicle), entities.get(vehicle))
        else {
            return;
        };
        let Some(mut seat) = driver.seat else {
            return;
        };
        if let Some(index) = place
            && !seat.seats.is_empty()
        {
            // The passenger list order gives each rider its place.
            let [x, z] = seat.seats[index.min(seat.seats.len() - 1)];
            seat.x = x * seat.scale;
            seat.z = z * seat.scale;
        }
        if seat.kneels {
            let behind = place.is_some_and(|index| index > 0);
            let (sits, since) = crate::rider::camel_rest(entity, now);
            seat.y -= crate::rider::camel_sinks(behind, sits, since) * seat.scale;
        }
        seat.y = seat.top.height(seat.y, entity);
        let scale = self.scale_of(entity);
        for side in [&mut seat.x, &mut seat.y, &mut seat.z] {
            *side *= scale;
        }
        let own = entities.get(passenger).map_or(1.0, |e| self.scale_of(e));
        if let Some(rider) = self.motions.get_mut(&passenger) {
            if place.is_some()
                && !seat.seats.is_empty()
                && seat.turn == RiderTurn::Body
                && rider.animal
            {
                seat.turn = RiderTurn::BodyQuarter;
            }
            rider.ride(passenger, &driver, seat, own);
        }
        let lives = self.motions.get(&passenger).is_none_or(|rider| rider.lives);
        if let Some(carrier) = self.motions.get_mut(&vehicle) {
            carrier.carrying |= lives;
        }
    }

    /// Seats the riders of the own player, whom the server does not list among the entities, on a body
    /// that is `height` tall with its feet at `feet`, and whoever rides them. `drawn` puts them there
    /// for this frame, so that they do not shake against the own model.
    pub fn seat_on_own(
        &mut self,
        riders: &[i32],
        feet: [f64; 3],
        height: f64,
        drawn: bool,
        entities: &EntityStore,
    ) {
        if riders.is_empty() {
            return;
        }
        let now = self.game_time.floor();
        let mut rides = std::mem::take(&mut self.rides);
        rides.clear();
        for id in riders {
            let own = entities.get(*id).map_or(1.0, |e| self.scale_of(e));
            if let Some(rider) = self.motions.get_mut(id)
                && !rider.frozen
            {
                rider.sit_on(feet, height, own);
                if let Some(entity) = entities.get(*id) {
                    list_riders(&mut rides, *id, &entity.passengers);
                }
            }
        }
        // Each one adds its own riders behind it.
        let mut next = 0;
        while let Some(&ride) = rides.get(next) {
            next += 1;
            self.seat_rider(&ride, entities, now);
            // No more than there are, or a circle would never end.
            if rides.len() < self.motions.len()
                && let Some(entity) = entities.get(ride.passenger)
            {
                list_riders(&mut rides, ride.passenger, &entity.passengers);
            }
        }
        if drawn {
            let above = rides.iter().map(|ride| ride.passenger);
            for id in riders.iter().copied().chain(above) {
                if let Some(rider) = self.motions.get_mut(&id) {
                    rider.prev_pos = rider.pos;
                }
            }
        }
        self.rides = rides;
    }

    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    pub fn set_game_time(&mut self, ticks: f64) {
        self.game_time = ticks;
    }

    /// Whether this camel sits or is about to, and the ticks since its body began to sit down or get up.
    pub fn camel_rest(&self, entity: &Entity) -> (bool, f32) {
        let body = self.motions.get(&entity.id).and_then(|motion| motion.rest);
        let at = self.ticks as f64 + f64::from(self.partial_of(entity.id));
        crate::rider::RestingBody::sample(body, entity, self.game_time, at)
    }

    /// Draws everything at this part of the tick, whatever the clock says, for the picture tool.
    pub fn show_at(&mut self, partial: Option<f32>) {
        self.shown_at = partial;
    }

    pub fn partial(&self) -> f32 {
        if let Some(partial) = self.shown_at {
            return partial;
        }
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32
    }

    /// Where between its last two ticks an entity is drawn.
    pub fn partial_of(&self, id: i32) -> f32 {
        match self.motions.get(&id) {
            Some(motion) if motion.settled => 1.0,
            _ => self.partial(),
        }
    }

    pub fn get(&self, id: i32) -> Option<&Motion> {
        self.motions.get(&id)
    }

    /// The motion of this very entity, not of an older one with the same number.
    pub fn of(&self, entity: &Entity) -> Option<&Motion> {
        self.get(entity.id)
            .filter(|motion| motion.uuid == entity.uuid)
    }

    pub fn sample(&self, id: i32) -> Option<EntityPose> {
        let partial = self.partial_of(id);
        self.motions.get(&id).map(|m| m.sample(partial))
    }

    /// Where a display is drawn this frame.
    pub fn placement(&self, entity: &Entity) -> Placement {
        let Some(motion) = self.of(entity) else {
            return Placement {
                position: entity.position,
                yaw: entity.yaw,
                pitch: entity.pitch,
            };
        };
        motion.placement(if motion.settled { 1.0 } else { self.partial() })
    }

    /// The server's place for an entity; for a passenger, which gets none, its seat.
    pub fn server_place(&self, entity: &Entity) -> [f64; 3] {
        self.of(entity)
            .filter(|motion| motion.is_seated(entity))
            .map_or(entity.position, Motion::position)
    }

    /// The dust of a sprint does not leave the block the body was in at the last move packet while the
    /// body has gone on into the next: that block's lower edge along x and z, `None` where the body is
    /// still in it (`05_sprint_players` in `1.21.11-particles-others`, run 52197928228).
    pub fn dust_edge(&self, id: i32) -> [Option<f64>; 2] {
        let Some(motion) = self.motions.get(&id) else {
            return [None; 2];
        };
        let now = column(motion.sample(self.partial()).position);
        std::array::from_fn(|i| {
            let edge = motion.column[i];
            (now[i] != edge && edge.is_finite()).then_some(edge)
        })
    }

    /// How many ticks the entity has been dying, `None` while it lives.
    pub fn dying(&self, id: i32) -> Option<f32> {
        let ticks = self.motions.get(&id)?.death_time;
        (ticks > 0).then(|| ticks as f32 + self.partial_of(id))
    }

    pub fn mood(&self, id: i32) -> Mood {
        self.moods
            .get(&id)
            .map_or_else(Mood::default, |moods| moods.sample(self.partial_of(id)))
    }

    /// Where a dragon has been.
    pub fn flight(&self, id: i32) -> Option<&Flight> {
        self.flights.get(&id)
    }

    /// The entity's own yaw at the partial tick (a boat or a minecart is drawn at it).
    pub fn sample_yaw(&self, id: i32) -> Option<f32> {
        let m = self.motions.get(&id)?;
        Some(lerp_angle(m.prev_yaw, m.yaw, self.partial_of(id)))
    }

    #[cfg(test)]
    pub fn tracked_len(&self) -> usize {
        self.motions.len()
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::{
        MoveEntityPos, MoveEntityPosRot, RemoveEntities, RotateHead, SpawnEntity, TeleportEntity,
    };

    use mako_protocol::v774::slot::Slot;

    use super::*;
    use crate::entities::LIVING_FLAGS;

    fn spawn(id: i32, uuid: u128, x: f64, y: f64, z: f64, yaw: i8) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid,
            kind: 55,
            position: [x, y, z],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw,
            head_yaw: yaw,
            data: 0,
        }
    }

    fn advance_ticks(motions: &mut Motions, store: &EntityStore, ticks: u32) {
        for _ in 0..ticks {
            motions.advance(TICK_SECONDS as f32, store);
        }
    }

    #[test]
    fn the_nearest_turn_is_found_for_any_angle() {
        assert_eq!(nearest_turn(10.0, 730.0), 730.0);
        assert_eq!(nearest_turn(350.0, 5.0), -10.0);
        assert_eq!(nearest_turn(0.0, 180.0), 360.0);
        assert_eq!(nearest_turn(20.0, 360_000.0), 360_020.0);
        for now in [f32::INFINITY, f32::NEG_INFINITY, 1.0e30, -1.0e12] {
            assert_eq!(nearest_turn(0.0, now), now);
        }
    }

    #[test]
    fn a_death_event_alone_kills_a_mob_and_healing_stops_its_fall() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
        store.spawn(&spawn(2, 2, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        die("minecraft:player", store.get_mut(1).unwrap());
        die("cow", store.get_mut(2).unwrap());
        motions.event(2, MotionEvent::Damage);
        advance_ticks(&mut motions, &store, 1);
        assert_eq!(motions.sample(2).unwrap().limb_amount, 0.0, "no kick");
        advance_ticks(&mut motions, &store, 2);
        assert_eq!((motions.dying(1), motions.dying(2)), (None, Some(3.0)));
        // It stays as it is, and goes on when it dies again.
        let health = |store: &mut EntityStore, health| {
            let entity = store.get_mut(2).unwrap();
            entity
                .metadata
                .insert(HEALTH_INDEX, EntityDataValue::Float(health));
        };
        health(&mut store, 20.0);
        advance_ticks(&mut motions, &store, 5);
        assert_eq!(motions.dying(2), Some(3.0));
        health(&mut store, 0.0);
        advance_ticks(&mut motions, &store, 2);
        assert_eq!(motions.sample(2).unwrap().dying, Some(5.0));
        // Another entity under the same number stands.
        store.spawn(&spawn(2, 3, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        advance_ticks(&mut motions, &store, 1);
        assert_eq!(motions.dying(2), None);
    }

    #[test]
    fn a_player_added_again_after_its_death_stands_up() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        store
            .get_mut(1)
            .unwrap()
            .metadata
            .insert(HEALTH_INDEX, EntityDataValue::Float(0.0));
        advance_ticks(&mut motions, &store, 3);
        assert_eq!(motions.dying(1), Some(3.0));
        store.remove(&RemoveEntities {
            entity_ids: vec![1],
        });
        store.spawn(&spawn(1, 1, 8.0, 64.0, 0.0, 0));
        motions.track(&store);
        let pose = motions.sample(1).unwrap();
        assert_eq!((pose.dying, pose.hurt), (None, false));
        assert_eq!(pose.position, [8.0, 64.0, 0.0]);
    }

    #[test]
    fn whoever_comes_goes_or_is_swapped_is_seen_by_the_next_track() {
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        motions.track(&store);
        store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
        store.spawn(&spawn(2, 2, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        motions.track(&store);
        assert_eq!(motions.tracked_len(), 2);

        store.remove(&RemoveEntities {
            entity_ids: vec![1],
        });
        motions.track(&store);
        assert!(motions.get(1).is_none() && motions.get(2).is_some());

        store.get_mut(2).unwrap().uuid = 9;
        motions.track(&store);
        assert!(motions.of(store.get(2).unwrap()).is_some());

        motions.clear();
        motions.track(&store);
        assert_eq!(motions.tracked_len(), 1);

        let mut other = EntityStore::new();
        other.spawn(&spawn(3, 3, 0.0, 64.0, 0.0, 0));
        motions.track(&other);
        assert!(motions.get(2).is_none() && motions.get(3).is_some());

        other.clear();
        motions.track(&other);
        assert_eq!(motions.tracked_len(), 0);
    }

    #[test]
    fn a_place_that_is_no_number_is_no_edge_for_dust() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut store = EntityStore::new();
            store.spawn(&spawn(1, 1, bad, 64.0, bad, 0));
            let mut motions = Motions::default();
            motions.track(&store);
            advance_ticks(&mut motions, &store, 3);
            assert_eq!(motions.dust_edge(1), [None; 2], "{bad}");
        }
    }

    #[test]
    fn tracks_spawn_update_destroy_and_id_reuse() {
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        store.spawn(&spawn(5, 100, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        assert_eq!(motions.tracked_len(), 1);
        let pose = motions.sample(5).unwrap();
        assert_eq!(pose.position, [0.0, 64.0, 0.0]);

        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 5,
            dx: 3 * 4096,
            dy: 0,
            dz: 0,
            on_ground: true,
        }));
        advance_ticks(&mut motions, &store, 3);
        assert_eq!(motions.get(5).unwrap().pos[0], 3.0);

        store.remove(&RemoveEntities {
            entity_ids: vec![5],
        });
        motions.track(&store);
        assert!(motions.sample(5).is_none());
        assert_eq!(motions.tracked_len(), 0);

        store.spawn(&spawn(5, 200, 10.0, 64.0, 10.0, 0));
        motions.track(&store);
        let pose = motions.sample(5).unwrap();
        assert_eq!(pose.position, [10.0, 64.0, 10.0]);
        assert!(pose.age < 1.0);
    }

    #[test]
    fn moves_to_a_new_position_in_three_ticks() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);

        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 7,
            dx: 3 * 4096,
            dy: 0,
            dz: 0,
            on_ground: false,
        }));
        let mut xs = Vec::new();
        for _ in 0..4 {
            motions.advance(TICK_SECONDS as f32, &store);
            xs.push(motions.get(7).unwrap().pos[0]);
        }
        assert_eq!(xs, vec![1.0, 2.0, 3.0, 3.0]);
    }

    #[test]
    fn samples_between_ticks_with_partial_time() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 7,
            dx: 6 * 4096,
            dy: 0,
            dz: 0,
            on_ground: false,
        }));
        motions.advance(TICK_SECONDS as f32, &store);
        motions.advance(TICK_SECONDS as f32 * 0.5, &store);
        let pose = motions.sample(7).unwrap();
        assert!((pose.position[0] - 1.0).abs() < 1e-9, "{pose:?}");
        assert!(pose.age > 1.0 && pose.age < 2.0, "{pose:?}");
    }

    /// A pig that the server moved in a frozen world was seen at its old place until the world went
    /// on (`moved_seen`, oracle run 52309040229). Whoever rides or plays goes on.
    #[test]
    fn a_frozen_world_leaves_everything_where_its_last_tick_ended() {
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        for id in [7, 8] {
            store.spawn(&spawn(id, 1, 0.0, 64.0, 0.0, 0));
        }
        motions.track(&store);
        for entity_id in [7, 8] {
            assert!(store.move_rel(&MoveEntityPos {
                entity_id,
                dx: 3 * 4096,
                dy: 0,
                dz: 0,
                on_ground: false,
            }));
        }
        let tick = TICK_SECONDS as f32;
        let seen = |motions: &Motions| {
            [7, 8].map(|id| (motions.sample(id).unwrap().position[0] * 1000.0).round() / 1000.0)
        };
        motions.advance(tick, &store);
        motions.freeze(true, &store, |entity| entity.id == 8);
        assert_eq!(seen(&motions), [1.0, 0.0]);
        motions.advance(tick, &store);
        motions.freeze(true, &store, |entity| entity.id == 8);
        assert_eq!(seen(&motions), [1.0, 1.0]);
        motions.freeze(false, &store, |_| true);
        assert_eq!(seen(&motions), [1.0, 1.0]);
        motions.advance(tick, &store);
        assert_eq!(seen(&motions), [1.0, 2.0]);
        motions.advance(tick, &store);
        assert_eq!(seen(&motions), [2.0, 3.0]);
    }

    #[test]
    fn a_frozen_world_holds_a_camel_on_its_way_down() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
        let data = &mut store.get_mut(1).unwrap().metadata;
        data.insert(19, EntityDataValue::Long(-10));
        let mut motions = Motions::default();
        motions.track_rules(&store, |_| motion_rules("minecraft:camel"));
        for tick in 10..20 {
            motions.set_game_time(f64::from(tick));
            advance_ticks(&mut motions, &store, 1);
        }
        let since = |motions: &Motions| motions.camel_rest(store.get(1).unwrap());
        let (sits, before) = since(&motions);
        assert!(sits);
        motions.freeze(true, &store, |_| false);
        for _ in 0..3 {
            let (_, held) = since(&motions);
            assert!((held - before - 1.0).abs() < 1e-3, "{held}");
            advance_ticks(&mut motions, &store, 1);
        }
        motions.freeze(false, &store, |_| true);
        advance_ticks(&mut motions, &store, 1);
        let (_, after) = since(&motions);
        assert!((after - before - 1.0).abs() < 1e-3, "{after}");
    }

    #[test]
    fn a_frozen_world_holds_dropped_items() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track_rules(&store, |_| motion_rules("minecraft:item"));
        let mut height = 64.0;
        let mut fall = |motions: &mut Motions| {
            let mut asked = 0;
            motions.advance_with(TICK_SECONDS as f32, &store, |_| {
                height -= 1.0;
                asked += 1;
                Some([0.0, height, 0.0])
            });
            (asked, motions.get(7).unwrap().position()[1])
        };
        assert_eq!(fall(&mut motions), (1, 63.0));
        motions.freeze(true, &store, |_| false);
        assert_eq!(fall(&mut motions), (0, 63.0));
        motions.freeze(false, &store, |_| true);
        assert_eq!(fall(&mut motions), (1, 62.0));
    }

    #[test]
    fn yaw_lerp_takes_the_short_way_around() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
        assert_eq!(wrap_degrees(180.0), -180.0);
        assert_eq!(wrap_degrees(-180.0), -180.0);
        assert_eq!(wrap_degrees(725.0), 5.0);
        for i in -8000..8000 {
            let angle = i as f32 * 0.137;
            let mut slow = angle % 360.0;
            if slow >= 180.0 {
                slow -= 360.0;
            } else if slow < -180.0 {
                slow += 360.0;
            }
            assert_eq!(wrap_degrees(angle).to_bits(), slow.to_bits(), "{angle}");
        }
        assert_eq!(wrap_degrees(-0.0).to_bits(), (-0.0f32).to_bits());
        assert!(wrap_degrees(f32::NAN).is_nan());
        assert_eq!(lerp_angle(170.0, -170.0, 0.5), 180.0);

        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 120));
        let mut motions = Motions::default();
        motions.track(&store);
        assert!(store.move_rel_rot(&MoveEntityPosRot {
            entity_id: 7,
            dx: 0,
            dy: 0,
            dz: 0,
            yaw: -120,
            pitch: 0,
            on_ground: false,
        }));
        motions.advance(TICK_SECONDS as f32, &store);
        assert!((motions.get(7).unwrap().yaw - 176.25).abs() < 1e-4);
        advance_ticks(&mut motions, &store, 2);
        // The recorded client keeps the angle in 0..360 after the lerp (`1.21.11-interp`).
        assert!((motions.get(7).unwrap().yaw - 191.25).abs() < 1e-4);
    }

    fn world_of(names: &[&'static str]) -> (EntityStore, impl Fn(&Entity) -> MotionRules + use<>) {
        let mut store = EntityStore::new();
        for id in 1..=names.len() as i32 {
            store.spawn(&spawn(id, id as u128, 0.0, 64.0, 0.0, 0));
        }
        let names = names.to_vec();
        let rules = move |entity: &Entity| motion_rules(names[entity.id as usize - 1]);
        (store, rules)
    }

    fn teleport(store: &mut EntityStore, id: i32, position: [f64; 3], yaw: f32) {
        assert!(store.teleport(&TeleportEntity {
            entity_id: id,
            position,
            motion: [0.0; 3],
            yaw,
            pitch: 0.0,
            relative: 0,
            on_ground: true,
        }));
    }

    #[test]
    fn a_click_box_is_where_its_carrier_brought_it() {
        let (mut store, rules) = world_of(&["minecraft:pig", "minecraft:interaction"]);
        let mut motions = Motions::default();
        motions.track_rules(&store, rules);
        store.get_mut(1).unwrap().passengers = vec![2];
        advance_ticks(&mut motions, &store, 1);
        teleport(&mut store, 1, [3.0, 64.0, 0.0], 0.0);
        let height = motions.motions[&2].pos[1];
        assert!(height > 64.5, "it sits on the pig: {height}");
        for x in [1.0, 2.0, 3.0] {
            advance_ticks(&mut motions, &store, 1);
            let rider = store.get(2).unwrap();
            let at = motions.get(2).unwrap().place(rider);
            assert!((at[0] - x).abs() < 1e-9 && at[1] == height, "{at:?}");
            assert_eq!(motions.server_place(rider), at);
        }
        // Off the pig it stays, until the server names a place.
        store.get_mut(1).unwrap().passengers.clear();
        teleport(&mut store, 1, [9.0, 64.0, 0.0], 0.0);
        advance_ticks(&mut motions, &store, 3);
        let rider = store.get(2).unwrap();
        assert_eq!(motions.get(2).unwrap().place(rider)[0], 3.0);
        teleport(&mut store, 2, [5.0, 64.0, 0.0], 0.0);
        let rider = store.get(2).unwrap();
        assert_eq!(motions.get(2).unwrap().place(rider), [5.0, 64.0, 0.0]);
        assert_eq!(motions.server_place(rider), [5.0, 64.0, 0.0]);
    }

    #[test]
    fn a_stack_moves_with_its_lowest_one() {
        // Whoever sits at the top has the lowest number, so the order of the ids does not help.
        let (mut store, rules) = world_of(&[
            "minecraft:text_display",
            "minecraft:armor_stand",
            "minecraft:item_display",
            "minecraft:player",
        ]);
        let mut motions = Motions::default();
        motions.track_rules(&store, rules);
        for id in 2..=4 {
            store.get_mut(id).unwrap().passengers = vec![id - 1];
        }
        for x in 1..20 {
            teleport(&mut store, 4, [f64::from(x), 64.0, 0.0], 0.0);
            advance_ticks(&mut motions, &store, 1);
            let below = motions.motions[&4].pos;
            // The player is 1.8 high, a display nothing and the stand 1.975.
            for (id, height) in [(3, 1.8), (2, 1.8), (1, 3.775)] {
                let at = motions.motions[&id].pos;
                assert_eq!(at[0], below[0], "{id}");
                assert!((at[1] - 64.0 - height).abs() < 1e-6, "{id}: {at:?}");
            }
        }
        // A server may say that two sit on each other.
        store.get_mut(1).unwrap().passengers = vec![4];
        advance_ticks(&mut motions, &store, 1);
    }

    #[test]
    fn riders_of_the_own_player_follow_it() {
        let (mut store, rules) = world_of(&["minecraft:armor_stand", "minecraft:text_display"]);
        store.get_mut(1).unwrap().passengers = vec![2];
        let mut motions = Motions::default();
        motions.track_rules(&store, rules);
        advance_ticks(&mut motions, &store, 1);
        motions.seat_on_own(&[1], [7.0, 70.0, 7.0], 1.5, false, &store);
        let (stand, label) = (motions.motions[&1], motions.motions[&2]);
        assert_eq!(stand.pos, [7.0, 71.5, 7.0]);
        assert_eq!(stand.prev_pos, [0.0, 64.0, 0.0]);
        assert!((label.pos[1] - 73.475).abs() < 1e-6, "{:?}", label.pos);
        motions.seat_on_own(&[1], [7.5, 70.0, 7.0], 1.8, true, &store);
        let label = motions.motions[&2];
        assert_eq!(label.prev_pos, label.pos);
        assert_eq!(label.pos[0], 7.5);
        // Everybody on everybody ends all the same.
        store.get_mut(2).unwrap().passengers = vec![1, 2];
        motions.seat_on_own(&[1, 2, 9], [0.0; 3], 1.8, true, &store);
    }

    /// `far_teleports` in `1.21.11-carried`.
    #[test]
    fn a_teleport_past_64_blocks_is_not_walked() {
        for (way, first) in [(60.0, 20.0), (63.9, 21.3), (64.1, 64.1), (100.0, 100.0)] {
            let (mut store, rules) = world_of(&["minecraft:pig"]);
            let mut motions = Motions::default();
            motions.track_rules(&store, rules);
            advance_ticks(&mut motions, &store, 1);
            teleport(&mut store, 1, [0.0, 64.0, way], 90.0);
            advance_ticks(&mut motions, &store, 1);
            let pig = motions.motions[&1];
            assert!((pig.pos[2] - first).abs() < 1e-6, "{way}: {:?}", pig.pos);
            let there = first == way;
            assert_eq!(pig.prev_pos == pig.pos, there, "{way}");
            assert_eq!((pig.prev_yaw, pig.yaw) == (90.0, 90.0), there, "{way}");
        }
    }

    #[test]
    fn a_teleported_display_glides_over_its_duration() {
        let (mut store, rules) = world_of(&["minecraft:block_display"]);
        let display = store.get_mut(1).unwrap();
        display.yaw = 170.0;
        let ticks = EntityDataValue::Int(10);
        let index = crate::display::META_POSITION_DURATION;
        display.metadata.insert(index, ticks);
        let mut motions = Motions::default();
        motions.track_rules(&store, rules);
        teleport(&mut store, 1, [4.0, 64.0, 0.0], -170.0);
        // The picture is a tick behind.
        advance_ticks(&mut motions, &store, 6);
        let half = motions.placement(store.get(1).unwrap());
        assert!((half.position[0] - 2.0).abs() < 1e-6, "{half:?}");
        assert!((half.yaw - 180.0).abs() < 1e-3, "{half:?}");
        advance_ticks(&mut motions, &store, 5);
        let done = motions.placement(store.get(1).unwrap());
        assert_eq!(done.position, [4.0, 64.0, 0.0]);
        assert_eq!(wrap_degrees(done.yaw), -170.0);
        // Without a duration it is there at once.
        let display = store.get_mut(1).unwrap();
        display.metadata.insert(index, EntityDataValue::Int(0));
        teleport(&mut store, 1, [8.0, 64.0, 0.0], 0.0);
        motions.advance(TICK_SECONDS as f32, &store);
        assert_eq!(
            motions.placement(store.get(1).unwrap()),
            Placement {
                position: [8.0, 64.0, 0.0],
                yaw: 0.0,
                pitch: 0.0,
            }
        );
    }

    #[test]
    fn a_player_turns_its_body_under_a_rider() {
        let turned = |rider: Option<i32>| {
            let (mut store, rules) = world_of(&["minecraft:player", "minecraft:armor_stand"]);
            store.get_mut(1).unwrap().passengers = rider.into_iter().collect();
            let mut motions = Motions::default();
            motions.track_rules(&store, rules);
            advance_ticks(&mut motions, &store, 2);
            let at = store.get(1).unwrap().position;
            teleport(&mut store, 1, at, 90.0);
            advance_ticks(&mut motions, &store, 30);
            motions.get(1).unwrap().raw().body_yaw
        };
        assert!(turned(None) > 30.0);
        assert_eq!(turned(Some(2)), turned(None));
    }

    /// A husk in front and a villager behind on a camel that sits down and gets up again: their heights over
    /// its feet at whole ticks (`1.21.11-model-camel-sit/cs_up`, oracle run 52363545821). Between the ticks 115
    /// and 133 the recorded client's clock was a tick behind; none of those is here.
    #[test]
    fn riders_go_down_and_up_with_their_camel() {
        let recorded = [
            (38, 1.1463, 1.9692),
            (45, 0.9925, 1.9385),
            (56, 0.7509, 1.8902),
            (60, 0.6338, 1.7847),
            (63, 0.48, 1.508),
            (72, 0.07, 0.77),
            (97, 0.07, 0.77),
            (105, 0.193, 0.8238),
            (107, 0.2545, 0.8507),
            (112, 0.4083, 0.918),
            (137, 1.0189, 1.3604),
            (144, 1.1419, 1.6402),
            (148, 1.2121, 1.8001),
            (160, 1.3, 2.0),
        ];
        let mut store = EntityStore::new();
        for id in 1..4 {
            store.spawn(&spawn(id, id as u128, 0.0, 64.0, 0.0, 0));
        }
        store.get_mut(1).unwrap().passengers = vec![2, 3];
        let mut motions = Motions::default();
        motions.track_rules(&store, |entity| {
            motion_rules(match entity.id {
                1 => "minecraft:camel",
                2 => "minecraft:husk",
                _ => "minecraft:villager",
            })
        });
        // The commands came at 30 and at 100, by the ticks of the recording.
        for tick in 20..=160 {
            let change = match tick {
                ..30 => 1,
                30..100 => -30,
                _ => 100,
            };
            let data = &mut store.get_mut(1).unwrap().metadata;
            data.insert(19, EntityDataValue::Long(change));
            motions.set_game_time(f64::from(tick - 1));
            advance_ticks(&mut motions, &store, 1);
            let height = |id: i32| motions.motions[&id].pos[1] - 64.0;
            let now = recorded.iter().find(|(at, ..)| *at == tick);
            if let Some((_, front, back)) = now {
                assert!((height(2) - front).abs() < 0.001, "{tick}: {}", height(2));
                assert!((height(3) - back).abs() < 0.001, "{tick}: {}", height(3));
            }
        }
    }

    /// A camel that comes into view while it sits down or gets up begins with it then, and sits or stands at
    /// once when the world's clock says so (`1.21.11-model-camel-sit/cs_view`, oracle run 52350082307). In
    /// `cs_up` (52363545821) that clock was a tick behind for a while, and the body went on.
    #[test]
    fn a_camel_that_comes_into_view_begins_its_movement_then() {
        // The number of the server, the recorded tick it came into view in, the world's time less the
        // recorded tick, and how far its body was in the frames of some ticks. `None`: it was over.
        let up = [
            (204, Some(0.0)),
            (216, Some(12.0)),
            (234, Some(30.0)),
            (235, None),
        ];
        let down = [(116, Some(15.0)), (121, Some(20.0)), (122, None)];
        for (change, seen, clock, recorded) in
            [(586, 203, 403, &up[..]), (-485, 100, 403, &down[..])]
        {
            let mut store = EntityStore::new();
            store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
            let data = &mut store.get_mut(1).unwrap().metadata;
            data.insert(19, EntityDataValue::Long(change));
            let mut motions = Motions::default();
            motions.track_rules(&store, |_| motion_rules("minecraft:camel"));
            motions.set_game_time(f64::from(seen + clock));
            let first = motions.camel_rest(store.get(1).unwrap());
            assert_eq!(first.0, change < 0);
            assert!(first.1 < 0.0 || first.1 >= 52.0, "it stands: {first:?}");
            for tick in seen + 1..=240 {
                motions.set_game_time(f64::from(tick + clock));
                advance_ticks(&mut motions, &store, 1);
                let (sits, since) = motions.camel_rest(store.get(1).unwrap());
                assert_eq!(sits, change < 0);
                match recorded.iter().find(|(at, _)| *at == tick) {
                    Some((_, Some(body))) => {
                        assert!((since - body).abs() < 1e-3, "{tick}: {since}")
                    }
                    Some((_, None)) => assert!(since >= if sits { 40.0 } else { 52.0 }, "{tick}"),
                    None => {}
                }
            }
        }
        let mut store = EntityStore::new();
        store.spawn(&spawn(1, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track_rules(&store, |_| motion_rules("minecraft:camel"));
        for tick in 90..=134 {
            let change = if tick < 101 { -30 } else { 102 };
            let data = &mut store.get_mut(1).unwrap().metadata;
            data.insert(19, EntityDataValue::Long(change));
            let behind = i32::from((115..=133).contains(&tick));
            motions.set_game_time(f64::from(tick - behind));
            advance_ticks(&mut motions, &store, 1);
            let (sits, since) = motions.camel_rest(store.get(1).unwrap());
            if tick >= 102 {
                assert!(!sits);
                assert!(
                    (since - (tick - 102) as f32).abs() < 1e-3,
                    "{tick}: {since}"
                );
            }
        }
    }

    /// A stab with a netherite spear takes 23 ticks, a blow with anything else 6
    /// (`1.21.11-spear-pose/third_stab`, oracle run 52185235259), also a mob's, and the main hand's item
    /// decides for both arms (`1.21.11-shots-mob-spears/ms_off`, 52307558600).
    #[test]
    fn a_stab_takes_as_long_as_the_spear_says() {
        const SPEAR: i32 = 9;
        const AXE: i32 = 3;
        for name in [
            "minecraft:player",
            "minecraft:zombie",
            "minecraft:piglin",
            "minecraft:skeleton",
            "minecraft:vindicator",
        ] {
            for (hand, item, stabs, length) in [
                (0, SPEAR, true, 23),
                (0, AXE, false, 6),
                (1, SPEAR, false, 6),
            ] {
                for blow in [MotionEvent::Swing, MotionEvent::SwingOffHand] {
                    let mut store = EntityStore::new();
                    store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
                    store.get_mut(7).unwrap().equipment.insert(
                        hand,
                        Slot {
                            count: 1,
                            item_id: item,
                            ..Slot::default()
                        },
                    );
                    let mut motions = Motions::default();
                    motions.set_stabs([(SPEAR, 23)].into_iter());
                    motions.track_rules(&store, |_| motion_rules(name));
                    advance_ticks(&mut motions, &store, 1);
                    motions.event(7, blow);
                    let mut ticks = 0;
                    loop {
                        advance_ticks(&mut motions, &store, 1);
                        ticks += 1;
                        if !motions.motions[&7].swinging {
                            break;
                        }
                        assert_eq!(motions.motions[&7].stabs, stabs);
                        assert!(ticks < 40);
                    }
                    assert_eq!(ticks, length + 1, "{name} {hand} {item} {blow:?}");
                }
            }
        }
    }

    /// The recorded swing of the legs at an even pace, and how far they walk in a tick.
    #[test]
    fn every_kind_has_its_own_stride() {
        for (name, pace, swing, steps) in [
            ("minecraft:camel", 0.06, 0.36, 0.36),
            ("minecraft:camel_husk", 0.13, 0.78, 0.78),
            ("minecraft:sniffer", 0.13, 0.52, 0.52),
            ("minecraft:sniffer", 0.26, 1.0, 1.0),
            ("minecraft:frog", 0.01, 0.25, 0.25),
            ("minecraft:frog", 0.03, 0.75, 0.75),
            ("minecraft:frog", 0.05, 1.0, 1.0),
            ("minecraft:creaking", 0.02, 0.5, 0.5),
            ("minecraft:creaking", 0.05, 1.0, 1.25),
            ("minecraft:creaking", 0.2, 1.0, 3.0),
        ] {
            let mut store = EntityStore::new();
            store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
            let mut motions = Motions::default();
            motions.track_rules(&store, |_| MotionRules {
                exact: true,
                ..motion_rules(name)
            });
            let mut before = 0.0;
            for tick in 1..80 {
                store.get_mut(7).unwrap().position[0] = pace * f64::from(tick);
                before = motions.get(7).unwrap().sample(1.0).limb_swing;
                motions.advance(0.05, &store);
            }
            let pose = motions.get(7).unwrap().sample(1.0);
            assert!((pose.limb_amount - swing).abs() < 0.001, "{name}: {pose:?}");
            let taken = pose.limb_swing - before;
            assert!((taken - steps).abs() < 0.001, "{name}: {taken}");
            assert_eq!(pose.steps(false), pose.limb_swing);
            assert_eq!(pose.steps(true), pose.limb_swing * 3.0);
        }
    }

    #[test]
    fn walking_builds_up_limb_swing_and_turns_the_body() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        for _ in 0..20 {
            assert!(store.move_rel(&MoveEntityPos {
                entity_id: 7,
                dx: -7 * 4096 / 10,
                dy: 0,
                dz: 0,
                on_ground: true,
            }));
            motions.advance(TICK_SECONDS as f32, &store);
        }
        let pose = motions.get(7).unwrap().sample(1.0);
        assert!(pose.limb_amount > 0.5, "{pose:?}");
        assert!(pose.limb_swing > 2.0);
        // A moving mob's body follows its yaw (measured, `pig_walk`), here 0.
        assert!(pose.body_yaw.abs() < 1e-4, "{pose:?}");
        advance_ticks(&mut motions, &store, 40);
        assert!(motions.get(7).unwrap().sample(1.0).limb_amount < 0.01);
    }

    #[test]
    fn the_gliding_pose_swims_only_without_the_gliding_flag() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let data = &mut store.get_mut(7).unwrap().metadata;
        data.insert(POSE_INDEX, EntityDataValue::Pose(POSE_FALL_FLYING));
        let mut motions = Motions::default();
        motions.track(&store);
        advance_ticks(&mut motions, &store, 20);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert_eq!((pose.gliding, pose.swim), (None, 1.0));
        store
            .get_mut(7)
            .unwrap()
            .metadata
            .insert(FLAGS_INDEX, EntityDataValue::Byte(FLAG_GLIDING as i8));
        advance_ticks(&mut motions, &store, 20);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert_eq!((pose.gliding, pose.swim), (Some(20.0), 0.0));
    }

    #[test]
    fn a_raised_shield_keeps_the_body_close_to_the_look() {
        // The body of the real own player (`1.21.11-model-use`, oracle run 52152132563): it stood
        // 35 and 50 degrees off the look when the shield went up, and in `01_shield` the look
        // turned by 50 behind the raised shield.
        const SHIELD: i32 = 9;
        let body = |start: f32, look: f32, item: i32, turned_after: u32, at: f32| {
            let mut store = EntityStore::new();
            store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
            let mut motions = Motions::default();
            motions.set_shield(Some(SHIELD));
            motions.track_rules(&store, |_| MotionRules {
                exact: true,
                ..motion_rules("minecraft:player")
            });
            let turn = |store: &mut EntityStore, yaw: f32| {
                let entity = store.get_mut(7).unwrap();
                (entity.yaw, entity.head_yaw) = (yaw, yaw);
            };
            // Turning twice leaves the body where the test wants it.
            for yaw in [start + 50.0, look] {
                turn(&mut store, yaw);
                advance_ticks(&mut motions, &store, 2);
            }
            let entity = store.get_mut(7).unwrap();
            entity
                .metadata
                .insert(LIVING_FLAGS, EntityDataValue::Byte(1));
            entity.equipment.insert(
                0,
                Slot {
                    count: 1,
                    item_id: item,
                    ..Slot::default()
                },
            );
            for ticks in 1..=at as u32 {
                if turned_after == ticks {
                    turn(&mut store, look + 50.0);
                }
                advance_ticks(&mut motions, &store, 1);
            }
            let pose = motions.get(7).unwrap().sample(at.fract());
            assert!((pose.using.unwrap() - at).abs() < 1e-3, "{pose:?}");
            wrap_degrees(pose.body_yaw)
        };
        for (start, look, item, turned_after, at, recorded) in [
            (35.0, 0.0, SHIELD, 0, 4.58, 35.0),
            (35.0, 0.0, SHIELD, 0, 5.02, 34.6),
            (35.0, 0.0, SHIELD, 0, 6.92, 15.0),
            (49.9986, 0.0, SHIELD, 0, 5.64, 27.5995),
            (0.0, 0.0, SHIELD, 16, 16.46, 16.1),
            (0.0, 0.0, SHIELD, 16, 17.18, 35.0),
            // A bow leaves the body where it is.
            (35.0, 0.0, 1, 0, 25.4, 35.0),
        ] {
            let ours = body(start, look, item, turned_after, at);
            assert!(
                (ours - recorded).abs() < 0.02,
                "at {at}: {ours}, {recorded}"
            );
        }
    }

    #[test]
    fn a_teleported_player_keeps_its_body_behind_the_head_instead_of_walking() {
        // The real client (`27_flip_yaws` trace, a player teleported 6.5 blocks while turning to
        // 180 degrees): the body ends 50 degrees behind the head and is never turned toward the
        // jump.
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 1));
        let mut motions = Motions::default();
        motions.track_with(&store, |_| AVATAR_HEAD_LIMIT);
        advance_ticks(&mut motions, &store, 2);
        assert!(store.teleport(&TeleportEntity {
            entity_id: 7,
            position: [0.5, 64.0, 6.5],
            motion: [0.0; 3],
            yaw: 180.0,
            pitch: 0.0,
            relative: 0,
            on_ground: true,
        }));
        assert!(store.rotate_head(&RotateHead {
            entity_id: 7,
            head_yaw: -128,
        }));
        advance_ticks(&mut motions, &store, 30);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert!(
            (wrap_degrees(pose.body_yaw - 130.0)).abs() < 1.0,
            "{pose:?}"
        );
    }

    #[test]
    fn boats_rafts_and_minecarts_seat_their_riders_as_measured() {
        // Measured with the real client (`ride_vehicle_riders`): the attachment heights of a boat
        // (0.1875), a raft (0.5) and a minecart (0.1875, a villager 0.1875 lower).
        let boat = vehicle_seat("minecraft:oak_boat").unwrap();
        assert_eq!(boat.y, 0.1875);
        assert_eq!(boat.z, 0.0);
        let chest = vehicle_seat("minecraft:cherry_chest_boat").unwrap();
        assert_eq!(chest.z, f64::from(0.15f32));
        assert_eq!(
            boat.seats,
            &[
                [0.0, 0.200_000_002_980_232_24],
                [0.0, -0.600_000_023_841_857_9]
            ]
        );
        let raft = vehicle_seat("minecraft:bamboo_raft").unwrap();
        assert_eq!(raft.y, 0.5);
        for cart in [
            "minecraft:minecart",
            "minecraft:chest_minecart",
            "minecraft:furnace_minecart",
            "minecraft:hopper_minecart",
            "minecraft:tnt_minecart",
            "minecraft:spawner_minecart",
            "minecraft:command_block_minecart",
        ] {
            let seat = vehicle_seat(cart).unwrap();
            assert!(
                seat.y == 0.1875 && seat.villager_extra == 0.1875 && seat.seats.is_empty(),
                "{cart}"
            );
        }
    }

    /// Two animals in a boat turn to its sides by their ids, one alone or a mob that is no animal looks
    /// ahead (`1.21.11-shots-kinds2/boat_two` and `boat_sideways`, oracle run 52197354986).
    #[test]
    fn two_animals_in_a_boat_sit_across_it() {
        const BOAT: i32 = 1;
        let turned = |riders: &[(i32, &str)]| {
            let mut store = EntityStore::new();
            store.spawn(&spawn(BOAT, 1, 0.0, 64.0, 0.0, 0));
            for &(id, _) in riders {
                store.spawn(&spawn(id, id as u128, 0.0, 64.0, 0.0, 0));
            }
            store.get_mut(BOAT).unwrap().passengers = riders.iter().map(|rider| rider.0).collect();
            let mut motions = Motions::default();
            motions.track_rules(&store, |entity| {
                let rider = riders.iter().find(|rider| rider.0 == entity.id);
                motion_rules(rider.map_or("minecraft:oak_boat", |rider| rider.1))
            });
            advance_ticks(&mut motions, &store, 5);
            riders
                .iter()
                .map(|rider| motions.sample(rider.0).unwrap().body_yaw.rem_euclid(360.0))
                .collect::<Vec<_>>()
        };
        let (cow, pig, zombie) = ("minecraft:cow", "minecraft:pig", "minecraft:zombie");
        assert_eq!(turned(&[(80, cow), (81, pig)]), [90.0, 270.0]);
        assert_eq!(turned(&[(83, cow), (84, pig)]), [270.0, 90.0]);
        assert_eq!(turned(&[(80, cow)]), [0.0]);
        assert_eq!(turned(&[(80, cow), (81, zombie)]), [90.0, 0.0]);
    }

    #[test]
    fn swing_runs_six_ticks_and_hurt_flashes_ten() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        motions.event(7, MotionEvent::Swing);
        motions.event(7, MotionEvent::Hurt);
        motions.event(999, MotionEvent::Swing);
        let expected = [0.0, 1.0 / 6.0, 2.0 / 6.0, 0.5, 4.0 / 6.0, 5.0 / 6.0, 1.0];
        for want in expected {
            motions.advance(TICK_SECONDS as f32, &store);
            let swing = motions.get(7).unwrap().sample(1.0).swing;
            assert!((swing - want).abs() < 1e-4, "{swing} vs {want}");
        }
        assert!(motions.sample(7).unwrap().hurt);
        advance_ticks(&mut motions, &store, 3);
        assert!(!motions.sample(7).unwrap().hurt);
    }

    #[test]
    fn catch_up_is_capped() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        motions.advance(10.0, &store);
        assert!(motions.partial() < 1.0);
        assert_eq!(motions.sample(7).unwrap().age, 10.0 + motions.partial());
    }

    /// A real client's first nineteen ticks of a level glide out of a fall
    /// (`1.21.11-model-pose/own_glide.json`, run 50957107551): the step of the tick before
    /// (down, forward), the partial tick of the frame and the drawn wing's `z` rotation. A fit
    /// over 186 ticks leaves 0.00004 radians at ease 0.3 and power 1.5; power 1.49 or 1.51
    /// leaves thirty times as much.
    #[test]
    fn the_wings_follow_the_real_client_tick_by_tick() {
        const TICKS: [(f64, f64, f32, f32); 19] = [
            (-1.1951, 0.0, 0.14, -0.2614),
            (-1.1198, 0.1131, 0.48, -0.263),
            (-1.0053, 0.2135, 0.28, -0.2679),
            (-0.9043, 0.3028, 0.58, -0.2914),
            (-0.8152, 0.3821, 0.38, -0.3182),
            (-0.7367, 0.4527, 0.08, -0.3491),
            (-0.6674, 0.5156, 0.5, -0.4404),
            (-0.6063, 0.5717, 0.14, -0.489),
            (-0.5524, 0.6217, 0.38, -0.5959),
            (-0.5048, 0.6665, 0.8, -0.725),
            (-0.4629, 0.7066, 0.5, -0.7877),
            (-0.4259, 0.7426, 0.14, -0.844),
            (-0.3933, 0.7749, 0.26, -0.936),
            (-0.3645, 0.804, 0.18, -1.0053),
            (-0.3392, 0.8302, 0.44, -1.089),
            (-0.3168, 0.8539, 0.1, -1.1287),
            (-0.297, 0.8754, 0.18, -1.1854),
            (-0.2796, 0.8948, 0.2, -1.2317),
            (-0.2643, 0.9126, 0.02, -1.2645),
        ];
        let rest = std::f32::consts::PI / 12.0;
        let drawn = |spread: f32| -(rest + spread * (std::f32::consts::FRAC_PI_2 - rest));
        let mut spread = 0.0;
        for (tick, (down, forward, partial, real)) in TICKS.into_iter().enumerate() {
            let next = spread + (wing_spread([0.0, down, forward]) - spread) * WING_EASE;
            let ours = drawn(spread + (next - spread) * partial);
            spread = next;
            assert!(
                (ours - real).abs() < 1.0e-3,
                "tick {tick}: {ours} against {real}"
            );
        }
    }

    /// Turns of the left wing as the real client drew them: a zombie from its first tick on (oracle
    /// run 51215852669, `08_side`) and the own player going into a crouch (run 52103824979,
    /// `15_own_crouch`).
    #[test]
    fn wings_ease_into_their_pose_like_the_recorded_ones() {
        use mako_protocol::v774::metadata::{EntityDataEntry, clientbound::SetEntityData};
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        store.spawn(&spawn(5, 100, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        let close = |motions: &Motions, partial: f32, real: [f32; 3]| {
            let ours = motions.get(5).unwrap().sample(partial).wings;
            for (ours, real) in ours.into_iter().zip(real) {
                assert!(
                    (ours - real).abs() < 1.0e-4,
                    "{partial}: {ours} against {real}"
                );
            }
        };
        for (partial, real) in [
            (0.38, 0.0298),
            (0.18, 0.0884),
            (0.32, 0.1458),
            (0.12, 0.1752),
            (0.22, 0.2031),
            (0.44, 0.2236),
        ] {
            advance_ticks(&mut motions, &store, 1);
            close(&motions, partial, [real, 0.0, -real]);
        }
        advance_ticks(&mut motions, &store, 60);
        close(&motions, 0.5, [0.2618, 0.0, -0.2618]);
        assert!(store.apply_metadata(&SetEntityData {
            entity_id: 5,
            entries: vec![EntityDataEntry {
                index: POSE_INDEX,
                value: EntityDataValue::Pose(POSE_CROUCHING),
            }],
        }));
        for (partial, real) in [
            (0.24, [0.2932, 0.0063, -0.2995]),
            (0.56, [0.444, 0.0364, -0.4805]),
            (0.24, [0.4997, 0.0476, -0.5473]),
            (0.56, [0.5736, 0.0624, -0.636]),
        ] {
            advance_ticks(&mut motions, &store, 1);
            close(&motions, partial, real);
        }
        advance_ticks(&mut motions, &store, 60);
        close(
            &motions,
            0.5,
            [0.6981, 0.0873, -std::f32::consts::FRAC_PI_4],
        );
    }

    #[test]
    fn swim_lean_moves_nine_hundredths_a_tick_by_the_pose_alone() {
        use mako_protocol::v774::metadata::{EntityDataEntry, clientbound::SetEntityData};
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        store.spawn(&spawn(5, 100, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        let pose = |id| SetEntityData {
            entity_id: 5,
            entries: vec![EntityDataEntry {
                index: 6,
                value: EntityDataValue::Pose(id),
            }],
        };
        let lean = |motions: &Motions| motions.get(5).unwrap().swim;
        advance_ticks(&mut motions, &store, 3);
        assert_eq!(lean(&motions), 0.0);
        assert!(store.apply_metadata(&pose(3)));
        advance_ticks(&mut motions, &store, 1);
        assert!((lean(&motions) - 0.09).abs() < 1e-6);
        advance_ticks(&mut motions, &store, 10);
        assert!(
            (lean(&motions) - 0.99).abs() < 1e-5,
            "11 ticks: {}",
            lean(&motions)
        );
        advance_ticks(&mut motions, &store, 1);
        assert_eq!(lean(&motions), 1.0);
        // Another pose takes it back down at the same pace.
        assert!(store.apply_metadata(&pose(5)));
        advance_ticks(&mut motions, &store, 1);
        assert!((lean(&motions) - 0.91).abs() < 1e-5);
        advance_ticks(&mut motions, &store, 11);
        assert_eq!(lean(&motions), 0.0);
    }

    #[test]
    fn tracks_entities_of_any_kind() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        store.spawn(&SpawnEntity {
            kind: 999999,
            ..spawn(8, 2, 1.0, 64.0, 1.0, 0)
        });
        motions.track(&store);
        assert!(motions.sample(8).is_some());
        assert_eq!(motions.tracked_len(), 2);
    }
}
