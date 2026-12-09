use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass, BlockState, BlockStateInfo, World};

use crate::aabb::{Aabb, COLLISION_EPSILON};
use crate::math::floor_double;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    SoulSoil,
    PowderSnow,
    SweetBerryBush,
    Climbable,
    SlabBottom,
    SlabTop,
    Fence,
    Wall,
    Passable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockPhysics {
    pub kind: BlockKind,
    pub friction: f32,
    pub speed_factor: f32,
    pub jump_factor: f32,
}

impl BlockPhysics {
    pub const AIR: Self = Self {
        kind: BlockKind::Air,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
    };

    pub const SOLID: Self = Self {
        kind: BlockKind::Solid,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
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
                | BlockKind::Passable
        )
    }
}

fn prop_value<'a>(info: &'a BlockStateInfo, key: &str) -> Option<&'a str> {
    info.properties
        .iter()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v.as_ref())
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

pub fn classify_block(registry: &BlockRegistry, state: BlockState) -> BlockPhysics {
    if state == AIR || registry.is_air(state) {
        return BlockPhysics::AIR;
    }
    let Some(entry) = registry.block(state) else {
        return BlockPhysics::SOLID;
    };
    let short = entry.short_name.as_str();
    match short {
        "water" => BlockPhysics {
            kind: BlockKind::Water,
            ..BlockPhysics::AIR
        },
        "lava" => BlockPhysics {
            kind: BlockKind::Lava,
            ..BlockPhysics::AIR
        },
        "bubble_column" => {
            let drag = registry
                .state(state)
                .and_then(|info| prop_value(info, "drag"))
                == Some("true");
            BlockPhysics {
                kind: if drag {
                    BlockKind::BubbleColumnDown
                } else {
                    BlockKind::BubbleColumnUp
                },
                ..BlockPhysics::AIR
            }
        }
        "cobweb" => BlockPhysics {
            kind: BlockKind::Cobweb,
            ..BlockPhysics::AIR
        },
        "honey_block" => BlockPhysics {
            kind: BlockKind::Honey,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 0.5,
        },
        "slime_block" => BlockPhysics {
            kind: BlockKind::Slime,
            friction: 0.8,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "ice" | "frosted_ice" => BlockPhysics {
            kind: BlockKind::Ice,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "packed_ice" => BlockPhysics {
            kind: BlockKind::PackedIce,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "blue_ice" => BlockPhysics {
            kind: BlockKind::BlueIce,
            friction: 0.989,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "soul_sand" => BlockPhysics {
            kind: BlockKind::SoulSand,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 1.0,
        },
        "soul_soil" => BlockPhysics {
            kind: BlockKind::SoulSoil,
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
        "ladder"
        | "vine"
        | "twisting_vines"
        | "twisting_vines_plant"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "cave_vines"
        | "cave_vines_plant"
        | "scaffolding" => BlockPhysics {
            kind: BlockKind::Climbable,
            ..BlockPhysics::AIR
        },
        _ if short.ends_with("_slab") => {
            let slab_type = registry
                .state(state)
                .and_then(|info| prop_value(info, "type"));
            let kind = match slab_type {
                Some("double") => BlockKind::Solid,
                Some("top") => BlockKind::SlabTop,
                _ => BlockKind::SlabBottom,
            };
            BlockPhysics {
                kind,
                ..BlockPhysics::SOLID
            }
        }
        _ if short.ends_with("_fence") || short == "nether_brick_fence" => BlockPhysics {
            kind: BlockKind::Fence,
            ..BlockPhysics::SOLID
        },
        _ if short.ends_with("_wall") => BlockPhysics {
            kind: BlockKind::Wall,
            ..BlockPhysics::SOLID
        },
        _ if entry.render_class == BlockRenderClass::Cutout && !has_solid_cutout_shape(short) => {
            BlockPhysics {
                kind: BlockKind::Passable,
                ..BlockPhysics::AIR
            }
        }
        _ => BlockPhysics::SOLID,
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
        BlockKind::SoulSand => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.875, bz + 1.0)),
        BlockKind::Honey => out.push(Aabb::new(
            bx + 0.0625,
            by,
            bz + 0.0625,
            bx + 0.9375,
            by + 0.9375,
            bz + 0.9375,
        )),
        BlockKind::SlabBottom => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.5, bz + 1.0)),
        BlockKind::SlabTop => out.push(Aabb::new(bx, by + 0.5, bz, bx + 1.0, by + 1.0, bz + 1.0)),
        BlockKind::Fence | BlockKind::Wall => out.push(Aabb::new(
            bx + 0.25,
            by,
            bz + 0.25,
            bx + 0.75,
            by + 1.5,
            bz + 0.75,
        )),
        BlockKind::Air
        | BlockKind::Water
        | BlockKind::Lava
        | BlockKind::BubbleColumnUp
        | BlockKind::BubbleColumnDown
        | BlockKind::Cobweb
        | BlockKind::PowderSnow
        | BlockKind::SweetBerryBush
        | BlockKind::Climbable
        | BlockKind::Passable => {}
    }
}

pub trait CollisionWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics;

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>);

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool;
}

