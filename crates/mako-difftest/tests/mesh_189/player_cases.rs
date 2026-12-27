//! Reader of the players and armour stands that `PlayerProbe.java` in tools/oracle-189 records.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use glam::DVec3;
use mako_assets::Image;
use mako_protocol::play::players::metadata_entries;
use mako_protocol::slot::read_slot;
use mako_render::CapeSwing;
use mako_world::{
    Entities, Entity, EntityKind, FixedPos, MetaValue, OBJECT_ARMOR_STAND, SkinModel, Worn,
};

use crate::Result;
use crate::input::Input;
use crate::pixels::{self, View};

const MAGIC: &[u8; 8] = b"MKPLAY01";
const SKIN_WIDTH: u32 = 64;
const SKINS: usize = 3;
const DEATH_TICKS: f32 = 20.0;
const META_SKIN_PARTS: u8 = 10;

pub struct PlayerCase {
    pub stand: bool,
    pub id: i32,
    /// Sky and block light in sixteenths of a level.
    pub light: [i32; 2],
    /// With the flags, equipment and pose that a server announces.
    pub entity: Entity,
    pub at: DVec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub hurt: bool,
    pub death: f32,
    pub skin: Option<usize>,
    pub used: Option<f32>,
    /// The two low bits of the bed block.
    pub bed: Option<i32>,
    pub model: SkinModel,
    pub riding: bool,
    pub spectator: bool,
    pub casting: bool,
    pub label: bool,
    pub cape: Option<CapeSwing>,
    pub views: Vec<View>,
}

pub struct Players {
    pub skins: Vec<Image>,
    pub cape: Image,
    pub cases: Vec<PlayerCase>,
}

fn texture(input: &mut Input) -> Result<Image> {
    let height = u32::try_from(input.i32()?)?;
    let mut rgba = Vec::new();
    for _ in 0..SKIN_WIDTH * height {
        let [a, r, g, b] = input.array()?;
        rgba.extend([r, g, b, a]);
    }
    Ok(Image {
        width: SKIN_WIDTH,
        height,
        rgba,
    })
}

fn entity(input: &mut Input, stand: bool) -> Result<Entity> {
    let kind = if stand {
        EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            data: 0,
        }
    } else {
        EntityKind::Player { uuid: 0 }
    };
    let mut entities = Entities::default();
    let place = FixedPos { x: 0, y: 0, z: 0 };
    entities.spawn(1, Entity::new(kind, place, 0, 0));
    let len = input.len()?;
    for (index, value) in metadata_entries(input.bytes(len)?)? {
        match (index, &value) {
            (0, MetaValue::Int(flags)) => {
                entities.set_flags(1, *flags as u8);
            }
            (META_SKIN_PARTS, MetaValue::Int(parts)) if !stand => {
                entities.set_skin_parts(1, *parts as u8);
            }
            _ => {}
        }
        entities.apply_meta(1, index, value);
    }
    for slot in 0..5 {
        let len = input.len()?;
        let stack = read_slot(&mut input.bytes(len)?)?;
        entities.set_equipment(1, slot, stack.as_ref().map(Worn::from_stack));
    }
    Ok(entities.get(1).ok_or("the player is gone")?.clone())
}

fn case(input: &mut Input) -> Result<PlayerCase> {
    let name = input.text()?;
    let stand = input.flag()?;
    let id = input.i32()?;
    let light = input.i32()?;
    let entity = entity(input, stand)?;
    let at = DVec3::new(input.f64()?, input.f64()?, input.f64()?);
    let [body_yaw, head_yaw, pitch] = [input.f32()?, input.f32()?, input.f32()?];
    let [limb_swing, limb_amount] = [input.f32()?, input.f32()?];
    let [age, swing] = [input.f32()?, input.f32()?];
    let hurt = input.flag()?;
    let death = (input.i32()? as f32 / DEATH_TICKS).min(1.0);
    let skin = usize::try_from(input.i32()?).ok();
    let used = input.i32()?;
    let bed = input.i32()?;
    let model = if input.flag()? {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    };
    let [riding, spectator, casting] = [input.flag()?, input.flag()?, input.flag()?];
    let label = input.flag()?;
    let cape = if input.flag()? {
        let [lift, side] = [input.f32()?, input.f32()?];
        Some(CapeSwing { lift, side })
    } else {
        None
    };
    let mut views = Vec::new();
    for angle in 0..2 {
        views.push(pixels::view(input, format!("{name}-{angle}"))?);
    }
    Ok(PlayerCase {
        stand,
        id,
        light: [light >> 16 & 0xff, light & 0xff],
        entity,
        at,
        body_yaw,
        head_yaw,
        pitch,
        limb_swing,
        limb_amount,
        age,
        swing,
        hurt,
        death,
        skin,
        used: (used > 0).then_some(used as f32),
        bed: (bed >= 0).then_some(bed),
        model,
        riding,
        spectator,
        casting,
        label,
        cape,
        views,
    })
}

pub fn read(path: &Path) -> Result<Players> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a player recording, or an old one: record it again".into());
    }
    let mut skins = Vec::new();
    for _ in 0..SKINS {
        skins.push(texture(&mut input)?);
    }
    let cape = texture(&mut input)?;
    let mut cases = Vec::new();
    while input.flag()? {
        cases.push(case(&mut input)?);
    }
    Ok(Players { skins, cape, cases })
}
