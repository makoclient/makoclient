use std::cell::Cell;

use mako_world_v774::registry::holds_water_by;
use mako_world_v774::{AIR, BlockEntry, BlockRegistry, BlockRenderClass, BlockState, World};
use rustc_hash::FxHashMap;

use crate::aabb::{Aabb, COLLISION_EPSILON};
use crate::block_shapes::{self, PixelBoxes};
use crate::math::floor_double;
use crate::outline::{self, Outline};
use crate::pistons;
use mako_world_v774::position::outline_offset;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Air,
    Solid,
    Water,
    Lava,
    BubbleColumnUp,
    BubbleColumnDown,
    Cobweb,
    Honey,
    Slime,
    Ice,
    PackedIce,
    BlueIce,
    SoulSand,
    Mud,
    SoulSoil,
    Farmland,
    PowderSnow,
    SweetBerryBush,
    Climbable,
    /// A ladder; the name is the way it faces. Vines stay `Climbable`.
    LadderNorth,
    LadderSouth,
    LadderEast,
    LadderWest,
    SlabBottom,
    SlabTop,
    /// A fence post with no neighbour; its arms are in `FenceArms`.
    Fence,
    /// A fence that joins its neighbours: bit 0 north, 1 east, 2 south, 3 west.
    FenceArms(u8),
    /// A wall or a shut fence gate: its outline, drawn up to 1.5 blocks.
    Tall(Outline),
    /// A block that collides with its outline (door, pane, chest, carpet). `blocks_motion` tells
    /// whether it also stops water and rain.
    Outlined {
        shape: Outline,
        blocks_motion: bool,
    },
    /// A block whose collision differs from its outline.
    Boxes {
        boxes: PixelBoxes,
        blocks_motion: bool,
    },
    /// No collision, but it stops water and rain: a sign, a banner, an open gate.
    Open,
    /// A thin post, shifted inside its cell by the position.
    Bamboo,
    /// Pointed dripstone: its outline, shifted inside its cell by the position.
    Dripstone(Outline),
    /// Climbable. What it holds up depends on the walker, so `player` adds its boxes; `floor`
    /// tells an overhanging piece, which also has a floor inside.
    Scaffolding {
        floor: bool,
    },
    /// A snow layer with this many layers (1 to 8); it is `layers - 1` eighths tall.
    SnowLayer(u8),
    Stairs(StairShape),
    /// A bed: nine pixels tall, and it bounces whoever lands on it. Under the mattress it has
    /// only its two legs, on the side this names.
    Bed(HorizontalFacing),
    Passable,
}

impl BlockKind {
    /// A fence, a wall or a shut gate: 1.5 blocks tall, so it holds a player up.
    pub fn is_fence_or_wall(self) -> bool {
        matches!(self, Self::Fence | Self::FenceArms(_) | Self::Tall(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HorizontalFacing {
    North,
    South,
    East,
    West,
}

impl HorizontalFacing {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "east" => Some(Self::East),
            "west" => Some(Self::West),
            _ => None,
        }
    }
}

/// How a stair block is cut: which way it rises, whether it hangs from the top of the
/// cell, and whether it is a straight run or a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StairShape {
    pub facing: HorizontalFacing,
    pub top: bool,
    pub corner: StairCorner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StairCorner {
    Straight,
    InnerLeft,
    InnerRight,
    OuterLeft,
    OuterRight,
}

impl StairShape {
    /// The shape for the `facing`, `half` and `shape` block state properties.
    pub fn from_properties(facing: &str, half: &str, shape: &str) -> Option<Self> {
        let corner = match shape {
            "straight" => StairCorner::Straight,
            "inner_left" => StairCorner::InnerLeft,
            "inner_right" => StairCorner::InnerRight,
            "outer_left" => StairCorner::OuterLeft,
            "outer_right" => StairCorner::OuterRight,
            _ => return None,
        };
        Some(Self {
            facing: HorizontalFacing::parse(facing)?,
            top: half == "top",
            corner,
        })
    }

    /// The quarters of the cell the step layer fills, as (x, z) signs around the centre
    /// (+1 is the east or south half). The stair rises towards `facing`; left and right
    /// are as seen looking that way.
    fn step_quarters(self, out: &mut [(i8, i8); 3]) -> usize {
        let (fx, fz): (i8, i8) = match self.facing {
            HorizontalFacing::East => (1, 0),
            HorizontalFacing::West => (-1, 0),
            HorizontalFacing::South => (0, 1),
            HorizontalFacing::North => (0, -1),
        };
        let (lx, lz) = (fz, -fx);
        let ahead_left = (fx + lx, fz + lz);
        let ahead_right = (fx - lx, fz - lz);
        match self.corner {
            StairCorner::OuterLeft => {
                out[0] = ahead_left;
                1
            }
            StairCorner::OuterRight => {
                out[0] = ahead_right;
                1
            }
            StairCorner::Straight => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                2
            }
            StairCorner::InnerLeft => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                out[2] = (lx - fx, lz - fz);
                3
            }
            StairCorner::InnerRight => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                out[2] = (-lx - fx, -lz - fz);
                3
            }
        }
    }
}

fn push_stair_boxes(shape: StairShape, bx: f64, by: f64, bz: f64, out: &mut Vec<Aabb>) {
    let (base, step) = if shape.top { (0.5, 0.0) } else { (0.0, 0.5) };
    out.push(Aabb::new(
        bx,
        by + base,
        bz,
        bx + 1.0,
        by + base + 0.5,
        bz + 1.0,
    ));
    let mut quarters = [(0, 0); 3];
    let count = shape.step_quarters(&mut quarters);
    for &(qx, qz) in &quarters[..count] {
        let (x0, x1) = if qx > 0 { (0.5, 1.0) } else { (0.0, 0.5) };
        let (z0, z1) = if qz > 0 { (0.5, 1.0) } else { (0.0, 0.5) };
        out.push(Aabb::new(
            bx + x0,
            by + step,
            bz + z0,
            bx + x1,
            by + step + 0.5,
            bz + z1,
        ));
    }
}

/// The legs of a bed stand at its outer end: where the head points, and behind the foot.
fn bed_legs(facing: Option<&str>, part: Option<&str>) -> HorizontalFacing {
    let facing = facing
        .and_then(HorizontalFacing::parse)
        .unwrap_or(HorizontalFacing::North);
    if part == Some("head") {
        return facing;
    }
    match facing {
        HorizontalFacing::North => HorizontalFacing::South,
        HorizontalFacing::South => HorizontalFacing::North,
        HorizontalFacing::East => HorizontalFacing::West,
        HorizontalFacing::West => HorizontalFacing::East,
    }
}

fn push_bed_boxes(legs: HorizontalFacing, bx: f64, by: f64, bz: f64, out: &mut Vec<Aabb>) {
    out.push(Aabb::new(
        bx,
        by + BED_LEG,
        bz,
        bx + 1.0,
        by + BED_HEIGHT,
        bz + 1.0,
    ));
    let far = 1.0 - BED_LEG;
    let corners = match legs {
        HorizontalFacing::North => [(0.0, 0.0), (far, 0.0)],
        HorizontalFacing::South => [(0.0, far), (far, far)],
        HorizontalFacing::West => [(0.0, 0.0), (0.0, far)],
        HorizontalFacing::East => [(far, 0.0), (far, far)],
    };
    for (x, z) in corners {
        out.push(Aabb::new(
            bx + x,
            by,
            bz + z,
            bx + x + BED_LEG,
            by + BED_LEG,
            bz + z + BED_LEG,
        ));
    }
}

/// The water in a block: `amount` runs from 0 (none) to 8 (a source or falling water); flowing
/// water of block state `level` 1 to 7 holds `8 - level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FluidState {
    pub amount: u8,
    pub falling: bool,
}

impl FluidState {
    pub const NONE: Self = Self {
        amount: 0,
        falling: false,
    };
    pub const SOURCE: Self = Self {
        amount: 8,
        falling: false,
    };

    /// The water of a `water` block with its `level` property (0 source, 1 to 7 flowing, 8 and
    /// above falling).
    pub fn from_level(level: u8) -> Self {
        match level {
            0 => Self::SOURCE,
            1..=7 => Self {
                amount: 8 - level,
                falling: false,
            },
            _ => Self {
                amount: 8,
                falling: true,
            },
        }
    }

    pub fn is_empty(self) -> bool {
        self.amount == 0
    }

