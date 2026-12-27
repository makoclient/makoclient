//! Block traits in the recording of `SpawnProbe.java`.

use std::collections::BTreeMap;

use mako_physics::{blocks_movement, has_solid_top};
use mako_world::{BlockState, Column, ColumnPos, World};

use crate::Result;
use crate::input::Input;

const LAST_BLOCK: u16 = 197;

/// The traits of blocks that decide where particles appear.
pub fn traits(input: &mut Input, wrong: &mut BTreeMap<String, Vec<String>>) -> Result {
    let mut world = World::new();
    world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
    let mut lists = [const { Vec::new() }; 2];
    for id in 0..=LAST_BLOCK {
        if blocks_movement(id) != input.flag()? {
            lists[0].push(id.to_string());
        }
        for _ in 0..16 {
            let [meta] = input.array()?;
            world.set_block(1, 1, 1, BlockState::new(id, meta));
            let name = format!("{id}:{meta}");
            if has_solid_top(&world, [1, 1, 1]) != input.flag()? && !lists[1].contains(&name) {
                lists[1].push(name);
            }
        }
    }
    for (name, list) in ["blocks movement", "solid top"].into_iter().zip(lists) {
        if !list.is_empty() {
            wrong.insert(name.into(), vec![list.join(", ")]);
        }
    }
    Ok(())
}
