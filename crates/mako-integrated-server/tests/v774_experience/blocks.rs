//! What a broken block gives.

use std::time::Duration;

use mako_integrated_server::GameMode;
use mako_protocol::v774::play::BlockPos;
use serde_json::Value;

use super::client::{BLOCKS, Client, TOOLS, World, orbs, points, recording, values};

/// Blocks in reach, and none of them where the player stands.
fn cells() -> impl Iterator<Item = [i32; 3]> {
    [-60, -59]
        .into_iter()
        .flat_map(|y| (-2_i32..=3).map(move |z| (y, z)))
        .flat_map(|(y, z)| (-2_i32..=2).map(move |x| [x, y, z]))
        .filter(|[x, _, z]| x.abs() + z.abs() > 1)
}

struct Row {
    block: String,
    tool: String,
    /// By `/setblock ... destroy`, not with the tool.
    command: bool,
    least: f64,
    most: f64,
    mean: f64,
    deviation: f64,
}

/// What the real server gave a player, as far as these tests know the tool and the block.
fn rows() -> Vec<Row> {
    let recording = recording();
    let row = |row: &Value| {
        let text = |key: &str| row[key].as_str().unwrap().to_string();
        let (block, tool) = (text("block"), text("tool"));
        let known = BLOCKS.contains(&block.as_str()) || block.starts_with("creaking_heart");
        let command = text("how") == "setblock destroy";
        if !(command || text("how") == "player") || !known || !TOOLS.contains(&tool.as_str()) {
            return None;
        }
        let sums = row["sums"].as_object().unwrap().iter();
        let sums: Vec<(f64, f64)> = sums
            .map(|(points, times)| (points.parse().unwrap(), times.as_f64().unwrap()))
            .collect();
        let samples: f64 = sums.iter().map(|(_, times)| times).sum();
        let mean = sums.iter().map(|(p, n)| p * n).sum::<f64>() / samples;
        let spread = sums
            .iter()
            .map(|(p, n)| (p - mean).powi(2) * n)
            .sum::<f64>()
            / samples;
        Some(Row {
            block,
            tool,
            command,
            least: sums.iter().map(|(p, _)| *p).fold(f64::MAX, f64::min),
            most: sums.iter().map(|(p, _)| *p).fold(0.0, f64::max),
            mean,
            deviation: spread.sqrt(),
        })
    };
    let rows: Vec<Row> = recording["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(row)
        .collect();
    assert!(rows.len() > 60, "{} rows", rows.len());
    rows
}

/// Breaks as many of a block as the player can take the orbs of in a few seconds. Says what is wrong.
fn broken(row: &Row) -> Option<String> {
    let world = World::new(GameMode::Survival, 0);
    let server = world.serve();
    let player = Client::join(&server);
    player.hold(&row.tool);
    // The less a block gives, the more of them it takes to tell it from nothing.
    let count = match row.mean {
        mean if mean > 10.0 => 8,
        mean if mean > 2.0 => 24,
        _ => 50,
    };
    let cells: Vec<[i32; 3]> = cells().take(count).collect();
    for [x, y, z] in &cells {
        let at = BlockPos {
            x: *x,
            y: *y,
            z: *z,
        };
        server.set_block(at, world.state(&row.block)).unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    for cell in &cells {
        if row.command {
            let [x, y, z] = cell;
            player.command(&format!("setblock {x} {y} {z} air destroy"));
        } else {
            player.dig(*cell);
        }
    }
    let heard = player.take_all();
    for [x, y, z] in &cells {
        assert_eq!(server.block(*x, *y, *z).unwrap(), Some(0), "{}", row.block);
    }
    server.shutdown().unwrap();
    let found = f64::from(points(&heard).unwrap_or(0));
    let count = cells.len() as f64;
    // Five deviations: one wrong alarm in more than a million.
    let off = 5.0 * row.deviation * count.sqrt() + 1.0e-6;
    let fits = (row.least * count..=row.most * count).contains(&found)
        && (found - row.mean * count).abs() <= off;
    (!fits).then(|| {
        format!(
            "{count} {} with {} (by a command: {}): {found} points, the real server gives {:.2} each ({} to {})",
            row.block, row.tool, row.command, row.mean, row.least, row.most
        )
    })
}

#[test]
fn blocks_give_the_experience_the_real_ones_give() {
    let rows: Vec<Row> = rows().into_iter().filter(|row| row.most > 0.0).collect();
    let mut wrong = Vec::new();
    for some in rows.chunks(12) {
        std::thread::scope(|scope| {
            let threads: Vec<_> = some.iter().map(|row| scope.spawn(|| broken(row))).collect();
            wrong.extend(
                threads
                    .into_iter()
                    .filter_map(|thread| thread.join().unwrap()),
            );
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The wrong tool, Silk Touch, and ores whose metal has to be smelted first.
#[test]
fn blocks_that_give_nothing_give_nothing() {
    let rows: Vec<Row> = rows().into_iter().filter(|row| row.most == 0.0).collect();
    assert!(rows.iter().any(|row| row.tool == "silk_touch"));
    let world = World::new(GameMode::Survival, 0);
    let server = world.serve();
    let player = Client::join(&server);
    let cells: Vec<[i32; 3]> = cells().collect();
    for some in rows.chunks(cells.len()) {
        for (row, [x, y, z]) in some.iter().zip(&cells) {
            let at = BlockPos {
                x: *x,
                y: *y,
                z: *z,
            };
            server.set_block(at, world.state(&row.block)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        for (row, cell) in some.iter().zip(&cells) {
            player.hold(&row.tool);
            player.dig(*cell);
        }
        let heard = player.listen();
        assert_eq!(values(&heard), Vec::<i32>::new());
        assert_eq!(points(&heard).unwrap_or(0), 0);
        for (row, [x, y, z]) in some.iter().zip(&cells) {
            assert_eq!(server.block(*x, *y, *z).unwrap(), Some(0), "{}", row.block);
        }
    }
    server.shutdown().unwrap();
}

#[test]
fn a_player_in_creative_gets_nothing_for_a_block() {
    let world = World::new(GameMode::Creative, 0);
    let server = world.serve();
    let player = Client::join(&server);
    let at = BlockPos { x: 2, y: -60, z: 2 };
    server.set_block(at, world.state("diamond_ore")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    player.dig([2, -60, 2]);
    assert_eq!(values(&player.listen()), Vec::<i32>::new());
    assert_eq!(server.block(2, -60, 2).unwrap(), Some(0));
    server.shutdown().unwrap();
}

/// All 2,000 orbs looked at came from the middle of the block, with a motion of at most 0.2 to every
/// side and between 0 and 0.4 up.
#[test]
fn orbs_come_out_of_the_middle_of_the_block() {
    let world = World::new(GameMode::Survival, 0);
    let server = world.serve();
    let player = Client::join(&server);
    player.hold("netherite_pickaxe");
    let at = BlockPos { x: 3, y: -60, z: 2 };
    server.set_block(at, world.state("spawner")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    player.dig([3, -60, 2]);
    let heard = player.listen();
    server.shutdown().unwrap();
    let orbs = orbs(&heard);
    // 15 points are at least three orbs, and two of one size can be one from the beginning.
    assert!(orbs.len() >= 2, "{orbs:?}");
    for (place, motion, _) in orbs {
        assert_eq!(place, [3.5, -59.5, 2.5]);
        let [x, y, z] = motion;
        assert!(x.abs() < 0.201 && z.abs() < 0.201, "{motion:?}");
        assert!((-0.001..0.401).contains(&y), "{motion:?}");
    }
}
