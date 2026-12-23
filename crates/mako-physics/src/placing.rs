use mako_world::{BlockState, ItemStack, World};

use crate::aabb::Aabb;
use crate::activate::horizontal_facing;
use crate::shapes::{Kind, blocks_movement, collision_boxes, is_opaque_cube, kind};

const AIR: u16 = 0;
const FLOWING_WATER: u16 = 8;
const LAVA: u16 = 11;
const FIRE: u16 = 51;
const SNOW_LAYER: u16 = 78;
const TALL_GRASS: u16 = 31;
const DEAD_BUSH: u16 = 32;
const VINE: u16 = 106;
const GLASS: u16 = 20;
const STAINED_GLASS: u16 = 95;
const GLOWSTONE: u16 = 89;
const TNT: u16 = 46;
const SPAWNER: u16 = 52;
const SLIME_BLOCK: u16 = 165;
const BARRIER: u16 = 166;
const SEA_LANTERN: u16 = 169;
const HOPPER: u16 = 154;
const REDSTONE_WIRE: u16 = 55;
const FARMLAND: u16 = 60;
const SOUL_SAND: u16 = 88;
const SUGAR_CANE: u16 = 83;
const FLOWER_POT: u16 = 140;
const WORLD_TOP: i32 = 256;
const FLINT_AND_STEEL: u16 = 259;
const FLINT_AND_STEEL_DURABILITY: i16 = 64;
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const FACE_OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const HORIZONTAL_OFFSETS: [[i32; 2]; 4] = [[0, 1], [-1, 0], [0, -1], [1, 0]];
const OPPOSITE_FACING_META: [u8; 4] = [2, 5, 3, 4];
const STAIR_META: [u8; 4] = [2, 1, 3, 0];
const SIDE_FACES: [u8; 4] = [2, 5, 3, 4];
const STAIRS: &[u16] = &[
    53, 67, 108, 109, 114, 128, 134, 135, 136, 156, 163, 164, 180,
];
const DOOR_ITEMS: &[(u16, u16)] = &[
    (324, 64),
    (330, 71),
    (427, 193),
    (428, 194),
    (429, 195),
    (430, 196),
    (431, 197),
];
const SEED_ITEMS: &[(u16, u16, u16)] = &[
    (295, 59, FARMLAND),
    (361, 104, FARMLAND),
    (362, 105, FARMLAND),
    (391, 141, FARMLAND),
    (392, 142, FARMLAND),
    (372, 115, SOUL_SAND),
];
const REED_ITEMS: &[(u16, u16)] = &[
    (338, SUGAR_CANE),
    (354, 92),
    (356, 93),
    (379, 117),
    (380, 118),
    (390, 140),
    (404, 149),
    (287, 132),
];
const MINECARTS: &[u16] = &[328, 342, 343, 407, 408];
const RAILS: &[u16] = &[27, 28, 66, 157];
const FENCES: &[u16] = &[85, 113, 188, 189, 190, 191, 192];
const RECORDS: std::ops::RangeInclusive<u16> = 2256..=2267;
const HOES: std::ops::RangeInclusive<u16> = 290..=294;
const PAINTING: u16 = 321;
const ITEM_FRAME: u16 = 389;
const ARMOR_STAND: u16 = 416;
const BANNER: u16 = 425;
const LEAD: u16 = 420;
const FIRE_CHARGE: u16 = 385;
const ENDER_EYE: u16 = 381;
const DYE: u16 = 351;
const BONE_MEAL: i16 = 15;
const COCOA_BEANS: i16 = 3;
const JUKEBOX: u16 = 84;
const END_PORTAL_FRAME: u16 = 120;
const CACTUS: u16 = 81;
const DOUBLE_PLANT: u16 = 175;
const DOUBLE_PLANT_UPPER: u8 = 10;
const SNOW_MAX_META: u8 = 7;
const HUGE_MUSHROOM_ALL_OVER: u8 = 14;
const MUSHROOM_MAX_LIGHT: u8 = 13;
const SIGN: u16 = 323;
const BED: u16 = 355;
const SKULL: u16 = 397;
const SPAWN_EGG: u16 = 383;

type Cell = ([i32; 3], BlockState);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    Refused,
    Declined,
    Swing,
    Assumed,
    Placed { first: Cell, second: Option<Cell> },
    Ignite { at: [i32; 3] },
    Spent,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    pub eye: [f64; 3],
    pub yaw: f32,
    pub cursor: [f32; 3],
    pub adventure: bool,
}

pub(crate) fn is_block_item(item: u16) -> bool {
    item != AIR && item < 256
}

pub(crate) fn flint_durability() -> i16 {
    FLINT_AND_STEEL_DURABILITY
}

fn is_replaceable(state: BlockState) -> bool {
    match state.id() {
        AIR | FLOWING_WATER..=LAVA | TALL_GRASS | DEAD_BUSH | VINE | FIRE => true,
        SNOW_LAYER => state.meta() == 0,
        _ => false,
    }
}

fn is_replaceable_material(state: BlockState) -> bool {
    state.id() == SNOW_LAYER || is_replaceable(state)
}

fn has_meta_zero(item: u16) -> bool {
    matches!(
        item,
        25 | 30
            | 46
            | 52
            | 58
            | 70
            | 72
            | 79
            | 84
            | 88
            | 101
            | 102
            | 103
            | 110
            | 116
            | 122
            | 123
            | 129
            | 137
            | 138
            | 147
            | 148
            | 151
            | 152
            | 153
            | 165
            | 169
    ) || FENCES.contains(&item)
        || RAILS.contains(&item)
}

fn has_damage_meta(item: u16) -> bool {
    matches!(item, 97 | 139 | 160 | 168 | 171 | 179)
}

fn is_plain_cube(item: u16) -> bool {
    matches!(
        item,
        1..=5
            | 7
            | 12..=16
            | 19..=22
            | 24
            | 35
            | 41
            | 42
            | 45
            | 47..=49
            | 56
            | 57
            | 73
            | 80
            | 82
            | 87
            | 89
            | 95
            | 98
            | 112
            | 121
            | 133
            | 159
            | 172..=174
    )
}

fn step(at: [i32; 3], face: u8) -> [i32; 3] {
    let offset = FACE_OFFSETS[usize::from(face.min(5))];
    [at[0] + offset[0], at[1] + offset[1], at[2] + offset[2]]
}

fn behind(at: [i32; 3], face: u8) -> [i32; 3] {
    step(at, face ^ 1)
}

fn up(at: [i32; 3]) -> [i32; 3] {
    step(at, FACE_UP)
}

fn down(at: [i32; 3]) -> [i32; 3] {
    step(at, FACE_DOWN)
}

fn block_at(world: &World, at: [i32; 3]) -> BlockState {
    world.block(at[0], at[1], at[2])
}

fn is_normal_cube(world: &World, at: [i32; 3]) -> bool {
    is_opaque_cube(block_at(world, at).id())
}

pub fn has_solid_top(world: &World, at: [i32; 3]) -> bool {
    let state = block_at(world, at);
    let id = state.id();
    (is_opaque_cube(id) && !matches!(id, TNT | GLOWSTONE | SEA_LANTERN))
        || matches!(id, SPAWNER | END_PORTAL_FRAME | SLIME_BLOCK | BARRIER)
        || (kind(id) == Kind::Slab && state.meta() & 8 != 0)
        || (kind(id) == Kind::Stairs && state.meta() & 4 != 0)
        || id == HOPPER
        || (id == SNOW_LAYER && state.meta() == 6)
}

fn is_solid_material(world: &World, at: [i32; 3]) -> bool {
    let id = block_at(world, at).id();
    id != AIR && blocks_movement(id)
}

fn torch_support(world: &World, at: [i32; 3], face: u8) -> bool {
    match face {
        FACE_UP => {
            let below = down(at);
            let id = block_at(world, below).id();
            has_solid_top(world, below)
                || matches!(kind(id), Kind::Fence | Kind::Wall)
                || id == GLASS
                || id == STAINED_GLASS
        }
        2..=5 => is_normal_cube(world, behind(at, face)),
        _ => false,
    }
}

