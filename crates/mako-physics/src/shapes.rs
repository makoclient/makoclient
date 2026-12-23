use mako_world::{BlockState, World};

use crate::aabb::Aabb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    None,
    Full,
    Slab,
    Stairs,
    Fence,
    FenceGate,
    Wall,
    Pane,
    SnowLayer,
    Carpet,
    SoulSand,
    Farmland,
    Cactus,
    Ladder,
    EnchantingTable,
    EndPortalFrame,
    Bed,
    Chest,
    EnderChest,
    Cake,
    Daylight,
    Trapdoor,
    Door,
    Lily,
    Anvil,
    Hopper,
    Cauldron,
    BrewingStand,
    Skull,
    FlowerPot,
    PistonBase,
    PistonHead,
    Diode,
    DragonEgg,
    Cocoa,
}

const FULL_IDS: &[u16] = &[
    1, 2, 3, 4, 5, 7, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 35, 41, 42, 43, 45,
    46, 47, 48, 49, 52, 56, 57, 58, 61, 62, 73, 74, 79, 80, 82, 84, 86, 87, 89, 91, 95, 97, 98, 99,
    100, 103, 110, 112, 121, 123, 124, 125, 129, 133, 137, 138, 152, 153, 155, 158, 159, 161, 162,
    165, 166, 168, 169, 170, 172, 173, 174, 179, 181,
];

const NOT_OPAQUE_CUBE: &[u16] = &[18, 161, 20, 95, 79, 165, 52, 138, 166];
const GOURD_OR_GLASS_MATERIAL: &[u16] = &[86, 91, 103, 89, 123, 124, 169, 46];
const NON_BLOCKING_IDS: &[u16] = &[
    0, 6, 8, 9, 10, 11, 27, 28, 30, 31, 32, 37, 38, 39, 40, 50, 51, 55, 59, 65, 66, 69, 75, 76, 77,
    78, 83, 90, 93, 94, 104, 105, 106, 111, 115, 119, 127, 131, 132, 140, 141, 142, 143, 144, 149,
    150, 157, 171, 175,
];

const fn set(table: &mut [Kind; 256], ids: &[u16], kind: Kind) {
    let mut i = 0;
    while i < ids.len() {
        table[ids[i] as usize] = kind;
        i += 1;
    }
}

const fn build_kinds() -> [Kind; 256] {
    let mut t = [Kind::None; 256];
    set(&mut t, FULL_IDS, Kind::Full);
    set(&mut t, &[44, 126, 182], Kind::Slab);
    set(
        &mut t,
        &[
            53, 67, 108, 109, 114, 128, 134, 135, 136, 156, 163, 164, 180,
        ],
        Kind::Stairs,
    );
    set(&mut t, &[85, 113, 188, 189, 190, 191, 192], Kind::Fence);
    set(&mut t, &[107, 183, 184, 185, 186, 187], Kind::FenceGate);
    set(&mut t, &[139], Kind::Wall);
    set(&mut t, &[101, 102, 160], Kind::Pane);
    set(&mut t, &[78], Kind::SnowLayer);
    set(&mut t, &[171], Kind::Carpet);
    set(&mut t, &[88], Kind::SoulSand);
    set(&mut t, &[60], Kind::Farmland);
    set(&mut t, &[81], Kind::Cactus);
    set(&mut t, &[65], Kind::Ladder);
    set(&mut t, &[116], Kind::EnchantingTable);
    set(&mut t, &[120], Kind::EndPortalFrame);
    set(&mut t, &[26], Kind::Bed);
    set(&mut t, &[54, 146], Kind::Chest);
    set(&mut t, &[130], Kind::EnderChest);
    set(&mut t, &[92], Kind::Cake);
    set(&mut t, &[151, 178], Kind::Daylight);
    set(&mut t, &[96, 167], Kind::Trapdoor);
    set(&mut t, &[64, 71, 193, 194, 195, 196, 197], Kind::Door);
    set(&mut t, &[111], Kind::Lily);
    set(&mut t, &[145], Kind::Anvil);
    set(&mut t, &[154], Kind::Hopper);
    set(&mut t, &[118], Kind::Cauldron);
    set(&mut t, &[117], Kind::BrewingStand);
    set(&mut t, &[144], Kind::Skull);
    set(&mut t, &[140], Kind::FlowerPot);
    set(&mut t, &[29, 33], Kind::PistonBase);
    set(&mut t, &[34], Kind::PistonHead);
    set(&mut t, &[93, 94, 149, 150], Kind::Diode);
    set(&mut t, &[122], Kind::DragonEgg);
    set(&mut t, &[127], Kind::Cocoa);
    t
}

static KINDS: [Kind; 256] = build_kinds();

const fn build_flags(ids: &[u16]) -> [bool; 256] {
    let mut t = [false; 256];
    let mut i = 0;
    while i < ids.len() {
        t[ids[i] as usize] = true;
        i += 1;
    }
    t
}

static NOT_OPAQUE: [bool; 256] = build_flags(NOT_OPAQUE_CUBE);
static GOURD_GLASS: [bool; 256] = build_flags(GOURD_OR_GLASS_MATERIAL);
static NON_BLOCKING: [bool; 256] = build_flags(NON_BLOCKING_IDS);

