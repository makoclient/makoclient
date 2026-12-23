//! Reader of the objects that `ObjectProbe.java` in tools/oracle-189 records.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use glam::DVec3;
use mako_protocol::play::players::metadata_entries;
use mako_world::{Entities, Entity, EntityKind, FixedPos, painting_motive};

use crate::Result;
use crate::input::Input;
use crate::pixels::{self, View};

const MAGIC: &[u8; 8] = b"MKOBJS01";
/// Not object types: these have a packet of their own.
const ORB: i32 = -1;
const PAINTING: i32 = -2;

pub struct ObjectCase {
    pub entity: Entity,
    pub id: i32,
    /// Where it is, or the block it hangs in.
    pub at: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Sky and block light in sixteenths of a level.
    pub light: [i32; 2],
    /// Values that the client animates by itself, by their name in `ObjectCases.java`.
    pub values: HashMap<String, f32>,
    pub views: Vec<View>,
}

fn case(input: &mut Input) -> Result<ObjectCase> {
    let name = input.text()?;
    let (kind, data) = (input.i32()?, input.i32()?);
    let title = input.text()?;
    let at = DVec3::new(input.f64()?, input.f64()?, input.f64()?);
    let (yaw, pitch) = (input.f32()?, input.f32()?);
    let id = input.i32()?;
    let light = input.i32()?;
    let kind = match kind {
        ORB => EntityKind::XpOrb { count: data as i16 },
        PAINTING => EntityKind::Painting {
            motive: painting_motive(&title).ok_or("an unknown painting")?,
            direction: data as u8,
        },
        _ => EntityKind::Object {
            kind: u8::try_from(kind)?,
            data,
        },
    };
    let mut entities = Entities::default();
    let place = FixedPos { x: 0, y: 0, z: 0 };
    entities.spawn(1, Entity::new(kind, place, 0, 0));
    let len = input.len()?;
    for (index, value) in metadata_entries(input.bytes(len)?)? {
        entities.apply_meta(1, index, value);
    }
    let mut values = HashMap::new();
    for _ in 0..input.i32()? {
        values.insert(input.text()?, input.f32()?);
    }
    let mut views = Vec::new();
    for angle in 0..2 {
        views.push(pixels::view(input, format!("{name}-{angle}"))?);
    }
    Ok(ObjectCase {
        entity: entities.get(1).ok_or("the object is gone")?.clone(),
        id,
        at,
        yaw,
        pitch,
        light: [light >> 16 & 0xff, light & 0xff],
        values,
        views,
    })
}

pub fn read(path: &Path) -> Result<Vec<ObjectCase>> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not an object recording, or an old one: record it again".into());
    }
    let mut cases = Vec::new();
    while input.flag()? {
        cases.push(case(&mut input)?);
    }
    Ok(cases)
}
