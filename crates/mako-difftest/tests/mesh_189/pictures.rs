//! Pixels and light textures against the views recorded by the real client.

use std::fs;
use std::sync::OnceLock;

use mako_assets::{BlockAtlas, MinecraftDir};
use mako_render::mesher::{Mesher, TerrainSettings};
use mako_render::{biome_colors, block_models};
use mako_world::SectionPos;
use rayon::prelude::*;

use crate::judge::{difference, judge, save_all};
use crate::pixels::{self, Light, Pixels};
use crate::render::Studio;
use crate::{Result, VERSION, recording, traces};

/// Shares of pixels that may differ, see [`crate::judge::Verdict`].
const EDGE_SHARE: f64 = 0.02;
const PATCH_SHARE: f64 = 0.0005;

fn pixels() -> &'static Pixels {
    static PIXELS: OnceLock<Pixels> = OnceLock::new();
    PIXELS.get_or_init(|| {
        let path = traces().join("block-mesh-189.bin.gz.pixels.gz");
        pixels::read(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (run tools/block-mesh-189.sh)", path.display()))
    })
}

/// Our atlas with the animation frames the real client showed at that moment.
fn atlas_as_recorded(mut ours: BlockAtlas) -> BlockAtlas {
    let real = &recording().atlas;
    let base = &real.levels[0];
    for sprite in real.sprites.iter().filter(|s| s.animated) {
        let Some(rect) = ours.tiles.get(&sprite.name) else {
            continue;
        };
        let width = ours.image.width as usize;
        let x = (rect.u0 * width as f32).round() as usize;
        let y = (rect.v0 * ours.image.height as f32).round() as usize;
        for row in 0..sprite.height {
            let from = ((sprite.y + row) * base.width + sprite.x) * 4;
            let to = ((y + row) * width + x) * 4;
            let len = sprite.width * 4;
            ours.image.rgba[to..to + len].copy_from_slice(&base.rgba[from..from + len]);
        }
    }
    ours
}

fn studio() -> Result<Studio> {
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    biome_colors::install_from_jar(&mut jar);
    let atlas = atlas_as_recorded(jar.block_atlas()?);
    let world = &recording().world;
    let sections: Vec<SectionPos> = world
        .columns()
        .flat_map(|(pos, _)| {
            (0..16).map(move |y| SectionPos {
                x: pos.x,
                y,
                z: pos.z,
            })
        })
        .collect();
    let meshes: Vec<_> = sections
        .into_par_iter()
        .map_init(Mesher::new, |mesher, pos| {
            mesher.set_settings(TerrainSettings {
                smooth_lighting: 2,
                fancy: true,
                alternate_blocks: true,
                ..TerrainSettings::default()
            });
            (pos, mesher.mesh_section(world, pos))
        })
        .collect();
    Studio::new(&atlas, &meshes)
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn pixels_match_the_real_client() -> Result {
    let views = &pixels().views;
    let only = std::env::var("MAKO_MESH_SCENE").ok();
    let folder = traces().join("block-pixels-189");
    fs::create_dir_all(&folder)?;
    let mut studio = studio()?;
    let mut wrong = 0;
    for (index, view) in views.iter().enumerate() {
        if only
            .as_ref()
            .is_some_and(|scene| !view.name.contains(scene))
        {
            continue;
        }
        let ours = studio.draw(view)?;
        let verdict = judge(view, &ours, None);
        println!(
            "{index:02} {:<16} exact {:6.2}%  edges {:5.2}%  in patches {:6.3}%",
            view.name,
            verdict.exact * 100.0,
            verdict.edges * 100.0,
            verdict.patches * 100.0
        );
        wrong += usize::from(verdict.edges > EDGE_SHARE || verdict.patches > PATCH_SHARE);
        save_all(&folder, &format!("{index:02}-{}", view.name), view, &ours)?;
    }
    assert!(
        wrong == 0,
        "{wrong} of {} views differ, see {}",
        views.len(),
        folder.display()
    );
    Ok(())
}

fn worst(light: &Light) -> (u8, usize) {
    let cells = light.texture.iter().enumerate();
    cells
        .map(|(i, real)| {
            let ours = light.inputs.light((i / 16) as u8, (i % 16) as u8);
            (difference(ours.map(|c| (c * 255.0) as u8), *real), i)
        })
        .max()
        .unwrap_or_default()
}

#[test]
#[ignore = "requires a recording of the real client"]
fn light_textures_match_the_real_client() {
    let lights = &pixels().lights;
    let wrong: Vec<String> = lights
        .iter()
        .map(|light| (worst(light), light))
        .filter(|((off, _), _)| *off > 1)
        .map(|((off, i), l)| {
            format!(
                "{}: off by {off} at sky {} block {}",
                l.label,
                i / 16,
                i % 16
            )
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} light textures differ:\n{}",
        wrong.len(),
        lights.len(),
        wrong.join("\n")
    );
}
