//! Vanilla 1.21.11 terrain against golden worlds made by the real server (`tools/worldgen-oracle`).
//!
//! Needs the player's game jar for the worldgen JSON (`MAKO_WORLDGEN_JAR`); skipped without it.
//! With `MAKO_WORLDGEN_GOLDEN` (a folder of `<seed>-<stage>.blocks.gz` from the oracle) every block
//! is compared and a report is printed; without it the committed per-section hashes in
//! `tests/golden/1.21.11/` are compared. `MAKO_WORLDGEN_BLEND=all` runs every blended-noise
//! seeding hypothesis and reports each. The exact-chunk share may never drop below
//! `tests/golden/1.21.11/ratchet.txt`. With `MAKO_WORLDGEN_SEEDS` and `MAKO_WORLDGEN_STAGES` (the
//! oracle workflow sets both) a world that is missing from the folder is a failure too.

#![allow(clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mako_integrated_server::v774::worldgen::{
    AIR, BiomeEval, BiomeSource, BiomeTable, BlendedSeed, FLUID, LAVA, Options, SOLID,
    ShapeGenerator, WorldgenData, seed_from_text,
};
use sha2::{Digest, Sha256};

const OTHER: u8 = 255;
const SECTION: usize = 4096;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/1.21.11")
}

struct Golden {
    seed_text: String,
    stage: String,
    preset: String,
    min_section: i32,
    sections: usize,
    chunks: Vec<(i32, i32)>,
    palette: Vec<String>,
    blocks: Vec<u8>,
}

fn read_golden(path: &Path) -> Golden {
    let file = std::fs::File::open(path).expect("golden file");
    let mut reader = BufReader::new(flate2::read::GzDecoder::new(file));
    let mut header = String::new();
    reader.read_line(&mut header).expect("header");
    let h: serde_json::Value = serde_json::from_str(&header).expect("header json");
    let mut blocks = Vec::new();
    reader.read_to_end(&mut blocks).expect("blocks");
    let chunks = h["chunks"]
        .as_array()
        .expect("chunks")
        .iter()
        .map(|c| {
            (
                c[0].as_i64().unwrap_or_default() as i32,
                c[1].as_i64().unwrap_or_default() as i32,
            )
        })
        .collect();
    Golden {
        seed_text: h["seed"].as_str().unwrap_or_default().to_owned(),
        stage: h["stage"].as_str().unwrap_or_default().to_owned(),
        preset: h["preset"].as_str().unwrap_or("normal").to_owned(),
        min_section: h["min_section"].as_i64().unwrap_or(-4) as i32,
        sections: h["sections"].as_u64().unwrap_or(24) as usize,
        chunks,
        palette: h["palette"]
            .as_array()
            .expect("palette")
            .iter()
            .map(|s| s.as_str().unwrap_or_default().to_owned())
            .collect(),
        blocks,
    }
}

fn class_of(state: &str, default_block: &str) -> u8 {
    if state == "minecraft:air" {
        AIR
    } else if state == default_block {
        SOLID
    } else if state.starts_with("minecraft:water") {
        FLUID
    } else if state.starts_with("minecraft:lava") {
        LAVA
    } else {
        OTHER
    }
}

fn class_name(c: u8) -> &'static str {
    match c {
        AIR => "air",
        SOLID => "solid",
        FLUID => "water",
        LAVA => "lava",
        _ => "other",
    }
}

fn state_id(state: &str) -> u32 {
    let d = Sha256::digest(state.as_bytes());
    u32::from_le_bytes([d[0], d[1], d[2], d[3]])
}

/// Same hash as the oracle: SHA-256 over 4096 little-endian state ids, first 8 bytes as u64 LE.
fn section_hash(classes: &[u8], ids: &[u32; 4]) -> String {
    let mut h = Sha256::new();
    for &c in classes {
        h.update(ids[c.min(3) as usize].to_le_bytes());
    }
    let d = h.finalize();
    let mut b = [0u8; 8];
    b.copy_from_slice(&d[..8]);
    format!("{:016x}", u64::from_le_bytes(b))
}

fn blend_variants() -> Vec<(&'static str, BlendedSeed)> {
    let all = [
        ("terrain", BlendedSeed::TerrainHash),
        ("world", BlendedSeed::WorldSeed),
        ("java", BlendedSeed::JavaWorldSeed),
    ];
    match std::env::var("MAKO_WORLDGEN_BLEND").as_deref() {
        Ok("all") => all.to_vec(),
        Ok(name) => all.iter().copied().filter(|(n, _)| *n == name).collect(),
        Err(_) => vec![all[0]],
    }
}

