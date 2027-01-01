//! What every block state is to a player who walks on it or into it, against the real client's
//! (`1.21.11-block-probe/collision.json`).

mod game_blocks;

use std::collections::BTreeMap;
use std::error::Error;

use mako_physics_v774::Aabb;
use mako_physics_v774::collision::{classify_block, push_block_boxes};
use serde_json::Value;

const RECORD: &str = include_str!("../traces/1.21.11-block-probe/collision.json");

/// What these collide with depends on who walks into them.
const BY_WALKER: [&str; 3] = ["moving_piston", "powder_snow", "scaffolding"];

fn lines<'a>(record: &'a Value, key: &str) -> Result<Vec<&'a str>, Box<dyn Error>> {
    let list = record[key].as_array().ok_or("a list")?;
    list.iter()
        .map(|line| line.as_str().ok_or_else(|| "a line".into()))
        .collect()
}

type Box6 = [f64; 6];

fn filled(boxes: &[Box6], point: [f64; 3]) -> bool {
    boxes
        .iter()
        .any(|b| (0..3).all(|axis| point[axis] > b[axis] && point[axis] < b[axis + 3]))
}

fn same_space(ours: &[Box6], theirs: &[Box6]) -> bool {
    let middles = |axis: usize| -> Vec<f64> {
        let mut edges: Vec<f64> = ours
            .iter()
            .chain(theirs)
            .flat_map(|b| [b[axis], b[axis + 3]])
            .collect();
        edges.sort_by(f64::total_cmp);
        edges.dedup_by(|a, b| (*a - *b).abs() < 1.0e-9);
        edges.windows(2).map(|w| (w[0] + w[1]) * 0.5).collect()
    };
    let (xs, ys, zs) = (middles(0), middles(1), middles(2));
    xs.iter().all(|&x| {
        ys.iter().all(|&y| {
            zs.iter()
                .all(|&z| filled(ours, [x, y, z]) == filled(theirs, [x, y, z]))
        })
    })
}

#[test]
fn every_block_state_collides_like_in_the_real_client() -> Result<(), Box<dyn Error>> {
    let registry = game_blocks::game()?.registry;
    let record: Value = serde_json::from_str(RECORD)?;
    let shapes = lines(&record, "shapes")?
        .iter()
        .map(|shape| {
            shape
                .split(';')
                .filter(|one| !one.is_empty())
                .map(|one| {
                    let values: Vec<f64> =
                        one.split(',').map(str::parse).collect::<Result<_, _>>()?;
                    Box6::try_from(values).map_err(|_| "a box has six sides".into())
                })
                .collect::<Result<Vec<Box6>, Box<dyn Error>>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut states = 0;
    let mut wrong: BTreeMap<(String, &str), (usize, String)> = BTreeMap::new();
    for run in lines(&record, "runs")? {
        let fields: Vec<&str> = run.split(' ').collect();
        let [first, last, shape, friction, speed, jump, climbable] = fields[..] else {
            return Err(run.into());
        };
        let theirs = shapes.get(shape.parse::<usize>()?).ok_or("shape")?;
        for state in first.parse::<u32>()?..=last.parse()? {
            states += 1;
            let name = registry
                .short_name(state)
                .ok_or("a state without a block")?;
            let physics = classify_block(&registry, state);
            let mut out: Vec<Aabb> = Vec::new();
            push_block_boxes(physics, 0, 0, 0, &mut out);
            let ours: Vec<Box6> = out
                .iter()
                .map(|b| [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z])
                .collect();
            let mut report = |what: &'static str, ours: String, theirs: String| {
                let entry = wrong
                    .entry((name.to_string(), what))
                    .or_insert_with(|| (0, format!("state {state}: ours {ours}, real {theirs}")));
                entry.0 += 1;
            };
            if !BY_WALKER.contains(&name) && !same_space(&ours, theirs) {
                report("boxes", format!("{ours:?}"), format!("{theirs:?}"));
            }
            for (what, ours, theirs) in [
                ("friction", physics.friction, friction),
                ("speed", physics.speed_factor, speed),
                ("jump", physics.jump_factor, jump),
            ] {
                if ours.to_bits() != theirs.parse::<f32>()?.to_bits() {
                    report(what, ours.to_string(), theirs.to_string());
                }
            }
            let climbs = physics.kind.is_climbable();
            if climbs != (climbable == "1") {
                report("climbable", climbs.to_string(), climbable.to_string());
            }
        }
    }
    assert_eq!(states, registry.state_count());
    let list: Vec<String> = wrong
        .iter()
        .map(|((name, what), (count, first))| format!("{name} {what} x{count}, {first}"))
        .collect();
    assert!(
        list.is_empty(),
        "{} differ:\n{}",
        list.len(),
        list.join("\n")
    );
    Ok(())
}
