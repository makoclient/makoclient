use mako_physics::{Aabb, Kind, blocks_movement, collision_boxes, floor_double, kind};
use mako_world::World;

const GRAVITY: f64 = 0.08;
const DRAG: f64 = 0.98;
const JUMP_SPEED: f64 = 0.42;
const GROUND_FRICTION: f64 = 0.546;
const AIR_FRICTION: f64 = 0.91;
const AIR_CONTROL: f64 = 0.04;
const WATER_FRICTION: f64 = 0.8;
const WATER_GRAVITY: f64 = 0.02;
const WATER_LIFT: f64 = 0.04;
const CLIMB_SPEED: f64 = 0.2;
const GLIDE_FALL: f64 = 0.6;
const SAFE_FALL: f32 = 3.0;
const PROBE_AHEAD: f64 = 0.75;
const SIDE_STEPS: [f64; 4] = [0.8, -0.8, 1.6, -1.6];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub half: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub on_ground: bool,
    pub in_water: bool,
    pub against_wall: bool,
    pub fall: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Drive {
    pub push: [f64; 2],
    pub jump: bool,
    pub climb: bool,
    pub glide: bool,
}

pub fn bounds(pos: [f64; 3], shape: Shape) -> Aabb {
    Aabb::new(
        pos[0] - shape.half,
        pos[1],
        pos[2] - shape.half,
        pos[0] + shape.half,
        pos[1] + shape.height,
        pos[2] + shape.half,
    )
}

fn collect(world: &World, bb: &Aabb, out: &mut Vec<Aabb>) {
    out.clear();
    let (x0, x1) = (floor_double(bb.min_x), floor_double(bb.max_x + 1.0));
    let (y0, y1) = (floor_double(bb.min_y), floor_double(bb.max_y + 1.0));
    let (z0, z1) = (floor_double(bb.min_z), floor_double(bb.max_z + 1.0));
    for x in x0..x1 {
        for z in z0..z1 {
            for y in (y0 - 1)..y1 {
                let state = world.block(x, y, z);
                if !state.is_air() {
                    collision_boxes(world, x, y, z, state, bb, out);
                }
            }
        }
    }
}

pub fn box_is_clear(world: &World, bb: &Aabb, scratch: &mut Vec<Aabb>) -> bool {
    collect(world, bb, scratch);
    scratch.is_empty()
}

pub fn touches_block(world: &World, bb: &Aabb, ids: &[u16]) -> bool {
    let (x0, x1) = (floor_double(bb.min_x), floor_double(bb.max_x));
    let (y0, y1) = (floor_double(bb.min_y), floor_double(bb.max_y));
    let (z0, z1) = (floor_double(bb.min_z), floor_double(bb.max_z));
    (x0..=x1)
        .any(|x| (y0..=y1).any(|y| (z0..=z1).any(|z| ids.contains(&world.block(x, y, z).id()))))
}

pub fn column_loaded(world: &World, x: f64, z: f64) -> bool {
    world
        .column(mako_world::ColumnPos {
            x: floor_double(x) >> 4,
            z: floor_double(z) >> 4,
        })
        .is_some()
}

pub struct Landing {
    pub fall: f32,
}

