//! Pushed and falling blocks as the 1.8.9 client shows them, lit by the place that they are at.

use glam::Vec3;
use mako_render::mesher::{Alone, Mesher, SectionMesh, TerrainSettings};
use mako_render::moving_blocks::MovingBlock;
use mako_world::pistons::{MovingBlock as Pushed, PISTON_HEAD};
use mako_world::{BlockState, SectionPos, World};
use rustc_hash::FxHashMap;

type Key = ([i32; 3], BlockState, Alone);

#[derive(Default)]
pub struct MovingView {
    mesher: Mesher,
    meshes: FxHashMap<Key, (SectionPos, SectionMesh)>,
    shown: Vec<(Key, Vec3)>,
}

/// The arm of a head is short while the head is near its piston.
fn pushed(block: &Pushed, partial: f32) -> (Key, Vec3) {
    let position = block.position(partial);
    let shift = std::array::from_fn(|i| position[i] - block.to[i] as f32);
    let head = block.state.id() == PISTON_HEAD;
    let look = if head && block.near_piston(partial) {
        Alone::ShortHead
    } else {
        Alone::Pushed
    };
    ((block.to, block.state, look), Vec3::from_array(shift))
}

impl MovingView {
    pub fn begin(&mut self, settings: TerrainSettings) {
        self.shown.clear();
        self.mesher.set_settings(settings);
    }

    pub fn push(&mut self, block: &Pushed, partial: f32) {
        if block.progress(partial) < 1.0 {
            self.shown.push(pushed(block, partial));
        }
    }

    /// A block that falls: the middle of its floor now and at the end of the tick, which decides its light.
    pub fn fall(&mut self, world: &World, state: BlockState, now: [f64; 3], end: [f64; 3]) {
        let cell = end.map(|v| v.floor() as i32);
        if world.block(cell[0], cell[1], cell[2]) == state {
            return;
        }
        let corner = [now[0] - 0.5, now[1], now[2] - 0.5];
        let shift = std::array::from_fn(|i| (corner[i] - f64::from(cell[i])) as f32);
        self.shown
            .push(((cell, state, Alone::Falling), Vec3::from_array(shift)));
    }

    /// Meshes what is new since the last frame.
    pub fn finish(&mut self, world: &World) -> Vec<MovingBlock<'_>> {
        let Self {
            mesher,
            meshes,
            shown,
        } = self;
        meshes.retain(|key, _| shown.iter().any(|(k, _)| k == key));
        for (key, _) in &*shown {
            let (at, state, look) = *key;
            meshes
                .entry(*key)
                .or_insert_with(|| mesher.mesh_alone(world, at, state, look));
        }
        shown
            .iter()
            .filter_map(|(key, shift)| {
                let (section, mesh) = meshes.get(key)?;
                Some(MovingBlock {
                    section: *section,
                    mesh,
                    shift: *shift,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::{Column, ColumnPos};

    const SAND: BlockState = BlockState::new(12, 0);

    #[test]
    fn falling_blocks_hang_from_the_cell_of_the_end_of_the_tick() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        let mut view = MovingView::default();
        view.begin(TerrainSettings::default());
        view.fall(&world, SAND, [3.5, 70.2, 4.5], [3.5, 69.9, 4.5]);
        let blocks = view.finish(&world);
        assert_eq!(blocks.len(), 1);
        assert!((blocks[0].shift - Vec3::new(0.0, 1.2, 0.0)).length() < 1e-5);
        assert_eq!(blocks[0].mesh.quad_count(), 6);
    }

    #[test]
    fn a_block_that_has_landed_already_is_not_drawn_twice() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(3, 69, 4, SAND);
        let mut view = MovingView::default();
        view.begin(TerrainSettings::default());
        view.fall(&world, SAND, [3.5, 69.0, 4.5], [3.5, 69.0, 4.5]);
        assert!(view.finish(&world).is_empty());
    }
}