fn torch_any_support(world: &World, at: [i32; 3]) -> bool {
    (1..6).any(|face| torch_support(world, at, face))
}

fn bush_soil(item: u16, soil: BlockState) -> bool {
    match item {
        6 | 31 | 37 | 38 | DOUBLE_PLANT => matches!(soil.id(), 2 | 3 | FARMLAND),
        32 => matches!(soil.id(), 3 | 12 | 159 | 172),
        111 => soil.id() == 9,
        _ => false,
    }
}

fn mushroom_can_stay(world: &World, at: [i32; 3]) -> bool {
    let soil = block_at(world, down(at));
    if soil.id() == 110 || (soil.id() == 3 && soil.meta() == 2) {
        return true;
    }
    let light = world
        .sky_light_at(at[0], at[1], at[2])
        .max(world.block_light_at(at[0], at[1], at[2]));
    light < MUSHROOM_MAX_LIGHT && is_opaque_cube(soil.id())
}

fn cactus_can_stay(world: &World, at: [i32; 3]) -> bool {
    let free = HORIZONTAL_OFFSETS
        .iter()
        .all(|[dx, dz]| !is_solid_material(world, [at[0] + dx, at[1], at[2] + dz]));
    free && matches!(block_at(world, down(at)).id(), CACTUS | 12)
}

fn snow_support(world: &World, at: [i32; 3]) -> bool {
    let below = block_at(world, down(at));
    match below.id() {
        79 | 174 => false,
        18 | 161 => true,
        SNOW_LAYER => below.meta() >= 6,
        id => is_opaque_cube(id) && blocks_movement(id),
    }
}

fn vine_support(world: &World, at: [i32; 3], face: u8) -> bool {
    let support = match face {
        FACE_UP => up(at),
        2..=5 => behind(at, face),
        _ => return false,
    };
    let id = block_at(world, support).id();
    kind(id) == Kind::Full && blocks_movement(id)
}

fn vine_meta(face: u8) -> u8 {
    match face {
        2 => 1,
        3 => 4,
        4 => 8,
        5 => 2,
        _ => 0,
    }
}

fn horizontal_index(face: u8) -> u8 {
    match face {
        2 => 2,
        4 => 1,
        5 => 3,
        _ => 0,
    }
}

fn hopper_meta(face: u8) -> u8 {
    match face ^ 1 {
        FACE_UP => FACE_DOWN,
        other => other,
    }
}

fn next_to_cactus(world: &World, at: [i32; 3]) -> bool {
    HORIZONTAL_OFFSETS
        .iter()
        .any(|[dx, dz]| block_at(world, [at[0] + dx, at[1], at[2] + dz]).id() == CACTUS)
}

fn can_grow(world: &World, at: [i32; 3]) -> bool {
    let state = block_at(world, at);
    let meta = state.meta();
    match state.id() {
        59 | 104 | 105 | 141 | 142 => meta < 7,
        2 | 6 | 39 | 40 => true,
        31 => meta != 0,
        127 => meta >> 2 < 2,
        DOUBLE_PLANT => {
            let lower = if meta & 8 != 0 {
                block_at(world, down(at))
            } else {
                state
            };
            lower.id() == DOUBLE_PLANT && !matches!(lower.meta() & 7, 2 | 3)
        }
        _ => false,
    }
}

fn torch_meta(face: u8) -> u8 {
    match face {
        5 => 1,
        4 => 2,
        3 => 3,
        2 => 4,
        _ => 5,
    }
}

fn torch_state(world: &World, item: u16, at: [i32; 3], face: u8) -> BlockState {
    let facing = if torch_support(world, at, face) {
        face
    } else {
        SIDE_FACES
            .iter()
            .copied()
            .find(|&side| is_normal_cube(world, behind(at, side)))
            .unwrap_or(FACE_UP)
    };
    BlockState::new(item, torch_meta(facing))
}

fn ladder_support(world: &World, at: [i32; 3], face: u8) -> bool {
    (2..6).contains(&face) && is_normal_cube(world, behind(at, face))
}

fn ladder_state(world: &World, at: [i32; 3], face: u8) -> BlockState {
    let facing = if ladder_support(world, at, face) {
        face
    } else {
        SIDE_FACES
            .iter()
            .copied()
            .find(|&side| ladder_support(world, at, side))
            .unwrap_or(2)
    };
    BlockState::new(65, facing)
}

fn lever_state(world: &World, at: [i32; 3], face: u8, view: &View) -> BlockState {
    let along_x = horizontal_facing(view.yaw) & 1 == 1;
    let supported = |side: u8| is_normal_cube(world, behind(at, side));
    let facing = if supported(face) {
        face
    } else {
        (0..6).find(|&side| supported(side)).unwrap_or(FACE_DOWN)
    };
    let meta = match facing {
        FACE_DOWN => {
            if along_x {
                0
            } else {
                7
            }
        }
        FACE_UP => {
            if along_x {
                6
            } else {
                5
            }
        }
        5 => 1,
        4 => 2,
        3 => 3,
        _ => 4,
    };
    BlockState::new(69, meta)
}

fn button_state(world: &World, item: u16, at: [i32; 3], face: u8) -> BlockState {
    let facing = if is_normal_cube(world, behind(at, face)) {
        face
    } else {
        FACE_DOWN
    };
    let meta = match facing {
        FACE_DOWN => 0,
        FACE_UP => 5,
        5 => 1,
        4 => 2,
        3 => 3,
        _ => 4,
    };
    BlockState::new(item, meta)
}

fn piston_facing(view: &View, at: [i32; 3]) -> u8 {
    let [x, y, z] = view.eye;
    if (x as f32 - at[0] as f32).abs() < 2.0 && (z as f32 - at[2] as f32).abs() < 2.0 {
        if y - f64::from(at[1]) > 2.0 {
            return 1;
        }
        if f64::from(at[1]) - y > 0.0 {
            return 0;
        }
    }
    OPPOSITE_FACING_META[usize::from(horizontal_facing(view.yaw))]
}

fn axis_meta(face: u8) -> u8 {
    match face {
        0 | 1 => 0,
        2 | 3 => 8,
        _ => 4,
    }
}

fn upper_half(face: u8, cursor_y: f32) -> bool {
    face != FACE_DOWN && (face == FACE_UP || cursor_y <= 0.5)
}

fn chest_neighbours(world: &World, at: [i32; 3], id: u16) -> usize {
    HORIZONTAL_OFFSETS
        .iter()
        .filter(|[dx, dz]| block_at(world, [at[0] + dx, at[1], at[2] + dz]).id() == id)
        .count()
}

fn can_place_chest(world: &World, at: [i32; 3], id: u16) -> bool {
    let neighbours = chest_neighbours(world, at, id);
    if neighbours > 1 {
        return false;
    }
    !HORIZONTAL_OFFSETS.iter().any(|[dx, dz]| {
        let other = [at[0] + dx, at[1], at[2] + dz];
        block_at(world, other).id() == id && chest_neighbours(world, other, id) > 0
    })
}

fn chest_placement(world: &World, at: [i32; 3], id: u16, facing: usize) -> Placement {
    let mut first = BlockState::new(id, OPPOSITE_FACING_META[facing]);
    let mut second = None;
    for (side, [dx, dz]) in HORIZONTAL_OFFSETS.into_iter().enumerate() {
        let neighbour = [at[0] + dx, at[1], at[2] + dz];
        if block_at(world, neighbour).id() == id {
            if side % 2 == facing % 2 {
                first = BlockState::new(id, OPPOSITE_FACING_META[(side + 2) & 3]);
            } else {
                second = Some((neighbour, first));
            }
            break;
        }
    }
    Placement::Placed {
        first: (at, first),
        second,
    }
}