pub fn kind(id: u16) -> Kind {
    KINDS.get(usize::from(id)).copied().unwrap_or(Kind::None)
}

pub fn is_opaque_cube(id: u16) -> bool {
    let i = usize::from(id);
    match KINDS.get(i) {
        Some(Kind::Full) => !NOT_OPAQUE[i],
        Some(Kind::SoulSand) => true,
        _ => matches!(id, 43 | 125 | 181),
    }
}

pub fn pushes_players_out(id: u16) -> bool {
    const TNT: u16 = 46;
    const GLOWSTONE: u16 = 89;
    const REDSTONE_BLOCK: u16 = 152;
    const SLIME: u16 = 165;
    const BARRIER: u16 = 166;
    const SEA_LANTERN: u16 = 169;
    match id {
        TNT | GLOWSTONE | REDSTONE_BLOCK | SEA_LANTERN => false,
        SLIME | BARRIER => true,
        _ => is_opaque_cube(id),
    }
}

fn is_fence_solid(id: u16) -> bool {
    is_opaque_cube(id) && !GOURD_GLASS[usize::from(id)]
}

pub fn blocks_movement(id: u16) -> bool {
    NON_BLOCKING.get(usize::from(id)).is_some_and(|n| !n)
}

pub fn is_water(id: u16) -> bool {
    id == 8 || id == 9
}

pub fn is_lava(id: u16) -> bool {
    id == 10 || id == 11
}

pub fn slipperiness(id: u16) -> f32 {
    match id {
        79 | 174 => 0.98,
        165 => 0.8,
        _ => 0.6,
    }
}

fn is_fence(id: u16) -> bool {
    kind(id) == Kind::Fence
}

fn is_gate(id: u16) -> bool {
    kind(id) == Kind::FenceGate
}

fn add(out: &mut Vec<Aabb>, mask: &Aabb, x: i32, y: i32, z: i32, b: [f64; 6]) {
    let bb = Aabb {
        min_x: f64::from(x) + b[0],
        min_y: f64::from(y) + b[1],
        min_z: f64::from(z) + b[2],
        max_x: f64::from(x) + b[3],
        max_y: f64::from(y) + b[4],
        max_z: f64::from(z) + b[5],
    };
    if bb.intersects(mask) {
        out.push(bb);
    }
}