struct Stats {
    blocks: u64,
    wrong: u64,
    sections: u64,
    exact_sections: u64,
    chunks: u64,
    exact_chunks: u64,
    kinds: BTreeMap<(u8, u8), u64>,
    by_y: BTreeMap<i32, u64>,
    first: Vec<(i32, i32, i32, u8, u8)>,
    map: Vec<char>,
    /// The chunk with the most wrong blocks: (wrong, index, vanilla classes, ours).
    worst: (u64, usize, Vec<u8>, Vec<u8>),
}

fn compare(shape: &ShapeGenerator, golden: &Golden, report: &mut String) -> Stats {
    let classes: Vec<u8> = golden
        .palette
        .iter()
        .map(|s| class_of(s, &shape.default_block))
        .collect();
    let column = golden.sections * SECTION;
    assert_eq!(column, shape.column_len(), "height differs from the oracle");
    let min_y = golden.min_section * 16;
    assert_eq!(min_y, shape.min_y);
    let stats = Mutex::new(Stats {
        blocks: 0,
        wrong: 0,
        sections: 0,
        exact_sections: 0,
        chunks: 0,
        exact_chunks: 0,
        kinds: BTreeMap::new(),
        by_y: BTreeMap::new(),
        first: Vec::new(),
        map: vec!['?'; golden.chunks.len()],
        worst: (0, 0, Vec::new(), Vec::new()),
    });
    let start = std::time::Instant::now();
    shape.generate_many(&golden.chunks, |i, ours| {
        let (cx, cz) = golden.chunks[i];
        let theirs = &golden.blocks[i * column..(i + 1) * column];
        let mut wrong = 0u64;
        let mut exact_sections = 0u64;
        let mut local: Vec<(i32, i32, i32, u8, u8)> = Vec::new();
        let mut kinds: BTreeMap<(u8, u8), u64> = BTreeMap::new();
        let mut by_y: BTreeMap<i32, u64> = BTreeMap::new();
        for s in 0..golden.sections {
            let mut section_ok = true;
            for j in 0..SECTION {
                let k = s * SECTION + j;
                let want = classes[theirs[k] as usize];
                let got = ours[k];
                if want != got {
                    section_ok = false;
                    wrong += 1;
                    let y = min_y + (k / 256) as i32;
                    *kinds.entry((want, got)).or_default() += 1;
                    *by_y.entry(y).or_default() += 1;
                    if local.len() < 20 {
                        let x = cx * 16 + (k % 16) as i32;
                        let z = cz * 16 + ((k / 16) % 16) as i32;
                        local.push((x, y, z, want, got));
                    }
                }
            }
            if section_ok {
                exact_sections += 1;
            }
        }
        let mut st = stats.lock().expect("stats");
        st.blocks += column as u64;
        st.wrong += wrong;
        st.sections += golden.sections as u64;
        st.exact_sections += exact_sections;
        st.chunks += 1;
        if wrong == 0 {
            st.exact_chunks += 1;
        }
        for (k, v) in kinds {
            *st.kinds.entry(k).or_default() += v;
        }
        for (k, v) in by_y {
            *st.by_y.entry(k).or_default() += v;
        }
        if st.first.len() < 20 {
            st.first.extend(local.into_iter().take(20));
        }
        if wrong > st.worst.0 {
            let want: Vec<u8> = theirs.iter().map(|&b| classes[b as usize]).collect();
            st.worst = (wrong, i, want, ours.to_vec());
        }
        st.map[i] = if wrong == 0 {
            '#'
        } else if wrong < 100 {
            '+'
        } else {
            '.'
        };
    });
    let st = stats.into_inner().expect("stats");
    if st.worst.0 > 0 {
        let (wrong, i, want, got) = &st.worst;
        let (cx, cz) = golden.chunks[*i];
        // The layer with most mismatches, as a 16x16 grid: ' ' same, 'V' only vanilla solid,
        // 'O' only ours solid, '~' other difference.
        let mut best = (0usize, 0usize);
        for ly in 0..column / 256 {
            let n = (0..256)
                .filter(|j| want[ly * 256 + j] != got[ly * 256 + j])
                .count();
            if n > best.1 {
                best = (ly, n);
            }
        }
        let _ = writeln!(
            report,
            "    worst chunk ({cx}, {cz}): {wrong} wrong; layer y {} (x right, z down):",
            min_y + best.0 as i32
        );
        for z in 0..16 {
            let row: String = (0..16)
                .map(|x| {
                    let k = best.0 * 256 + z * 16 + x;
                    match (want[k] == SOLID, got[k] == SOLID, want[k] == got[k]) {
                        (_, _, true) => {
                            if want[k] == SOLID {
                                '#'
                            } else {
                                '.'
                            }
                        }
                        (true, false, _) => 'V',
                        (false, true, _) => 'O',
                        _ => '~',
                    }
                })
                .collect();
            let _ = writeln!(report, "      {row}");
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let _ = writeln!(
        report,
        "  {} chunks in {secs:.2} s ({:.0} chunks/s on {} threads)",
        st.chunks,
        st.chunks as f64 / secs.max(1e-9),
        std::thread::available_parallelism().map_or(1, |n| n.get())
    );
    st
}

fn pct(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 * 100.0 / b as f64
    }
}

/// The lowest share allowed for a stage. The `P_` probes are parts of S0 and share its line.
fn ratchet(stage: &str) -> f64 {
    let text = std::fs::read_to_string(golden_dir().join("ratchet.txt")).expect("ratchet.txt");
    let line = |name: &str| -> Option<f64> {
        text.lines().find_map(|l| {
            let mut it = l.split_whitespace();
            (it.next()? == name).then(|| it.next()?.parse().ok())?
        })
    };
    let probe = || stage.starts_with("P_").then(|| line("S0")).flatten();
    line(stage)
        .or_else(probe)
        .unwrap_or_else(|| panic!("ratchet.txt has no line for stage {stage}"))
}

type Worlds = BTreeSet<(String, String)>;

/// The worlds that `MAKO_WORLDGEN_SEEDS` and `MAKO_WORLDGEN_STAGES` ask for and `found` lacks.
fn missing_worlds(found: &Worlds, biome_stage: bool) -> Vec<String> {
    let seeds = std::env::var("MAKO_WORLDGEN_SEEDS").unwrap_or_default();
    let stages = std::env::var("MAKO_WORLDGEN_STAGES").unwrap_or_default();
    stages
        .split_whitespace()
        .filter(|stage| (*stage == "B0") == biome_stage)
        .flat_map(|stage| seeds.split_whitespace().map(move |seed| (seed, stage)))
        .filter(|(seed, stage)| !found.contains(&((*seed).to_owned(), (*stage).to_owned())))
        .map(|(seed, stage)| {
            format!("the real server's world is missing: seed {seed} stage {stage}")
        })
        .collect()
}

/// Rows for the workflow's job summary, next to the report.
fn write_table(name: &str, rows: &str) {
    if let Ok(path) = std::env::var("MAKO_WORLDGEN_REPORT") {
        let _ = std::fs::write(Path::new(&path).with_file_name(name), rows);
    }
}

#[test]
fn terrain_shape_matches_vanilla() {
    let Ok(jar) = std::env::var("MAKO_WORLDGEN_JAR") else {
        eprintln!("MAKO_WORLDGEN_JAR not set; skipping (the oracle workflow sets it)");
        return;
    };
    let data = WorldgenData::from_jar(Path::new(&jar)).expect("worldgen data from the jar");
    let mut report = String::new();
    let mut summary = String::new();
    let mut failures = Vec::new();

    if let Ok(dir) = std::env::var("MAKO_WORLDGEN_GOLDEN") {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("golden dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().ends_with(".blocks.gz"))
            .collect();
        files.sort();
        let mut found = Worlds::new();
        if files.is_empty() {
            let missing = missing_worlds(&found, false);
            assert!(missing.is_empty(), "{}", missing.join("\n"));
            // A biome-only run (stage B0); `biomes_match_vanilla` compares it.
            eprintln!("no .blocks.gz in {dir}; nothing to compare for the terrain shape");
            return;
        }
        for file in files {
            let golden = read_golden(&file);
            assert!(!golden.chunks.is_empty(), "{} is empty", file.display());
            found.insert((golden.seed_text.clone(), golden.stage.clone()));
            let floor = ratchet(&golden.stage);
            let seed = seed_from_text(&golden.seed_text).unwrap_or(0);
            // The stage's own noise settings and density overrides, written by the oracle.
            let suffix = if golden.preset == "normal" {
                String::new()
            } else {
                format!("-{}", golden.preset)
            };
            let settings = match golden.preset.as_str() {
                "normal" => "minecraft:overworld".to_owned(),
                other => format!("minecraft:{other}"),
            };
            let pack = Path::new(&dir).join(format!("{}{suffix}.datapack", golden.stage));
            let mut stage_data = data.clone();
            if pack.is_dir() {
                stage_data.overlay_dir(&pack).expect("stage data pack");
            }
            let data = &stage_data;
            for (name, blend) in blend_variants() {
                let options = Options {
                    blended_seed: blend,
                };
                let shape = ShapeGenerator::new(data, &settings, seed, options).expect("generator");
                let _ = writeln!(
                    report,
                    "seed {} ({seed}) stage {} preset {} blend {name}",
                    golden.seed_text, golden.stage, golden.preset
                );
                let st = compare(&shape, &golden, &mut report);
                let exact = pct(st.exact_chunks, st.chunks);
                if exact < floor {
                    failures.push(format!(
                        "seed {} stage {} preset {} blend {name}: exact chunks {exact:.2} % fell below the ratchet {floor:.2} %",
                        golden.seed_text, golden.stage, golden.preset
                    ));
                }
                let mut e = shape.new_eval();
                let mut out = vec![0u8; shape.column_len()];
                let timed = &golden.chunks[..golden.chunks.len().min(64)];
                let start = std::time::Instant::now();
                for &(cx, cz) in timed {
                    shape.generate(cx, cz, &mut e, &mut out);
                }
                let ms = start.elapsed().as_secs_f64() * 1000.0 / timed.len() as f64;
                let _ = writeln!(
                    summary,
                    "| {} | {} | blocks | {:.4} % | {} of {} | {exact:.2} % | {floor} % | {ms:.2} ms |",
                    golden.seed_text,
                    golden.stage,
                    pct(st.blocks - st.wrong, st.blocks),
                    st.wrong,
                    st.blocks
                );
                let _ = writeln!(
                    report,
                    "  blocks {:.4} % ({} wrong of {}), sections {:.2} % exact, chunks {exact:.2} % exact",
                    pct(st.blocks - st.wrong, st.blocks),
                    st.wrong,
                    st.blocks,
                    pct(st.exact_sections, st.sections)
                );
                for ((want, got), n) in &st.kinds {
                    let _ = writeln!(
                        report,
                        "    vanilla {} / ours {}: {n}",
                        class_name(*want),
                        class_name(*got)
                    );
                }
                let worst_y: Vec<String> = {
                    let mut v: Vec<(&i32, &u64)> = st.by_y.iter().collect();
                    v.sort_by(|a, b| b.1.cmp(a.1));
                    v.iter().take(8).map(|(y, n)| format!("y{y}:{n}")).collect()
                };
                let _ = writeln!(report, "    most wrong at {}", worst_y.join(" "));
                let mut e = shape.new_eval();
                let mut column = vec![0.0; shape.height as usize];
                for (x, y, z, want, got) in &st.first {
                    shape.prepare_chunk(x >> 4, z >> 4, &mut e);
                    shape.column_density(x >> 4, z >> 4, x & 15, z & 15, &mut e, &mut column);
                    let _ = writeln!(
                        report,
                        "    ({x}, {y}, {z}) vanilla {} ours {} (our density {:.3e})",
                        class_name(*want),
                        class_name(*got),
                        column[(y - shape.min_y) as usize]
                    );
                }
                let side = (golden.chunks.len() as f64).sqrt() as usize;
                if side * side == golden.chunks.len() {
                    let _ = writeln!(report, "    chunk map (# exact, + <100 wrong, . more):");
                    for row in st.map.chunks(side) {
                        let _ = writeln!(report, "    {}", row.iter().collect::<String>());
                    }
                }
            }
        }
        failures.extend(missing_worlds(&found, false));
    } else {
        // Committed hashes only.
        let mut found = false;
        for entry in std::fs::read_dir(golden_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".hashes") else {
                continue;
            };
            let Some((seed_text, stage)) = stem.rsplit_once('-') else {
                continue;
            };
            found = true;
            let seed = seed_from_text(seed_text).unwrap_or(0);
            let shape = ShapeGenerator::new(&data, "minecraft:overworld", seed, Options::default())
                .expect("generator");
            let ids = [
                state_id("minecraft:air"),
                state_id(&shape.default_block),
                state_id(&shape.default_fluid),
                state_id("minecraft:lava[level=0]"),
            ];
            let text = std::fs::read_to_string(&path).expect("hashes");
            let rows: Vec<(i32, i32, Vec<String>)> = text
                .lines()
                .filter(|l| !l.starts_with('#') && !l.is_empty())
                .map(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    (
                        f[0].parse().unwrap_or_default(),
                        f[1].parse().unwrap_or_default(),
                        f[2..].iter().map(|s| (*s).to_owned()).collect(),
                    )
                })
                .collect();
            let chunks: Vec<(i32, i32)> = rows.iter().map(|r| (r.0, r.1)).collect();
            let exact = Mutex::new((0u64, 0u64, 0u64));
            shape.generate_many(&chunks, |i, ours| {
                let mut ok = 0u64;
                for (s, want) in rows[i].2.iter().enumerate() {
                    if section_hash(&ours[s * SECTION..(s + 1) * SECTION], &ids) == *want {
                        ok += 1;
                    }
                }
                let mut e = exact.lock().expect("exact");
                e.0 += ok;
                e.1 += rows[i].2.len() as u64;
                if ok == rows[i].2.len() as u64 {
                    e.2 += 1;
                }
            });
            let (ok, total, chunks_ok) = exact.into_inner().expect("exact");
            let exact_chunks = pct(chunks_ok, chunks.len() as u64);
            let floor = ratchet(stage);
            if exact_chunks < floor {
                failures.push(format!(
                    "seed {seed_text} stage {stage}: exact chunks {exact_chunks:.2} % fell below the ratchet {floor:.2} %"
                ));
            }
            let _ = writeln!(
                report,
                "seed {seed_text} stage {stage}: sections {:.2} % exact, chunks {exact_chunks:.2} % exact",
                pct(ok, total)
            );
        }
        if !found {
            // Nothing to compare: show the top solid block of a few columns and the speed.
            let shape = ShapeGenerator::new(&data, "minecraft:overworld", 0, Options::default())
                .expect("generator");
            let chunks: Vec<(i32, i32)> = (-4..4)
                .flat_map(|cx| (-4..4).map(move |cz| (cx, cz)))
                .collect();
            let start = std::time::Instant::now();
            let tops = Mutex::new(vec![0i32; chunks.len()]);
            shape.generate_many(&chunks, |i, ours| {
                let top = (0..shape.height)
                    .rev()
                    .find(|ly| ours[(*ly as usize) * 256] == SOLID)
                    .map_or(shape.min_y, |ly| shape.min_y + ly);
                tops.lock().expect("tops")[i] = top;
            });
            let secs = start.elapsed().as_secs_f64();
            println!(
                "no committed hashes; seed 0, 64 chunks in {secs:.2} s; top solid at each chunk's corner: {:?}",
                tops.into_inner().expect("tops")
            );
            return;
        }
    }

    println!("{report}");
    if let Ok(path) = std::env::var("MAKO_WORLDGEN_REPORT") {
        let _ = std::fs::write(path, &report);
    }
    write_table("blocks.md", &summary);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Speed of the shape generator (prints only): one thread split into passes, then all cores.
#[test]
fn terrain_shape_speed() {
    let Ok(jar) = std::env::var("MAKO_WORLDGEN_JAR") else {
        return;
    };
    let data = WorldgenData::from_jar(Path::new(&jar)).expect("worldgen data from the jar");
    let shape = ShapeGenerator::new(&data, "minecraft:overworld", 0, Options::default())
        .expect("generator");
    let mut e = shape.new_eval();
    let mut out = vec![0u8; shape.column_len()];
    let mut density = vec![0.0; shape.height as usize];
    let n = 32;
    let mut corners = std::time::Duration::ZERO;
    let mut blocks = std::time::Duration::ZERO;
    for i in 0..n {
        let (cx, cz) = (i % 8 - 4, i / 8 - 2);
        let t = std::time::Instant::now();
        shape.prepare_chunk(cx, cz, &mut e);
        corners += t.elapsed();
        let t = std::time::Instant::now();
        for lz in 0..16 {
            for lx in 0..16 {
                shape.column_density(cx, cz, lx, lz, &mut e, &mut density);
            }
        }
        blocks += t.elapsed();
    }
    let start = std::time::Instant::now();
    for i in 0..n {
        shape.generate(i % 8 - 4, i / 8 + 10, &mut e, &mut out);
    }
    let single = start.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
    let chunks: Vec<(i32, i32)> = (0..256).map(|i| (i % 16 + 40, i / 16)).collect();
    let start = std::time::Instant::now();
    shape.generate_many(&chunks, |_, _| {});
    let all = start.elapsed().as_secs_f64();
    println!(
        "speed: one thread {single:.2} ms/chunk (corners {:.2} ms, blocks {:.2} ms); all cores {:.0} chunks/s",
        corners.as_secs_f64() * 1000.0 / f64::from(n),
        blocks.as_secs_f64() * 1000.0 / f64::from(n),
        256.0 / all
    );
}

// ---------------------------------------------------------------- biomes (stage B0)

const TESTDATA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mako-integrated-server/src/v774/worldgen/testdata/"
);