pub fn step(
    world: &World,
    scratch: &mut Vec<Aabb>,
    shape: Shape,
    body: &mut Body,
    drive: Drive,
) -> Option<Landing> {
    let wet = bounds(body.pos, shape).contract(0.001, 0.4, 0.001);
    body.in_water = touches_block(world, &wet, &[8, 9]);
    let lava = touches_block(world, &wet, &[10, 11]);
    let friction = if body.on_ground {
        GROUND_FRICTION
    } else {
        AIR_FRICTION
    };
    let accel = if body.on_ground {
        1.0 - GROUND_FRICTION
    } else if body.in_water || lava {
        1.0 - WATER_FRICTION
    } else {
        AIR_CONTROL
    };
    body.vel[0] += drive.push[0] * accel;
    body.vel[2] += drive.push[1] * accel;
    if drive.jump && body.on_ground {
        body.vel[1] = JUMP_SPEED;
    }
    if (body.in_water || lava) && (drive.jump || drive.push != [0.0; 2]) {
        body.vel[1] += WATER_LIFT;
    }
    let wanted = body.vel;
    let mut bb = bounds(body.pos, shape);
    collect(
        world,
        &bb.add_coord(wanted[0], wanted[1], wanted[2]),
        scratch,
    );
    let mut moved = wanted;
    for b in scratch.iter() {
        moved[1] = b.calculate_y_offset(&bb, moved[1]);
    }
    bb = bb.offset(0.0, moved[1], 0.0);
    for b in scratch.iter() {
        moved[0] = b.calculate_x_offset(&bb, moved[0]);
    }
    bb = bb.offset(moved[0], 0.0, 0.0);
    for b in scratch.iter() {
        moved[2] = b.calculate_z_offset(&bb, moved[2]);
    }
    bb = bb.offset(0.0, 0.0, moved[2]);
    body.pos = [
        (bb.min_x + bb.max_x) / 2.0,
        bb.min_y,
        (bb.min_z + bb.max_z) / 2.0,
    ];
    let blocked_x = moved[0] != wanted[0];
    let blocked_z = moved[2] != wanted[2];
    body.against_wall = blocked_x || blocked_z;
    let landed = wanted[1] < 0.0 && moved[1] != wanted[1];
    body.on_ground = landed;
    if blocked_x {
        body.vel[0] = 0.0;
    }
    if blocked_z {
        body.vel[2] = 0.0;
    }
    if moved[1] != wanted[1] {
        body.vel[1] = 0.0;
    }
    if moved[1] < 0.0 {
        body.fall -= moved[1] as f32;
    }
    let mut result = None;
    if body.in_water || lava {
        body.fall = 0.0;
        body.vel[1] = body.vel[1] * WATER_FRICTION - WATER_GRAVITY;
        body.vel[0] *= WATER_FRICTION;
        body.vel[2] *= WATER_FRICTION;
    } else {
        if landed {
            if body.fall > SAFE_FALL {
                result = Some(Landing { fall: body.fall });
            }
            body.fall = 0.0;
        }
        body.vel[1] = (body.vel[1] - GRAVITY) * DRAG;
        if drive.glide && body.vel[1] < 0.0 {
            body.vel[1] *= GLIDE_FALL;
            body.fall = 0.0;
        }
        body.vel[0] *= friction;
        body.vel[2] *= friction;
    }
    if drive.climb && body.against_wall {
        body.vel[1] = CLIMB_SPEED;
        body.fall = 0.0;
    }
    result
}

pub fn swim(
    world: &World,
    scratch: &mut Vec<Aabb>,
    shape: Shape,
    body: &mut Body,
    heading: [f64; 3],
) {
    let wet = bounds(body.pos, shape).contract(0.001, 0.4, 0.001);
    body.in_water = touches_block(world, &wet, &[8, 9]);
    if !body.in_water {
        let _ = step(world, scratch, shape, body, Drive::default());
        return;
    }
    let wanted = heading;
    let mut bb = bounds(body.pos, shape);
    collect(
        world,
        &bb.add_coord(wanted[0], wanted[1], wanted[2]),
        scratch,
    );
    let mut moved = wanted;
    for b in scratch.iter() {
        moved[1] = b.calculate_y_offset(&bb, moved[1]);
    }
    bb = bb.offset(0.0, moved[1], 0.0);
    for b in scratch.iter() {
        moved[0] = b.calculate_x_offset(&bb, moved[0]);
    }
    bb = bb.offset(moved[0], 0.0, 0.0);
    for b in scratch.iter() {
        moved[2] = b.calculate_z_offset(&bb, moved[2]);
    }
    bb = bb.offset(0.0, 0.0, moved[2]);
    body.pos = [
        (bb.min_x + bb.max_x) / 2.0,
        bb.min_y,
        (bb.min_z + bb.max_z) / 2.0,
    ];
    body.vel = moved;
    body.on_ground = false;
    body.against_wall = moved[0] != wanted[0] || moved[2] != wanted[2];
    body.fall = 0.0;
}

fn solid(world: &World, x: i32, y: i32, z: i32) -> bool {
    match world.block(x, y, z).id() {
        // Signs, pressure plates and banners stop water, but nobody who walks.
        63 | 68 | 70 | 72 | 147 | 148 | 176 | 177 => false,
        // Repeaters, cocoa, flower pots, skulls and comparators are the other way round.
        93 | 94 | 127 | 140 | 144 | 149 | 150 => true,
        id => blocks_movement(id),
    }
}