pub fn collision_boxes(
    world: &World,
    x: i32,
    y: i32,
    z: i32,
    state: BlockState,
    mask: &Aabb,
    out: &mut Vec<Aabb>,
) {
    let id = state.id();
    let meta = state.meta();
    let mut put = |b: [f64; 6]| add(out, mask, x, y, z, b);
    match kind(id) {
        Kind::None => {}
        Kind::Full => put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        Kind::Slab => {
            if meta & 8 != 0 {
                put([0.0, 0.5, 0.0, 1.0, 1.0, 1.0]);
            } else {
                put([0.0, 0.0, 0.0, 1.0, 0.5, 1.0]);
            }
        }
        Kind::Stairs => stairs(world, x, y, z, meta, &mut put),
        Kind::Fence => fence(world, x, y, z, id, &mut put),
        Kind::FenceGate => {
            if meta & 4 == 0 {
                if meta & 1 == 0 {
                    put([0.0, 0.0, 0.375, 1.0, 1.5, 0.625]);
                } else {
                    put([0.375, 0.0, 0.0, 0.625, 1.5, 1.0]);
                }
            }
        }
        Kind::Wall => wall(world, x, y, z, &mut put),
        Kind::Pane => pane(world, x, y, z, &mut put),
        Kind::SnowLayer => {
            let height = f64::from(f32::from(meta & 7) * 0.125f32);
            put([0.0, 0.0, 0.0, 1.0, height, 1.0]);
        }
        Kind::Carpet => put([0.0, 0.0, 0.0, 1.0, 0.0625, 1.0]),
        Kind::SoulSand => put([0.0, 0.0, 0.0, 1.0, 0.875, 1.0]),
        Kind::Farmland => put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        Kind::Cactus => put([0.0625, 0.0, 0.0625, 0.9375, 0.9375, 0.9375]),
        Kind::Ladder => match meta {
            2 => put([0.0, 0.0, 0.875, 1.0, 1.0, 1.0]),
            3 => put([0.0, 0.0, 0.0, 1.0, 1.0, 0.125]),
            4 => put([0.875, 0.0, 0.0, 1.0, 1.0, 1.0]),
            5 => put([0.0, 0.0, 0.0, 0.125, 1.0, 1.0]),
            _ => {}
        },
        Kind::EnchantingTable => put([0.0, 0.0, 0.0, 1.0, 0.75, 1.0]),
        Kind::EndPortalFrame => {
            put([0.0, 0.0, 0.0, 1.0, 0.8125, 1.0]);
            if meta & 4 != 0 {
                put([0.3125, 0.8125, 0.3125, 0.6875, 1.0, 0.6875]);
            }
        }
        Kind::Bed => put([0.0, 0.0, 0.0, 1.0, 0.5625, 1.0]),
        Kind::Chest => {
            let same = |dx: i32, dz: i32| world.block(x + dx, y, z + dz).id() == id;
            if same(0, -1) {
                put([0.0625, 0.0, 0.0, 0.9375, 0.875, 0.9375]);
            } else if same(0, 1) {
                put([0.0625, 0.0, 0.0625, 0.9375, 0.875, 1.0]);
            } else if same(-1, 0) {
                put([0.0, 0.0, 0.0625, 0.9375, 0.875, 0.9375]);
            } else if same(1, 0) {
                put([0.0625, 0.0, 0.0625, 1.0, 0.875, 0.9375]);
            } else {
                put([0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375]);
            }
        }
        Kind::EnderChest => put([0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375]),
        Kind::Cake => {
            let min = f64::from(f32::from(1 + meta * 2) / 16.0f32);
            put([min, 0.0, 0.0625, 0.9375, 0.4375, 0.9375]);
        }
        Kind::Daylight => put([0.0, 0.0, 0.0, 1.0, 0.375, 1.0]),
        Kind::Trapdoor => {
            let f = 0.1875;
            if meta & 4 != 0 {
                match meta & 3 {
                    0 => put([0.0, 0.0, 1.0 - f, 1.0, 1.0, 1.0]),
                    1 => put([0.0, 0.0, 0.0, 1.0, 1.0, f]),
                    2 => put([1.0 - f, 0.0, 0.0, 1.0, 1.0, 1.0]),
                    _ => put([0.0, 0.0, 0.0, f, 1.0, 1.0]),
                }
            } else if meta & 8 != 0 {
                put([0.0, 1.0 - f, 0.0, 1.0, 1.0, 1.0]);
            } else {
                put([0.0, 0.0, 0.0, 1.0, f, 1.0]);
            }
        }
        Kind::Door => door(world, x, y, z, meta, &mut put),
        Kind::Lily => put([0.0, 0.0, 0.0, 1.0, 0.015625, 1.0]),
        Kind::Anvil => {
            if meta & 1 == 0 {
                put([0.125, 0.0, 0.0, 0.875, 1.0, 1.0]);
            } else {
                put([0.0, 0.0, 0.125, 1.0, 1.0, 0.875]);
            }
        }
        Kind::Hopper => {
            put([0.0, 0.625, 0.0, 1.0, 1.0, 1.0]);
            put([0.0, 0.0, 0.0, 0.125, 1.0, 1.0]);
            put([0.0, 0.0, 0.0, 1.0, 1.0, 0.125]);
            put([0.875, 0.0, 0.0, 1.0, 1.0, 1.0]);
            put([0.0, 0.0, 0.875, 1.0, 1.0, 1.0]);
        }
        Kind::Cauldron => {
            put([0.0, 0.0, 0.0, 1.0, 0.3125, 1.0]);
            put([0.0, 0.0, 0.0, 0.125, 1.0, 1.0]);
            put([0.0, 0.0, 0.0, 1.0, 1.0, 0.125]);
            put([0.875, 0.0, 0.0, 1.0, 1.0, 1.0]);
            put([0.0, 0.0, 0.875, 1.0, 1.0, 1.0]);
        }
        Kind::BrewingStand => {
            put([0.4375, 0.0, 0.4375, 0.5625, 0.875, 0.5625]);
            put([0.0, 0.0, 0.0, 1.0, 0.125, 1.0]);
        }
        Kind::Skull => match meta & 7 {
            2 => put([0.25, 0.25, 0.5, 0.75, 0.75, 1.0]),
            3 => put([0.25, 0.25, 0.0, 0.75, 0.75, 0.5]),
            4 => put([0.5, 0.25, 0.25, 1.0, 0.75, 0.75]),
            5 => put([0.0, 0.25, 0.25, 0.5, 0.75, 0.75]),
            _ => put([0.25, 0.0, 0.25, 0.75, 0.5, 0.75]),
        },
        Kind::FlowerPot => put([0.3125, 0.0, 0.3125, 0.6875, 0.375, 0.6875]),
        Kind::PistonBase => {
            if meta & 8 == 0 {
                put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            } else {
                match meta & 7 {
                    0 => put([0.0, 0.25, 0.0, 1.0, 1.0, 1.0]),
                    1 => put([0.0, 0.0, 0.0, 1.0, 0.75, 1.0]),
                    2 => put([0.0, 0.0, 0.25, 1.0, 1.0, 1.0]),
                    3 => put([0.0, 0.0, 0.0, 1.0, 1.0, 0.75]),
                    4 => put([0.25, 0.0, 0.0, 1.0, 1.0, 1.0]),
                    _ => put([0.0, 0.0, 0.0, 0.75, 1.0, 1.0]),
                }
            }
        }
        Kind::PistonHead => match meta & 7 {
            0 => {
                put([0.0, 0.0, 0.0, 1.0, 0.25, 1.0]);
                put([0.375, 0.25, 0.375, 0.625, 1.0, 0.625]);
            }
            1 => {
                put([0.0, 0.75, 0.0, 1.0, 1.0, 1.0]);
                put([0.375, 0.0, 0.375, 0.625, 0.75, 0.625]);
            }
            2 => {
                put([0.0, 0.0, 0.0, 1.0, 1.0, 0.25]);
                put([0.375, 0.375, 0.25, 0.625, 0.625, 1.0]);
            }
            3 => {
                put([0.0, 0.0, 0.75, 1.0, 1.0, 1.0]);
                put([0.375, 0.375, 0.0, 0.625, 0.625, 0.75]);
            }
            4 => {
                put([0.0, 0.0, 0.0, 0.25, 1.0, 1.0]);
                put([0.25, 0.375, 0.375, 1.0, 0.625, 0.625]);
            }
            _ => {
                put([0.75, 0.0, 0.0, 1.0, 1.0, 1.0]);
                put([0.0, 0.375, 0.375, 0.75, 0.625, 0.625]);
            }
        },
        Kind::Diode => put([0.0, 0.0, 0.0, 1.0, 0.125, 1.0]),
        Kind::DragonEgg => put([0.0625, 0.0, 0.0625, 0.9375, 1.0, 0.9375]),
        Kind::Cocoa => cocoa(meta, &mut put),
    }
}

