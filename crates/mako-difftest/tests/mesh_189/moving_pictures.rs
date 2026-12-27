//! Pushed and falling blocks against the pictures that `MovingProbe.java` in tools/oracle-189 takes of the real client.

use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use glam::Vec3;
use mako_assets::MinecraftDir;
use mako_render::mesher::{Alone, Mesher, SectionMesh};
use mako_render::moving_blocks::MovingBlock;
use mako_render::{biome_colors, block_models};
use mako_world::pistons::{PISTON_HEAD, STICKY_PISTON};
use mako_world::{
    BlockState, Column, ColumnPos, LightData, SECTION_VOLUME, Section, SectionPos, World,
};

use crate::input::Input;
use crate::judge::Gallery;
use crate::pixels::{self, View};
use crate::render::Studio;
use crate::{Result, VERSION, traces};

const MAGIC: &[u8; 8] = b"MKMOVE01";
const FALLING: i32 = 0;
const RETRACTING: i32 = 2;
const STICKY: u8 = 8;
const DIRECTIONS: [Vec3; 6] = [
    Vec3::NEG_Y,
    Vec3::Y,
    Vec3::NEG_Z,
    Vec3::Z,
    Vec3::NEG_X,
    Vec3::X,
];

struct Case {
    world: World,
    at: [i32; 3],
    mode: i32,
    state: BlockState,
    facing: usize,
    /// Of a push from 0 to 1, or the height of a falling block.
    progress: f32,
    views: Vec<View>,
}

fn case(input: &mut Input) -> Result<Case> {
    let name = input.text()?;
    let mode = input.i32()?;
    let state = BlockState(u16::try_from(input.i32()?)?);
    let facing = input.len()?;
    let progress = input.f32()?;
    let biomes = input.array::<256>()?;
    let at = [input.i32()?, input.i32()?, input.i32()?];
    let reach = input.i32()?;
    let mut blocks = Box::new([BlockState::AIR; SECTION_VOLUME]);
    let (mut sky, mut glow) = (LightData::Uniform(15), LightData::Uniform(0));
    for y in -reach..=reach {
        for z in -reach..=reach {
            for x in -reach..=reach {
                let [x, y, z] =
                    [at[0] + x, at[1] + y, at[2] + z].map(|v| v.rem_euclid(16) as usize);
                let index = Section::index(x, y, z);
                blocks[index] = BlockState(u16::try_from(input.i32()?)?);
                let light = input.i32()?;
                sky.set(index, (light >> 20 & 15) as u8);
                glow.set(index, (light >> 4 & 15) as u8);
            }
        }
    }
    let mut section = Section::from_states(blocks);
    section.set_light(glow, sky);
    let mut column = Column::empty();
    column.biomes = Some(Box::new(biomes));
    column.sections[(at[1] >> 4) as usize] = Some(section);
    let mut world = World::new();
    let (x, z) = (at[0] >> 4, at[2] >> 4);
    world.insert_column(ColumnPos { x, z }, column);
    let mut views = Vec::new();
    for angle in 0..2 {
        views.push(pixels::view(input, format!("{name}-{angle}"))?);
    }
    Ok(Case {
        world,
        at,
        mode,
        state,
        facing,
        progress,
        views,
    })
}

/// What `mako_client_base::moving_view` shows for it, with the piston that the terrain shows.
fn meshes(mesher: &mut Mesher, case: &Case) -> Vec<(SectionPos, SectionMesh, Vec3)> {
    let mut mesh = |state, look, shift| {
        let (pos, mesh) = mesher.mesh_alone(&case.world, case.at, state, look);
        (pos, mesh, shift)
    };
    let away = DIRECTIONS[case.facing];
    let left = 1.0 - case.progress;
    let look = |short| {
        if short {
            Alone::ShortHead
        } else {
            Alone::Pushed
        }
    };
    match case.mode {
        FALLING => vec![mesh(case.state, Alone::Falling, Vec3::Y * case.progress)],
        RETRACTING => {
            let sticky = if case.state.id() == STICKY_PISTON {
                STICKY
            } else {
                0
            };
            let head = BlockState::new(PISTON_HEAD, case.facing as u8 | sticky);
            vec![
                mesh(head, look(case.progress >= 0.5), away * left),
                mesh(case.state, Alone::Pushed, Vec3::ZERO),
            ]
        }
        _ => {
            let short = case.state.id() == PISTON_HEAD && case.progress < 0.5;
            vec![mesh(case.state, look(short), away * -left)]
        }
    }
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn moving_blocks_match_the_real_client() -> Result {
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    biome_colors::install_from_jar(&mut jar);
    let mut studio = Studio::new(&jar.block_atlas()?, &[])?;
    let mut bytes = Vec::new();
    let file = File::open(traces().join("block-mesh-189.bin.gz.moving.gz"))?;
    GzDecoder::new(BufReader::new(file)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a recording of moving blocks, or an old one: record it again".into());
    }
    let mut mesher = Mesher::new();
    let mut gallery = Gallery::new("moving-pixels-189")?;
    while input.flag()? {
        let case = case(&mut input)?;
        let meshes = meshes(&mut mesher, &case);
        let blocks: Vec<_> = meshes
            .iter()
            .map(|(section, mesh, shift)| MovingBlock {
                section: *section,
                mesh,
                shift: *shift,
            })
            .collect();
        for view in &case.views {
            if gallery.wants(view) {
                gallery.show(view, &studio.draw_moving(view, &blocks)?)?;
            }
        }
    }
    gallery.close()
}