    /// The height of the water in its own block, in ninths of a block.
    pub fn own_height(self) -> f32 {
        f32::from(self.amount) / 9.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockPhysics {
    pub kind: BlockKind,
    pub friction: f32,
    pub speed_factor: f32,
    pub jump_factor: f32,
    /// Whether water beside a drop is held back here, where that differs from what
    /// [`Self::is_solid_support`] says.
    pub water_wall: Option<bool>,
    /// The ladder an open trapdoor carries on when it is the block right above it: the one that
    /// faces the same way (`1.21.11-moves-audit` `trapdoor_same`).
    pub ladder_top: Option<BlockKind>,
}

impl Default for BlockPhysics {
    fn default() -> Self {
        Self::AIR
    }
}

impl BlockKind {
    /// Whether standing in this block lets a player climb.
    pub fn is_climbable(self) -> bool {
        matches!(
            self,
            BlockKind::Climbable
                | BlockKind::Scaffolding { .. }
                | BlockKind::LadderNorth
                | BlockKind::LadderSouth
                | BlockKind::LadderEast
                | BlockKind::LadderWest
        )
    }
}

const BED_HEIGHT: f64 = 9.0 / 16.0;
const BED_LEG: f64 = 3.0 / 16.0;

impl BlockPhysics {
    pub const AIR: Self = Self {
        kind: BlockKind::Air,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
        water_wall: None,
        ladder_top: None,
    };

    pub const SOLID: Self = Self {
        kind: BlockKind::Solid,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
        water_wall: None,
        ladder_top: None,
    };

    pub fn is_liquid(self) -> bool {
        matches!(
            self.kind,
            BlockKind::Water
                | BlockKind::Lava
                | BlockKind::BubbleColumnUp
                | BlockKind::BubbleColumnDown
        )
    }

    /// Whether the block is a wall for water that runs off beside it.
    pub fn stops_water(self) -> bool {
        self.water_wall.unwrap_or_else(|| self.is_solid_support())
    }

    pub fn is_solid_support(self) -> bool {
        !matches!(
            self.kind,
            BlockKind::Air
                | BlockKind::Water
                | BlockKind::Lava
                | BlockKind::BubbleColumnUp
                | BlockKind::BubbleColumnDown
                | BlockKind::Cobweb
                | BlockKind::PowderSnow
                | BlockKind::SweetBerryBush
                | BlockKind::Climbable
                | BlockKind::Scaffolding { .. }
                | BlockKind::LadderNorth
                | BlockKind::LadderSouth
                | BlockKind::LadderEast
                | BlockKind::LadderWest
                | BlockKind::Passable
                | BlockKind::Dripstone(_)
                | BlockKind::Outlined {
                    blocks_motion: false,
                    ..
                }
                | BlockKind::Boxes {
                    blocks_motion: false,
                    ..
                }
        )
    }
}

fn has_solid_cutout_shape(short_name: &str) -> bool {
    matches!(
        short_name,
        "glass"
            | "glass_pane"
            | "iron_bars"
            | "cactus"
            | "spawner"
            | "trial_spawner"
            | "vault"
            | "barrier"
            | "beacon"
            | "copper_grate"
            | "bamboo"
            | "chain"
            | "iron_chain"
            | "end_rod"
            | "lantern"
            | "soul_lantern"
    ) || [
        "_leaves",
        "_door",
        "_trapdoor",
        "_bars",
        "_copper_grate",
        "_lantern",
    ]
    .iter()
    .any(|suffix| short_name.ends_with(suffix))
}

/// Blocks whose answer to water is another than to a player (`1.21.11-current-edge`,
/// `1.21.11-current-edge-more`): `Some(false)` lets it run off over them, `Some(true)` holds it.
fn water_wall(short_name: &str) -> Option<bool> {
    let ends = |suffixes: &[&str]| suffixes.iter().any(|suffix| short_name.ends_with(suffix));
    if matches!(
        short_name,
        "candle"
            | "sea_pickle"
            | "heavy_core"
            | "azalea"
            | "flowering_azalea"
            | "snow"
            | "repeater"
            | "comparator"
            | "flower_pot"
            | "cocoa"
            | "end_rod"
    ) || short_name.starts_with("potted_")
        || ends(&["_candle", "_golem_statue", "_skull", "_head"]) && short_name != "piston_head"
    {
        return Some(false);
    }
    let dead_coral = short_name.starts_with("dead_") && ends(&["_coral", "_fan"]);
    (dead_coral
        || matches!(short_name, "pointed_dripstone" | "amethyst_cluster")
        || ends(&["_amethyst_bud"]))
    .then_some(true)
}

pub fn classify_block(registry: &BlockRegistry, state: BlockState) -> BlockPhysics {
    if state == AIR || registry.is_air(state) {
        return BlockPhysics::AIR;
    }
    let Some(entry) = registry.block(state) else {
        return BlockPhysics::SOLID;
    };
    classify_entry(entry, |key| registry.property(state, key))
}

/// The physics of a state of `entry` whose properties `property` answers.
fn classify_entry<'a>(
    entry: &BlockEntry,
    property: impl Fn(&str) -> Option<&'a str>,
) -> BlockPhysics {
    let ladder_top = (entry.short_name.ends_with("_trapdoor") && property("open") == Some("true"))
        .then(|| ladder_kind(property("facing")));
    BlockPhysics {
        water_wall: water_wall(&entry.short_name),
        ladder_top,
        ..solid_physics(entry, property)
    }
}

fn ladder_kind(facing: Option<&str>) -> BlockKind {
    match facing {
        Some("south") => BlockKind::LadderSouth,
        Some("east") => BlockKind::LadderEast,
        Some("west") => BlockKind::LadderWest,
        _ => BlockKind::LadderNorth,
    }
}

fn solid_physics<'a>(
    entry: &BlockEntry,
    property: impl Fn(&str) -> Option<&'a str>,
) -> BlockPhysics {
    let short = entry.short_name.as_str();
    let cutout = entry.render_class == BlockRenderClass::Cutout && !has_solid_cutout_shape(short);
    let shaped = block_shapes::kind_of(short, cutout, &property);
    if let Some(kind) = shaped {
        return BlockPhysics {
            kind,
            ..BlockPhysics::SOLID
        };
    }
    match short {
        "water" => BlockPhysics {
            kind: BlockKind::Water,
            ..BlockPhysics::AIR
        },
        "lava" => BlockPhysics {
            kind: BlockKind::Lava,
            ..BlockPhysics::AIR
        },
        "bubble_column" => BlockPhysics {
            kind: if property("drag") == Some("true") {
                BlockKind::BubbleColumnDown
            } else {
                BlockKind::BubbleColumnUp
            },
            ..BlockPhysics::AIR
        },
        "cobweb" => BlockPhysics {
            kind: BlockKind::Cobweb,
            ..BlockPhysics::AIR
        },
        "honey_block" => BlockPhysics {
            kind: BlockKind::Honey,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 0.5,
            ..BlockPhysics::SOLID
        },
        "slime_block" => BlockPhysics {
            kind: BlockKind::Slime,
            friction: 0.8,
            speed_factor: 1.0,
            jump_factor: 1.0,
            ..BlockPhysics::SOLID
        },
        "ice" | "frosted_ice" => BlockPhysics {
            kind: BlockKind::Ice,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
            ..BlockPhysics::SOLID
        },
        "packed_ice" => BlockPhysics {
            kind: BlockKind::PackedIce,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
            ..BlockPhysics::SOLID
        },
        "blue_ice" => BlockPhysics {
            kind: BlockKind::BlueIce,
            friction: 0.989,
            speed_factor: 1.0,
            jump_factor: 1.0,
            ..BlockPhysics::SOLID
        },
        "soul_sand" => BlockPhysics {
            kind: BlockKind::SoulSand,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 1.0,
            ..BlockPhysics::SOLID
        },
        // As low as soul sand (`1.21.11-push-out-low`), though its outline is a whole cube.
        "mud" => BlockPhysics {
            kind: BlockKind::Mud,
            ..BlockPhysics::SOLID
        },
        "soul_soil" => BlockPhysics {
            kind: BlockKind::SoulSoil,
            ..BlockPhysics::SOLID
        },
        // `place_wheat_seeds` hits farmland's top at y=0.9375, not the full-block top.
        "farmland" => BlockPhysics {
            kind: BlockKind::Farmland,
            ..BlockPhysics::SOLID
        },
        "powder_snow" => BlockPhysics {
            kind: BlockKind::PowderSnow,
            ..BlockPhysics::AIR
        },
        "sweet_berry_bush" => BlockPhysics {
            kind: BlockKind::SweetBerryBush,
            ..BlockPhysics::AIR
        },
        // `resin_clump_inside_player` places the clump in the player's own cell; it has no
        // collision box even though its render-class fallback would otherwise be solid.
        "resin_clump" => BlockPhysics {
            kind: BlockKind::Passable,
            ..BlockPhysics::AIR
        },
        "ladder" => BlockPhysics {
            kind: ladder_kind(property("facing")),
            ..BlockPhysics::AIR
        },
        "vine"
        | "twisting_vines"
        | "twisting_vines_plant"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "cave_vines"
        | "cave_vines_plant" => BlockPhysics {
            kind: BlockKind::Climbable,
            ..BlockPhysics::AIR
        },
        _ if short.ends_with("_bed") => BlockPhysics {
            kind: BlockKind::Bed(bed_legs(property("facing"), property("part"))),
            ..BlockPhysics::SOLID
        },
        _ if short.ends_with("_slab") => BlockPhysics {
            kind: match property("type") {
                Some("double") => BlockKind::Solid,
                Some("top") => BlockKind::SlabTop,
                _ => BlockKind::SlabBottom,
            },
            ..BlockPhysics::SOLID
        },
        _ if short.ends_with("_fence") || short == "nether_brick_fence" => {
            let joined = |key: &str, bit: u8| {
                if property(key) == Some("true") {
                    bit
                } else {
                    0
                }
            };
            let arms =
                joined("north", 1) | joined("east", 2) | joined("south", 4) | joined("west", 8);
            BlockPhysics {
                kind: if arms == 0 {
                    BlockKind::Fence
                } else {
                    BlockKind::FenceArms(arms)
                },
                ..BlockPhysics::SOLID
            }
        }
        "snow" => {
            let layers = property("layers")
                .and_then(|layers| layers.parse::<u8>().ok())
                .unwrap_or(1)
                .clamp(1, 8);
            BlockPhysics {
                kind: BlockKind::SnowLayer(layers),
                ..BlockPhysics::SOLID
            }
        }
        _ if short.ends_with("_stairs") => {
            let shape = property("facing")
                .zip(property("half"))
                .zip(property("shape"))
                .and_then(|((facing, half), shape)| {
                    StairShape::from_properties(facing, half, shape)
                });
            match shape {
                Some(shape) => BlockPhysics {
                    kind: BlockKind::Stairs(shape),
                    ..BlockPhysics::SOLID
                },
                None => BlockPhysics::SOLID,
            }
        }
        _ if cutout => BlockPhysics {
            kind: BlockKind::Passable,
            ..BlockPhysics::AIR
        },
        _ => BlockPhysics::SOLID,
    }
}

