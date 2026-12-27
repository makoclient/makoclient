//! Reader of the blocks with a renderer of their own that `TileProbe.java` in tools/oracle-189 records.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use mako_protocol::{nbt, tile_data};
use mako_world::tiles::kind_of;
use mako_world::{
    BlockState, Column, ColumnPos, LightData, SECTION_VOLUME, Section, TileData, TileKind, World,
};

use crate::Result;
use crate::input::Input;
use crate::pixels::{self, View};

const MAGIC: &[u8; 8] = b"MKTILE02";

pub struct TileCase {
    pub world: World,
    /// World time in ticks, which swings the banners.
    pub time: i64,
    /// See `TileCases.java`.
    pub pose: Vec<f32>,
    /// Sky and block light.
    pub light: [u8; 2],
    pub views: Vec<View>,
}

struct Place {
    at: [i32; 3],
    light: i32,
}

fn world(state: BlockState, places: &[Place]) -> World {
    let [x, y, z] = places[0].at;
    let mut blocks = Box::new([BlockState::AIR; SECTION_VOLUME]);
    for place in places {
        let [x, y, z] = place.at.map(|v| (v & 15) as usize);
        blocks[Section::index(x, y, z)] = state;
    }
    let mut section = Section::from_states(blocks);
    let level = |shift: i32| LightData::Uniform((places[0].light >> shift & 15) as u8);
    section.set_light(level(4), level(20));
    let mut column = Column::empty();
    column.sections[(y >> 4) as usize] = Some(section);
    let mut world = World::new();
    world.insert_column(
        ColumnPos {
            x: x >> 4,
            z: z >> 4,
        },
        column,
    );
    world
}

fn case(input: &mut Input) -> Result<TileCase> {
    let name = input.text()?;
    let state = BlockState(u16::try_from(input.i32()?)?);
    let mut places = Vec::new();
    for _ in 0..input.len()? {
        places.push(Place {
            at: [input.i32()?, input.i32()?, input.i32()?],
            light: input.i32()?,
        });
    }
    let lines = [input.text()?, input.text()?, input.text()?, input.text()?];
    let lid_ticks = input.i32()?;
    let mut around = Vec::new();
    for _ in 0..input.len()? {
        let at = [input.i32()?, input.i32()?, input.i32()?];
        around.push((at, BlockState(u16::try_from(input.i32()?)?)));
    }
    let mut pose = Vec::new();
    for _ in 0..input.len()? {
        pose.push(input.f32()?);
    }
    let time = i64::from_be_bytes(input.array()?);
    let tag = nbt::read_root(input)?.ok_or("a block without its tag")?;
    let kind = kind_of(state.id()).ok_or("not a tile entity")?;
    let data = match kind {
        TileKind::Sign => TileData::Sign { lines },
        kind => tile_data::from_nbt(kind, &tag),
    };
    let mut world = world(state, &places);
    for ([x, y, z], state) in around {
        world.set_block(x, y, z, state);
    }
    for place in &places {
        world.tiles.set_data(place.at, data.clone());
        world.tiles.open_lid(place.at, u8::from(lid_ticks > 0));
    }
    for _ in 0..lid_ticks {
        world.tiles.tick();
    }
    let mut views = Vec::new();
    for angle in 0..2 {
        views.push(pixels::view(input, format!("{name}-{angle}"))?);
    }
    let light = [20, 4].map(|shift| (places[0].light >> shift & 15) as u8);
    Ok(TileCase {
        world,
        time,
        pose,
        light,
        views,
    })
}

pub fn read(path: &Path) -> Result<Vec<TileCase>> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a tile entity recording, or an old one: record it again".into());
    }
    let mut cases = Vec::new();
    while input.flag()? {
        cases.push(case(&mut input)?);
    }
    Ok(cases)
}
