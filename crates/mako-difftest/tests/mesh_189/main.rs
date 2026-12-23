//! Block meshes, texture mip levels, light and pixels against a recording of the real 1.8.9 client. See
//! docs/block-mesh-oracle.md for how to record it (the file holds Mojang data and is never committed).

mod cameras;
mod compare;
mod extra_pictures;
mod input;
mod judge;
mod map_card;
mod menus;
mod mob_cases;
mod mob_pictures;
mod motion;
mod moving_pictures;
mod object_cases;
mod object_pictures;
mod pictures;
mod pixels;
mod player_cases;
mod player_pictures;
mod quad;
mod recording;
mod render;
mod report;
mod skies;
mod spawn_traits;
mod spawns;
mod studio;
mod tile_cases;
mod tile_pictures;

use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use mako_assets::{Image, MinecraftDir};
use mako_render::mesher::{Mesher, TerrainSettings};
use mako_render::{atlas, biome_colors, block_models};
use quad::Tiles;
use rayon::prelude::*;
use recording::{Atlas, Recording};
use report::Report;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const VERSION: &str = "1.8.9";

fn traces() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle-traces")
}

fn recording() -> &'static Recording {
    static RECORDING: OnceLock<Recording> = OnceLock::new();
    RECORDING.get_or_init(|| {
        let path = std::env::var_os("MAKO_MESH_ORACLE")
            .map_or_else(|| traces().join("block-mesh-189.bin.gz"), PathBuf::from);
        recording::read(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (run tools/block-mesh-189.sh)", path.display()))
    })
}

fn sprite_pixels(atlas: &Atlas, index: usize, level: usize) -> Option<Image> {
    let sprite = &atlas.sprites[index];
    let mip = &atlas.levels[level];
    let (width, height) = (sprite.width >> level, sprite.height >> level);
    if width == 0 || height == 0 {
        return None;
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let start = (((sprite.y >> level) + y) * mip.width + (sprite.x >> level)) * 4;
        rgba.extend_from_slice(mip.rgba.get(start..start + width * 4)?);
    }
    Some(Image {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

fn see_through(atlas: &Atlas) -> HashSet<String> {
    (0..atlas.sprites.len())
        .filter(|&i| {
            sprite_pixels(atlas, i, 0)
                .is_some_and(|image| image.rgba.iter().skip(3).step_by(4).any(|a| *a < 255))
        })
        .map(|i| atlas.sprites[i].name.clone())
        .collect()
}

#[test]
#[ignore = "requires the 1.8.9 jar and a recording of the real client"]
fn block_meshes_match_the_real_client() -> Result {
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    biome_colors::install_from_jar(&mut jar);
    let atlas = jar.block_atlas()?;
    let tiles = Tiles {
        models: block_models::installed().ok_or("no block models")?,
        atlas: &atlas,
    };
    let recording = recording();
    let clear = see_through(&recording.atlas);
    let only = std::env::var("MAKO_MESH_SCENE").ok();
    let report = recording
        .sections
        .par_iter()
        .filter(|s| only.as_ref().is_none_or(|scene| s.scene.contains(scene)))
        .map_init(Mesher::new, |mesher, record| {
            mesher.set_settings(TerrainSettings {
                smooth_lighting: record.settings.smooth,
                fancy: record.settings.fancy,
                alternate_blocks: record.settings.alternatives,
                ..TerrainSettings::default()
            });
            let mesh = mesher.mesh_section(&recording.world, record.pos);
            let ours = quad::decode(&mesh, &tiles);
            compare::compare(record, &recording.world, &ours, &clear)
        })
        .reduce(Report::default, Report::merge);
    let file = traces().join("block-mesh-189-report.txt");
    fs::write(&file, report.text())?;
    assert!(report.quads() > 0, "nothing was compared");
    assert!(
        report.wrong_quads() == 0,
        "{}full report: {}",
        report.summary(),
        file.display()
    );
    Ok(())
}

#[test]
#[ignore = "requires the 1.8.9 jar and a recording of the real client"]
fn texture_mip_levels_match_the_real_client() -> Result {
    let ours = MinecraftDir::locate()?.version(VERSION)?.block_atlas()?;
    let real = &recording().atlas;
    let levels = real.levels.len();
    let mut wrong = Vec::new();
    let mut count = 0;
    let chain = atlas::atlas_mips(&ours, (levels - 1) as u8);
    assert_eq!(chain.len(), levels, "number of mip levels");
    for (index, sprite) in real.sprites.iter().enumerate() {
        let Some(rect) = ours.tiles.get(&sprite.name) else {
            continue;
        };
        if sprite.animated {
            continue;
        }
        for (level, mip) in chain.iter().enumerate() {
            let Some(want) = sprite_pixels(real, index, level) else {
                continue;
            };
            let x = (rect.u0 * mip.width as f32) as usize;
            let y = (rect.v0 * mip.height as f32) as usize;
            let mut worst = 0;
            for row in 0..want.height as usize {
                let len = want.width as usize * 4;
                let start = ((y + row) * mip.width as usize + x) * 4;
                let ours = &mip.rgba[start..start + len];
                let real = &want.rgba[row * len..(row + 1) * len];
                for (a, b) in ours.iter().zip(real) {
                    worst = worst.max(a.abs_diff(*b));
                }
            }
            count += 1;
            if worst > 0 {
                wrong.push((
                    worst,
                    format!("{} level {level}: off by {worst}", sprite.name),
                ));
            }
        }
    }
    wrong.sort_by(|a, b| b.cmp(a));
    let lines: Vec<&str> = wrong.iter().take(20).map(|(_, l)| l.as_str()).collect();
    assert!(count > 0, "nothing was compared");
    assert!(
        wrong.is_empty(),
        "{} of {count} sprite levels differ:\n{}",
        wrong.len(),
        lines.join("\n")
    );
    Ok(())
}