/// The `level` of a fluid block's state; a block without one is a source.
fn fluid_level<'a>(property: impl Fn(&str) -> Option<&'a str>) -> FluidState {
    let level = property("level")
        .and_then(|level| level.parse().ok())
        .unwrap_or(0);
    FluidState::from_level(level)
}

/// The water in `state`.
pub fn classify_fluid(registry: &BlockRegistry, state: BlockState) -> FluidState {
    registry.block(state).map_or(FluidState::NONE, |entry| {
        water_in(entry, |key| registry.property(state, key))
    })
}

fn water_in<'a>(entry: &BlockEntry, property: impl Fn(&str) -> Option<&'a str>) -> FluidState {
    match entry.short_name.as_str() {
        "water" => fluid_level(property),
        "bubble_column" => FluidState::SOURCE,
        name if holds_water_by(name, property) => FluidState::SOURCE,
        _ => FluidState::NONE,
    }
}

/// The lava in `state`.
fn classify_lava(registry: &BlockRegistry, state: BlockState) -> FluidState {
    registry.block(state).map_or(FluidState::NONE, |entry| {
        lava_in(entry, |key| registry.property(state, key))
    })
}

fn lava_in<'a>(entry: &BlockEntry, property: impl Fn(&str) -> Option<&'a str>) -> FluidState {
    match entry.short_name.as_str() {
        "lava" => fluid_level(property),
        _ => FluidState::NONE,
    }
}

/// What the table knows about a state.
#[derive(Debug, Clone, Copy)]
struct StatePhysics {
    physics: BlockPhysics,
    outline: Option<Outline>,
    water: FluidState,
    lava: FluidState,
    suffocates: bool,
}

/// Two states with equal keys have equal `StatePhysics`, down to the bits of the floats.
type StateKey = (
    BlockKind,
    [u32; 3],
    (Option<bool>, Option<BlockKind>),
    Option<Outline>,
    FluidState,
    FluidState,
    bool,
);

impl StatePhysics {
    /// `asked` is set when the answer depends on a property of the state, not on its block alone.
    fn of(registry: &BlockRegistry, state: BlockState, asked: &Cell<bool>) -> Self {
        let Some(entry) = registry
            .block(state)
            .filter(|_| state != AIR && !registry.is_air(state))
        else {
            asked.set(true);
            return Self {
                physics: classify_block(registry, state),
                outline: outline::of_state(registry, state),
                water: classify_fluid(registry, state),
                lava: classify_lava(registry, state),
                suffocates: outline::suffocates(registry, state),
            };
        };
        // A property the block does not have is missing from all its states.
        let property = |key: &str| registry.property(state, key).inspect(|_| asked.set(true));
        Self {
            physics: classify_entry(entry, property),
            outline: outline::find(&entry.short_name, property),
            water: water_in(entry, property),
            lava: lava_in(entry, property),
            suffocates: outline::suffocates_in(&entry.short_name, property),
        }
    }

    fn key(&self) -> StateKey {
        let BlockPhysics {
            kind,
            friction,
            speed_factor,
            jump_factor,
            water_wall,
            ladder_top,
        } = self.physics;
        (
            kind,
            [friction, speed_factor, jump_factor].map(f32::to_bits),
            (water_wall, ladder_top),
            self.outline,
            self.water,
            self.lava,
            self.suffocates,
        )
    }
}

/// `classify_block`, the outline and the fluids for every state of one registry, worked out once
/// so a collision probe is a table read instead of block name matching.
#[derive(Debug, Clone, Default)]
pub struct BlockPhysicsTable {
    /// Where each state's physics are in `kinds`: tens of thousands of states share a few hundred.
    states: Vec<u16>,
    kinds: Vec<StatePhysics>,
}

impl BlockPhysicsTable {
    pub fn new(registry: &BlockRegistry) -> Self {
        let mut states = Vec::with_capacity(registry.state_count());
        let mut kinds = Vec::new();
        let mut known: FxHashMap<StateKey, u16> = FxHashMap::default();
        // The last block whose states are all alike, and where its physics are.
        let mut alike: Option<(u16, u16)> = None;
        for state in 0..registry.state_count() {
            let state = state as BlockState;
            let block = registry.state(state).map(|info| info.block);
            if let Some((_, index)) = alike.filter(|(alike, _)| Some(*alike) == block) {
                states.push(index);
                continue;
            }
            let asked = Cell::new(false);
            let physics = StatePhysics::of(registry, state, &asked);
            let index = match known.get(&physics.key()) {
                Some(&index) => index,
                None => {
                    // The states past the end are worked out when they are asked for.
                    let Ok(index) = u16::try_from(kinds.len()) else {
                        break;
                    };
                    known.insert(physics.key(), index);
                    kinds.push(physics);
                    index
                }
            };
            states.push(index);
            alike = block.filter(|_| !asked.get()).map(|block| (block, index));
        }
        states.shrink_to_fit();
        kinds.shrink_to_fit();
        Self { states, kinds }
    }

    fn state(&self, state: BlockState) -> Option<&StatePhysics> {
        let index = *self.states.get(state as usize)?;
        self.kinds.get(usize::from(index))
    }

    /// The physics of `state`; `registry` must be the one the table was
    /// built from, and answers for states past the table.
    pub fn get(&self, registry: &BlockRegistry, state: BlockState) -> BlockPhysics {
        match self.state(state) {
            Some(known) => known.physics,
            None => classify_block(registry, state),
        }
    }

    /// The water in `state`.
    pub fn fluid(&self, registry: &BlockRegistry, state: BlockState) -> FluidState {
        match self.state(state) {
            Some(known) => known.water,
            None => classify_fluid(registry, state),
        }
    }

    /// The lava in `state`.
    pub fn lava(&self, registry: &BlockRegistry, state: BlockState) -> FluidState {
        match self.state(state) {
            Some(known) => known.lava,
            None => classify_lava(registry, state),
        }
    }

    /// Whether a body stuck in `state` is pushed out of it.
    pub fn suffocates(&self, registry: &BlockRegistry, state: BlockState) -> bool {
        match self.state(state) {
            Some(known) => known.suffocates,
            None => outline::suffocates(registry, state),
        }
    }