/// The overworld biome parameter list from the data generator (`MAKO_WORLDGEN_BIOME_PARAMS`).
fn biome_table() -> Option<BiomeTable> {
    let path = std::env::var("MAKO_WORLDGEN_BIOME_PARAMS").ok()?;
    let text = std::fs::read_to_string(&path).expect("biome parameter report");
    Some(BiomeTable::from_report(&text).expect("biome parameter report"))
}

/// cubiomes knows the 1.21.4 table, where 20 entries that are pale garden in 1.21.11 were dark
/// forest (same ranges, other biome). Those are the only allowed differences.
fn same_biome(cubiomes: &str, ours: &str) -> bool {
    let ours = ours.trim_start_matches("minecraft:");
    cubiomes == ours || (cubiomes == "dark_forest" && ours == "pale_garden")
}

/// Lookups in climate space against cubiomes `climateToBiome` (no previous result), many of them
/// exact ties between neighbouring entries.
#[test]
fn biome_lookup_matches_cubiomes() {
    let Some(table) = biome_table() else {
        eprintln!("MAKO_WORLDGEN_BIOME_PARAMS not set; skipping");
        return;
    };
    let text = std::fs::read_to_string(format!("{TESTDATA}cubiomes_lookup.txt")).expect("table");
    let mut rows = 0;
    let mut ties = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let mut p = [0i64; 7];
        for (k, v) in p.iter_mut().take(6).enumerate() {
            *v = f[k].parse().expect("number");
        }
        let ours = &table.names()[usize::from(table.search(&p, &mut None))];
        let tie = table.is_tie(&p);
        assert!(tie || same_biome(f[6], ours), "{line}: ours {ours}");
        assert_eq!(
            table.search(&p, &mut None),
            table.search_brute(&p),
            "{line}"
        );
        ties += usize::from(tie);
        rows += 1;
    }
    assert_eq!(rows, 400);
    println!("biome lookup: {rows} points, {ties} ties, every other one matches cubiomes");
}