fn cocoa(meta: u8, put: &mut impl FnMut([f64; 6])) {
    let age = i32::from((meta & 12) >> 2);
    let j = 4 + age * 2;
    let k = 5 + age * 2;
    let f = j as f32 / 2.0f32;
    let lo = f64::from((12 - k) as f32 / 16.0f32);
    let a = f64::from((8.0f32 - f) / 16.0f32);
    let b = f64::from((8.0f32 + f) / 16.0f32);
    let near = f64::from((15 - j) as f32 / 16.0f32);
    let far = f64::from((1 + j) as f32 / 16.0f32);
    match meta & 3 {
        0 => put([a, lo, near, b, 0.75, 0.9375]),
        2 => put([a, lo, 0.0625, b, 0.75, far]),
        1 => put([0.0625, lo, a, far, 0.75, b]),
        _ => put([near, lo, a, 0.9375, 0.75, b]),
    }
}

fn door(world: &World, x: i32, y: i32, z: i32, meta: u8, put: &mut impl FnMut([f64; 6])) {
    let (lower, upper) = if meta & 8 != 0 {
        (world.block(x, y - 1, z).meta(), meta)
    } else {
        (meta, world.block(x, y + 1, z).meta())
    };
    let facing = lower & 3;
    let open = lower & 4 != 0;
    let hinge_left = upper & 1 != 0;
    let f = 0.1875;
    let b = if open {
        match (facing, hinge_left) {
            (0, false) => [0.0, 0.0, 0.0, 1.0, 1.0, f],
            (0, true) => [0.0, 0.0, 1.0 - f, 1.0, 1.0, 1.0],
            (1, false) => [1.0 - f, 0.0, 0.0, 1.0, 1.0, 1.0],
            (1, true) => [0.0, 0.0, 0.0, f, 1.0, 1.0],
            (2, false) => [0.0, 0.0, 1.0 - f, 1.0, 1.0, 1.0],
            (2, true) => [0.0, 0.0, 0.0, 1.0, 1.0, f],
            (_, false) => [0.0, 0.0, 0.0, f, 1.0, 1.0],
            (_, true) => [1.0 - f, 0.0, 0.0, 1.0, 1.0, 1.0],
        }
    } else {
        match facing {
            0 => [0.0, 0.0, 0.0, f, 1.0, 1.0],
            1 => [0.0, 0.0, 0.0, 1.0, 1.0, f],
            2 => [1.0 - f, 0.0, 0.0, 1.0, 1.0, 1.0],
            _ => [0.0, 0.0, 1.0 - f, 1.0, 1.0, 1.0],
        }
    };
    put(b);
}

fn fence_connects(world: &World, x: i32, y: i32, z: i32, own: u16) -> bool {
    let id = world.block(x, y, z).id();
    if id == 166 {
        return false;
    }
    if (is_fence(id) && (id == 113) == (own == 113)) || is_gate(id) {
        return true;
    }
    is_fence_solid(id)
}

fn fence(world: &World, x: i32, y: i32, z: i32, own: u16, put: &mut impl FnMut([f64; 6])) {
    let n = fence_connects(world, x, y, z - 1, own);
    let s = fence_connects(world, x, y, z + 1, own);
    let w = fence_connects(world, x - 1, y, z, own);
    let e = fence_connects(world, x + 1, y, z, own);
    let (mut f, mut f1) = (0.375, 0.625);
    let (mut f2, mut f3) = (0.375, 0.625);
    if n {
        f2 = 0.0;
    }
    if s {
        f3 = 1.0;
    }
    if n || s {
        put([f, 0.0, f2, f1, 1.5, f3]);
    }
    f2 = 0.375;
    f3 = 0.625;
    if w {
        f = 0.0;
    }
    if e {
        f1 = 1.0;
    }
    if w || e || (!n && !s) {
        put([f, 0.0, f2, f1, 1.5, f3]);
    }
}