    /// The outline of `state`, looked up when the table was built rather than again for every
    /// raycast cell.
    pub fn outline(&self, registry: &BlockRegistry, state: BlockState) -> Option<Outline> {
        match self.state(state) {
            Some(known) => known.outline,
            None => outline::of_state(registry, state),
        }
    }
}

pub fn push_block_boxes(physics: BlockPhysics, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
    let bx = f64::from(x);
    let by = f64::from(y);
    let bz = f64::from(z);
    match physics.kind {
        BlockKind::Solid
        | BlockKind::Slime
        | BlockKind::Ice
        | BlockKind::PackedIce
        | BlockKind::BlueIce
        | BlockKind::SoulSoil => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 1.0, bz + 1.0)),
        BlockKind::SoulSand | BlockKind::Mud => {
            out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.875, bz + 1.0));
        }
        BlockKind::Farmland => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.9375, bz + 1.0)),
        BlockKind::Honey => out.push(Aabb::new(
            bx + 0.0625,
            by,
            bz + 0.0625,
            bx + 0.9375,
            by + 0.9375,
            bz + 0.9375,
        )),
        BlockKind::SlabBottom => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.5, bz + 1.0)),
        BlockKind::Bed(legs) => push_bed_boxes(legs, bx, by, bz, out),
        BlockKind::SlabTop => out.push(Aabb::new(bx, by + 0.5, bz, bx + 1.0, by + 1.0, bz + 1.0)),
        BlockKind::Stairs(shape) => push_stair_boxes(shape, bx, by, bz, out),
        BlockKind::Tall(shape) => out.extend(
            outline::boxes(shape)
                .iter()
                .map(|b| Aabb::new(bx + b[0], by, bz + b[2], bx + b[3], by + 1.5, bz + b[5])),
        ),
        BlockKind::Outlined { shape, .. } => outline::push(shape, [0.0; 3], [x, y, z], out),
        BlockKind::Dripstone(shape) => {
            let offset = outline_offset("pointed_dripstone", x, z);
            outline::push(shape, offset, [x, y, z], out);
        }
        BlockKind::Bamboo => {
            let [dx, _, dz] = outline_offset("bamboo", x, z);
            out.push(Aabb::new(
                bx + (0.40625 + dx),
                by,
                bz + (0.40625 + dz),
                bx + (0.59375 + dx),
                by + 1.0,
                bz + (0.59375 + dz),
            ));
        }
        BlockKind::Boxes { boxes, .. } => out.extend(boxes.iter().map(|b| {
            let [x0, y0, z0, x1, y1, z1] = b.map(|pixels| f64::from(pixels) / 16.0);
            Aabb::new(bx + x0, by + y0, bz + z0, bx + x1, by + y1, bz + z1)
        })),
        // A fence post is 4 pixels wide and 1.5 blocks tall; the arms are as wide as the post.
        BlockKind::Fence => out.push(Aabb::new(
            bx + 0.375,
            by,
            bz + 0.375,
            bx + 0.625,
            by + 1.5,
            bz + 0.625,
        )),
        BlockKind::FenceArms(arms) => {
            out.push(Aabb::new(
                bx + 0.375,
                by,
                bz + 0.375,
                bx + 0.625,
                by + 1.5,
                bz + 0.625,
            ));
            if arms & 1 != 0 {
                out.push(Aabb::new(
                    bx + 0.375,
                    by,
                    bz,
                    bx + 0.625,
                    by + 1.5,
                    bz + 0.375,
                ));
            }
            if arms & 2 != 0 {
                out.push(Aabb::new(
                    bx + 0.625,
                    by,
                    bz + 0.375,
                    bx + 1.0,
                    by + 1.5,
                    bz + 0.625,
                ));
            }
            if arms & 4 != 0 {
                out.push(Aabb::new(
                    bx + 0.375,
                    by,
                    bz + 0.625,
                    bx + 0.625,
                    by + 1.5,
                    bz + 1.0,
                ));
            }
            if arms & 8 != 0 {
                out.push(Aabb::new(
                    bx,
                    by,
                    bz + 0.375,
                    bx + 0.375,
                    by + 1.5,
                    bz + 0.625,
                ));
            }
        }
        // One layer has no collision; every further layer adds an eighth.
        BlockKind::SnowLayer(layers) => {
            if layers > 1 {
                out.push(Aabb::new(
                    bx,
                    by,
                    bz,
                    bx + 1.0,
                    by + f64::from(layers - 1) * 0.125,
                    bz + 1.0,
                ));
            }
        }
        // The ladder is a 3/16 plate on the block it hangs on.
        BlockKind::LadderNorth => {
            out.push(Aabb::new(bx, by, bz + 0.8125, bx + 1.0, by + 1.0, bz + 1.0))
        }
        BlockKind::LadderSouth => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 1.0, bz + 0.1875)),
        BlockKind::LadderEast => out.push(Aabb::new(bx, by, bz, bx + 0.1875, by + 1.0, bz + 1.0)),
        BlockKind::LadderWest => {
            out.push(Aabb::new(bx + 0.8125, by, bz, bx + 1.0, by + 1.0, bz + 1.0))
        }
        BlockKind::Air
        | BlockKind::Water
        | BlockKind::Lava
        | BlockKind::BubbleColumnUp
        | BlockKind::BubbleColumnDown
        | BlockKind::Cobweb
        | BlockKind::PowderSnow
        | BlockKind::SweetBerryBush
        | BlockKind::Climbable
        | BlockKind::Scaffolding { .. }
        | BlockKind::Open
        | BlockKind::Passable => {}
    }
}

pub trait CollisionWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics;

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>);

    /// `block_boxes` for a caller that already has the cell's `block_physics`, to save worlds
    /// that build one from the other a second lookup.
    fn boxes_of(&self, _physics: BlockPhysics, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.block_boxes(x, y, z, out);
    }

    /// Interaction outlines used by the crosshair raycast. Most blocks use their
    /// collision boxes; shaped or non-colliding blocks override this.
    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.block_boxes(x, y, z, out);
    }

    /// Whether a body stuck in this block is pushed out of it. Worlds that know the block
    /// override this.
    fn suffocates(&self, x: i32, y: i32, z: i32) -> bool {
        matches!(
            self.block_physics(x, y, z).kind,
            BlockKind::Solid
                | BlockKind::Slime
                | BlockKind::Ice
                | BlockKind::PackedIce
                | BlockKind::BlueIce
                | BlockKind::SoulSand
                | BlockKind::Mud
                | BlockKind::SoulSoil
                | BlockKind::Farmland
        )
    }

    /// Adds the wall of the world border where it stops a body that wants to move by `motion`.
    /// Worlds with a border override this.
    fn border_walls(&self, _body: &Aabb, _motion: [f64; 3], _out: &mut Vec<Aabb>) {}

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool;

    /// The water in the block. Worlds that know the `level` of flowing water override this;
    /// by default every water or bubble column block is a source.
    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        match self.block_physics(x, y, z).kind {
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown => {
                FluidState::SOURCE
            }
            _ => FluidState::NONE,
        }
    }

    /// Whether the block has water in it: water itself, a bubble column, a water plant or a
    /// waterlogged block.
    fn has_water(&self, x: i32, y: i32, z: i32) -> bool {
        !self.fluid_state(x, y, z).is_empty()
    }

    /// The lava in the block: like the water, a `level` 1 to 7 holds `8 - level` and lower than a
    /// source (`lava_flow`). By default every lava block is a source.
    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        match self.block_physics(x, y, z).kind {
            BlockKind::Lava => FluidState::SOURCE,
            _ => FluidState::NONE,
        }
    }

    /// The real world behind this view, for block names, tags and the held
    /// item. Test worlds have none.
    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        None
    }
}

#[derive(Clone, Copy)]
pub struct WorldCollider<'a> {
    pub world: &'a World,
    pub registry: &'a BlockRegistry,
    table: Option<&'a BlockPhysicsTable>,
    /// The way of the block under way that is pushing a body through this world.
    pub(crate) pushing: Option<[i32; 3]>,
}

impl<'a> WorldCollider<'a> {
    pub fn new(world: &'a World, registry: &'a BlockRegistry) -> Self {
        Self {
            world,
            registry,
            table: None,
            pushing: None,
        }
    }

    /// Reads block physics from `table`, built from this collider's registry.
    pub fn with_table(self, table: &'a BlockPhysicsTable) -> Self {
        Self {
            table: Some(table),
            ..self
        }
    }

