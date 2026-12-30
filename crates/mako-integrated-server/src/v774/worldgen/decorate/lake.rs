use serde_json::Value;

use super::blocks::Blocks;
use super::level::Pos;
use super::number::field;
use super::provider::StateProvider;
use super::{Builder, Context, Feature};

struct Lake {
    fluid: StateProvider,
    barrier: StateProvider,
    pocket: super::blocks::State,
}

const WIDTH: usize = 16;
const TALL: usize = 8;
const FILLED: usize = 4;

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(Lake {
        fluid: StateProvider::parse(field(value, "fluid")?, builder.blocks)?,
        barrier: StateProvider::parse(field(value, "barrier")?, builder.blocks)?,
        pocket: builder.blocks.intern("minecraft:cave_air"),
    }))
}

struct Shape([bool; WIDTH * WIDTH * TALL]);

impl Shape {
    fn index(x: usize, y: usize, z: usize) -> usize {
        (x * WIDTH + z) * TALL + y
    }

    fn inside(&self, x: usize, y: usize, z: usize) -> bool {
        self.0[Self::index(x, y, z)]
    }

    fn draw(cx: &mut Context<'_>) -> Self {
        let mut shape = Self([false; WIDTH * WIDTH * TALL]);
        for _ in 0..cx.random.next_int(4) + 4 {
            let size_x = cx.random.next_double() * 6.0 + 3.0;
            let size_y = cx.random.next_double() * 4.0 + 2.0;
            let size_z = cx.random.next_double() * 6.0 + 3.0;
            let mid_x = cx.random.next_double() * (16.0 - size_x - 2.0) + 1.0 + size_x / 2.0;
            let mid_y = cx.random.next_double() * (8.0 - size_y - 4.0) + 2.0 + size_y / 2.0;
            let mid_z = cx.random.next_double() * (16.0 - size_z - 2.0) + 1.0 + size_z / 2.0;
            for x in 1..WIDTH - 1 {
                for z in 1..WIDTH - 1 {
                    for y in 1..TALL - 1 {
                        let dx = (x as f64 - mid_x) / (size_x / 2.0);
                        let dy = (y as f64 - mid_y) / (size_y / 2.0);
                        let dz = (z as f64 - mid_z) / (size_z / 2.0);
                        if dx * dx + dy * dy + dz * dz < 1.0 {
                            shape.0[Self::index(x, y, z)] = true;
                        }
                    }
                }
            }
        }
        shape
    }

    fn border(&self, x: usize, y: usize, z: usize) -> bool {
        !self.inside(x, y, z)
            && ((x > 0 && self.inside(x - 1, y, z))
                || (x + 1 < WIDTH && self.inside(x + 1, y, z))
                || (z > 0 && self.inside(x, y, z - 1))
                || (z + 1 < WIDTH && self.inside(x, y, z + 1))
                || (y > 0 && self.inside(x, y - 1, z))
                || (y + 1 < TALL && self.inside(x, y + 1, z)))
    }

    fn cells(&self) -> impl Iterator<Item = (usize, usize, usize)> + use<> {
        (0..WIDTH).flat_map(|x| (0..WIDTH).flat_map(move |z| (0..TALL).map(move |y| (x, y, z))))
    }
}

fn fits(cx: &Context<'_>, shape: &Shape, corner: Pos, fluid: super::blocks::State) -> bool {
    shape
        .cells()
        .filter(|&(x, y, z)| shape.border(x, y, z))
        .all(|(x, y, z)| {
            let state = cx.level.state(corner.offset(x as i32, y as i32, z as i32));
            if y >= FILLED {
                !cx.blocks.is_liquid(state)
            } else {
                cx.blocks.is_solid(state) || state == fluid
            }
        })
}

impl Feature for Lake {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let corner = at.offset(0, -(FILLED as i32), 0);
        let shape = Shape::draw(cx);
        let fluid = self.fluid.state(cx, at);
        if !fits(cx, &shape, corner, fluid) {
            return false;
        }
        for (x, y, z) in shape.cells() {
            if shape.inside(x, y, z) {
                let state = if y >= FILLED { self.pocket } else { fluid };
                cx.set(corner.offset(x as i32, y as i32, z as i32), state);
            }
        }
        let barrier = self.barrier.state(cx, at);
        if barrier == Blocks::AIR {
            return true;
        }
        for (x, y, z) in shape.cells() {
            if !shape.border(x, y, z) || (y >= FILLED && cx.random.next_int(2) == 0) {
                continue;
            }
            let spot = corner.offset(x as i32, y as i32, z as i32);
            if cx.blocks.is_solid(cx.level.state(spot)) {
                cx.set(spot, barrier);
            }
        }
        true
    }
}
