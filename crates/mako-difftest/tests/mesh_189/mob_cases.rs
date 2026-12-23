//! Reader of the mobs that `MobProbe.java` in tools/oracle-189 records.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use mako_protocol::play::players::metadata_entries;
use mako_render::mob_model::{MobInstance, MobKind, MobLook, wet_fur};
use mako_world::{EQUIPMENT_SLOTS, Entities, Entity, EntityKind, FixedPos, MetaValue, Worn};

use crate::Result;
use crate::input::Input;
use crate::pixels::{self, View};

const MAGIC: &[u8; 8] = b"MKMOBS02";
const DEATH_TICKS: f32 = 20.0;
const FEET: [f32; 3] = [8.5, 200.0, 8.5];

pub struct MobCase {
    /// Stands at its place in the world. The light is not set yet.
    pub mob: MobInstance,
    pub equipment: [Option<Worn>; EQUIPMENT_SLOTS],
    /// Sky and block light level where it stands.
    pub light: [u8; 2],
    pub views: Vec<View>,
}

/// The look our client gives a mob that a server sends with this metadata.
fn look(kind: u8, metadata: &[u8]) -> Result<(MobKind, MobLook)> {
    let mut entities = Entities::default();
    let at = FixedPos { x: 0, y: 0, z: 0 };
    entities.spawn(1, Entity::new(EntityKind::Mob { kind }, at, 0, 0));
    for (index, value) in metadata_entries(metadata)? {
        if let (0, MetaValue::Int(flags)) = (index, &value) {
            entities.set_flags(1, *flags as u8);
        }
        entities.apply_meta(1, index, value);
    }
    let entity = entities.get(1).ok_or("the mob is gone")?;
    Ok(MobLook::from_entity(entity).ok_or("not a mob")?)
}

/// A value that the client animates by itself, by its name in `MobPoses.java`.
fn animated(mob: &mut MobInstance, name: &str, parts: &[f32]) -> Result {
    match (name, parts) {
        ("shake", &[v]) => mob.shake = v,
        ("beg", &[v]) => mob.beg = v,
        ("graze", &[v]) => mob.graze = v,
        ("feed", &[v]) => mob.feed = v,
        ("chew", &[v]) => mob.chew = v,
        ("rear", &[v]) => mob.rear = v,
        ("wet", &[shake, light]) => mob.dim = wet_fur(shake, light as u8),
        ("stretch", &[v]) => mob.stretch = v,
        ("lean", &[tilt, roll]) => mob.lean = [tilt, roll],
        ("swish", &[]) => mob.swish = true,
        ("dying", &[v]) => mob.dying = v.next_down(),
        ("slam", &[v]) => mob.slam = v,
        ("rose", &[v]) => mob.rose = v,
        ("hop", &[v]) => mob.hop = v,
        ("guardian", &[spikes, tail]) => (mob.spikes, mob.tail) = (spikes, tail),
        ("wither", &[a, b, c, d]) => mob.side_heads = [[a, b], [c, d]],
        ("dragon", &[wing, ref spine @ ..]) => {
            mob.dragon.wing = wing;
            for (own, seen) in mob.dragon.spine.iter_mut().zip(spine.as_chunks().0) {
                *own = *seen;
            }
        }
        _ => return Err(format!("unknown value {name}").into()),
    }
    Ok(())
}

fn case(input: &mut Input) -> Result<MobCase> {
    let name = input.text()?;
    let id = u8::try_from(input.i32()?)?;
    let light = input.i32()?;
    let len = input.len()?;
    let (kind, look) = look(id, input.bytes(len)?)?;
    let mut equipment = [const { None }; EQUIPMENT_SLOTS];
    for worn in &mut equipment {
        let item = u16::try_from(input.i32()?)?;
        *worn = (item != 0).then(|| Worn::plain(item));
    }
    let mut mob = MobInstance::new(kind, look, FEET.into());
    mob.body_yaw = input.f32()?;
    mob.head_yaw = input.f32()?;
    mob.head_pitch = input.f32()?;
    mob.limb_swing = input.f32()?;
    mob.limb_amount = input.f32()?;
    // The recording is made at the very end of a tick.
    mob.age = input.f32()?.next_down();
    mob.swing = input.f32()?;
    mob.hurt = input.flag()?;
    mob.death = (input.i32()? as f32 / DEATH_TICKS).min(1.0);
    mob.swell = input.f32()?;
    let animation = input.f32()?;
    if matches!(kind, MobKind::Chicken | MobKind::Squid) {
        mob.flap = animation;
    }
    mob.id = input.i32()?;
    for _ in 0..input.i32()? {
        let value = input.text()?;
        let mut parts = Vec::new();
        for _ in 0..input.i32()? {
            parts.push(input.f32()?);
        }
        animated(&mut mob, &value, &parts)?;
    }
    let mut views = Vec::new();
    for angle in 0..2 {
        views.push(pixels::view(input, format!("{name}-{angle}"))?);
    }
    Ok(MobCase {
        mob,
        equipment,
        light: [(light >> 20 & 15) as u8, (light >> 4 & 15) as u8],
        views,
    })
}

pub fn read(path: &Path) -> Result<Vec<MobCase>> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a mob recording, or an old one: record it again".into());
    }
    let mut cases = Vec::new();
    while input.flag()? {
        cases.push(case(&mut input)?);
    }
    Ok(cases)
}