    pub fn physics_of(&self, state: BlockState) -> BlockPhysics {
        match self.table {
            Some(table) => table.get(self.registry, state),
            None => classify_block(self.registry, state),
        }
    }

    pub fn push_outline_of(&self, state: BlockState, [x, y, z]: [i32; 3], out: &mut Vec<Aabb>) {
        let shape = match self.table {
            Some(table) => table.outline(self.registry, state),
            None => outline::of_state(self.registry, state),
        };
        let Some(shape) = shape else {
            push_block_boxes(self.physics_of(state), x, y, z, out);
            return;
        };
        let name = self.registry.short_name(state).unwrap_or_default();
        outline::push(shape, outline_offset(name, x, z), [x, y, z], out);
    }

    pub fn state_suffocates(&self, state: BlockState) -> bool {
        match self.table {
            Some(table) => table.suffocates(self.registry, state),
            None => outline::suffocates(self.registry, state),
        }
    }

    pub fn fluid_of(&self, state: BlockState) -> FluidState {
        match self.table {
            Some(table) => table.fluid(self.registry, state),
            None => classify_fluid(self.registry, state),
        }
    }
}

impl CollisionWorld for WorldCollider<'_> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world
            .block(x, y, z)
            .map_or(BlockPhysics::AIR, |state| self.physics_of(state))
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.boxes_of(self.block_physics(x, y, z), x, y, z, out);
    }

    fn boxes_of(&self, physics: BlockPhysics, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        push_block_boxes(physics, x, y, z, out);
        if !self.world.moving_blocks().is_empty() {
            pistons::boxes_in(self, [x, y, z], out);
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        if let Some(state) = self.world.block(x, y, z) {
            self.push_outline_of(state, [x, y, z], out);
        }
    }

    fn suffocates(&self, x: i32, y: i32, z: i32) -> bool {
        self.world
            .block(x, y, z)
            .is_some_and(|state| self.state_suffocates(state))
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.column(chunk_x, chunk_z).is_some()
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world
            .block(x, y, z)
            .map_or(FluidState::NONE, |state| self.fluid_of(state))
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world
            .block(x, y, z)
            .map_or(FluidState::NONE, |state| match self.table {
                Some(table) => table.lava(self.registry, state),
                None => classify_lava(self.registry, state),
            })
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        Some(*self)
    }
}

/// A world with the boxes of entities a player stands on and bumps into (boats), on top of
/// its blocks. Each box shows up in every block cell it overlaps.
pub struct WithEntityBoxes<'a, W> {
    pub world: &'a W,
    pub boxes: &'a [Aabb],
}