/// Climate values and biomes at quart cells against cubiomes `sampleBiomeNoise`.
#[test]
fn climate_matches_cubiomes() {
    let (Ok(jar), Some(table)) = (std::env::var("MAKO_WORLDGEN_JAR"), biome_table()) else {
        eprintln!("MAKO_WORLDGEN_JAR or MAKO_WORLDGEN_BIOME_PARAMS not set; skipping");
        return;
    };
    let data = WorldgenData::from_jar(Path::new(&jar)).expect("worldgen data from the jar");
    let text = std::fs::read_to_string(format!("{TESTDATA}cubiomes_biomes.txt")).expect("table");
    let mut sources: BTreeMap<(i64, bool), (BiomeSource, BiomeEval)> = BTreeMap::new();
    let mut rows = 0;
    let mut depth_off_by_one = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let n: Vec<i64> = f[..11].iter().map(|v| v.parse().expect("number")).collect();
        let (seed, large) = (n[0], n[1] == 1);
        let (source, be) = sources.entry((seed, large)).or_insert_with(|| {
            let settings = if large {
                "minecraft:large_biomes"
            } else {
                "minecraft:overworld"
            };
            let s = BiomeSource::new(&data, settings, seed, table.clone()).expect("biome source");
            let be = s.new_eval();
            (s, be)
        });
        let (x, y, z) = (n[2] as i32, n[3] as i32, n[4] as i32);
        let p = source.climate(be, x, y, z);
        // The five noise values are bit-exact. cubiomes computes depth with its own formula
        // (`1 - 4y/128 - 83/160 + (spline + 0.015F)`, the 0.015 added in float), while the
        // router adds the JSON constant -0.5037500262260437 to the spline in double. Where the
        // depth sits on a 1/10000 step (ocean offsets are constants) the two land on either side
        // of it, about 2.4e-8 apart, and the quantized depths differ by one. We keep the router's
        // arithmetic: the terrain shape (stage S0), built from the same offset, is exact, and
        // stage B0 matches every cell with it.
        let five = [0, 1, 2, 3, 5];
        assert!(
            five.iter().all(|&k| p[k] == n[5 + k]),
            "{line}: climate {:?}",
            &p[..6]
        );
        if p[4] != n[9] {
            assert!((p[4] - n[9]).abs() <= 1, "{line}: depth {}", p[4]);
            println!(
                "  depth off by one at {line}: ours {:.9}",
                source.climate_raw(be, x, y, z)[4] * 10_000.0
            );
            depth_off_by_one += 1;
            rows += 1;
            continue;
        }
        let ours = &source.names()[usize::from(source.table().search(&p, &mut None))];
        assert!(
            source.table().is_tie(&p) || same_biome(f[11], ours),
            "{line}: ours {ours}"
        );
        rows += 1;
    }
    assert_eq!(rows, 192);
    assert!(
        depth_off_by_one <= 20,
        "{depth_off_by_one} depths off by one"
    );
    println!("climate: {rows} cells match cubiomes ({depth_off_by_one} depths off by one)");
}