fn tall(world: &World, x: i32, y: i32, z: i32) -> bool {
    matches!(
        kind(world.block(x, y, z).id()),
        Kind::Fence | Kind::FenceGate | Kind::Wall
    )
}

fn liquid(world: &World, x: i32, y: i32, z: i32) -> bool {
    matches!(world.block(x, y, z).id(), 8..=11)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ahead {
    Walk,
    Jump,
    Blocked,
}

pub fn probe(
    world: &World,
    pos: [f64; 3],
    dir: [f64; 2],
    height: f64,
    drop_limit: i32,
    wade: bool,
) -> Ahead {
    let x = floor_double(pos[0] + dir[0] * PROBE_AHEAD);
    let z = floor_double(pos[2] + dir[1] * PROBE_AHEAD);
    let y = floor_double(pos[1] + 0.01);
    let body = height.ceil() as i32;
    let here_x = floor_double(pos[0]);
    let here_z = floor_double(pos[2]);
    if solid(world, x, y, z) || tall(world, x, y, z) {
        let step_clear = !solid(world, x, y + 1, z)
            && !tall(world, x, y, z)
            && !solid(world, x, y + body, z)
            && !solid(world, here_x, y + body, here_z);
        return if step_clear {
            Ahead::Jump
        } else {
            Ahead::Blocked
        };
    }
    if (0..body).any(|dy| solid(world, x, y + dy, z)) {
        return Ahead::Blocked;
    }
    if liquid(world, x, y, z) && (!wade || matches!(world.block(x, y, z).id(), 10 | 11)) {
        return Ahead::Blocked;
    }
    for fall in 1..=drop_limit.max(1) {
        if solid(world, x, y - fall, z) || tall(world, x, y - fall, z) {
            let wet = liquid(world, x, y - fall + 1, z);
            return if wet && !wade {
                Ahead::Blocked
            } else {
                Ahead::Walk
            };
        }
        if liquid(world, x, y - fall, z) {
            let lava = matches!(world.block(x, y - fall, z).id(), 10 | 11);
            return if wade && !lava {
                Ahead::Walk
            } else {
                Ahead::Blocked
            };
        }
    }
    Ahead::Blocked
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heading {
    pub push: [f64; 2],
    pub jump: bool,
    pub blocked: bool,
}

pub fn steer(
    world: &World,
    pos: [f64; 3],
    to: [f64; 3],
    speed: f64,
    height: f64,
    drop_limit: i32,
    wade: bool,
) -> Heading {
    let dx = to[0] - pos[0];
    let dz = to[2] - pos[2];
    let distance = dx.hypot(dz);
    if distance < 0.15 {
        return Heading {
            push: [0.0; 2],
            jump: false,
            blocked: false,
        };
    }
    let toward = [dx / distance, dz / distance];
    let base = toward[1].atan2(toward[0]);
    let pick = |angle: f64| {
        let dir = [angle.cos(), angle.sin()];
        (dir, probe(world, pos, dir, height, drop_limit, wade))
    };
    let (dir, ahead) = pick(base);
    if ahead != Ahead::Blocked {
        return Heading {
            push: [dir[0] * speed, dir[1] * speed],
            jump: ahead == Ahead::Jump,
            blocked: false,
        };
    }
    for turn in SIDE_STEPS {
        let (dir, ahead) = pick(base + turn);
        if ahead != Ahead::Blocked {
            return Heading {
                push: [dir[0] * speed, dir[1] * speed],
                jump: ahead == Ahead::Jump,
                blocked: false,
            };
        }
    }
    Heading {
        push: [0.0; 2],
        jump: false,
        blocked: true,
    }
}

pub fn line_of_sight(world: &World, from: [f64; 3], to: [f64; 3]) -> bool {
    let delta = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
    let steps = (length / 0.5).ceil().max(1.0) as usize;
    (1..steps).all(|i| {
        let t = i as f64 / steps as f64;
        let x = floor_double(from[0] + delta[0] * t);
        let y = floor_double(from[1] + delta[1] * t);
        let z = floor_double(from[2] + delta[2] * t);
        let id = world.block(x, y, z).id();
        !(blocks_movement(id) && kind(id) == Kind::Full)
    })
}