impl<W: CollisionWorld> CollisionWorld for WithEntityBoxes<'_, W> {
    fn border_walls(&self, body: &Aabb, motion: [f64; 3], out: &mut Vec<Aabb>) {
        self.world.border_walls(body, motion, out);
    }

    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.boxes_of(self.world.block_physics(x, y, z), x, y, z, out);
    }

    fn boxes_of(&self, physics: BlockPhysics, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.world.boxes_of(physics, x, y, z, out);
        let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
        for b in self.boxes {
            if b.min_x < bx + 1.0
                && b.max_x > bx
                && b.min_y < by + 1.0
                && b.max_y > by
                && b.min_z < bz + 1.0
                && b.max_z > bz
            {
                out.push(*b);
            }
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.world.pick_boxes(x, y, z, out);
    }

    fn suffocates(&self, x: i32, y: i32, z: i32) -> bool {
        self.world.suffocates(x, y, z)
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world.fluid_state(x, y, z)
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world.lava_state(x, y, z)
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        self.world.dig_world()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionResult {
    pub dx: f64,
    pub dy: f64,
    pub dz: f64,
    pub collided_x: bool,
    pub collided_y: bool,
    pub collided_z: bool,
    pub horizontal_collision: bool,
}

/// How far the collision of a block may stick out of its cell: the arm of a piston head reaches a
/// quarter of a block into the cell behind it, fences and walls half a block above their own.
const REACH_OUT: f64 = 0.25;
const REACH_UP: f64 = 0.5;

/// A range of cells, both ends included.
struct Cells {
    min: [i32; 3],
    max: [i32; 3],
}

impl Cells {
    /// Every cell a move through `query` looks at.
    fn around(query: &Aabb) -> Self {
        let first = |v: f64| floor_double(v - COLLISION_EPSILON) - 1;
        let last = |v: f64| floor_double(v + COLLISION_EPSILON) + 1;
        Self {
            min: [query.min_x, query.min_y, query.min_z].map(first),
            max: [query.max_x, query.max_y, query.max_z].map(last),
        }
    }

    /// The cells of `around` whose blocks may come as close to `query` as `COLLISION_EPSILON`.
    /// `None` past the world's border, where rounding eats up that margin.
    fn reaching(query: &Aabb) -> Option<Self> {
        let min = [query.min_x, query.min_y, query.min_z];
        let max = [query.max_x, query.max_y, query.max_z];
        if !min.iter().chain(&max).all(|v| v.abs() <= 4.0e7) {
            return None;
        }
        Some(Self {
            min: [
                floor_double(min[0] - (REACH_OUT + COLLISION_EPSILON)),
                floor_double(min[1] - (REACH_UP + COLLISION_EPSILON)),
                floor_double(min[2] - (REACH_OUT + COLLISION_EPSILON)),
            ],
            max: max.map(|v| floor_double(v + (REACH_OUT + COLLISION_EPSILON))),
        })
    }

    /// Calls `visit` for each cell, lowest layer first, until it returns true; whether it did.
    fn any(&self, mut visit: impl FnMut(i32, i32, i32) -> bool) -> bool {
        for y in self.min[1]..=self.max[1] {
            for z in self.min[2]..=self.max[2] {
                for x in self.min[0]..=self.max[0] {
                    if visit(x, y, z) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn collect(&self, world: &impl CollisionWorld, out: &mut Vec<Aabb>) {
        out.clear();
        self.any(|x, y, z| {
            world.block_boxes(x, y, z, out);
            false
        });
    }
}

fn collect_around(query: &Aabb, world: &impl CollisionWorld, out: &mut Vec<Aabb>) {
    out.clear();
    if query.is_searchable() {
        Cells::around(query).collect(world, out);
    }
}

/// Lends `run` an empty list that keeps its memory from one call to the next.
pub(crate) fn with_boxes<R>(run: impl FnOnce(&mut Vec<Aabb>) -> R) -> R {
    thread_local! {
        static BOXES: Cell<Vec<Aabb>> = const { Cell::new(Vec::new()) };
    }
    let mut boxes = BOXES.take();
    boxes.clear();
    let result = run(&mut boxes);
    BOXES.set(boxes);
    result
}

pub fn has_collision(aabb: &Aabb, world: &impl CollisionWorld) -> bool {
    let deflated = aabb.deflate(COLLISION_EPSILON, COLLISION_EPSILON, COLLISION_EPSILON);
    if !deflated.is_searchable() {
        return false;
    }
    let cells = Cells::reaching(&deflated).unwrap_or_else(|| Cells::around(&deflated));
    with_boxes(|boxes| {
        cells.any(|x, y, z| {
            boxes.clear();
            world.block_boxes(x, y, z, boxes);
            boxes.iter().any(|b| deflated.intersects(b))
        }) || {
            boxes.clear();
            world.border_walls(aabb, [0.0; 3], boxes);
            boxes.iter().any(|b| deflated.intersects(b))
        }
    })
}

/// Whether `body` has a floor at most `depth` below its feet. Whole cubes still count
/// `COLLISION_EPSILON` further down, lower shapes do not (`1.21.11-edge-tiny`: with a step height
/// of 1 a cube 1.0 below holds, with one of 0.5 a slab 0.5 below does not).
pub(crate) fn floor_within(body: &Aabb, depth: f64, world: &impl CollisionWorld) -> bool {
    let mut below = body.deflate(COLLISION_EPSILON, 0.0, COLLISION_EPSILON);
    below.max_y = below.min_y;
    below.min_y -= depth + COLLISION_EPSILON;
    if !below.is_searchable() {
        return false;
    }
    let cells = Cells::reaching(&below).unwrap_or_else(|| Cells::around(&below));
    with_boxes(|boxes| {
        cells.any(|x, y, z| {
            boxes.clear();
            world.block_boxes(x, y, z, boxes);
            boxes.iter().any(|b| {
                let whole = b.max_x - b.min_x == 1.0
                    && b.max_y - b.min_y == 1.0
                    && b.max_z - b.min_z == 1.0;
                let least = if whole { 0.0 } else { COLLISION_EPSILON };
                below.intersects(b) && b.max_y - below.min_y > least
            })
        })
    })
}

/// `collide_axes` with the blocks `aabb` could meet on its way, which must be few enough to search.
///
/// The blocks of `Cells::around` that `Cells::reaching` leaves out lie outside the whole move, so
/// they fail the overlap test of the other two axes and stop nothing on their own. They still
/// count in one way: `Aabb::collide_x` and its siblings drop what is left of a move once it is
/// below `COLLISION_EPSILON` and one more box follows, wherever that is. A move that keeps such a
/// rest is worked out again with all of them.
fn collide_move(
    aabb: &Aabb,
    [dx, dy, dz]: [f64; 3],
    world: &impl CollisionWorld,
    boxes: &mut Vec<Aabb>,
) -> (f64, f64, f64) {
    let query = aabb.expand_towards(dx, dy, dz);
    let thick = [
        aabb.max_x - aabb.min_x,
        aabb.max_y - aabb.min_y,
        aabb.max_z - aabb.min_z,
    ]
    .iter()
    .all(|&size| size > 1.0e-6);
    if thick && let Some(cells) = Cells::reaching(&query) {
        cells.collect(world, boxes);
        world.border_walls(aabb, [dx, dy, dz], boxes);
        let moved = collide_axes(aabb, dx, dy, dz, boxes);
        let rest = |wanted: f64, moved: f64| {
            wanted != 0.0 && moved.abs() < COLLISION_EPSILON && moved.to_bits() != 0
        };
        if !(rest(dx, moved.0) || rest(dy, moved.1) || rest(dz, moved.2)) {
            return moved;
        }
    }
    collect_around(&query, world, boxes);
    world.border_walls(aabb, [dx, dy, dz], boxes);
    collide_axes(aabb, dx, dy, dz, boxes)
}

fn collide_axes(aabb: &Aabb, dx: f64, dy: f64, dz: f64, boxes: &[Aabb]) -> (f64, f64, f64) {
    let mut moved = *aabb;
    let mut rx = dx;
    let mut ry = dy;
    let mut rz = dz;

    if ry != 0.0 {
        for b in boxes {
            ry = b.collide_y(&moved, ry);
        }
        moved = moved.offset(0.0, ry, 0.0);
    }

    let z_first = rz.abs() > rx.abs();
    if z_first && rz != 0.0 {
        for b in boxes {
            rz = b.collide_z(&moved, rz);
        }
        moved = moved.offset(0.0, 0.0, rz);
    }
    if rx != 0.0 {
        for b in boxes {
            rx = b.collide_x(&moved, rx);
        }
        moved = moved.offset(rx, 0.0, 0.0);
    }
    if !z_first && rz != 0.0 {
        for b in boxes {
            rz = b.collide_z(&moved, rz);
        }
    }

    (rx, ry, rz)
}

/// How much of `step` the box can move, one axis after the other, without stepping up.
pub(crate) fn collide_with(
    aabb: &Aabb,
    step: [f64; 3],
    world: &impl CollisionWorld,
    scratch: &mut Vec<Aabb>,
) -> [f64; 3] {
    let [dx, dy, dz] = step;
    let swept = aabb.expand_towards(dx, dy, dz);
    if !swept.is_searchable() || (dx + dy + dz).is_nan() {
        return [0.0; 3];
    }
    collide_move(aabb, step, world, scratch).into()
}

pub fn collide_swept(
    aabb: &Aabb,
    dx: f64,
    dy: f64,
    dz: f64,
    step_height: f64,
    on_ground: bool,
    world: &impl CollisionWorld,
) -> CollisionResult {
    let expanded = aabb.expand_towards(dx, dy, dz);
    if !expanded.is_searchable() || (dx + dy + dz).is_nan() {
        return CollisionResult {
            dx: 0.0,
            dy: 0.0,
            dz: 0.0,
            collided_x: true,
            collided_y: true,
            collided_z: true,
            horizontal_collision: true,
        };
    }
    with_boxes(|boxes| collide_stepping(aabb, [dx, dy, dz], step_height, on_ground, world, boxes))
}

fn collide_stepping(
    aabb: &Aabb,
    [dx, dy, dz]: [f64; 3],
    step_height: f64,
    on_ground: bool,
    world: &impl CollisionWorld,
    boxes: &mut Vec<Aabb>,
) -> CollisionResult {
    // A block the move does not reach must not swallow a step below the epsilon
    // (`seagrass_soul_sand`: 3.7e-8 sideways while rising off the floor).
    let swept = aabb.expand_towards(dx, dy, dz);
    Cells::reaching(&swept)
        .unwrap_or_else(|| Cells::around(&swept))
        .collect(world, boxes);
    boxes.retain(|b| swept.intersects(b));
    // The wall of the border does swallow it (`glide_outside`: 5.7e-17 sideways).
    world.border_walls(aabb, [dx, dy, dz], boxes);
    let (mut rx, mut ry, mut rz) = collide_axes(aabb, dx, dy, dz, boxes);
    let collided_x = (rx - dx).abs() > COLLISION_EPSILON;
    let collided_y = (ry - dy).abs() > COLLISION_EPSILON;
    let collided_z = (rz - dz).abs() > COLLISION_EPSILON;
    let mut horizontal_collision = collided_x || collided_z;

    let landed = collided_y && dy < 0.0;
    if (on_ground || landed) && horizontal_collision && step_height > 0.0 {
        // A fall that ends on the floor lands first and steps from there: a wall taller than
        // the step height beside the landing spot stays a wall (1.21 rule, how Grim predicts it).
        let base_y = if landed { ry } else { 0.0 };
        let start = aabb.offset(0.0, base_y, 0.0);
        let step_expanded = start.expand_towards(dx, step_height, dz);
        // All of them: a box out of the way can still end the rest of a move (`collide_move`).
        collect_around(&step_expanded, world, boxes);
        world.border_walls(aabb, [dx, dy, dz], boxes);

        let base_dist = rx * rx + rz * rz;
        // The lowest ledge that gets the player further wins, not the highest in reach
        // (`lantern_chain`: the lantern's body before its cap). Ground as high as the feet is one
        // too: who runs over a gap or loses the floor to a blast stays level with the rim
        // (`sprint_gap_2`, `vanish_walk_11`). What the move does not reach is none, like the
        // ground behind him (`soul_sand_blast`).
        let mut tried = None;
        let mut step = None;
        while step.is_none()
            && let Some(ledge) = boxes
                .iter()
                .filter(|b| step_expanded.is_above_or_below(b))
                .map(|b| b.max_y - start.min_y)
                .filter(|&height| height >= 0.0 && height <= step_height)
                .filter(|&height| tried.is_none_or(|tried| height > tried))
                .min_by(f64::total_cmp)
        {
            tried = Some(ledge);
            let (sx, sy, sz) = collide_axes(&start, dx, ledge, dz, boxes);
            step = (sx * sx + sz * sz > base_dist).then_some((sx, sy, sz));
        }
        // Who jumps into the edge of a low ceiling goes on below it, level with the floor
        // (`mix_2_18`, `mix_2_19`).
        if let Some((best_x, best_y, best_z)) = step {
            rx = best_x;
            ry = base_y + best_y;
            rz = best_z;
            horizontal_collision =
                (rx - dx).abs() > COLLISION_EPSILON || (rz - dz).abs() > COLLISION_EPSILON;
        }
    }

    CollisionResult {
        dx: rx,
        dy: ry,
        dz: rz,
        collided_x: (rx - dx).abs() > COLLISION_EPSILON,
        collided_y: (ry - dy).abs() > COLLISION_EPSILON,
        collided_z: (rz - dz).abs() > COLLISION_EPSILON,
        horizontal_collision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    pub(crate) struct MockWorld {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl MockWorld {
        pub fn flat_floor(y: i32, radius: i32) -> Self {
            let mut world = Self::default();
            for x in -radius..=radius {
                for z in -radius..=radius {
                    world.set(x, y, z, BlockPhysics::SOLID);
                }
            }
            world
        }

        pub fn set(&mut self, x: i32, y: i32, z: i32, physics: BlockPhysics) {
            if physics.kind == BlockKind::Air {
                self.blocks.remove(&(x, y, z));
            } else {
                self.blocks.insert((x, y, z), physics);
            }
        }
    }

    impl CollisionWorld for MockWorld {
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

    fn stairs(facing: HorizontalFacing, top: bool, corner: StairCorner) -> BlockPhysics {
        BlockPhysics {
            kind: BlockKind::Stairs(StairShape {
                facing,
                top,
                corner,
            }),
            ..BlockPhysics::SOLID
        }
    }

    fn stair_boxes(physics: BlockPhysics) -> Vec<Aabb> {
        let mut out = Vec::new();
        push_block_boxes(physics, 0, 0, 0, &mut out);
        out
    }

    #[test]
    fn flowing_water_holds_eight_minus_its_level() {
        assert_eq!(FluidState::from_level(0), FluidState::SOURCE);
        assert_eq!(FluidState::from_level(3).amount, 5);
        assert_eq!(FluidState::from_level(7).amount, 1);
        let falling = FluidState::from_level(8);
        assert!(falling.falling && falling.amount == 8);
        assert!(FluidState::NONE.is_empty());
        assert_eq!(FluidState::SOURCE.own_height(), 8.0 / 9.0);
    }

    fn covers(boxes: &[Aabb], x: f64, y: f64, z: f64) -> bool {
        boxes.iter().any(|b| {
            x > b.min_x && x < b.max_x && y > b.min_y && y < b.max_y && z > b.min_z && z < b.max_z
        })
    }

    #[test]
    fn stairs_fill_the_base_and_the_quarters_they_rise_towards() {
        use HorizontalFacing::*;
        let straight = stair_boxes(stairs(East, false, StairCorner::Straight));
        assert!(covers(&straight, 0.25, 0.25, 0.25));
        assert!(covers(&straight, 0.75, 0.75, 0.25));
        assert!(covers(&straight, 0.75, 0.75, 0.75));
        assert!(!covers(&straight, 0.25, 0.75, 0.25));
        assert!(!covers(&straight, 0.25, 0.75, 0.75));

        let hanging = stair_boxes(stairs(North, true, StairCorner::Straight));
        assert!(covers(&hanging, 0.5, 0.75, 0.5));
        assert!(covers(&hanging, 0.25, 0.25, 0.25));
        assert!(!covers(&hanging, 0.25, 0.25, 0.75));

        // Facing south, left is east.
        let outer_left = stair_boxes(stairs(South, false, StairCorner::OuterLeft));
        assert!(covers(&outer_left, 0.75, 0.75, 0.75));
        assert!(!covers(&outer_left, 0.25, 0.75, 0.75));
        assert!(!covers(&outer_left, 0.75, 0.75, 0.25));
        let outer_right = stair_boxes(stairs(South, false, StairCorner::OuterRight));
        assert!(covers(&outer_right, 0.25, 0.75, 0.75));
        assert!(!covers(&outer_right, 0.75, 0.75, 0.75));
        let inner_left = stair_boxes(stairs(South, false, StairCorner::InnerLeft));
        assert!(covers(&inner_left, 0.75, 0.75, 0.25));
        assert!(covers(&inner_left, 0.25, 0.75, 0.75));
        assert!(!covers(&inner_left, 0.25, 0.75, 0.25));
        let inner_right = stair_boxes(stairs(South, false, StairCorner::InnerRight));
        assert!(covers(&inner_right, 0.25, 0.75, 0.25));
        assert!(!covers(&inner_right, 0.75, 0.75, 0.25));
    }

    /// The physics of a block with one value for each of its named properties.
    fn shaped(name: &str, properties: &[(&str, &'static str)]) -> BlockPhysics {
        let kind = block_shapes::kind_of(name, false, |key| {
            properties
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| *value)
        });
        BlockPhysics {
            kind: kind.unwrap(),
            ..BlockPhysics::SOLID
        }
    }

    fn all_shapes() -> Vec<BlockPhysics> {
        let of = |kind| BlockPhysics {
            kind,
            ..BlockPhysics::SOLID
        };
        let mut shapes = vec![
            BlockPhysics::SOLID,
            of(BlockKind::SlabBottom),
            of(BlockKind::SlabTop),
            of(BlockKind::Bed(HorizontalFacing::North)),
            of(BlockKind::Bed(HorizontalFacing::East)),
            of(BlockKind::Honey),
            of(BlockKind::SoulSand),
            of(BlockKind::Farmland),
            of(BlockKind::Fence),
            of(BlockKind::FenceArms(15)),
            of(BlockKind::SnowLayer(8)),
            of(BlockKind::LadderNorth),
            of(BlockKind::LadderSouth),
            of(BlockKind::LadderEast),
            of(BlockKind::LadderWest),
            stairs(HorizontalFacing::North, false, StairCorner::InnerLeft),
            stairs(HorizontalFacing::South, true, StairCorner::OuterRight),
            shaped("cactus", &[]),
            shaped("lectern", &[]),
            shaped("sculk_shrieker", &[]),
            shaped("pale_moss_carpet", &[]),
            shaped("big_dripleaf", &[]),
            shaped("bamboo", &[]),
            shaped("oak_wall_hanging_sign", &[("facing", "east")]),
            shaped("pitcher_crop", &[("age", "0")]),
            shaped("pitcher_crop", &[("age", "3")]),
            shaped("cobblestone_wall", &[("up", "true"), ("east", "tall")]),
        ];
        for facing in ["down", "east", "north", "south", "up", "west"] {
            shapes.push(shaped("piston_head", &[("facing", facing)]));
        }
        for thickness in ["base", "frustum", "middle", "tip", "tip_merge"] {
            shapes.push(shaped("pointed_dripstone", &[("thickness", thickness)]));
        }
        shapes
    }

    #[test]
    fn no_collision_box_leaves_its_cell_further_than_the_reach() {
        let within = |b: &Aabb, [x, y, z]: [f64; 3]| {
            b.min_x >= x - REACH_OUT
                && b.max_x <= x + 1.0 + REACH_OUT
                && b.min_y >= y - REACH_OUT
                && b.max_y <= y + 1.0 + REACH_UP
                && b.min_z >= z - REACH_OUT
                && b.max_z <= z + 1.0 + REACH_OUT
        };
        for shape in 0..=Outline::MAX {
            for b in outline::boxes(shape) {
                let [x0, y0, z0, x1, y1, z1] = *b;
                let b = Aabb::new(x0, y0, z0, x1, y1, z1);
                assert!(within(&b, [0.0; 3]), "outline {shape}: {b:?}");
            }
        }
        let mut out = Vec::new();
        for physics in all_shapes() {
            for x in -8..8 {
                out.clear();
                push_block_boxes(physics, x, 0, 3 * x, &mut out);
                assert!(!out.is_empty(), "{physics:?}");
                let cell = [f64::from(x), 0.0, f64::from(3 * x)];
                assert!(out.iter().all(|b| within(b, cell)), "{physics:?}: {out:?}");
            }
        }
    }

    #[test]
    fn the_blocks_in_reach_stop_a_move_exactly_like_all_blocks_around_it() {
        let shapes = all_shapes();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize % below
        };
        let nudges = [
            0.0, 0.0, 0.0, 5.0e-8, -5.0e-8, 1.0e-7, -1.0e-7, 3.0e-7, 0.01,
        ];
        let steps = [
            0.0, -0.0, 4.0e-8, -9.0e-8, 1.0e-7, 0.003, -0.0784, 0.0625, 0.42, -0.28, 1.0, -3.9,
        ];
        let boats = [Aabb::from_feet(1.3, 0.4, 0.2, 1.375, 0.5625)];
        let (mut near, mut all) = (Vec::new(), Vec::new());
        let mut stopped = 0;
        for _ in 0..200 {
            let mut blocks = MockWorld::default();
            for _ in 0..60 {
                let at = |v: usize| v as i32 - 3;
                let physics = shapes[random(shapes.len())];
                blocks.set(at(random(7)), at(random(7)), at(random(7)), physics);
            }
            let world = WithEntityBoxes {
                world: &blocks,
                boxes: &boats[..random(2)],
            };
            for _ in 0..100 {
                let mut at = |cells: usize| {
                    random(cells * 16) as f64 / 16.0 - 1.5 + nudges[random(nudges.len())]
                };
                let (x, y, z) = (at(3), at(3), at(3));
                let (width, height) =
                    [(0.6, 1.8), (0.6, 1.5), (0.2, 0.2), (1.375, 0.5625)][random(4)];
                let start = Aabb::from_feet(x, y, z, width, height);
                let step = [0; 3].map(|_| steps[random(steps.len())]);
                let [dx, dy, dz] = step;

                Cells::around(&start.expand_towards(dx, dy, dz)).collect(&world, &mut all);
                let expected = collide_axes(&start, dx, dy, dz, &all);
                let moved = collide_move(&start, step, &world, &mut near);
                let bits = |(x, y, z): (f64, f64, f64)| [x, y, z].map(f64::to_bits);
                assert_eq!(bits(moved), bits(expected), "{start:?} by {step:?}");
                stopped += usize::from(bits(moved) != step.map(f64::to_bits));

                let inner = start.deflate(COLLISION_EPSILON, COLLISION_EPSILON, COLLISION_EPSILON);
                Cells::around(&inner).collect(&world, &mut all);
                assert_eq!(
                    has_collision(&start, &world),
                    all.iter().any(|b| inner.intersects(b)),
                    "{start:?}"
                );
            }
        }
        assert!(stopped > 1000, "only {stopped} moves met a block");
    }

    #[test]
    fn a_player_walks_up_a_stair_but_not_into_the_next_full_block() {
        let mut world = MockWorld::flat_floor(0, 8);
        world.set(
            3,
            1,
            0,
            stairs(HorizontalFacing::East, false, StairCorner::Straight),
        );
        let start = Aabb::from_feet(2.6, 1.0, 0.5, 0.6, 1.8);
        let res = collide_swept(&start, 0.28, -0.0784, 0.0, 0.6, true, &world);
        assert!((res.dx - 0.28).abs() < 1e-9, "stepped dx {}", res.dx);
        assert!((res.dy - 0.5).abs() < 1e-9, "stepped dy {}", res.dy);
        assert!(!res.horizontal_collision);
    }

    #[test]
    fn a_fall_lands_before_it_steps_so_a_tall_wall_stays_a_wall() {
        // Floor top at 1.0, a full block beside the landing spot (top 2.0). The player falls
        // along its face from 1.437: stepping from the landing spot (1.0) cannot clear it.
        let mut world = MockWorld::flat_floor(0, 8);
        world.set(2, 1, 0, BlockPhysics::SOLID);
        let start = Aabb::from_feet(1.7, 1.437, 0.5, 0.6, 1.8);
        let res = collide_swept(&start, 0.2, -0.85, 0.0, 0.6, false, &world);
        assert!(res.collided_x && res.collided_y);
        assert!(res.dx.abs() < 1e-9, "dx {}", res.dx);
        assert!((res.dy + 0.437).abs() < 1e-9, "dy {}", res.dy);

        // A half block beside the landing spot is still stepped onto.
        world.set(
            2,
            1,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let res = collide_swept(&start, 0.2, -0.85, 0.0, 0.6, false, &world);
        assert!((res.dx - 0.2).abs() < 1e-9, "dx {}", res.dx);
        assert!((res.dy + 0.437 - 0.5).abs() < 1e-9, "dy {}", res.dy);
    }

    #[test]
    fn swept_collision_handles_floor_walls_step_up_and_ceiling() {
        let mut world = MockWorld::flat_floor(0, 8);
        let player = Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 1.8);

        let fall = collide_swept(&player, 0.0, -0.5, 0.0, 0.6, false, &world);
        assert!(fall.collided_y);
        assert!(fall.dy.abs() < 1e-9);

        // 0.5-block bottom slab ahead can be stepped onto with step_height = 0.6.
        world.set(
            2,
            1,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let stepped = collide_swept(&player, 1.8, 0.0, 0.0, 0.6, true, &world);
        assert!(!stepped.collided_x);
        assert!((stepped.dx - 1.8).abs() < 1e-6);
        assert!((stepped.dy - 0.5).abs() < 1e-6);

        // Full 1.0-block wall ahead cannot be stepped over when step_height = 0.6.
        world.set(2, 1, 0, BlockPhysics::SOLID);
        let blocked = collide_swept(&player, 1.8, 0.0, 0.0, 0.6, true, &world);
        assert!(blocked.collided_x);
        assert!(blocked.horizontal_collision);
        assert!(blocked.dx < 1.25);

        // Ceiling clearance test.
        world.set(0, 3, 0, BlockPhysics::SOLID);
        assert!(has_collision(
            &Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 2.2),
            &world
        ));
        assert!(!has_collision(
            &Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 1.8),
            &world
        ));
    }

    /// The game reads the table, the replays do not.
    #[test]
    fn the_table_knows_which_blocks_hold_water_back() {
        let blocks = [
            ("stone", true),
            ("azalea", false),
            ("snow", false),
            ("skeleton_skull", false),
            ("pointed_dripstone", true),
            ("amethyst_cluster", true),
            ("dead_tube_coral", true),
        ];
        let report: serde_json::Map<String, serde_json::Value> = blocks
            .iter()
            .enumerate()
            .map(|(at, (name, _))| {
                let states = serde_json::json!({"states": [{"id": at + 1, "default": true}]});
                (format!("minecraft:{name}"), states)
            })
            .chain([(
                "minecraft:air".to_string(),
                serde_json::json!({"states": [{"id": 0, "default": true}]}),
            )])
            .collect();
        let report = serde_json::Value::Object(report).to_string();
        let registry = BlockRegistry::from_blocks_report(report.as_bytes()).unwrap();
        let table = BlockPhysicsTable::new(&registry);
        for (name, stops) in blocks {
            let state = registry
                .default_state(&format!("minecraft:{name}"))
                .unwrap();
            assert_eq!(
                classify_block(&registry, state).stops_water(),
                stops,
                "{name}"
            );
            assert_eq!(table.get(&registry, state).stops_water(), stops, "{name}");
        }
    }

    #[test]
    fn classify_block_identifies_1_21_11_special_blocks() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:honey_block": {"states": [{"id": 1, "default": true}]},
            "minecraft:blue_ice": {"states": [{"id": 2, "default": true}]},
            "minecraft:bubble_column": {"states": [
                {"id": 3, "properties": {"drag": "false"}},
                {"id": 4, "properties": {"drag": "true"}}
            ]},
            "minecraft:oak_slab": {"states": [
                {"id": 5, "properties": {"type": "bottom"}},
                {"id": 6, "properties": {"type": "double"}}
            ]},
            "minecraft:short_grass": {"states": [{"id": 7, "default": true}]},
            "minecraft:stone_button": {"states": [
                {"id": 8, "properties": {"face": "floor", "facing": "east", "powered": "true"}}
            ]},
            "minecraft:snow": {"states": [
                {"id": 9, "properties": {"layers": "1"}}
            ]},
            "minecraft:note_block": {"states": [
                {"id": 10, "properties": {"powered": "true"}},
                {"id": 11, "properties": {"powered": "false"}}
            ]},
            "minecraft:lava": {"states": [
                {"id": 12, "properties": {"level": "0"}},
                {"id": 13, "properties": {"level": "3"}}
            ]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        assert_eq!(classify_block(&reg, 0).kind, BlockKind::Air);
        assert_eq!(classify_block(&reg, 1).kind, BlockKind::Honey);
        assert_eq!(classify_block(&reg, 2).kind, BlockKind::BlueIce);
        assert_eq!(classify_block(&reg, 2).friction, 0.989);
        assert_eq!(classify_block(&reg, 3).kind, BlockKind::BubbleColumnUp);
        assert_eq!(classify_block(&reg, 4).kind, BlockKind::BubbleColumnDown);
        assert_eq!(classify_block(&reg, 5).kind, BlockKind::SlabBottom);
        assert_eq!(classify_block(&reg, 6).kind, BlockKind::Solid);
        assert_eq!(classify_block(&reg, 7).kind, BlockKind::Passable);

        let table = BlockPhysicsTable::new(&reg);
        let boxes = |state| table.outline(&reg, state).map(outline::boxes);
        assert_eq!(
            boxes(8),
            Some(&[[0.375, 0.0, 0.3125, 0.625, 0.0625, 0.6875]][..])
        );
        assert_eq!(boxes(9), Some(&[[0.0, 0.0, 0.0, 1.0, 0.125, 1.0]][..]));
        assert_eq!(table.states[10], table.states[11]);
        assert_eq!(table.lava(&reg, 13), FluidState::from_level(3));
        for state in 0..16 {
            assert_eq!(
                table.get(&reg, state),
                classify_block(&reg, state),
                "state {state}"
            );
            assert_eq!(table.outline(&reg, state), outline::of_state(&reg, state));
            assert_eq!(table.fluid(&reg, state), classify_fluid(&reg, state));
            assert_eq!(table.lava(&reg, state), classify_lava(&reg, state));
        }
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.set_block(0, 0, 0, 1);
        let plain = WorldCollider::new(&world, &reg);
        let tabled = plain.with_table(&table);
        for y in -1..2 {
            assert_eq!(plain.block_physics(0, y, 0), tabled.block_physics(0, y, 0));
        }
    }
}
