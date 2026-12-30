#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mako_integrated_server::v774::worldgen::decorate::Decorator;
use mako_integrated_server::v774::worldgen::decorate::blocks::{Blocks, State};
use mako_integrated_server::v774::worldgen::decorate::data::{FeatureData, biome_order};
use mako_integrated_server::v774::worldgen::decorate::level::{Region, RegionChunk};
use mako_integrated_server::v774::worldgen::{
    AIR, BiomeSource, BiomeTable, FLUID, LAVA, Options, SOLID, ShapeGenerator, WorldgenData,
    seed_from_text, zoom_seed,
};

const VANILLA_BIOMES: [&str; 2] = ["IX", "RF"];

struct Golden {
    seed_text: String,
    stage: String,
    chunks: Vec<(i32, i32)>,
    palette: Vec<String>,
    blocks: Vec<u8>,
}

fn read_golden(path: &Path) -> Golden {
    let file = std::fs::File::open(path).expect("golden file");
    let mut reader = BufReader::new(flate2::read::GzDecoder::new(file));
    let mut header = String::new();
    reader.read_line(&mut header).expect("header");
    let header: serde_json::Value = serde_json::from_str(&header).expect("header json");
    let mut blocks = Vec::new();
    reader.read_to_end(&mut blocks).expect("blocks");
    let text = |key: &str| header[key].as_str().expect("header text").to_owned();
    let list = |key: &str| header[key].as_array().expect("header list").clone();
    Golden {
        seed_text: text("seed"),
        stage: text("stage"),
        chunks: list("chunks")
            .iter()
            .map(|c| {
                let part = |i: usize| c[i].as_i64().expect("chunk position") as i32;
                (part(0), part(1))
            })
            .collect(),
        palette: list("palette")
            .iter()
            .map(|s| s.as_str().expect("palette entry").to_owned())
            .collect(),
        blocks,
    }
}

fn places_nothing(data: &FeatureData, placed: &str) -> bool {
    let feature = &data.placed[placed]["feature"];
    let feature = feature.as_str().map_or(feature, |id| &data.configured[id]);
    feature["type"] == "minecraft:no_op"
}

struct World {
    blocks: Blocks,
    decorator: Decorator,
    low: (i32, i32),
    side: (i32, i32),
    bounds: (i32, i32),
    zoom_seed: i64,
    terrain: Vec<(Vec<State>, Vec<u16>)>,
}

impl World {
    fn new(jar: &Path, golden: &Golden, pack: &Path, report: Option<&str>) -> Self {
        let seed = seed_from_text(&golden.seed_text).unwrap_or(0);
        let mut terrain_data = WorldgenData::from_jar(jar).expect("terrain data");
        terrain_data.overlay_dir(pack).expect("terrain pack");
        let mut feature_data = FeatureData::from_jar(jar).expect("feature data");
        feature_data.overlay_dir(pack).expect("feature pack");
        let shape = ShapeGenerator::new(
            &terrain_data,
            "minecraft:overworld",
            seed,
            Options::default(),
        )
        .expect("terrain");
        let source = report.map(|text| {
            let table = BiomeTable::from_report(text).expect("biome report");
            BiomeSource::new(&terrain_data, "minecraft:overworld", seed, table).expect("biomes")
        });
        let plains = vec!["minecraft:plains".to_owned()];
        let order = report.map_or(plains.clone(), |t| biome_order(t).expect("biome order"));
        let names = source.as_ref().map_or(plains, |s| s.names().to_vec());

        let mut blocks = Blocks::new(feature_data.block_tags.clone());
        let mut classes = [Blocks::AIR; 4];
        classes[usize::from(AIR)] = Blocks::AIR;
        classes[usize::from(SOLID)] = blocks.intern(&shape.default_block);
        classes[usize::from(FLUID)] = blocks.intern(&shape.default_fluid);
        classes[usize::from(LAVA)] = blocks.intern("minecraft:lava[level=0]");
        let decorator =
            Decorator::new(&feature_data, &mut blocks, seed, &order, &names).expect("features");
        let missing: Vec<&str> = decorator
            .unsupported()
            .iter()
            .filter(|(id, _)| !places_nothing(&feature_data, id))
            .map(|(_, reason)| reason.as_str())
            .collect();
        assert!(missing.is_empty(), "{missing:?}");

        let xs = || golden.chunks.iter().map(|c| c.0);
        let zs = || golden.chunks.iter().map(|c| c.1);
        let low = (
            xs().min().expect("chunks") - 2,
            zs().min().expect("chunks") - 2,
        );
        let side = (
            xs().max().expect("chunks") + 3 - low.0,
            zs().max().expect("chunks") + 3 - low.1,
        );
        let all: Vec<(i32, i32)> = (0..side.0 * side.1)
            .map(|i| (low.0 + i % side.0, low.1 + i / side.0))
            .collect();
        let shapes = Mutex::new(vec![Vec::new(); all.len()]);
        shape.generate_many(&all, |i, ours| {
            let states = ours.iter().map(|&c| classes[usize::from(c)]).collect();
            shapes.lock().expect("shapes")[i] = states;
        });
        let cells = shape.column_len() / 64;
        let mut eval = source.as_ref().map(BiomeSource::new_eval);
        let terrain = shapes
            .into_inner()
            .expect("shapes")
            .into_iter()
            .zip(&all)
            .map(|(states, &(cx, cz))| {
                let mut biomes = vec![0u16; cells];
                if let (Some(source), Some(eval)) = (&source, &mut eval) {
                    source.fill_chunk(eval, cx, cz, &mut biomes);
                }
                (states, biomes)
            })
            .collect();
        Self {
            blocks,
            decorator,
            low,
            side,
            bounds: (shape.min_y, shape.height),
            zoom_seed: zoom_seed(seed),
            terrain,
        }
    }