fn can_place_at(world: &World, item: u16, at: [i32; 3], face: u8) -> bool {
    match item {
        50 | 76 => torch_any_support(world, at),
        65 => (2..6).any(|side| ladder_support(world, at, side)),
        54 | 146 => can_place_chest(world, at, item),
        69 | 77 | 143 => is_normal_cube(world, behind(at, face)),
        96 | 167 => {
            let support = block_at(world, behind(at, face));
            (2..6).contains(&face)
                && (is_opaque_cube(support.id())
                    || support.id() == GLOWSTONE
                    || matches!(kind(support.id()), Kind::Slab | Kind::Stairs))
        }
        107 | 183..=187 => is_solid_material(world, down(at)),
        27 | 28 | 66 | 157 => has_solid_top(world, down(at)),
        70 | 72 | 147 | 148 => {
            has_solid_top(world, down(at)) || FENCES.contains(&block_at(world, down(at)).id())
        }
        171 => block_at(world, down(at)).id() != AIR,
        6 | 31 | 32 | 37 | 38 | 111 => bush_soil(item, block_at(world, down(at))),
        DOUBLE_PLANT => {
            bush_soil(item, block_at(world, down(at))) && block_at(world, up(at)).id() == AIR
        }
        39 | 40 => mushroom_can_stay(world, at),
        CACTUS => cactus_can_stay(world, at),
        SNOW_LAYER => snow_support(world, at),
        106 => vine_support(world, at, face),
        131 => (2..6).contains(&face) && is_normal_cube(world, behind(at, face)),
        _ => true,
    }
}

fn placed_state(
    world: &World,
    item: u16,
    damage: i16,
    at: [i32; 3],
    face: u8,
    view: &View,
) -> Option<BlockState> {
    let facing = usize::from(horizontal_facing(view.yaw));
    let meta = (damage & 15) as u8;
    let state = match item {
        17 | 162 => BlockState::new(item, (meta & 3) | axis_meta(face)),
        170 => BlockState::new(item, axis_meta(face)),
        155 => {
            if meta == 2 {
                BlockState::new(item, [2, 2, 4, 4, 3, 3][usize::from(face.min(5))])
            } else {
                BlockState::new(item, meta)
            }
        }
        44 | 126 | 182 => {
            let top = if upper_half(face, view.cursor[1]) {
                0
            } else {
                8
            };
            BlockState::new(item, (meta & 7) | top)
        }
        id if STAIRS.contains(&id) => {
            let half = if upper_half(face, view.cursor[1]) {
                0
            } else {
                4
            };
            BlockState::new(item, STAIR_META[facing] | half)
        }
        50 | 76 => torch_state(world, item, at, face),
        65 => ladder_state(world, at, face),
        61 | 130 => BlockState::new(item, OPPOSITE_FACING_META[facing]),
        23 | 158 | 29 | 33 => BlockState::new(item, piston_facing(view, at)),
        86 | 91 => BlockState::new(item, ((facing + 2) & 3) as u8),
        96 | 167 => {
            let top = if view.cursor[1] > 0.5 { 8 } else { 0 };
            BlockState::new(item, face.saturating_sub(2) | top)
        }
        107 | 183..=187 => BlockState::new(item, facing as u8),
        145 => BlockState::new(item, ((facing + 1) & 3) as u8 | (((damage & 3) as u8) << 2)),
        69 => lever_state(world, at, face, view),
        77 | 143 => button_state(world, item, at, face),
        18 | 161 => BlockState::new(item, (meta & 3) | 4),
        6 => BlockState::new(item, meta & 7),
        31 | 38 => BlockState::new(item, meta),
        32 | 37 | 39 | 40 | 111 | CACTUS | SNOW_LAYER => BlockState::new(item, 0),
        106 => BlockState::new(item, vine_meta(face)),
        131 => BlockState::new(item, horizontal_index(face)),
        99 | 100 => BlockState::new(item, HUGE_MUSHROOM_ALL_OVER),
        END_PORTAL_FRAME => BlockState::new(item, ((facing + 2) & 3) as u8),
        HOPPER => BlockState::new(item, hopper_meta(face)),
        id if has_meta_zero(id) => BlockState::new(id, 0),
        id if has_damage_meta(id) => BlockState::new(id, meta),
        id if is_plain_cube(id) => BlockState::new(id, meta),
        _ => return None,
    };
    Some(state)
}

fn is_blocked(world: &World, at: [i32; 3], id: u16, player_box: &Aabb, blockers: &[Aabb]) -> bool {
    let cell = Aabb::new(
        f64::from(at[0]),
        f64::from(at[1]),
        f64::from(at[2]),
        f64::from(at[0] + 1),
        f64::from(at[1] + 1),
        f64::from(at[2] + 1),
    );
    let mut boxes = Vec::new();
    match kind(id) {
        Kind::Full | Kind::Stairs => boxes.push(cell),
        _ => collision_boxes(
            world,
            at[0],
            at[1],
            at[2],
            BlockState::new(id, 0),
            &cell,
            &mut boxes,
        ),
    }
    boxes
        .iter()
        .any(|bb| bb.intersects(player_box) || blockers.iter().any(|other| bb.intersects(other)))
}

struct Context<'a> {
    world: &'a World,
    stack: &'a ItemStack,
    block: [i32; 3],
    face: u8,
    view: &'a View,
    player_box: &'a Aabb,
    blockers: &'a [Aabb],
}

