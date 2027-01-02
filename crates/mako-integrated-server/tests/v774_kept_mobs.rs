//! No mob of a saved world gets lost, however far the players travelled and whatever a newer Mako
//! put into the file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mako_integrated_server::v774::{
    FlatBlocks, LocalServer, SavesV774, ServerConfig, WorldTypeV774,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Value, json};

const BLOCKS: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 1, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 2, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 3, "default": true}]}
}"#;
/// What Mako up to 0.2.1 reads: this many chunks, and this many bytes.
const OLD_CHUNKS: usize = 262_144;
const OLD_BYTES: u64 = 8 * 1024 * 1024;
const OLD_MOBS: usize = 16_384;

struct World {
    _temp: tempfile::TempDir,
    saves: SavesV774,
    folder: String,
}

impl World {
    fn new(mobs: &[Value], visited: &[[i32; 2]]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Far", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
            .unwrap();
        let world = Self {
            _temp: temp,
            saves,
            folder,
        };
        let file = json!({"format": 1, "mobs": mobs, "populated": visited});
        std::fs::write(world.mob_file(), serde_json::to_vec(&file).unwrap()).unwrap();
        world
    }

    fn mob_file(&self) -> PathBuf {
        self.saves.dir(&self.folder).unwrap().join("mobs.json")
    }

    /// Opens the world, closes it and returns what is in the file then.
    fn play(&self) -> Value {
        serde_json::from_str(&self.play_text()).unwrap()
    }

    fn play_text(&self) -> String {
        let blocks = Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap());
        let items = ItemRegistry::from_items_report(br#"{"minecraft:air": {}}"#).unwrap();
        let flat = FlatBlocks::from_registry(&blocks);
        let target = self.saves.open_locked(&self.folder, blocks, items.into());
        let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target.unwrap());
        server.unwrap().shutdown().unwrap();
        let damaged = self.mob_file().with_extension("json.damaged");
        assert!(!damaged.exists(), "the mobs were put aside");
        std::fs::read_to_string(self.mob_file()).unwrap()
    }
}

fn mob(kind: &str, x: f64) -> Value {
    json!({
        "kind": kind, "position": [x, -60.0, 8.5], "yaw": 53.00909, "health": 7.0, "age": 20,
        "persistent": true, "colour": 0, "sheared": false, "growth": 0, "breed_wait": 0,
        "rides": false, "ridden": false, "gear": null,
    })
}

fn visited(file: &Value) -> BTreeSet<[i32; 2]> {
    let number = |value: &Value| value.as_i64().unwrap() as i32;
    let near = file["populated"].as_array().unwrap();
    let mut chunks: BTreeSet<_> = near
        .iter()
        .map(|at| [number(&at[0]), number(&at[1])])
        .collect();
    for region in file["populated_far"].as_array().into_iter().flatten() {
        let bits = STANDARD.decode(region["chunks"].as_str().unwrap()).unwrap();
        let set = (0..1024).filter(|bit| bits[bit / 8] & 1 << (bit % 8) != 0);
        chunks.extend(set.map(|bit| {
            let (x, z) = (bit as i32 & 31, bit as i32 >> 5);
            [number(&region["x"]) * 32 + x, number(&region["z"]) * 32 + z]
        }));
    }
    chunks
}

/// The file is over both limits of the versions before, as such a version writes it.
#[test]
fn a_far_explored_world_keeps_its_mobs() {
    let cow = mob("minecraft:cow", 8.5);
    let chunks: Vec<[i32; 2]> = (0..600_000)
        .map(|n| [n % 1000 - 1_600_500, n / 1000 + 1_500_000])
        .collect();
    let world = World::new(std::slice::from_ref(&cow), &chunks);
    assert!(std::fs::metadata(world.mob_file()).unwrap().len() > OLD_BYTES);
    for _ in 0..2 {
        let file = world.play();
        assert_eq!(file["mobs"], json!([cow]));
        assert!(
            visited(&file)
                .iter()
                .eq(&chunks.iter().copied().collect::<BTreeSet<_>>())
        );
        // So that they also open it.
        assert!(file["populated"].as_array().unwrap().len() <= OLD_CHUNKS);
        assert!(std::fs::metadata(world.mob_file()).unwrap().len() <= OLD_BYTES);
    }
}