    fn decorate(&self, reverse: bool) -> Region {
        let chunks = self
            .terrain
            .iter()
            .map(|(states, biomes)| RegionChunk {
                states: states.clone(),
                biomes: biomes.clone(),
            })
            .collect();
        let mut region = Region::new(
            self.low,
            self.side,
            self.bounds,
            self.zoom_seed,
            &self.blocks,
            chunks,
        )
        .expect("region");
        let mut order: Vec<(i32, i32)> = (1..self.side.0 - 1)
            .flat_map(|x| (1..self.side.1 - 1).map(move |z| (x, z)))
            .map(|(x, z)| (self.low.0 + x, self.low.1 + z))
            .collect();
        if reverse {
            order.reverse();
        }
        for (cx, cz) in order {
            self.decorator.decorate(&mut region, &self.blocks, cx, cz);
        }
        region
    }
}

struct Outcome {
    decorated: u64,
    wrong: u64,
    order_dependent: u64,
}

fn compare(world: &World, golden: &Golden) -> Outcome {
    let forward = world.decorate(false);
    let backward = world.decorate(true);
    let column = world.bounds.1 as usize * 256;
    assert_eq!(golden.blocks.len(), golden.chunks.len() * column);
    let mut outcome = Outcome {
        decorated: 0,
        wrong: 0,
        order_dependent: 0,
    };
    let mut kinds: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut chunks_wrong = 0;
    let mut first = Vec::new();
    let mut from_order = [0u64; 2];
    for (i, &(cx, cz)) in golden.chunks.iter().enumerate() {
        let theirs = &golden.blocks[i * column..(i + 1) * column];
        let a = forward.chunk(cx, cz).expect("chunk");
        let b = backward.chunk(cx, cz).expect("chunk");
        let base = ((cz - world.low.1) * world.side.0 + cx - world.low.0) as usize;
        let base = &world.terrain[base].0;
        let before = outcome.wrong;
        for k in 0..column {
            let want = golden.palette[usize::from(theirs[k])].as_str();
            let text = |state: State| world.blocks.info(state).text.as_str();
            let (ours, other) = (text(a[k]), text(b[k]));
            outcome.decorated += u64::from(want != text(base[k]) || a[k] != base[k]);
            from_order[0] += u64::from(ours != want);
            from_order[1] += u64::from(other != want);
            if ours == want && other == want {
                continue;
            }
            if ours == want || other == want {
                outcome.order_dependent += 1;
                continue;
            }
            outcome.wrong += 1;
            *kinds.entry((want.to_owned(), ours.to_owned())).or_default() += 1;
            if first.len() < 20 {
                let x = cx * 16 + (k % 16) as i32;
                let z = cz * 16 + (k / 16 % 16) as i32;
                let y = world.bounds.0 + (k / 256) as i32;
                first.push(format!("({x}, {y}, {z}) vanilla {want} ours {ours}"));
            }
        }
        chunks_wrong += usize::from(outcome.wrong > before);
    }
    println!(
        "stage {} seed {}: {} decorated blocks, {} wrong in {chunks_wrong} of {} chunks, {} depend on the chunk order ({} and {} differ in each order)",
        golden.stage,
        golden.seed_text,
        outcome.decorated,
        outcome.wrong,
        golden.chunks.len(),
        outcome.order_dependent,
        from_order[0],
        from_order[1],
    );
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for ((want, ours), n) in kinds.iter().take(25) {
        println!("    vanilla {want} / ours {ours}: {n}");
    }
    for line in first {
        println!("    {line}");
    }
    outcome
}

#[test]
fn decoration_matches_vanilla() {
    let (Ok(jar), Ok(dir)) = (
        std::env::var("MAKO_WORLDGEN_JAR"),
        std::env::var("MAKO_WORLDGEN_FEATURES"),
    ) else {
        eprintln!("MAKO_WORLDGEN_JAR or MAKO_WORLDGEN_FEATURES not set; skipping");
        return;
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("golden dir")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".blocks.gz"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no golden worlds in {dir}");
    let mut failed = Vec::new();
    for file in files {
        let golden = read_golden(&file);
        let report = VANILLA_BIOMES.contains(&golden.stage.as_str()).then(|| {
            let path = std::env::var("MAKO_WORLDGEN_BIOME_PARAMS").expect("biome report path");
            std::fs::read_to_string(path).expect("biome report")
        });
        let pack = Path::new(&dir).join(format!("{}.datapack", golden.stage));
        assert!(pack.is_dir(), "no data pack for stage {}", golden.stage);
        let world = World::new(Path::new(&jar), &golden, &pack, report.as_deref());
        let outcome = compare(&world, &golden);
        assert!(outcome.decorated > 0, "nothing was decorated");
        if outcome.wrong > 0 {
            failed.push(format!(
                "{} {}: {}",
                golden.stage, golden.seed_text, outcome.wrong
            ));
        }
    }
    assert!(failed.is_empty(), "wrong blocks: {failed:?}");
}