impl Context<'_> {
    fn clicked(&self) -> BlockState {
        block_at(self.world, self.block)
    }

    fn target(&self) -> ([i32; 3], u8) {
        let clicked = self.clicked();
        if clicked.id() == SNOW_LAYER && clicked.meta() == 0 {
            (self.block, FACE_UP)
        } else if is_replaceable(clicked) {
            (self.block, self.face)
        } else {
            (step(self.block, self.face), self.face)
        }
    }

    fn can_be_placed(&self, at: [i32; 3], face: u8, id: u16) -> bool {
        if is_blocked(self.world, at, id, self.player_box, self.blockers) {
            return false;
        }
        if !is_replaceable_material(block_at(self.world, at)) {
            return false;
        }
        can_place_at(self.world, id, at, face)
    }

    fn block_item(&self) -> Placement {
        let item = self.stack.item;
        if matches!(item, 44 | 126 | 182) {
            return self.slab();
        }
        if item == SNOW_LAYER {
            return self.snow();
        }
        let (at, face) = self.target();
        if !self.can_be_placed(at, face, item) {
            return Placement::Refused;
        }
        if self.view.adventure {
            return Placement::Declined;
        }
        if !(0..WORLD_TOP).contains(&at[1]) {
            return Placement::Swing;
        }
        if matches!(item, 54 | 146) {
            return chest_placement(
                self.world,
                at,
                item,
                usize::from(horizontal_facing(self.view.yaw)),
            );
        }
        if item == DOUBLE_PLANT {
            return Placement::Placed {
                first: (at, BlockState::new(item, (self.stack.damage & 7) as u8)),
                second: Some((up(at), BlockState::new(item, DOUBLE_PLANT_UPPER))),
            };
        }
        match placed_state(self.world, item, self.stack.damage, at, face, self.view) {
            Some(state) => Placement::Placed {
                first: (at, state),
                second: None,
            },
            None => Placement::Assumed,
        }
    }

    fn snow(&self) -> Placement {
        let clicked = self.clicked();
        let (check_at, check_face) = if clicked.id() == SNOW_LAYER {
            (self.block, FACE_UP)
        } else if is_replaceable(clicked) {
            (self.block, self.face)
        } else {
            (step(self.block, self.face), self.face)
        };
        if !self.can_be_placed(check_at, check_face, SNOW_LAYER) {
            return Placement::Refused;
        }
        if self.view.adventure {
            return Placement::Declined;
        }
        let at = if (self.face == FACE_UP && clicked.id() == SNOW_LAYER) || is_replaceable(clicked)
        {
            self.block
        } else {
            step(self.block, self.face)
        };
        let there = block_at(self.world, at);
        if there.id() == SNOW_LAYER && there.meta() < SNOW_MAX_META {
            let meta = there.meta() + 1;
            let layer = Aabb::new(
                f64::from(at[0]),
                f64::from(at[1]),
                f64::from(at[2]),
                f64::from(at[0] + 1),
                f64::from(at[1]) + f64::from(meta) * 0.125,
                f64::from(at[2] + 1),
            );
            if !layer.intersects(self.player_box)
                && !self.blockers.iter().any(|b| layer.intersects(b))
            {
                return Placement::Placed {
                    first: (at, BlockState::new(SNOW_LAYER, meta)),
                    second: None,
                };
            }
        }
        let next = if is_replaceable(there) {
            at
        } else {
            step(at, self.face)
        };
        if !self.can_be_placed(next, self.face, SNOW_LAYER) {
            return Placement::Declined;
        }
        if !(0..WORLD_TOP).contains(&next[1]) {
            return Placement::Swing;
        }
        Placement::Placed {
            first: (next, BlockState::new(SNOW_LAYER, 0)),
            second: None,
        }
    }

    fn slab(&self) -> Placement {
        let item = self.stack.item;
        let variant = (self.stack.damage & 7) as u8;
        let clicked = self.clicked();
        let top = clicked.meta() & 8 != 0;
        let merges_clicked = clicked.id() == item
            && ((self.face == FACE_UP && !top) || (self.face == FACE_DOWN && top));
        let neighbour = step(self.block, self.face);
        let neighbour_state = block_at(self.world, neighbour);
        let can = merges_clicked || neighbour_state.id() == item || {
            let (at, face) = self.target();
            self.can_be_placed(at, face, item)
        };
        if !can {
            return Placement::Refused;
        }
        if self.view.adventure {
            return Placement::Declined;
        }
        let double = if item == 44 {
            43
        } else if item == 182 {
            181
        } else {
            125
        };
        if merges_clicked && clicked.meta() & 7 == variant {
            return self.merge(self.block, double, variant);
        }
        if neighbour_state.id() == item && neighbour_state.meta() & 7 == variant {
            return self.merge(neighbour, double, variant);
        }
        let (at, face) = self.target();
        if !self.can_be_placed(at, face, item) {
            return Placement::Swing;
        }
        if !(0..WORLD_TOP).contains(&at[1]) {
            return Placement::Swing;
        }
        match placed_state(self.world, item, self.stack.damage, at, face, self.view) {
            Some(state) => Placement::Placed {
                first: (at, state),
                second: None,
            },
            None => Placement::Assumed,
        }
    }

    fn merge(&self, at: [i32; 3], double: u16, variant: u8) -> Placement {
        let full = Aabb::new(
            f64::from(at[0]),
            f64::from(at[1]),
            f64::from(at[2]),
            f64::from(at[0] + 1),
            f64::from(at[1] + 1),
            f64::from(at[2] + 1),
        );
        if full.intersects(self.player_box) || self.blockers.iter().any(|b| full.intersects(b)) {
            return Placement::Swing;
        }
        Placement::Placed {
            first: (at, BlockState::new(double, variant)),
            second: None,
        }
    }

    fn door(&self, block_id: u16) -> Placement {
        if self.face != FACE_UP {
            return Placement::Declined;
        }
        let (at, _) = self.target();
        if self.view.adventure
            || at[1] >= WORLD_TOP - 1
            || !has_solid_top(self.world, down(at))
            || !is_replaceable(block_at(self.world, at))
            || !is_replaceable(block_at(self.world, up(at)))
        {
            return Placement::Declined;
        }
        let facing = usize::from(horizontal_facing(self.view.yaw));
        let side = |turn: usize| {
            let [dx, dz] = HORIZONTAL_OFFSETS[(facing + turn) & 3];
            [at[0] + dx, at[1], at[2] + dz]
        };
        let (right, left) = (side(1), side(3));
        let solid = |cell: [i32; 3]| {
            usize::from(is_normal_cube(self.world, cell))
                + usize::from(is_normal_cube(self.world, up(cell)))
        };
        let has_door = |cell: [i32; 3]| {
            block_at(self.world, cell).id() == block_id
                || block_at(self.world, up(cell)).id() == block_id
        };
        let hinge_right = (has_door(left) && !has_door(right)) || solid(right) > solid(left);
        let lower = BlockState::new(block_id, ((facing + 1) & 3) as u8);
        let upper = BlockState::new(block_id, 8 | u8::from(hinge_right));
        Placement::Placed {
            first: (at, lower),
            second: Some((up(at), upper)),
        }
    }

    fn seed(&self, crop: u16, soil: u16) -> Placement {
        let above = up(self.block);
        if self.face != FACE_UP
            || self.view.adventure
            || self.clicked().id() != soil
            || block_at(self.world, above).id() != AIR
        {
            return Placement::Declined;
        }
        Placement::Placed {
            first: (above, BlockState::new(crop, 0)),
            second: None,
        }
    }

    fn dust(&self) -> Placement {
        let (at, _) = self.target();
        if self.view.adventure
            || !is_replaceable(block_at(self.world, at))
            || !(has_solid_top(self.world, down(at))
                || block_at(self.world, down(at)).id() == GLOWSTONE)
        {
            return Placement::Declined;
        }
        Placement::Placed {
            first: (at, BlockState::new(REDSTONE_WIRE, 0)),
            second: None,
        }
    }

    fn ignite(&self) -> Placement {
        if self.view.adventure {
            return Placement::Declined;
        }
        Placement::Ignite {
            at: step(self.block, self.face),
        }
    }

    fn sign(&self) -> Placement {
        let clicked = self.clicked().id();
        let at = step(self.block, self.face);
        if self.face == FACE_DOWN
            || clicked == AIR
            || !blocks_movement(clicked)
            || self.view.adventure
            || !is_replaceable(block_at(self.world, at))
            || next_to_cactus(self.world, at)
        {
            return Placement::Declined;
        }
        Placement::Swing
    }

    fn armor_stand(&self) -> Placement {
        if self.face == FACE_DOWN {
            return Placement::Declined;
        }
        let at = if is_replaceable(self.clicked()) {
            self.block
        } else {
            step(self.block, self.face)
        };
        let free = |cell: [i32; 3]| {
            let state = block_at(self.world, cell);
            state.id() == AIR || is_replaceable(state)
        };
        if self.view.adventure || !free(at) || !free(up(at)) {
            return Placement::Declined;
        }
        let space = Aabb::new(
            f64::from(at[0]),
            f64::from(at[1]),
            f64::from(at[2]),
            f64::from(at[0] + 1),
            f64::from(at[1] + 2),
            f64::from(at[2] + 1),
        );
        if space.intersects(self.player_box) || self.blockers.iter().any(|b| space.intersects(b)) {
            return Placement::Declined;
        }
        Placement::Spent
    }

    fn minecart(&self) -> Placement {
        if RAILS.contains(&self.clicked().id()) {
            Placement::Spent
        } else {
            Placement::Declined
        }
    }

    fn hanging(&self) -> Placement {
        if self.face < 2 || self.view.adventure {
            return Placement::Declined;
        }
        let front_id = block_at(self.world, step(self.block, self.face)).id();
        if is_solid_material(self.world, self.block)
            && (front_id == AIR || !blocks_movement(front_id))
        {
            Placement::Spent
        } else {
            Placement::Swing
        }
    }

    fn hoe(&self) -> Placement {
        let clicked = self.clicked();
        let tillable = clicked.id() == 2 || (clicked.id() == 3 && clicked.meta() < 2);
        if self.view.adventure
            || self.face == FACE_DOWN
            || block_at(self.world, up(self.block)).id() != AIR
            || !tillable
        {
            return Placement::Declined;
        }
        Placement::Swing
    }

    fn dye(&self) -> Placement {
        if self.view.adventure {
            return Placement::Declined;
        }
        match self.stack.damage {
            BONE_MEAL if can_grow(self.world, self.block) => Placement::Swing,
            COCOA_BEANS => self.cocoa(),
            _ => Placement::Declined,
        }
    }

    fn cocoa(&self) -> Placement {
        let clicked = self.clicked();
        if clicked.id() != 17 || clicked.meta() & 3 != 3 || self.face < 2 {
            return Placement::Declined;
        }
        let at = step(self.block, self.face);
        if block_at(self.world, at).id() != AIR {
            return Placement::Swing;
        }
        let meta = horizontal_index(self.face ^ 1);
        Placement::Placed {
            first: (at, BlockState::new(127, meta)),
            second: None,
        }
    }

    fn ender_eye(&self) -> Placement {
        let clicked = self.clicked();
        if !self.view.adventure && clicked.id() == END_PORTAL_FRAME && clicked.meta() & 4 == 0 {
            Placement::Swing
        } else {
            Placement::Declined
        }
    }

    fn record(&self) -> Placement {
        let clicked = self.clicked();
        if clicked.id() == JUKEBOX && clicked.meta() & 1 == 0 {
            Placement::Swing
        } else {
            Placement::Declined
        }
    }

    fn lead(&self) -> Placement {
        if FENCES.contains(&self.clicked().id()) {
            Placement::Swing
        } else {
            Placement::Declined
        }
    }

    fn skull(&self) -> Placement {
        if self.face == FACE_DOWN || self.view.adventure {
            return Placement::Declined;
        }
        let clicked = self.clicked();
        let at = if is_replaceable(clicked) {
            self.block
        } else if blocks_movement(clicked.id()) {
            step(self.block, self.face)
        } else {
            return Placement::Declined;
        };
        if !is_replaceable(block_at(self.world, at)) {
            return Placement::Declined;
        }
        Placement::Swing
    }

    fn reed(&self, block_id: u16) -> Placement {
        if self.view.adventure {
            return Placement::Declined;
        }
        let (at, _) = self.target();
        let below = down(at);
        let supported = match block_id {
            92 => is_solid_material(self.world, below),
            93 | 149 | FLOWER_POT => has_solid_top(self.world, below),
            SUGAR_CANE => {
                let base = block_at(self.world, below).id();
                base == SUGAR_CANE
                    || (matches!(base, 2 | 3 | 12)
                        && HORIZONTAL_OFFSETS.iter().any(|[dx, dz]| {
                            matches!(
                                block_at(self.world, [below[0] + dx, below[1], below[2] + dz]).id(),
                                8 | 9
                            )
                        }))
            }
            _ => true,
        };
        if !(0..WORLD_TOP).contains(&at[1]) {
            return Placement::Swing;
        }
        if !supported
            || is_blocked(self.world, at, block_id, self.player_box, self.blockers)
            || !is_replaceable(block_at(self.world, at))
        {
            return Placement::Declined;
        }
        let facing = usize::from(horizontal_facing(self.view.yaw));
        let meta = match block_id {
            93 | 149 => ((facing + 2) & 3) as u8,
            _ => 0,
        };
        Placement::Placed {
            first: (at, BlockState::new(block_id, meta)),
            second: None,
        }
    }
}