#[test]
fn a_world_with_very_many_mobs_keeps_them_all() {
    let mobs: Vec<Value> = (0..OLD_MOBS + 1000)
        .map(|n| mob("minecraft:sheep", n as f64 + 0.5))
        .collect();
    let world = World::new(&mobs, &[[0, 0]]);
    for _ in 0..2 {
        assert_eq!(world.play()["mobs"].as_array().unwrap().len(), mobs.len());
    }
}

/// Opens a world with a cow and `others` three times: all have to stay as they were.
fn all_stay(others: &[Value]) {
    let cow = mob("minecraft:cow", 8.5);
    let (first, rest) = others.split_at(1);
    let all = [first, std::slice::from_ref(&cow), rest].concat();
    let world = World::new(&all, &[[0, 0]]);
    for _ in 0..3 {
        let file = world.play();
        let mobs = file["mobs"].as_array().unwrap();
        for mob in &all {
            assert!(mobs.contains(mob), "{mob} is not in {file}");
        }
        assert_eq!(mobs.len(), all.len());
    }
}

#[test]
fn mobs_of_a_kind_that_this_version_does_not_know_stay_as_they_were() {
    let mut wolf = mob("minecraft:wolf", 10.123_456_789_012_345);
    wolf["tame"] = json!({"owner": "5e771e12", "sits": true, "collar": [0.1, 1e-7, -3]});
    let mut giant = mob(
        "minecraft:a_mob_with_a_very_long_name_that_nobody_knows",
        1.0,
    );
    giant["health"] = json!(4000.0);
    all_stay(&[wolf, giant]);
}

#[test]
fn mobs_in_a_form_that_this_version_does_not_know_stay_as_they_were() {
    let mut pig = mob("minecraft:pig", 12.5);
    pig["health"] = json!({"now": 3, "most": 10});
    all_stay(&[pig, json!({"kind": "minecraft:allay"})]);
}

/// Numbers larger than any this version can hold, and white space: nothing in such an entry is read.
#[test]
fn an_unknown_mob_stays_to_the_letter() {
    let wolf = r#"{"kind": "minecraft:wolf", "position": [1e400, -60.0, 0.10],  "owner": 340282366920938463463374607431768211455, "name": "a \"b\" ]},{ \u00e9"}"#;
    let world = World::new(&[], &[]);
    let cow = mob("minecraft:cow", 8.5);
    let file = format!(r#"{{ "format": 1, "mobs": [ {wolf} , {cow} ], "populated": [[3, -4]] }}"#);
    std::fs::write(world.mob_file(), file).unwrap();
    for _ in 0..2 {
        let text = world.play_text();
        assert!(text.contains(wolf), "{text}");
        assert!(text.contains(r#""kind":"minecraft:cow""#), "{text}");
        assert!(text.contains(r#""populated":[[3,-4]]"#), "{text}");
    }
}

#[test]
fn a_broken_square_of_visited_chunks_takes_nothing_with_it() {
    let world = World::new(&[], &[]);
    let cow = mob("minecraft:cow", 8.5);
    let square = STANDARD.encode([255; 128]);
    let file = json!({"format": 1, "mobs": [cow], "populated": [[1, 1]], "populated_far": [
        {"x": 5, "z": 5}, 7, {"x": 9, "z": -9, "chunks": square}, {"x": 1, "z": 1, "chunks": "?"},
    ]});
    std::fs::write(world.mob_file(), file.to_string()).unwrap();
    for _ in 0..2 {
        let file = world.play();
        assert_eq!(file["mobs"], json!([cow]));
        let visited = visited(&file);
        assert_eq!(visited.len(), 1025);
        assert!(visited.contains(&[1, 1]) && visited.contains(&[9 * 32, -9 * 32 + 31]));
    }
}