fn wall_connects(world: &World, x: i32, y: i32, z: i32) -> bool {
    let id = world.block(x, y, z).id();
    if id == 166 {
        return false;
    }
    if id == 139 || is_gate(id) {
        return true;
    }
    is_fence_solid(id)
}

fn wall(world: &World, x: i32, y: i32, z: i32, put: &mut impl FnMut([f64; 6])) {
    let n = wall_connects(world, x, y, z - 1);
    let s = wall_connects(world, x, y, z + 1);
    let w = wall_connects(world, x - 1, y, z);
    let e = wall_connects(world, x + 1, y, z);
    let (mut f, mut f1, mut f2, mut f3) = (0.25, 0.75, 0.25, 0.75);
    if n {
        f2 = 0.0;
    }
    if s {
        f3 = 1.0;
    }
    if w {
        f = 0.0;
    }
    if e {
        f1 = 1.0;
    }
    if n && s && !w && !e {
        f = 0.3125;
        f1 = 0.6875;
    } else if !n && !s && w && e {
        f2 = 0.3125;
        f3 = 0.6875;
    }
    put([f, 0.0, f2, f1, 1.5, f3]);
}

fn pane_connects(world: &World, x: i32, y: i32, z: i32) -> bool {
    let id = world.block(x, y, z).id();
    is_opaque_cube(id) || matches!(id, 101 | 102 | 160 | 20 | 95)
}

fn pane(world: &World, x: i32, y: i32, z: i32, put: &mut impl FnMut([f64; 6])) {
    let n = pane_connects(world, x, y, z - 1);
    let s = pane_connects(world, x, y, z + 1);
    let w = pane_connects(world, x - 1, y, z);
    let e = pane_connects(world, x + 1, y, z);
    let any = w || e || n || s;
    if (!w || !e) && any {
        if w {
            put([0.0, 0.0, 0.4375, 0.5, 1.0, 0.5625]);
        } else if e {
            put([0.5, 0.0, 0.4375, 1.0, 1.0, 0.5625]);
        }
    } else {
        put([0.0, 0.0, 0.4375, 1.0, 1.0, 0.5625]);
    }
    if (!n || !s) && any {
        if n {
            put([0.4375, 0.0, 0.0, 0.5625, 1.0, 0.5]);
        } else if s {
            put([0.4375, 0.0, 0.5, 0.5625, 1.0, 1.0]);
        }
    } else {
        put([0.4375, 0.0, 0.0, 0.5625, 1.0, 1.0]);
    }
}

const EAST: u8 = 0;
const WEST: u8 = 1;
const SOUTH: u8 = 2;
const NORTH: u8 = 3;

fn stair_at(world: &World, x: i32, y: i32, z: i32) -> Option<(u8, bool)> {
    let s = world.block(x, y, z);
    (kind(s.id()) == Kind::Stairs).then(|| (s.meta() & 3, s.meta() & 4 != 0))
}

fn stairs(world: &World, x: i32, y: i32, z: i32, meta: u8, put: &mut impl FnMut([f64; 6])) {
    let top = meta & 4 != 0;
    let facing = meta & 3;
    if top {
        put([0.0, 0.5, 0.0, 1.0, 1.0, 1.0]);
    } else {
        put([0.0, 0.0, 0.0, 1.0, 0.5, 1.0]);
    }
    let neighbour = |dx: i32, dz: i32| {
        stair_at(world, x + dx, y, z + dz)
            .filter(|(_, t)| *t == top)
            .map(|(f, _)| f)
    };
    let same = |dx: i32, dz: i32| stair_at(world, x + dx, y, z + dz) == Some((facing, top));
    let (f, f1) = if top { (0.0, 0.5) } else { (0.5, 1.0) };
    let (mut f2, mut f3, mut f4, mut f5) = (0.0, 1.0, 0.0, 0.5);
    let mut plain = true;
    match facing {
        EAST | WEST => {
            let dx = if facing == EAST { 1 } else { -1 };
            if facing == EAST {
                f2 = 0.5;
            } else {
                f3 = 0.5;
            }
            f5 = 1.0;
            match neighbour(dx, 0) {
                Some(NORTH) if !same(0, 1) => {
                    f5 = 0.5;
                    plain = false;
                }
                Some(SOUTH) if !same(0, -1) => {
                    f4 = 0.5;
                    plain = false;
                }
                _ => {}
            }
        }
        _ => {
            let dz = if facing == SOUTH { 1 } else { -1 };
            if facing == SOUTH {
                f4 = 0.5;
                f5 = 1.0;
            }
            match neighbour(0, dz) {
                Some(WEST) if !same(1, 0) => {
                    f3 = 0.5;
                    plain = false;
                }
                Some(EAST) if !same(-1, 0) => {
                    f2 = 0.5;
                    plain = false;
                }
                _ => {}
            }
        }
    }
    put([f2, f, f4, f3, f1, f5]);
    if !plain {
        return;
    }
    let (mut g2, mut g3, mut g4, mut g5) = (0.0, 0.5, 0.5, 1.0);
    let mut extra = false;
    match facing {
        EAST | WEST => {
            let dx = if facing == EAST { -1 } else { 1 };
            if let Some(n) = neighbour(dx, 0) {
                if facing == WEST {
                    g2 = 0.5;
                    g3 = 1.0;
                }
                match n {
                    NORTH if !same(0, -1) => {
                        g4 = 0.0;
                        g5 = 0.5;
                        extra = true;
                    }
                    SOUTH if !same(0, 1) => {
                        g4 = 0.5;
                        g5 = 1.0;
                        extra = true;
                    }
                    _ => {}
                }
            }
        }
        _ => {
            let dz = if facing == SOUTH { -1 } else { 1 };
            if let Some(n) = neighbour(0, dz) {
                if facing == SOUTH {
                    g4 = 0.0;
                    g5 = 0.5;
                }
                match n {
                    WEST if !same(-1, 0) => extra = true,
                    EAST if !same(1, 0) => {
                        g2 = 0.5;
                        g3 = 1.0;
                        extra = true;
                    }
                    _ => {}
                }
            }
        }
    }
    if extra {
        put([g2, f, g4, g3, f1, g5]);
    }
}

