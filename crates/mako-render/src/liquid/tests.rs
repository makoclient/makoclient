use mako_world::{BlockState, Column, ColumnPos, SectionPos, World};

use crate::mesher::{Mesher, SectionMesh};
use crate::vertex::PackedVertex;

const STONE: BlockState = BlockState::new(1, 0);
const WATER: BlockState = BlockState::new(9, 0);

fn mesh(blocks: &[([i32; 3], BlockState)]) -> SectionMesh {
    let mut w = World::new();
    for x in -1..=1 {
        for z in -1..=1 {
            w.insert_column(ColumnPos { x, z }, Column::empty());
        }
    }
    for ([x, y, z], state) in blocks {
        w.set_block(*x, *y, *z, *state);
    }
    Mesher::new().mesh_section(&w, SectionPos { x: 0, y: 0, z: 0 })
}

fn quads(mesh: &SectionMesh, face: u32) -> Vec<&[PackedVertex; 4]> {
    let water = mesh.translucent().as_chunks::<4>().0.iter();
    water.filter(|q| q[0].unpack().face == face).collect()
}

fn heights(quad: &[PackedVertex; 4]) -> [f32; 4] {
    quad.map(|v| v.local_position()[1])
}

#[test]
fn a_lone_source_shows_its_surface_and_sides_from_both_sides() {
    let m = mesh(&[([2, 2, 2], WATER)]);
    assert_eq!(quads(&m, 0).len(), 2);
    assert_eq!(quads(&m, 1).len(), 1);
    assert!((2..6).all(|face| quads(&m, face).len() == 2));
    // One source among three open cells: (11 / 9 + 3) / 14 below the top.
    let expected = 3.0 - (11.0 / 9.0 + 3.0) / 14.0;
    for y in heights(quads(&m, 0)[0]) {
        assert!((y - expected).abs() < 0.005, "{y}");
    }
}

#[test]
fn the_surface_stays_under_a_solid_block() {
    let m = mesh(&[([2, 2, 2], WATER), ([2, 3, 2], STONE)]);
    assert_eq!(quads(&m, 0).len(), 2);
}

#[test]
fn covered_water_is_full_height_and_has_no_surface() {
    let m = mesh(&[([2, 2, 2], WATER), ([2, 3, 2], WATER)]);
    assert_eq!(quads(&m, 0).len(), 2);
    let lower = quads(&m, 2).into_iter().find(|q| heights(q)[3] == 2.0);
    assert_eq!(heights(lower.unwrap())[0], 3.0);
}

#[test]
fn solid_neighbours_do_not_lower_the_surface() {
    let around = [[1, 1], [1, 2], [2, 1]].map(|[x, z]| ([x, 2, z], STONE));
    let mut blocks = around.to_vec();
    blocks.push(([2, 2, 2], WATER));
    let m = mesh(&blocks);
    let corner = quads(&m, 0)[0][0].local_position();
    assert_eq!([corner[0], corner[2]], [2.0, 2.0]);
    assert!((corner[1] - (3.0 - 1.0 / 9.0)).abs() < 0.005);
}

#[test]
fn flowing_water_turns_the_flow_texture() {
    let flow = |at| mesh(&[([2, 2, 2], WATER), (at, BlockState::new(8, 3))]);
    let uvs = |m: &SectionMesh| -> Vec<_> {
        let quad = quads(m, 0)
            .into_iter()
            .find(|q| q[0].local_position()[0] == 2.0 && q[0].local_position()[2] == 2.0)
            .unwrap();
        quad.iter().map(|v| v.free_uv().unwrap()).collect()
    };
    let (east, south) = (uvs(&flow([3, 2, 2])), uvs(&flow([2, 2, 3])));
    assert_ne!(east, south);
    for uv in [east, south] {
        assert_eq!(uv.iter().map(|uv| uv[0]).sum::<u32>(), 4 * 8 * 16);
    }
}

#[test]
fn a_lake_across_chunk_borders_has_only_a_flat_surface() {
    let mut blocks = Vec::new();
    for x in -16..32 {
        for z in -16..32 {
            blocks.push(([x, 1, z], STONE));
            blocks.push(([x, 2, z], WATER));
        }
    }
    let m = mesh(&blocks);
    let tops = quads(&m, 0);
    assert_eq!(tops.len() * 4, m.translucent().len());
    assert_eq!(tops.len(), 512);
    assert!(tops.iter().all(|q| heights(q) == heights(tops[0])));
}