pub(crate) fn place_on_support(
    world: &World,
    stack: &ItemStack,
    block: [i32; 3],
    face: u8,
) -> [i32; 3] {
    let face = face.min(5);
    let item = stack.item;
    if !is_block_item(item) || matches!(item, 44 | 126 | 182 | SNOW_LAYER) {
        return block;
    }
    let clicked = block_at(world, block);
    if clicked.id() == SNOW_LAYER && clicked.meta() == 0 {
        down(block)
    } else if is_replaceable(clicked) {
        step(block, face ^ 1)
    } else {
        block
    }
}

pub(crate) fn place(
    world: &World,
    stack: &ItemStack,
    block: [i32; 3],
    face: u8,
    view: &View,
    player_box: &Aabb,
    blockers: &[Aabb],
) -> Placement {
    if stack.count == 0 {
        return Placement::Declined;
    }
    let context = Context {
        world,
        stack,
        block,
        face: face.min(5),
        view,
        player_box,
        blockers,
    };
    let item = stack.item;
    if is_block_item(item) {
        return context.block_item();
    }
    if let Some(&(_, door)) = DOOR_ITEMS.iter().find(|(id, _)| *id == item) {
        return context.door(door);
    }
    if let Some(&(_, crop, soil)) = SEED_ITEMS.iter().find(|(id, _, _)| *id == item) {
        return context.seed(crop, soil);
    }
    if let Some(&(_, id)) = REED_ITEMS.iter().find(|(reed, _)| *reed == item) {
        return context.reed(id);
    }
    match item {
        REDSTONE_ITEM => context.dust(),
        FLINT_AND_STEEL => context.ignite(),
        SIGN | BANNER => context.sign(),
        SKULL => context.skull(),
        ARMOR_STAND => context.armor_stand(),
        PAINTING | ITEM_FRAME => context.hanging(),
        DYE => context.dye(),
        ENDER_EYE => context.ender_eye(),
        LEAD => context.lead(),
        BED | SPAWN_EGG | FIRE_CHARGE => Placement::Swing,
        id if MINECARTS.contains(&id) => context.minecart(),
        id if HOES.contains(&id) => context.hoe(),
        id if RECORDS.contains(&id) => context.record(),
        _ => Placement::Declined,
    }
}

const REDSTONE_ITEM: u16 = 331;

#[cfg(test)]
mod tests {
    use mako_world::{Column, ColumnPos};

    use super::*;

    const FLOOR: i32 = 60;
    const STONE: u16 = 1;

