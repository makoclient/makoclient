#![allow(clippy::expect_used)]

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use mako_integrated_server::v774::worldgen::decorate::Decorator;
use mako_integrated_server::v774::worldgen::decorate::blocks::{Blocks, State};
use mako_integrated_server::v774::worldgen::decorate::data::FeatureData;
use mako_integrated_server::v774::worldgen::decorate::level::{Region, RegionChunk};
use serde_json::Value;

const MIN_Y: i32 = -64;
const HEIGHT: i32 = 128;
const ORIGIN_Y: i32 = -60;

const EXACT: [&str; 33] = [
    "birch",
    "chance_of_spruce",
    "coin",
    "flower_default",
    "forced_beehive",
    "forced_cocoa",
    "forced_trunk_vine",
    "jungle_tree_no_vine",
    "oak",
    "one_of_three",
    "patch_berry_bush",
    "patch_cactus",
    "patch_dead_bush",
    "patch_dry_grass",
    "patch_grass",
    "patch_grass_jungle",
    "patch_large_fern",
    "patch_leaf_litter",
    "patch_melon",
    "patch_pumpkin",
    "patch_sunflower",
    "patch_tall_grass",
    "pine",
    "spruce",
    "swamp_oak",
    "two_forced_beehive",
    "two_forced_cocoa",
    "two_forced_trunk_vine",
    "two_jungle_tree_no_vine",
    "two_oak",
    "two_pine",
    "two_spruce",
    "wildflowers_birch_forest",
];

type Cell = (i32, i32, i32, String);

fn flat_layers(pack: &Path, name: &str) -> Vec<String> {
    let path = pack.join(format!("data/mako/dimension/{name}.json"));
    let text = std::fs::read_to_string(path).expect("dimension");
    let json: Value = serde_json::from_str(&text).expect("dimension json");
    let mut out = Vec::new();
    for layer in json["generator"]["settings"]["layers"]
        .as_array()
        .expect("layers")
    {
        let block = layer["block"].as_str().expect("block");
        for _ in 0..layer["height"].as_u64().expect("height") {
            out.push(block.to_owned());
        }
    }
    out
}

fn ours(
    decorator: &Decorator,
    blocks: &Blocks,
    base: &[State],
    layers: &[String],
    (cx, cz): (i32, i32),
    seed: i64,
) -> BTreeSet<Cell> {
    let chunks = (0..9)
        .map(|_| RegionChunk {
            states: base.to_vec(),
            biomes: vec![0; HEIGHT as usize / 4 * 16],
        })
        .collect();
    let mut region = Region::new(
        (cx - 1, cz - 1),
        (3, 3),
        (MIN_Y, HEIGHT),
        seed,
        blocks,
        chunks,
    )
    .expect("region");
    decorator.decorate(&mut region, blocks, cx, cz);
    let (ox, oz) = (cx * 16 + 8, cz * 16 + 8);
    let mut out = BTreeSet::new();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let states = region.chunk(cx + dx, cz + dz).expect("chunk");
            for (i, &state) in states.iter().enumerate() {
                let x = (cx + dx) * 16 + (i % 16) as i32 - ox;
                let z = (cz + dz) * 16 + (i / 16 % 16) as i32 - oz;
                if !(-16..16).contains(&x) || !(-16..16).contains(&z) {
                    continue;
                }
                let info = blocks.info(state);
                let expected = layers.get(i / 256).map_or("minecraft:air", String::as_str);
                if info.block != expected {
                    out.insert((x, MIN_Y + (i / 256) as i32 - ORIGIN_Y, z, info.text.clone()));
                }
            }
        }
    }
    out
}

fn theirs(sample: &Value) -> BTreeSet<Cell> {
    sample["blocks"]
        .as_array()
        .expect("blocks")
        .iter()
        .map(|b| {
            let part = |i: usize| b[i].as_i64().expect("offset") as i32;
            let state = b[3].as_str().expect("state").to_owned();
            (part(0), part(1), part(2), state)
        })
        .collect()
}

#[test]
fn features_match_vanilla_samples() {
    let (Ok(jar), Ok(dir)) = (
        std::env::var("MAKO_WORLDGEN_JAR"),
        std::env::var("MAKO_WORLDGEN_SAMPLES"),
    ) else {
        eprintln!("MAKO_WORLDGEN_JAR or MAKO_WORLDGEN_SAMPLES not set; skipping");
        return;
    };
    let dir = Path::new(&dir);
    let pack = dir.join("pack");
    let file = std::fs::File::open(dir.join("features.json.gz")).expect("samples");
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .expect("samples");
    let samples: Value = serde_json::from_str(&text).expect("samples json");
    let seed: i64 = samples["seed"]
        .as_str()
        .expect("seed")
        .parse()
        .expect("seed number");
    let mut data = FeatureData::from_jar(Path::new(&jar)).expect("feature data");
    data.overlay_dir(&pack).expect("probe pack");

    let experiments = samples["experiments"].as_object().expect("experiments");
    let mut failed = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, experiment) in experiments {
        let layers = flat_layers(&pack, name);
        let mut blocks = Blocks::new(data.block_tags.clone());
        let biome = [format!("mako:{name}")];
        let decorator =
            Decorator::new(&data, &mut blocks, seed, &biome, &biome).expect("decorator");
        if let Some(reason) = decorator.unsupported().values().next() {
            println!("{name}: unsupported ({reason})");
            continue;
        }
        let mut base = vec![Blocks::AIR; HEIGHT as usize * 256];
        for (y, block) in layers.iter().enumerate() {
            let text = if block == "minecraft:grass_block" {
                "minecraft:grass_block[snowy=false]"
            } else {
                block
            };
            base[y * 256..(y + 1) * 256].fill(blocks.intern(text));
        }
        let all = experiment["samples"].as_array().expect("samples");
        let mut wrong = 0;
        let mut first = None;
        for sample in all {
            let chunk = (
                sample["cx"].as_i64().expect("cx") as i32,
                sample["cz"].as_i64().expect("cz") as i32,
            );
            let want = theirs(sample);
            let got = ours(&decorator, &blocks, &base, &layers, chunk, seed);
            if want == got {
                continue;
            }
            wrong += 1;
            first.get_or_insert_with(|| {
                let missing: Vec<_> = want.difference(&got).take(6).collect();
                let extra: Vec<_> = got.difference(&want).take(6).collect();
                format!("chunk {chunk:?} missing {missing:?} extra {extra:?}")
            });
        }
        println!(
            "{name}: {} of {} samples exact",
            all.len() - wrong,
            all.len()
        );
        if let Some(first) = first {
            println!("    {first}");
        }
        seen.insert(name.as_str());
        if wrong > 0 && EXACT.contains(&name.as_str()) {
            failed.push(format!("{name}: {wrong} wrong"));
        }
    }
    for name in EXACT {
        if !seen.contains(name) {
            failed.push(format!("{name}: not compared"));
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