fn stair_ray_boxes(meta: u8, put: &mut impl FnMut([f64; 6])) {
    let facing = meta & 3;
    let base_y = usize::from(meta & 4 != 0);
    for y in 0..2 {
        for z in 0..2 {
            for x in 0..2 {
                let step = match facing {
                    EAST => x == 1,
                    WEST => x == 0,
                    SOUTH => z == 1,
                    _ => z == 0,
                };
                if y == base_y || step {
                    let [x, y, z] = [x, y, z].map(|axis| axis as f64 * 0.5);
                    put([x, y, z, x + 0.5, y + 0.5, z + 0.5]);
                }
            }
        }
    }
}
const BUSH: u8 = 1;
const SMALL: u8 = 2;
const TORCH: u8 = 3;
const FULL_OUTLINE: u8 = 4;
const BUTTON: u8 = 5;
const BREWING_STAND: u8 = 6;
const LEVER: u8 = 7;
const CAKE: u8 = 8;
const RAIL: u8 = 9;
const VINE: u8 = 10;
const STANDING_SIGN: u8 = 11;
const WALL_SIGN: u8 = 12;
const CROP: u8 = 13;
const STEM: u8 = 14;
const SUGAR_CANE: u8 = 15;
const MUSHROOM: u8 = 16;
const FLAT: u8 = 17;
const PLATE: u8 = 18;
const TRIPWIRE_HOOK: u8 = 19;
const PORTAL: u8 = 20;
const STANDING_BANNER: u8 = 21;
const WALL_BANNER: u8 = 22;

const fn build_outline() -> [u8; 256] {
    let mut t = [0u8; 256];
    t[6] = BUSH;
    t[31] = BUSH;
    t[32] = BUSH;
    t[37] = SMALL;
    t[38] = SMALL;
    t[50] = TORCH;
    t[75] = TORCH;
    t[76] = TORCH;
    t[90] = PORTAL;
    t[176] = STANDING_BANNER;
    t[177] = WALL_BANNER;
    t[30] = FULL_OUTLINE;
    t[175] = FULL_OUTLINE;
    t[77] = BUTTON;
    t[143] = BUTTON;
    t[117] = BREWING_STAND;
    t[69] = LEVER;
    t[92] = CAKE;
    t[27] = RAIL;
    t[28] = RAIL;
    t[66] = RAIL;
    t[157] = RAIL;
    t[106] = VINE;
    t[63] = STANDING_SIGN;
    t[68] = WALL_SIGN;
    t[59] = CROP;
    t[115] = CROP;
    t[141] = CROP;
    t[142] = CROP;
    t[104] = STEM;
    t[105] = STEM;
    t[83] = SUGAR_CANE;
    t[39] = MUSHROOM;
    t[40] = MUSHROOM;
    t[51] = FULL_OUTLINE;
    t[55] = FLAT;
    t[119] = FLAT;
    t[111] = FLAT;
    t[132] = FLAT;
    t[70] = PLATE;
    t[72] = PLATE;
    t[147] = PLATE;
    t[148] = PLATE;
    t[131] = TRIPWIRE_HOOK;
    t
}

fn lever_box(meta: u8) -> [f32; 6] {
    let (lo, hi) = (0.25, 0.75);
    match meta & 7 {
        0 | 7 => [lo, 0.4, lo, hi, 1.0, hi],
        1 => [0.0, 0.2, 0.3125, 0.375, 0.8, 0.6875],
        2 => [0.625, 0.2, 0.3125, 1.0, 0.8, 0.6875],
        3 => [0.3125, 0.2, 0.0, 0.6875, 0.8, 0.375],
        4 => [0.3125, 0.2, 0.625, 0.6875, 0.8, 1.0],
        _ => [lo, 0.0, lo, hi, 0.6, hi],
    }
}

fn button_box(meta: u8) -> [f64; 6] {
    let depth = if meta & 8 != 0 { 0.0625 } else { 0.125 };
    let (lo, hi, low, high) = (0.3125, 0.6875, 0.375, 0.625);
    match meta & 7 {
        0 => [lo, 1.0 - depth, low, hi, 1.0, high],
        1 => [0.0, low, lo, depth, high, hi],
        2 => [1.0 - depth, low, lo, 1.0, high, hi],
        3 => [lo, low, 0.0, hi, high, depth],
        4 => [lo, low, 1.0 - depth, hi, high, 1.0],
        _ => [lo, 0.0, low, hi, depth, high],
    }
}