    fn world() -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        for x in 0..8 {
            for z in 0..8 {
                world.set_block(x, FLOOR, z, BlockState::new(STONE, 0));
            }
        }
        world.set_block(5, FLOOR + 1, 5, BlockState::new(STONE, 0));
        world
    }

    fn view(yaw: f32) -> View {
        View {
            eye: [20.0, 62.0, 20.0],
            yaw,
            cursor: [0.5, 1.0, 0.5],
            adventure: false,
        }
    }

    fn put(
        world: &World,
        item: u16,
        damage: i16,
        block: [i32; 3],
        face: u8,
        v: &View,
    ) -> Placement {
        let stack = ItemStack::new(item, 3, damage);
        let player = Aabb::new(100.0, 70.0, 100.0, 101.0, 72.0, 101.0);
        place(world, &stack, block, face, v, &player, &[])
    }

    fn placed(placement: Placement) -> (Cell, Option<Cell>) {
        match placement {
            Placement::Placed { first, second } => (first, second),
            other => panic!("not placed: {other:?}"),
        }
    }

    fn top() -> [i32; 3] {
        [2, FLOOR, 2]
    }

    fn post() -> [i32; 3] {
        [5, FLOOR + 1, 5]
    }

    #[test]
    fn stairs_face_the_player_and_flip_with_the_cursor() {
        let w = world();
        for (yaw, meta) in [(0.0, 2), (90.0, 1), (180.0, 3), (-90.0, 0)] {
            let (first, _) = placed(put(&w, 53, 0, top(), 1, &view(yaw)));
            assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(53, meta)));
        }
        let mut high = view(0.0);
        high.cursor = [0.5, 0.75, 0.0];
        let (first, _) = placed(put(&w, 53, 0, post(), 4, &high));
        assert_eq!(first.0, [4, FLOOR + 1, 5]);
        assert_eq!(first.1.meta() & 4, 4);
        let (first, _) = placed(put(&w, 53, 0, top(), 0, &view(0.0)));
        assert_eq!(first.1.meta() & 4, 4);
        high.cursor[1] = 0.25;
        let (first, _) = placed(put(&w, 53, 0, post(), 4, &high));
        assert_eq!(first.1.meta() & 4, 0);
    }

    #[test]
    fn slabs_pick_a_half_and_merge_into_double_slabs() {
        let mut w = world();
        let mut v = view(0.0);
        let (first, _) = placed(put(&w, 44, 3, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(44, 3));
        v.cursor[1] = 0.75;
        let (first, _) = placed(put(&w, 44, 3, post(), 4, &v));
        assert_eq!(first, ([4, FLOOR + 1, 5], BlockState::new(44, 3 | 8)));
        w.set_block(2, FLOOR + 1, 2, BlockState::new(44, 3));
        let (first, _) = placed(put(&w, 44, 3, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(43, 3)));
        let (first, _) = placed(put(&w, 44, 4, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first.0, [2, FLOOR + 2, 2]);
        assert_eq!(first.1.id(), 44);
        let (first, _) = placed(put(&w, 126, 1, [2, FLOOR + 1, 2], 4, &v));
        assert_eq!(first.0, [1, FLOOR + 1, 2]);
        w.set_block(1, FLOOR + 1, 2, BlockState::new(126, 1));
        let (first, _) = placed(put(&w, 126, 1, [2, FLOOR + 1, 2], 4, &v));
        assert_eq!(first, ([1, FLOOR + 1, 2], BlockState::new(125, 1)));
    }

    #[test]
    fn logs_follow_the_clicked_face() {
        let w = world();
        let v = view(0.0);
        for (face, meta) in [(1, 2), (0, 2), (2, 10), (3, 10), (4, 6), (5, 6)] {
            let block = if face < 2 { top() } else { post() };
            let (first, _) = placed(put(&w, 17, 2, block, face, &v));
            assert_eq!(first.1, BlockState::new(17, meta), "face {face}");
        }
        let (first, _) = placed(put(&w, 162, 1, post(), 5, &v));
        assert_eq!(first.1, BlockState::new(162, 5));
    }

    #[test]
    fn torches_use_the_side_or_fall_back() {
        let mut w = world();
        let v = view(0.0);
        let (first, _) = placed(put(&w, 50, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(50, 5)));
        w.set_block(3, FLOOR + 1, 2, BlockState::new(STONE, 0));
        let (first, _) = placed(put(&w, 50, 0, [3, FLOOR + 1, 2], 4, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(50, 2)));
        let (first, _) = placed(put(&w, 76, 0, [3, FLOOR + 1, 2], 5, &v));
        assert_eq!(first.1.id(), 76);
        assert_eq!(put(&w, 50, 0, [5, FLOOR + 3, 5], 1, &v), Placement::Refused);
        assert_eq!(put(&w, 50, 0, [5, FLOOR + 3, 5], 2, &v), Placement::Refused);
    }

    #[test]
    fn ladders_need_a_wall_and_face_away_from_it() {
        let mut w = world();
        let v = view(0.0);
        assert_eq!(put(&w, 65, 0, top(), 1, &v), Placement::Refused);
        w.set_block(2, FLOOR + 1, 2, BlockState::new(STONE, 0));
        let (first, _) = placed(put(&w, 65, 0, [2, FLOOR + 1, 2], 3, &v));
        assert_eq!(first, ([2, FLOOR + 1, 3], BlockState::new(65, 3)));
        w.set_block(3, FLOOR + 2, 2, BlockState::new(STONE, 0));
        let (first, _) = placed(put(&w, 65, 0, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first, ([2, FLOOR + 2, 2], BlockState::new(65, 4)));
    }

    #[test]
    fn furnaces_chests_and_pistons_face_the_player() {
        let w = world();
        for (yaw, meta) in [(0.0, 2), (90.0, 5), (180.0, 3), (-90.0, 4)] {
            for item in [61, 54, 146, 130] {
                let (first, _) = placed(put(&w, item, 0, top(), 1, &view(yaw)));
                assert_eq!(first.1, BlockState::new(item, meta));
            }
            let (first, _) = placed(put(&w, 29, 0, top(), 1, &view(yaw)));
            assert_eq!(first.1, BlockState::new(29, meta));
        }
        let mut above = view(0.0);
        above.eye = [2.5, 66.0, 2.5];
        let (first, _) = placed(put(&w, 33, 0, top(), 1, &above));
        assert_eq!(first.1, BlockState::new(33, 1));
        above.eye = [2.5, 55.0, 2.5];
        let (first, _) = placed(put(&w, 23, 0, top(), 1, &above));
        assert_eq!(first.1, BlockState::new(23, 0));
        above.eye = [9.5, 66.0, 2.5];
        let (first, _) = placed(put(&w, 158, 0, top(), 1, &above));
        assert_eq!(first.1, BlockState::new(158, 2));
    }

    #[test]
    fn chests_refuse_a_third_neighbour() {
        let mut w = world();
        let v = view(0.0);
        w.set_block(1, FLOOR + 1, 2, BlockState::new(54, 2));
        let (first, _) = placed(put(&w, 54, 0, top(), 1, &v));
        assert_eq!(first.0, [2, FLOOR + 1, 2]);
        w.set_block(3, FLOOR + 1, 2, BlockState::new(54, 2));
        assert_eq!(put(&w, 54, 0, top(), 1, &v), Placement::Refused);
        let mut w = world();
        w.set_block(1, FLOOR + 1, 2, BlockState::new(54, 2));
        w.set_block(0, FLOOR + 1, 2, BlockState::new(54, 2));
        assert_eq!(put(&w, 54, 0, top(), 1, &v), Placement::Refused);
    }

    #[test]
    fn doors_need_the_top_face_and_pick_a_hinge() {
        let mut w = world();
        let v = view(0.0);
        let (first, second) = placed(put(&w, 324, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(64, 1)));
        assert_eq!(second, Some(([2, FLOOR + 2, 2], BlockState::new(64, 8))));
        assert_eq!(put(&w, 324, 0, top(), 2, &v), Placement::Declined);
        w.set_block(1, FLOOR + 1, 2, BlockState::new(STONE, 0));
        w.set_block(1, FLOOR + 2, 2, BlockState::new(STONE, 0));
        let (_, second) = placed(put(&w, 324, 0, top(), 1, &v));
        assert_eq!(second.map(|s| s.1.meta()), Some(9));
        let (first, _) = placed(put(&w, 330, 0, top(), 1, &view(-90.0)));
        assert_eq!(first.1, BlockState::new(71, 0));
        let (first, _) = placed(put(&w, 431, 0, top(), 1, &view(180.0)));
        assert_eq!(first.1, BlockState::new(197, 3));
        assert_eq!(put(&w, 324, 0, [2, 255, 2], 1, &v), Placement::Declined);
    }

    #[test]
    fn seeds_go_on_their_soil_only() {
        let mut w = world();
        let v = view(0.0);
        assert_eq!(put(&w, 295, 0, top(), 1, &v), Placement::Declined);
        w.set_block(2, FLOOR, 2, BlockState::new(FARMLAND, 7));
        let (first, _) = placed(put(&w, 295, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(59, 0)));
        assert_eq!(put(&w, 295, 0, top(), 2, &v), Placement::Declined);
        assert_eq!(put(&w, 372, 0, top(), 1, &v), Placement::Declined);
        w.set_block(2, FLOOR, 2, BlockState::new(SOUL_SAND, 0));
        let (first, _) = placed(put(&w, 372, 0, top(), 1, &v));
        assert_eq!(first.1.id(), 115);
    }

    #[test]
    fn signs_and_beds_only_swing_on_the_client() {
        let w = world();
        let v = view(0.0);
        assert_eq!(put(&w, 323, 0, top(), 1, &v), Placement::Swing);
        assert_eq!(put(&w, 323, 0, top(), 0, &v), Placement::Declined);
        assert_eq!(put(&w, 355, 0, top(), 2, &v), Placement::Swing);
        assert_eq!(put(&w, 383, 90, top(), 1, &v), Placement::Swing);
        assert_eq!(put(&w, 397, 0, top(), 1, &v), Placement::Swing);
        assert_eq!(put(&w, 397, 0, top(), 0, &v), Placement::Declined);
        let mut blocked = world();
        blocked.set_block(2, FLOOR + 1, 2, BlockState::new(STONE, 0));
        assert_eq!(put(&blocked, 397, 0, top(), 1, &v), Placement::Declined);
    }

    #[test]
    fn flint_and_steel_lights_the_cell_next_to_the_face() {
        let w = world();
        let v = view(0.0);
        assert_eq!(
            put(&w, 259, 0, top(), 1, &v),
            Placement::Ignite {
                at: [2, FLOOR + 1, 2]
            }
        );
        let mut adventure = view(0.0);
        adventure.adventure = true;
        assert_eq!(put(&w, 259, 0, top(), 1, &adventure), Placement::Declined);
    }

    #[test]
    fn redstone_dust_needs_a_solid_top() {
        let w = world();
        let v = view(0.0);
        let (first, _) = placed(put(&w, 331, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(55, 0)));
        assert_eq!(
            put(&w, 331, 0, [2, FLOOR + 5, 2], 1, &v),
            Placement::Declined
        );
    }

    #[test]
    fn reed_items_decline_when_they_cannot_stand() {
        let mut w = world();
        let v = view(180.0);
        let (first, _) = placed(put(&w, 356, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(93, 0)));
        let (first, _) = placed(put(&w, 354, 0, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(92, 0));
        let (first, _) = placed(put(&w, 154, 0, post(), 5, &v));
        assert_eq!(first, ([6, FLOOR + 1, 5], BlockState::new(154, 4)));
        let (first, _) = placed(put(&w, 154, 0, post(), 1, &v));
        assert_eq!(first.1, BlockState::new(154, 0));
        assert_eq!(put(&w, 338, 0, top(), 1, &v), Placement::Declined);
        w.set_block(3, FLOOR, 2, BlockState::new(9, 0));
        w.set_block(2, FLOOR, 2, BlockState::new(12, 0));
        let (first, _) = placed(put(&w, 338, 0, top(), 1, &v));
        assert_eq!(first.1.id(), 83);
    }

    #[test]
    fn entities_block_solid_blocks_but_not_torches() {
        let w = world();
        let v = view(0.0);
        let stack = ItemStack::new(STONE, 3, 0);
        let cell = Aabb::new(2.2, 61.0, 2.2, 2.8, 62.8, 2.8);
        let blocked = place(&w, &stack, top(), 1, &v, &cell, &[]);
        assert_eq!(blocked, Placement::Refused);
        let stack = ItemStack::new(50, 3, 0);
        assert!(matches!(
            place(&w, &stack, top(), 1, &v, &cell, &[]),
            Placement::Placed { .. }
        ));
        let boat = Aabb::new(1.5, 61.0, 1.5, 3.0, 61.6, 3.0);
        let stack = ItemStack::new(STONE, 3, 0);
        assert_eq!(
            place(
                &w,
                &stack,
                top(),
                1,
                &v,
                &Aabb::new(50.0, 70.0, 50.0, 51.0, 72.0, 51.0),
                &[boat]
            ),
            Placement::Refused
        );
    }

    #[test]
    fn adventure_mode_declines_after_the_check() {
        let w = world();
        let mut v = view(0.0);
        v.adventure = true;
        assert_eq!(put(&w, STONE, 0, top(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 44, 0, top(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 50, 0, [5, FLOOR + 3, 5], 1, &v), Placement::Refused);
    }

    #[test]
    fn height_limit_allows_the_swing_without_placing_above_the_world() {
        let mut w = world();
        w.set_block(2, 255, 2, BlockState::new(STONE, 0));
        let v = view(0.0);
        assert_eq!(put(&w, STONE, 0, [2, 255, 2], 1, &v), Placement::Swing);
        assert!(matches!(
            put(&w, STONE, 0, [2, 254, 2], 1, &v),
            Placement::Placed { .. }
        ));
    }

    #[test]
    fn levers_and_buttons_need_a_support_and_pick_the_orientation() {
        let mut w = world();
        let v = view(0.0);
        let (first, _) = placed(put(&w, 69, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(69, 5)));
        let (first, _) = placed(put(&w, 69, 0, top(), 1, &view(90.0)));
        assert_eq!(first.1, BlockState::new(69, 6));
        w.set_block(2, FLOOR + 2, 2, BlockState::new(STONE, 0));
        let (first, _) = placed(put(&w, 69, 0, [2, FLOOR + 2, 2], 0, &view(90.0)));
        assert_eq!(first.1, BlockState::new(69, 0));
        let (first, _) = placed(put(&w, 77, 0, [2, FLOOR + 2, 2], 4, &v));
        assert_eq!(first, ([1, FLOOR + 2, 2], BlockState::new(77, 2)));
        assert_eq!(put(&w, 77, 0, [5, FLOOR + 3, 5], 2, &v), Placement::Refused);
    }

    fn with_floor(id: u16, meta: u8) -> World {
        let mut w = world();
        w.set_block(2, FLOOR, 2, BlockState::new(id, meta));
        w
    }

    #[test]
    fn plants_need_their_soil() {
        let v = view(0.0);
        assert_eq!(put(&world(), 6, 2, top(), 1, &v), Placement::Refused);
        let grass = with_floor(2, 0);
        let (first, _) = placed(put(&grass, 6, 10, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(6, 2)));
        let (first, _) = placed(put(&grass, 38, 3, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(38, 3));
        let (first, _) = placed(put(&grass, 31, 1, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(31, 1));
        assert_eq!(put(&grass, 32, 0, top(), 1, &v), Placement::Refused);
        let sand = with_floor(12, 0);
        let (first, _) = placed(put(&sand, 32, 0, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(32, 0));
        let mut water = world();
        water.set_block(4, FLOOR, 5, BlockState::new(9, 0));
        let (first, _) = placed(put(&water, 111, 0, post(), 4, &v));
        assert_eq!(first, ([4, FLOOR + 1, 5], BlockState::new(111, 0)));
        assert_eq!(put(&grass, 111, 0, top(), 1, &v), Placement::Refused);
    }

    #[test]
    fn mushrooms_stand_on_mycelium_or_podzol_but_not_in_light() {
        let v = view(0.0);
        let (first, _) = placed(put(&with_floor(110, 0), 39, 0, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(39, 0));
        let (first, _) = placed(put(&with_floor(3, 2), 40, 0, top(), 1, &v));
        assert_eq!(first.1, BlockState::new(40, 0));
        let mut lit = world();
        lit.set_has_sky_light(true);
        lit.compute_light();
        assert_eq!(put(&lit, 40, 0, top(), 1, &v), Placement::Refused);
    }

    #[test]
    fn cactus_needs_sand_and_free_sides() {
        let v = view(0.0);
        assert_eq!(put(&world(), 81, 0, top(), 1, &v), Placement::Refused);
        let mut sand = with_floor(12, 0);
        let (first, _) = placed(put(&sand, 81, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(81, 0)));
        sand.set_block(3, FLOOR + 1, 2, BlockState::new(STONE, 0));
        assert_eq!(put(&sand, 81, 0, top(), 1, &v), Placement::Refused);
        sand.set_block(3, FLOOR + 1, 2, BlockState::new(50, 5));
        assert!(matches!(
            put(&sand, 81, 0, top(), 1, &v),
            Placement::Placed { .. }
        ));
    }

    #[test]
    fn double_plants_set_both_halves() {
        let v = view(0.0);
        let mut grass = with_floor(2, 0);
        let (first, second) = placed(put(&grass, 175, 4, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(175, 4)));
        assert_eq!(second, Some(([2, FLOOR + 2, 2], BlockState::new(175, 10))));
        grass.set_block(2, FLOOR + 2, 2, BlockState::new(STONE, 0));
        assert_eq!(put(&grass, 175, 4, top(), 1, &v), Placement::Refused);
    }

    #[test]
    fn snow_layers_stack_and_need_support() {
        let v = view(0.0);
        let (first, _) = placed(put(&world(), 78, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(78, 0)));
        let mut w = world();
        w.set_block(2, FLOOR + 1, 2, BlockState::new(78, 2));
        let (first, _) = placed(put(&w, 78, 0, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(78, 3)));
        let (first, _) = placed(put(&w, 78, 0, [2, FLOOR + 1, 2], 4, &v));
        assert_eq!(first, ([1, FLOOR + 1, 2], BlockState::new(78, 0)));
        w.set_block(3, FLOOR + 1, 2, BlockState::new(STONE, 0));
        let (first, _) = placed(put(&w, 78, 0, [3, FLOOR + 1, 2], 4, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(78, 3)));
        w.set_block(2, FLOOR + 1, 2, BlockState::new(78, 7));
        let (first, _) = placed(put(&w, 78, 0, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first, ([2, FLOOR + 2, 2], BlockState::new(78, 0)));
        assert_eq!(
            put(&with_floor(79, 0), 78, 0, top(), 1, &v),
            Placement::Refused
        );
    }

    #[test]
    fn stone_replaces_a_deep_snow_layer_next_to_the_clicked_face() {
        let mut w = world();
        w.set_block(4, FLOOR + 1, 5, BlockState::new(78, 3));
        let (first, _) = placed(put(&w, STONE, 0, post(), 4, &view(0.0)));
        assert_eq!(first, ([4, FLOOR + 1, 5], BlockState::new(STONE, 0)));
    }

    #[test]
    fn vines_hang_on_the_clicked_side() {
        let v = view(0.0);
        let w = world();
        for (face, at, meta) in [
            (2, [5, FLOOR + 1, 4], 1),
            (3, [5, FLOOR + 1, 6], 4),
            (4, [4, FLOOR + 1, 5], 8),
            (5, [6, FLOOR + 1, 5], 2),
        ] {
            let (first, _) = placed(put(&w, 106, 0, post(), face, &v));
            assert_eq!(first, (at, BlockState::new(106, meta)), "face {face}");
        }
        assert_eq!(put(&w, 106, 0, top(), 1, &v), Placement::Refused);
        assert_eq!(put(&w, 106, 0, top(), 0, &v), Placement::Refused);
    }

    #[test]
    fn connecting_and_flat_blocks_keep_their_item_metadata() {
        let v = view(0.0);
        let w = world();
        for (item, damage, meta) in [
            (85, 0, 0),
            (113, 0, 0),
            (190, 0, 0),
            (101, 0, 0),
            (102, 0, 0),
            (160, 14, 14),
            (139, 1, 1),
            (171, 5, 5),
            (66, 0, 0),
            (27, 0, 0),
            (70, 0, 0),
            (147, 0, 0),
            (58, 5, 0),
            (129, 0, 0),
            (165, 0, 0),
            (168, 2, 2),
            (18, 1, 5),
            (161, 9, 5),
        ] {
            let (first, _) = placed(put(&w, item, damage, top(), 1, &v));
            assert_eq!(first.1, BlockState::new(item, meta), "item {item}");
        }
    }

    #[test]
    fn pressure_plates_stand_on_fences_and_rails_do_not() {
        let v = view(0.0);
        let mut w = world();
        w.set_block(2, FLOOR + 1, 2, BlockState::new(85, 0));
        let (first, _) = placed(put(&w, 72, 0, [2, FLOOR + 1, 2], 1, &v));
        assert_eq!(first, ([2, FLOOR + 2, 2], BlockState::new(72, 0)));
        assert_eq!(put(&w, 66, 0, [2, FLOOR + 1, 2], 1, &v), Placement::Refused);
    }

    #[test]
    fn tripwire_hooks_end_portal_frames_and_hoppers_orient() {
        let w = world();
        let v = view(0.0);
        let (first, _) = placed(put(&w, 131, 0, post(), 4, &v));
        assert_eq!(first, ([4, FLOOR + 1, 5], BlockState::new(131, 1)));
        let (first, _) = placed(put(&w, 131, 0, post(), 3, &v));
        assert_eq!(first.1, BlockState::new(131, 0));
        assert_eq!(put(&w, 131, 0, top(), 1, &v), Placement::Refused);
        for (yaw, meta) in [(0.0, 2), (90.0, 3), (180.0, 0), (-90.0, 1)] {
            let (first, _) = placed(put(&w, 120, 0, top(), 1, &view(yaw)));
            assert_eq!(first.1, BlockState::new(120, meta));
        }
        let (first, _) = placed(put(&w, 154, 0, post(), 2, &v));
        assert_eq!(first.1, BlockState::new(154, 3));
        let (first, _) = placed(put(&w, 287, 0, top(), 1, &v));
        assert_eq!(first, ([2, FLOOR + 1, 2], BlockState::new(132, 0)));
        assert_eq!(put(&w, 410, 0, top(), 1, &v), Placement::Declined);
    }

    #[test]
    fn armor_stands_minecarts_and_hanging_items_spend_one() {
        let v = view(0.0);
        let mut w = world();
        assert_eq!(put(&w, 416, 0, top(), 1, &v), Placement::Spent);
        assert_eq!(put(&w, 416, 0, top(), 0, &v), Placement::Declined);
        w.set_block(2, FLOOR + 2, 2, BlockState::new(STONE, 0));
        assert_eq!(put(&w, 416, 0, top(), 1, &v), Placement::Declined);
        w.set_block(3, FLOOR + 1, 3, BlockState::new(66, 0));
        assert_eq!(put(&w, 328, 0, [3, FLOOR + 1, 3], 1, &v), Placement::Spent);
        assert_eq!(put(&w, 342, 0, top(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 389, 0, post(), 4, &v), Placement::Spent);
        assert_eq!(put(&w, 321, 0, post(), 2, &v), Placement::Spent);
        assert_eq!(put(&w, 389, 0, top(), 1, &v), Placement::Declined);
        w.set_block(4, FLOOR + 1, 5, BlockState::new(STONE, 0));
        assert_eq!(put(&w, 389, 0, post(), 4, &v), Placement::Swing);
    }

    #[test]
    fn hoes_bone_meal_and_cocoa_follow_the_clicked_block() {
        let v = view(0.0);
        let grass = with_floor(2, 0);
        assert_eq!(put(&grass, 290, 0, top(), 1, &v), Placement::Swing);
        assert_eq!(put(&grass, 290, 0, top(), 0, &v), Placement::Declined);
        assert_eq!(put(&world(), 290, 0, top(), 1, &v), Placement::Declined);
        assert_eq!(
            put(&with_floor(3, 2), 293, 0, top(), 1, &v),
            Placement::Declined
        );
        let mut w = world();
        w.set_block(2, FLOOR + 1, 2, BlockState::new(59, 3));
        assert_eq!(put(&w, 351, 15, [2, FLOOR + 1, 2], 1, &v), Placement::Swing);
        w.set_block(2, FLOOR + 1, 2, BlockState::new(59, 7));
        assert_eq!(
            put(&w, 351, 15, [2, FLOOR + 1, 2], 1, &v),
            Placement::Declined
        );
        w.set_block(5, FLOOR + 1, 5, BlockState::new(17, 3));
        let (first, _) = placed(put(&w, 351, 3, post(), 2, &v));
        assert_eq!(first, ([5, FLOOR + 1, 4], BlockState::new(127, 0)));
        let (first, _) = placed(put(&w, 351, 3, post(), 5, &v));
        assert_eq!(first, ([6, FLOOR + 1, 5], BlockState::new(127, 1)));
        assert_eq!(put(&w, 351, 3, post(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 351, 1, post(), 2, &v), Placement::Declined);
    }

    #[test]
    fn eyes_records_leads_and_banners_only_swing_where_they_fit() {
        let v = view(0.0);
        let mut w = world();
        w.set_block(2, FLOOR, 2, BlockState::new(120, 2));
        assert_eq!(put(&w, 381, 0, top(), 1, &v), Placement::Swing);
        w.set_block(2, FLOOR, 2, BlockState::new(120, 6));
        assert_eq!(put(&w, 381, 0, top(), 1, &v), Placement::Declined);
        w.set_block(2, FLOOR, 2, BlockState::new(84, 0));
        assert_eq!(put(&w, 2258, 0, top(), 1, &v), Placement::Swing);
        w.set_block(2, FLOOR, 2, BlockState::new(84, 1));
        assert_eq!(put(&w, 2258, 0, top(), 1, &v), Placement::Declined);
        w.set_block(2, FLOOR, 2, BlockState::new(85, 0));
        assert_eq!(put(&w, 420, 0, top(), 1, &v), Placement::Swing);
        assert_eq!(put(&w, 420, 0, post(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 425, 0, post(), 1, &v), Placement::Swing);
        w.set_block(5, FLOOR + 2, 4, BlockState::new(81, 0));
        assert_eq!(put(&w, 425, 0, post(), 1, &v), Placement::Declined);
        assert_eq!(put(&w, 323, 0, post(), 1, &v), Placement::Declined);
    }
}