pub struct WorldCollider<'a> {
    pub world: &'a World,
    pub registry: &'a BlockRegistry,
}

impl<'a> WorldCollider<'a> {
    pub fn new(world: &'a World, registry: &'a BlockRegistry) -> Self {
        Self { world, registry }
    }
}

impl CollisionWorld for WorldCollider<'_> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world
            .block(x, y, z)
            .map_or(BlockPhysics::AIR, |state| {
                classify_block(self.registry, state)
            })
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let physics = self.block_physics(x, y, z);
        push_block_boxes(physics, x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.column(chunk_x, chunk_z).is_some()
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

fn collect_boxes(query: &Aabb, world: &impl CollisionWorld, out: &mut Vec<Aabb>) {
    out.clear();
    let min_x = floor_double(query.min_x - COLLISION_EPSILON) - 1;
    let max_x = floor_double(query.max_x + COLLISION_EPSILON) + 1;
    let min_y = floor_double(query.min_y - COLLISION_EPSILON) - 1;
    let max_y = floor_double(query.max_y + COLLISION_EPSILON) + 1;
    let min_z = floor_double(query.min_z - COLLISION_EPSILON) - 1;
    let max_z = floor_double(query.max_z + COLLISION_EPSILON) + 1;
    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                world.block_boxes(x, y, z, out);
            }
        }
    }
}

pub fn has_collision(aabb: &Aabb, world: &impl CollisionWorld) -> bool {
    let deflated = aabb.deflate(COLLISION_EPSILON, COLLISION_EPSILON, COLLISION_EPSILON);
    let mut boxes = Vec::new();
    collect_boxes(&deflated, world, &mut boxes);
    boxes.iter().any(|b| deflated.intersects(b))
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
    let mut boxes = Vec::new();
    collect_boxes(&expanded, world, &mut boxes);

    let (mut rx, mut ry, mut rz) = collide_axes(aabb, dx, dy, dz, &boxes);
    let collided_x = (rx - dx).abs() > COLLISION_EPSILON;
    let collided_y = (ry - dy).abs() > COLLISION_EPSILON;
    let collided_z = (rz - dz).abs() > COLLISION_EPSILON;
    let mut horizontal_collision = collided_x || collided_z;

    let fell_onto_ground = on_ground || (collided_y && dy < 0.0);
    if fell_onto_ground && horizontal_collision && step_height > 0.0 {
        let step_expanded = aabb.expand_towards(dx, step_height, dz);
        let mut step_boxes = Vec::new();
        collect_boxes(&step_expanded, world, &mut step_boxes);

        let (sx, sy, sz) = collide_axes(aabb, dx, step_height, dz, &step_boxes);
        let up_only = collide_axes(aabb, 0.0, step_height, 0.0, &step_boxes).1;
        let stepped = aabb.offset(0.0, up_only, 0.0);
        let (lx, _, lz) = collide_axes(&stepped, dx, 0.0, dz, &step_boxes);

        let base_dist = rx * rx + rz * rz;
        let step_dist = sx * sx + sz * sz;
        let lifted_dist = lx * lx + lz * lz;

        let (best_x, best_y, best_z) = if lifted_dist > step_dist {
            (lx, up_only, lz)
        } else {
            (sx, sy, sz)
        };
        if best_x * best_x + best_z * best_z > base_dist {
            let down_start = aabb.offset(best_x, best_y, best_z);
            let drop_y = collide_axes(&down_start, 0.0, -best_y + ry, 0.0, &step_boxes).1;
            rx = best_x;
            ry = best_y + drop_y;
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
    use rustc_hash::FxHashMap;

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
            "minecraft:short_grass": {"states": [{"id": 7, "default": true}]}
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
    }
}
