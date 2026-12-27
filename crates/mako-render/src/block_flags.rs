//! What the 1.8.9 mesher has to know about every block state. The block lists come from the real client's own
//! block properties. See docs/block-mesh-oracle.md.

use mako_world::BlockState;
use mako_world::blocks::render_tables;
use mako_world::light::{MAX_LIGHT, light_tables};

use crate::face_culling::has_own_rule;

pub const FLAG_OCCLUDES: u32 = 1;
pub const FLAG_LEAVES: u32 = 1 << 1;
pub const FLAG_NEIGHBOUR_LIGHT: u32 = 1 << 3;
pub const FLAG_SHADES: u32 = 1 << 4;
pub const FLAG_CLEAR: u32 = 1 << 5;
pub const FLAG_SLAB: u32 = 1 << 6;
pub const FLAG_FULL_CUBE: u32 = 1 << 7;
pub const FLAG_OWN_CULLING: u32 = 1 << 2;
pub const EMISSION_SHIFT: u32 = 8;
/// Two bits: solid, cutout with mip levels, cutout without, translucent.
const LAYER_SHIFT: u32 = 12;
/// Without these a cell simply has its stored light.
pub const SPECIAL_LIGHT: u32 = FLAG_NEIGHBOUR_LIGHT | FLAG_SLAB | 15 << EMISSION_SHIFT;

pub const LAYER_CUTOUT_MIPPED: u32 = 1;
pub const LAYER_CUTOUT: u32 = 2;
pub const LAYER_TRANSLUCENT: u32 = 3;
const CUTOUT_MIPPED: [u16; 7] = [2, 18, 101, 102, 131, 154, 161];
const CUTOUT: [u16; 45] = [
    6, 20, 26, 27, 28, 30, 31, 32, 37, 38, 39, 40, 50, 51, 52, 55, 59, 64, 65, 66, 71, 75, 76, 81,
    83, 92, 93, 94, 96, 104, 105, 106, 111, 115, 117, 127, 138, 140, 141, 142, 149, 150, 157, 167,
    175,
];
const DOORS: std::ops::RangeInclusive<u16> = 193..=197;
const TRANSLUCENT: [u16; 8] = [8, 9, 79, 90, 95, 132, 160, 165];

const LEAVES: [u16; 2] = [18, 161];
const SLABS: [u16; 6] = [43, 44, 125, 126, 181, 182];
/// Blocks that darken corners although they are not opaque cubes.
const SHADING: [u16; 6] = [18, 52, 79, 120, 161, 165];
pub const BARRIER: u16 = 166;
/// Blocks of a material that does not block light.
const CLEAR: [u16; 45] = [
    0, 6, 27, 28, 31, 32, 37, 38, 39, 40, 50, 51, 55, 59, 65, 66, 69, 75, 76, 77, 78, 83, 90, 93,
    94, 104, 105, 106, 111, 115, 119, 127, 131, 132, 140, 141, 142, 143, 144, 149, 150, 157, 166,
    171, 175,
];

pub fn block_flags() -> &'static [u32] {
    static FLAGS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    FLAGS.get_or_init(|| (0..=u16::MAX).map(|id| flags_of(BlockState(id))).collect())
}

fn flags_of(state: BlockState) -> u32 {
    let info = render_tables().state(state);
    let light = light_tables();
    let id = state.id();
    let slab = SLABS.contains(&id);
    let opacity = light.opacity(state);
    let neighbour_light =
        id != 0 && (opacity == 0 || slab || (!info.occludes && opacity >= MAX_LIGHT));
    let shades = info.occludes || SHADING.contains(&id);
    [
        (info.occludes, FLAG_OCCLUDES),
        (LEAVES.contains(&id), FLAG_LEAVES),
        (neighbour_light, FLAG_NEIGHBOUR_LIGHT),
        (shades, FLAG_SHADES),
        (CLEAR.contains(&id), FLAG_CLEAR),
        (slab, FLAG_SLAB),
        (shades || id == BARRIER, FLAG_FULL_CUBE),
        (has_own_rule(id), FLAG_OWN_CULLING),
    ]
    .into_iter()
    .filter(|(set, _)| *set)
    .fold(0, |all, (_, flag)| all | flag)
        | u32::from(light.emission(state)) << EMISSION_SHIFT
        | layer_of(id) << LAYER_SHIFT
}

fn layer_of(id: u16) -> u32 {
    if CUTOUT_MIPPED.contains(&id) {
        LAYER_CUTOUT_MIPPED
    } else if CUTOUT.contains(&id) || DOORS.contains(&id) {
        LAYER_CUTOUT
    } else if TRANSLUCENT.contains(&id) {
        LAYER_TRANSLUCENT
    } else {
        0
    }
}

pub fn layer(flags: u32) -> u32 {
    flags >> LAYER_SHIFT & 3
}
