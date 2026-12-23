use super::*;
use crate::Aabb;
use crate::collision::{BlockPhysics, push_block_boxes};

fn boxes(state: &str) -> Vec<[f64; 6]> {
    let (name, properties) = state.split_once('[').unwrap_or((state, ""));
    let kind = kind_of(name, false, |key| {
        properties
            .trim_end_matches(']')
            .split(',')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
    .unwrap_or_else(|| panic!("no kind for {state}"));
    let mut out: Vec<Aabb> = Vec::new();
    let physics = BlockPhysics {
        kind,
        ..BlockPhysics::SOLID
    };
    push_block_boxes(physics, 0, 0, 0, &mut out);
    out.iter()
        .map(|b| [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z].map(|v| v * 16.0))
        .collect()
}

#[test]
fn doors_and_trapdoors_are_thin_plates_where_they_stand() {
    let door = |facing, hinge, open| {
        boxes(&format!(
            "oak_door[facing={facing},hinge={hinge},open={open}]"
        ))
    };
    assert_eq!(
        door("east", "left", "false"),
        [[0.0, 0.0, 0.0, 3.0, 16.0, 16.0]]
    );
    assert_eq!(
        door("east", "left", "true"),
        [[0.0, 0.0, 0.0, 16.0, 16.0, 3.0]]
    );
    assert_eq!(
        door("east", "right", "true"),
        [[0.0, 0.0, 13.0, 16.0, 16.0, 16.0]]
    );
    assert_eq!(
        boxes("oak_trapdoor[facing=north,half=bottom,open=false]"),
        [[0.0, 0.0, 0.0, 16.0, 3.0, 16.0]]
    );
    assert_eq!(
        boxes("oak_trapdoor[facing=north,half=bottom,open=true]"),
        [[0.0, 0.0, 13.0, 16.0, 16.0, 16.0]]
    );
}

#[test]
fn shut_gates_and_walls_are_a_block_and_a_half_tall() {
    assert_eq!(
        boxes("oak_fence_gate[facing=north,in_wall=false,open=false]"),
        [[0.0, 0.0, 6.0, 16.0, 24.0, 10.0]]
    );
    assert!(boxes("oak_fence_gate[facing=north,in_wall=false,open=true]").is_empty());
    let wall = "cobblestone_wall[east=low,north=none,south=none,up=true,west=tall]";
    let wall = boxes(wall);
    assert!(wall.iter().all(|b| b[1] == 0.0 && b[4] == 24.0), "{wall:?}");
    assert!(wall.iter().any(|b| b[0] == 0.0) && wall.iter().any(|b| b[3] == 16.0));
}

#[test]
fn signs_plates_buttons_and_portals_let_a_player_through() {
    for state in [
        "oak_sign[rotation=0]",
        "oak_wall_sign[facing=north]",
        "oak_hanging_sign[rotation=0]",
        "stone_pressure_plate[powered=false]",
        "stone_button[face=floor,facing=north]",
        "white_wall_banner[facing=north]",
        "nether_portal[axis=x]",
        "end_portal",
    ] {
        assert!(boxes(state).is_empty(), "{state}");
    }
}

#[test]
fn low_blocks_hold_a_player_up() {
    assert_eq!(boxes("white_carpet"), [[0.0, 0.0, 0.0, 16.0, 1.0, 16.0]]);
    assert_eq!(boxes("dirt_path"), [[0.0, 0.0, 0.0, 16.0, 15.0, 16.0]]);
    assert_eq!(boxes("mangrove_roots"), [[0.0, 0.0, 0.0, 16.0, 16.0, 16.0]]);
    assert_eq!(boxes("potted_poppy"), [[5.0, 0.0, 5.0, 11.0, 6.0, 11.0]]);
}

/// A misspelled name would silently stay a full cube.
#[test]
fn every_listed_block_exists() {
    for name in outline::block_names() {
        if collides_with_outline(name) {
            assert!(kind_of(name, false, |_| None).is_some(), "{name}");
        }
    }
    let listed: Vec<_> = include_str!("../block_shapes.rs")
        .lines()
        .map(|line| line.trim().trim_start_matches("| "))
        .take_while(|line| *line != "#[cfg(test)]")
        .filter(|line| line.starts_with('"') && line.ends_with('"'))
        .flat_map(|line| line.split(" | "))
        .map(|name| name.trim_matches('"'))
        .collect();
    assert!(listed.len() > 50, "{}", listed.len());
    let names = outline::block_names();
    for name in listed {
        assert!(names.contains(&name), "{name}");
    }
}