fn tripwire_hook_box(meta: u8) -> [f32; 6] {
    let (lo, hi, low, high) = (0.3125, 0.6875, 0.2, 0.8);
    match meta & 3 {
        0 => [lo, low, 0.0, hi, high, 0.375],
        1 => [0.625, low, lo, 1.0, high, hi],
        2 => [lo, low, 0.625, hi, high, 1.0],
        _ => [0.0, low, lo, 0.375, high, hi],
    }
}

static OUTLINE: [u8; 256] = build_outline();

fn single(b: [f32; 6]) -> [f64; 6] {
    b.map(f64::from)
}

pub fn selection_boxes(
    world: &World,
    x: i32,
    y: i32,
    z: i32,
    state: BlockState,
    for_ray: bool,
    out: &mut Vec<Aabb>,
) -> bool {
    let id = state.id();
    let meta = state.meta();
    let mut put = |b: [f64; 6]| {
        out.push(Aabb {
            min_x: f64::from(x) + b[0],
            min_y: f64::from(y) + b[1],
            min_z: f64::from(z) + b[2],
            max_x: f64::from(x) + b[3],
            max_y: f64::from(y) + b[4],
            max_z: f64::from(z) + b[5],
        });
    };
    if for_ray && kind(id) == Kind::Cactus {
        put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        return true;
    }
    match OUTLINE.get(usize::from(id)).copied().unwrap_or(0) {
        BUSH => {
            let f = 0.4f32;
            put(single([0.5 - f, 0.0, 0.5 - f, 0.5 + f, f * 2.0, 0.5 + f]));
            return true;
        }
        SMALL => {
            let f = 0.2f32;
            put(single([0.5 - f, 0.0, 0.5 - f, 0.5 + f, f * 3.0, 0.5 + f]));
            return true;
        }
        TORCH => {
            let bounds = match meta {
                1 => [0.0, 0.2, 0.35, 0.3, 0.8, 0.65],
                2 => [0.7, 0.2, 0.35, 1.0, 0.8, 0.65],
                3 => [0.35, 0.2, 0.0, 0.65, 0.8, 0.3],
                4 => [0.35, 0.2, 0.7, 0.65, 0.8, 1.0],
                _ => [0.4, 0.0, 0.4, 0.6, 0.6, 0.6],
            };
            put(single(bounds));
            return true;
        }
        FULL_OUTLINE => {
            put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            return true;
        }
        BUTTON => {
            put(button_box(meta));
            return true;
        }
        LEVER => {
            put(single(lever_box(meta)));
            return true;
        }
        TRIPWIRE_HOOK => {
            put(single(tripwire_hook_box(meta)));
            return true;
        }
        CAKE => {
            let min = f64::from(f32::from(1 + (meta & 7) * 2) / 16.0f32);
            put([min, 0.0, 0.0625, 0.9375, 0.5, 0.9375]);
            return true;
        }
        BREWING_STAND => {
            put([0.0, 0.0, 0.0, 1.0, 0.125, 1.0]);
            return true;
        }
        RAIL => {
            let shape = if id == 66 { meta } else { meta & 7 };
            let height = if (2..=5).contains(&shape) {
                0.625
            } else {
                0.125
            };
            put([0.0, 0.0, 0.0, 1.0, height, 1.0]);
            return true;
        }
        VINE => {
            match meta {
                0 if is_opaque_cube(world.block(x, y + 1, z).id()) => {
                    put([0.0, 0.9375, 0.0, 1.0, 1.0, 1.0]);
                }
                0 if for_ray => {}
                1 => put([0.0, 0.0, 0.9375, 1.0, 1.0, 1.0]),
                2 => put([0.0, 0.0, 0.0, 0.0625, 1.0, 1.0]),
                4 => put([0.0, 0.0, 0.0, 1.0, 1.0, 0.0625]),
                8 => put([0.9375, 0.0, 0.0, 1.0, 1.0, 1.0]),
                _ => put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            }
            return true;
        }
        STANDING_SIGN => {
            put([0.25, 0.0, 0.25, 0.75, 1.0, 0.75]);
            return true;
        }
        WALL_SIGN => {
            let bounds = match meta {
                2 => [0.0, 0.28125, 0.875, 1.0, 0.78125, 1.0],
                3 => [0.0, 0.28125, 0.0, 1.0, 0.78125, 0.125],
                4 => [0.875, 0.28125, 0.0, 1.0, 0.78125, 1.0],
                _ => [0.0, 0.28125, 0.0, 0.125, 0.78125, 1.0],
            };
            put(bounds);
            return true;
        }
        CROP => {
            put([0.0, 0.0, 0.0, 1.0, 0.25, 1.0]);
            return true;
        }
        STEM => {
            let height = f64::from((meta & 7) + 1) * 0.125;
            put([0.375, 0.0, 0.375, 0.625, height, 0.625]);
            return true;
        }
        MUSHROOM => {
            let f = 0.2f32;
            put(single([0.5 - f, 0.0, 0.5 - f, 0.5 + f, f * 2.0, 0.5 + f]));
            return true;
        }
        FLAT => {
            let height = match id {
                111 => 0.015625,
                132 if meta & 2 == 0 => 0.09375,
                132 => 0.15625,
                _ => 0.0625,
            };
            put([0.0, 0.0, 0.0, 1.0, height, 1.0]);
            return true;
        }
        PLATE => {
            let height = if meta > 0 { 0.03125 } else { 0.0625 };
            put([0.0625, 0.0, 0.0625, 0.9375, height, 0.9375]);
            return true;
        }
        SUGAR_CANE => {
            put([0.125, 0.0, 0.125, 0.875, 1.0, 0.875]);
            return true;
        }
        PORTAL => {
            if meta & 3 == 2 {
                put([0.375, 0.0, 0.0, 0.625, 1.0, 1.0]);
            } else {
                put([0.0, 0.0, 0.375, 1.0, 1.0, 0.625]);
            }
            return true;
        }
        STANDING_BANNER => {
            put([0.25, 0.0, 0.25, 0.75, 1.0, 0.75]);
            return true;
        }
        WALL_BANNER => {
            let bounds = match meta {
                3 => [0.0, 0.0, 0.0, 1.0, 0.78125, 0.125],
                4 => [0.875, 0.0, 0.0, 1.0, 0.78125, 1.0],
                5 => [0.0, 0.0, 0.0, 0.125, 0.78125, 1.0],
                _ => [0.0, 0.0, 0.875, 1.0, 0.78125, 1.0],
            };
            put(bounds);
            return true;
        }
        _ => {}
    }
    match kind(id) {
        Kind::Stairs if for_ray => stair_ray_boxes(meta, &mut put),
        Kind::Stairs => put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        Kind::Full => put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        Kind::Farmland => put([0.0, 0.0, 0.0, 1.0, 0.9375, 1.0]),
        Kind::SoulSand | Kind::Cauldron | Kind::EndPortalFrame => {
            put([0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
        }
        Kind::Slab => {
            if meta & 8 != 0 {
                put([0.0, 0.5, 0.0, 1.0, 1.0, 1.0]);
            } else {
                put([0.0, 0.0, 0.0, 1.0, 0.5, 1.0]);
            }
        }
        Kind::SnowLayer => {
            let height = f64::from((meta & 7) + 1) * 0.125;
            put([0.0, 0.0, 0.0, 1.0, height, 1.0]);
        }
        Kind::Fence => {
            let n = fence_connects(world, x, y, z - 1, id);
            let s = fence_connects(world, x, y, z + 1, id);
            let w = fence_connects(world, x - 1, y, z, id);
            let e = fence_connects(world, x + 1, y, z, id);
            put([
                if w { 0.0 } else { 0.375 },
                0.0,
                if n { 0.0 } else { 0.375 },
                if e { 1.0 } else { 0.625 },
                1.0,
                if s { 1.0 } else { 0.625 },
            ]);
        }
        Kind::FenceGate => {
            if meta & 1 == 0 {
                put([0.0, 0.0, 0.375, 1.0, 1.0, 0.625]);
            } else {
                put([0.375, 0.0, 0.0, 0.625, 1.0, 1.0]);
            }
        }
        Kind::Wall => {
            let n = wall_connects(world, x, y, z - 1);
            let s = wall_connects(world, x, y, z + 1);
            let w = wall_connects(world, x - 1, y, z);
            let e = wall_connects(world, x + 1, y, z);
            let (mut a, mut b, mut c, mut d, mut top) = (0.25, 0.75, 0.25, 0.75, 1.0);
            if n {
                c = 0.0;
            }
            if s {
                d = 1.0;
            }
            if w {
                a = 0.0;
            }
            if e {
                b = 1.0;
            }
            if n && s && !w && !e {
                top = 0.8125;
                a = 0.3125;
                b = 0.6875;
            } else if !n && !s && w && e {
                top = 0.8125;
                c = 0.3125;
                d = 0.6875;
            }
            put([a, 0.0, c, b, top, d]);
        }
        Kind::Pane => {
            let n = pane_connects(world, x, y, z - 1);
            let s = pane_connects(world, x, y, z + 1);
            let w = pane_connects(world, x - 1, y, z);
            let e = pane_connects(world, x + 1, y, z);
            let any = w || e || n || s;
            let (mut a, mut b, mut c, mut d) = (0.4375, 0.5625, 0.4375, 0.5625);
            if (!w || !e) && any {
                if w {
                    a = 0.0;
                } else if e {
                    b = 1.0;
                }
            } else {
                a = 0.0;
                b = 1.0;
            }
            if (!n || !s) && any {
                if n {
                    c = 0.0;
                } else if s {
                    d = 1.0;
                }
            } else {
                c = 0.0;
                d = 1.0;
            }
            put([a, 0.0, c, b, 1.0, d]);
        }
        _ => return false,
    }
    true
}
