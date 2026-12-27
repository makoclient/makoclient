//! Reader of the block mesh oracle file that `MeshWriter.java` in tools/oracle-189 writes.

use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use mako_world::model_state::pot_contents;
use mako_world::{
    BlockState, Column, ColumnPos, LightData, SECTION_VOLUME, Section, SectionPos, TileData, World,
};

use crate::Result;
use crate::input::Input;
use crate::quad::{Layer, Quad, Vertex};

const MAGIC: &[u8; 8] = b"MKMESH01";
const VERTEX_BYTES: usize = 28;
const SPRITE_PREFIX: &str = "minecraft:blocks/";

pub struct Sprite {
    pub name: String,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub animated: bool,
}

pub struct MipLevel {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub struct Atlas {
    pub sprites: Vec<Sprite>,
    pub levels: Vec<MipLevel>,
    /// Sprite index of every texel of level 0.
    owner: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Settings {
    pub fancy: bool,
    pub smooth: u8,
    pub alternatives: bool,
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let graphics = if self.fancy { "fancy" } else { "fast" };
        let alternatives = if self.alternatives { "on" } else { "off" };
        write!(
            f,
            "({graphics}, smooth lighting {}, alternate blocks {alternatives})",
            self.smooth
        )
    }
}

pub struct BlockMesh {
    pub cell: u16,
    pub quads: Vec<Quad>,
}

pub struct SectionRecord {
    pub scene: String,
    pub settings: Settings,
    pub pos: SectionPos,
    pub blocks: Vec<BlockMesh>,
}

pub struct Recording {
    pub atlas: Atlas,
    pub world: World,
    pub sections: Vec<SectionRecord>,
}

impl Atlas {
    fn read(input: &mut Input) -> Result<Self> {
        let mut sprites = Vec::new();
        for _ in 0..input.len()? {
            let name = input.text()?;
            sprites.push(Sprite {
                name: name
                    .strip_prefix(SPRITE_PREFIX)
                    .unwrap_or(&name)
                    .to_string(),
                x: input.len()?,
                y: input.len()?,
                width: input.len()?,
                height: input.len()?,
                animated: input.flag()?,
            });
        }
        let mut levels = Vec::new();
        for _ in 0..input.len()? {
            let (width, height) = (input.len()?, input.len()?);
            levels.push(MipLevel {
                width,
                height,
                rgba: input.bytes(width * height * 4)?.to_vec(),
            });
        }
        let base = levels.first().ok_or("atlas has no levels")?;
        let mut owner = vec![u16::MAX; base.width * base.height];
        for (i, s) in sprites.iter().enumerate() {
            for y in s.y..s.y + s.height {
                owner[y * base.width + s.x..][..s.width].fill(i as u16);
            }
        }
        Ok(Self {
            sprites,
            levels,
            owner,
        })
    }

    /// The sprite a quad shows, found from the centre of its texture coordinates.
    fn sprite_of(&self, uvs: &[[f32; 2]; 4]) -> Result<usize> {
        let base = &self.levels[0];
        let mid = |axis: usize| uvs.iter().map(|uv| uv[axis]).sum::<f32>() / 4.0;
        let x = (mid(0) * base.width as f32) as usize;
        let y = (mid(1) * base.height as f32) as usize;
        let owner = *self
            .owner
            .get(y * base.width + x)
            .ok_or("texture coordinate outside the atlas")?;
        (owner != u16::MAX)
            .then_some(usize::from(owner))
            .ok_or_else(|| "quad without a sprite".into())
    }