/// Biomes per quart cell against the vanilla server's region files (oracle stage B0).
#[test]
fn biomes_match_vanilla() {
    let (Ok(jar), Ok(dir)) = (
        std::env::var("MAKO_WORLDGEN_JAR"),
        std::env::var("MAKO_WORLDGEN_GOLDEN"),
    ) else {
        eprintln!("MAKO_WORLDGEN_JAR or MAKO_WORLDGEN_GOLDEN not set; skipping");
        return;
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("golden dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let s = p.to_string_lossy();
            s.ends_with(".biomes.gz") && (s.contains("-B0.") || s.contains("-B0-"))
        })
        .collect();
    files.sort();
    let mut found = Worlds::new();
    if files.is_empty() {
        let missing = missing_worlds(&found, true);
        assert!(missing.is_empty(), "{}", missing.join("\n"));
        eprintln!("no B0 .biomes.gz in {dir}; skipping");
        return;
    }
    let table = biome_table().expect("MAKO_WORLDGEN_BIOME_PARAMS must be set for stage B0");
    let data = WorldgenData::from_jar(Path::new(&jar)).expect("worldgen data from the jar");
    let mut report = String::new();
    let mut summary = String::new();
    let mut worst = 100.0f64;
    let floor = ratchet("B0");
    for file in files {
        // Same layout as the block files: header line, then one byte per cell.
        let golden = read_golden(&file);
        assert!(!golden.chunks.is_empty(), "{} is empty", file.display());
        found.insert((golden.seed_text.clone(), golden.stage.clone()));
        let seed = seed_from_text(&golden.seed_text).unwrap_or(0);
        let settings = match golden.preset.as_str() {
            "normal" => "minecraft:overworld".to_owned(),
            other => format!("minecraft:{other}"),
        };
        let source = BiomeSource::new(&data, &settings, seed, table.clone()).expect("source");
        assert_eq!(
            source.sections(),
            golden.sections,
            "height differs from the oracle"
        );
        assert_eq!(source.min_section(), golden.min_section);
        let per_chunk = golden.sections * 64;
        let mut be = source.new_eval();
        let mut probe = source.new_eval();
        let mut ours = vec![0u16; per_chunk];
        let (mut wrong, mut wrong_ties, mut wrong_nocache) = (0u64, 0u64, 0u64);
        let mut first = Vec::new();
        let mut fill = std::time::Duration::ZERO;
        for (i, &(cx, cz)) in golden.chunks.iter().enumerate() {
            let t = std::time::Instant::now();
            source.fill_chunk(&mut be, cx, cz, &mut ours);
            fill += t.elapsed();
            let theirs = &golden.blocks[i * per_chunk..(i + 1) * per_chunk];
            for (k, (&o, &t)) in ours.iter().zip(theirs).enumerate() {
                let want = &golden.palette[usize::from(t)];
                let got = &source.names()[usize::from(o)];
                let j = k % 64;
                let qx = cx * 4 + (j & 3) as i32;
                let qz = cz * 4 + ((j >> 2) & 3) as i32;
                let qy = (golden.min_section + (k / 64) as i32) * 4 + (j >> 4) as i32;
                let p = source.climate(&mut probe, qx, qy, qz);
                let nocache = &source.names()[usize::from(source.table().search(&p, &mut None))];
                if nocache != want {
                    wrong_nocache += 1;
                }
                if want != got {
                    wrong += 1;
                    let closest = source.table().closest_biomes(&p);
                    let tie = closest.len() > 1;
                    wrong_ties += u64::from(tie);
                    if first.len() < 20 {
                        // The cell's neighbours in the chunk at the same Y (vanilla's result).
                        let near = |dx: i32, dz: i32| -> String {
                            let (lx, lz) = ((j & 3) as i32 + dx, ((j >> 2) & 3) as i32 + dz);
                            if !(0..4).contains(&lx) || !(0..4).contains(&lz) {
                                return "-".into();
                            }
                            let n = (k / 64) * 64 + (j >> 4 << 4) + (lz as usize) * 4 + lx as usize;
                            golden.palette[usize::from(theirs[n])].replace("minecraft:", "")
                        };
                        let tied: Vec<&str> = closest
                            .iter()
                            .map(|&b| source.names()[usize::from(b)].as_str())
                            .collect();
                        first.push(format!(
                            "    quart ({qx}, {qy}, {qz}) vanilla {want} ours {got}{} climate {:?}; closest {tied:?}; vanilla at x-1 {} z-1 {}",
                            if tie { " (tie)" } else { "" },
                            &p[..6],
                            near(-1, 0),
                            near(0, -1)
                        ));
                    }
                }
            }
        }
        if std::env::var("MAKO_BIOME_ORDERS").is_ok() {
            // Which cell order and cache lifetime reproduce vanilla's tie choices.
            let ys = golden.sections * 4;
            let mut orders: Vec<(&str, Vec<usize>)> = Vec::new();
            let idx = |y: usize, z: usize, x: usize| (y >> 2) * 64 + ((y & 3) << 4) + (z << 2) + x;
            let mut v = Vec::new();
            for z in 0..4 {
                for x in 0..4 {
                    for y in 0..ys {
                        v.push(idx(y, z, x));
                    }
                }
            }
            orders.push(("col_zx_up", v));
            let mut v = Vec::new();
            for x in 0..4 {
                for z in 0..4 {
                    for y in 0..ys {
                        v.push(idx(y, z, x));
                    }
                }
            }
            orders.push(("col_xz_up", v));
            let mut v = Vec::new();
            for z in 0..4 {
                for x in 0..4 {
                    for y in (0..ys).rev() {
                        v.push(idx(y, z, x));
                    }
                }
            }
            orders.push(("col_zx_down", v));
            for (name, down, xz) in [
                ("y_up_zx", false, false),
                ("y_up_xz", false, true),
                ("y_down_zx", true, false),
                ("y_down_xz", true, true),
            ] {
                let mut v = Vec::new();
                let yr: Vec<usize> = if down {
                    (0..ys).rev().collect()
                } else {
                    (0..ys).collect()
                };
                for y in yr {
                    for a in 0..4 {
                        for b in 0..4 {
                            v.push(if xz { idx(y, b, a) } else { idx(y, a, b) });
                        }
                    }
                }
                orders.push((name, v));
            }
            // Section by section from the bottom, the three axes in each order (outer first).
            for name in [
                "sec_xyz", "sec_xzy", "sec_yxz", "sec_yzx", "sec_zxy", "sec_zyx",
            ] {
                let axes: Vec<char> = name[4..].chars().collect();
                let mut v = Vec::new();
                for s in 0..golden.sections {
                    for a in 0..4 {
                        for b in 0..4 {
                            for c in 0..4 {
                                let mut xyz = [0usize; 3];
                                for (axis, val) in axes.iter().zip([a, b, c]) {
                                    xyz[match axis {
                                        'x' => 0,
                                        'y' => 1,
                                        _ => 2,
                                    }] = val;
                                }
                                v.push(idx(s * 4 + xyz[1], xyz[2], xyz[0]));
                            }
                        }
                    }
                }
                orders.push((name, v));
            }
            let mut points = vec![[0i64; 7]; per_chunk];
            let mut counts = vec![[0u64; 2]; orders.len()];
            let mut keep = vec![None; orders.len()];
            for (i, &(cx, cz)) in golden.chunks.iter().enumerate() {
                for (k, p) in points.iter_mut().enumerate() {
                    let j = k % 64;
                    let qx = cx * 4 + (j & 3) as i32;
                    let qz = cz * 4 + ((j >> 2) & 3) as i32;
                    let qy = (golden.min_section + (k / 64) as i32) * 4 + (j >> 4) as i32;
                    *p = source.climate(&mut probe, qx, qy, qz);
                }
                let theirs = &golden.blocks[i * per_chunk..(i + 1) * per_chunk];
                for (o, (_, order)) in orders.iter().enumerate() {
                    let mut fresh = None;
                    for &k in order {
                        let want = &golden.palette[usize::from(theirs[k])];
                        for (mode, last) in [&mut fresh, &mut keep[o]].into_iter().enumerate() {
                            let got = &source.names()
                                [usize::from(source.table().search(&points[k], last))];
                            if got != want {
                                counts[o][mode] += 1;
                            }
                        }
                    }
                }
            }
            for (o, (name, _)) in orders.iter().enumerate() {
                let _ = writeln!(
                    report,
                    "    order {name}: {} wrong (cache per chunk), {} wrong (cache kept)",
                    counts[o][0], counts[o][1]
                );
            }
        }
        let cells = (golden.chunks.len() * per_chunk) as u64;
        let ok = pct(cells - wrong, cells);
        worst = worst.min(ok);
        let ms = fill.as_secs_f64() * 1000.0 / golden.chunks.len() as f64;
        let _ = writeln!(
            summary,
            "| {} | {} | biomes | {ok:.4} % | {wrong} of {cells} | | {floor} % | {ms:.2} ms |",
            golden.seed_text, golden.stage
        );
        let _ = writeln!(
            report,
            "biomes seed {} ({seed}) preset {}: cells {ok:.4} % match ({wrong} wrong of {cells}, {wrong_ties} of them ties; {wrong_nocache} wrong without the previous result); {ms:.3} ms per chunk on one thread",
            golden.seed_text, golden.preset
        );
        for line in first {
            let _ = writeln!(report, "{line}");
        }
    }
    println!("{report}");
    if let Ok(path) = std::env::var("MAKO_WORLDGEN_REPORT") {
        let path = Path::new(&path).with_file_name("biome-report.txt");
        let _ = std::fs::write(path, &report);
    }
    write_table("biomes.md", &summary);
    let missing = missing_worlds(&found, true);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    assert!(
        worst >= floor,
        "biome cells {worst:.4} % fell below the ratchet {floor:.4} %"
    );
}