    fn quad(&self, layer: Layer, raw: &[u8]) -> Result<Quad> {
        let float =
            |at: usize| -> Result<f32> { Ok(f32::from_le_bytes(raw[at..at + 4].try_into()?)) };
        let mut uvs = [[0.0; 2]; 4];
        for (i, uv) in uvs.iter_mut().enumerate() {
            *uv = [float(i * VERTEX_BYTES + 16)?, float(i * VERTEX_BYTES + 20)?];
        }
        let sprite = &self.sprites[self.sprite_of(&uvs)?];
        let base = &self.levels[0];
        let mut vertices = [Vertex::default(); 4];
        for (i, vertex) in vertices.iter_mut().enumerate() {
            let at = i * VERTEX_BYTES;
            let texel = |uv: f32, size: usize, start: usize, side: usize| {
                (uv * size as f32 - start as f32) * 16.0 / side as f32
            };
            *vertex = Vertex {
                pos: [float(at)?, float(at + 4)?, float(at + 8)?],
                uv: [
                    texel(uvs[i][0], base.width, sprite.x, sprite.width),
                    texel(uvs[i][1], base.height, sprite.y, sprite.height),
                ],
                color: std::array::from_fn(|c| f32::from(raw[at + 12 + c])),
                block: f32::from(u16::from_le_bytes([raw[at + 24], raw[at + 25]])),
                sky: f32::from(u16::from_le_bytes([raw[at + 26], raw[at + 27]])),
            };
        }
        Ok(Quad {
            sprite: sprite.name.clone(),
            layer,
            vertices,
        })
    }
}

fn read_column(input: &mut Input, world: &mut World) -> Result {
    let pos = ColumnPos {
        x: input.i32()?,
        z: input.i32()?,
    };
    let mut column = Column::empty();
    column.biomes = Some(Box::new(input.array()?));
    let mask = input.u16()?;
    for (y, slot) in column.sections.iter_mut().enumerate() {
        if mask & (1 << y) == 0 {
            continue;
        }
        let states: Vec<BlockState> = input
            .bytes(SECTION_VOLUME * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| BlockState(u16::from_be_bytes(*c)))
            .collect();
        let mut section = Section::from_states(states.try_into().map_err(|_| "section size")?);
        let block = LightData::from_bytes(&input.array()?);
        let sky = LightData::from_bytes(&input.array()?);
        section.set_light(block, sky);
        *slot = Some(section);
    }
    world.insert_column(pos, column);
    for _ in 0..input.len()? {
        let at = [input.i32()?, input.i32()?, input.i32()?];
        let (item, data) = (input.u16()?, input.i32()?);
        let contents = pot_contents(item, data);
        world.tiles.set_data(at, TileData::FlowerPot { contents });
    }
    Ok(())
}

fn read_section(input: &mut Input, atlas: &Atlas) -> Result<SectionRecord> {
    let scene = input.text()?;
    let settings = Settings {
        fancy: input.flag()?,
        smooth: input.u8()?,
        alternatives: input.flag()?,
    };
    let pos = SectionPos {
        x: input.i32()?,
        y: input.i32()?,
        z: input.i32()?,
    };
    let mut blocks = Vec::new();
    for _ in 0..input.len()? {
        let cell = input.u16()?;
        let layer = Layer::from_ordinal(input.u8()?)?;
        let vertices = usize::from(input.u16()?);
        let quads = input
            .bytes(vertices * VERTEX_BYTES)?
            .as_chunks::<{ VERTEX_BYTES * 4 }>()
            .0
            .iter()
            .map(|raw| atlas.quad(layer, raw))
            .collect::<Result<_>>()?;
        blocks.push(BlockMesh { cell, quads });
    }
    Ok(SectionRecord {
        scene,
        settings,
        pos,
        blocks,
    })
}

pub fn read(path: &Path) -> Result<Recording> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a block mesh recording, or an old one: record it again".into());
    }
    let atlas = Atlas::read(&mut input)?;
    let mut world = World::new();
    world.set_has_sky_light(true);
    for _ in 0..input.len()? {
        read_column(&mut input, &mut world)?;
    }
    let mut sections = Vec::new();
    while input.flag()? {
        sections.push(read_section(&mut input, &atlas)?);
    }
    Ok(Recording {
        atlas,
        world,
        sections,
    })
}
