use serde_json::Value;

use super::super::data::full_id;
use super::blocks::{BlockSet, Blocks, Fluid, State};
use super::level::{Level, Pos};
use super::number::{field, kind};
use super::survive::survives;

#[derive(Debug, Clone)]
pub enum Predicate {
    True,
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
    Blocks(BlockSet, Shift),
    Fluids(Vec<String>, Shift),
    Solid(Shift),
    InsideWorld(Shift),
    Replaceable(Shift),
    WouldSurvive(String, Shift),
}

type Shift = (i32, i32, i32);

fn shift(value: &Value) -> Result<Shift, String> {
    let Some(offset) = value.get("offset") else {
        return Ok((0, 0, 0));
    };
    let part = |i: usize| {
        offset
            .get(i)
            .and_then(Value::as_i64)
            .map(|n| n as i32)
            .ok_or("offset needs three whole numbers")
    };
    Ok((part(0)?, part(1)?, part(2)?))
}

fn fluid_ids(value: &Value) -> Result<Vec<String>, String> {
    let one = |v: &Value| -> Result<Vec<String>, String> {
        let text = v.as_str().ok_or("fluid is not text")?;
        let ids: &[Fluid] = match text.replace("minecraft:", "").as_str() {
            "#water" => &[Fluid::Water, Fluid::FlowingWater],
            "#lava" => &[Fluid::Lava, Fluid::FlowingLava],
            "water" => &[Fluid::Water],
            "flowing_water" => &[Fluid::FlowingWater],
            "lava" => &[Fluid::Lava],
            "flowing_lava" => &[Fluid::FlowingLava],
            "empty" => return Ok(vec!["minecraft:empty".into()]),
            other => return Err(format!("unknown fluid {other}")),
        };
        Ok(ids.iter().map(|f| f.id().to_owned()).collect())
    };
    match value {
        Value::Array(list) => {
            let mut out = Vec::new();
            for entry in list {
                out.extend(one(entry)?);
            }
            Ok(out)
        }
        other => one(other),
    }
}

impl Predicate {
    pub fn parse(value: &Value, blocks: &Blocks) -> Result<Self, String> {
        let list = || -> Result<Vec<Self>, String> {
            field(value, "predicates")?
                .as_array()
                .ok_or("predicates is not a list")?
                .iter()
                .map(|v| Self::parse(v, blocks))
                .collect()
        };
        Ok(match kind(value)? {
            "true" => Self::True,
            "all_of" => Self::All(list()?),
            "any_of" => Self::Any(list()?),
            "not" => Self::Not(Box::new(Self::parse(field(value, "predicate")?, blocks)?)),
            "matching_blocks" => {
                Self::Blocks(blocks.set_of(field(value, "blocks")?)?, shift(value)?)
            }
            "matching_block_tag" => {
                let tag = field(value, "tag")?.as_str().ok_or("tag is not text")?;
                Self::Blocks(blocks.tag(tag), shift(value)?)
            }
            "matching_fluids" => Self::Fluids(fluid_ids(field(value, "fluids")?)?, shift(value)?),
            "solid" => Self::Solid(shift(value)?),
            "replaceable" => Self::Replaceable(shift(value)?),
            "would_survive" => {
                let name = field(field(value, "state")?, "Name")?
                    .as_str()
                    .ok_or("Name is not text")?;
                Self::WouldSurvive(full_id(name), shift(value)?)
            }
            "inside_world_bounds" => Self::InsideWorld(shift(value)?),
            other => return Err(format!("unsupported block predicate {other}")),
        })
    }

    pub fn test(&self, level: &dyn Level, blocks: &Blocks, at: Pos) -> bool {
        let state = |s: &Shift| level.state(at.offset(s.0, s.1, s.2));
        match self {
            Self::True => true,
            Self::All(list) => list.iter().all(|p| p.test(level, blocks, at)),
            Self::Any(list) => list.iter().any(|p| p.test(level, blocks, at)),
            Self::Not(inner) => !inner.test(level, blocks, at),
            Self::Blocks(set, s) => set.contains(blocks, state(s)),
            Self::Fluids(ids, s) => {
                let id = blocks
                    .info(state(s))
                    .fluid
                    .map_or("minecraft:empty", Fluid::id);
                ids.iter().any(|f| f == id)
            }
            Self::Solid(s) => blocks.is_solid(state(s)),
            Self::InsideWorld(s) => level.contains_y(at.y + s.1),
            Self::Replaceable(s) => {
                blocks.is_air(state(s)) || blocks.in_tag(state(s), "minecraft:replaceable")
            }
            Self::WouldSurvive(block, s) => {
                survives(level, blocks, at.offset(s.0, s.1, s.2), block)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum RuleTest {
    Always,
    Block(BlockSet),
    State(State),
}

impl RuleTest {
    pub fn parse(value: &Value, blocks: &mut Blocks) -> Result<Self, String> {
        let name = field(value, "predicate_type")?
            .as_str()
            .ok_or("predicate_type is not text")?;
        Ok(match name.trim_start_matches("minecraft:") {
            "always_true" => Self::Always,
            "block_match" => Self::Block(blocks.set_of(field(value, "block")?)?),
            "blockstate_match" => Self::State(blocks.parse(field(value, "block_state")?)?),
            "tag_match" => {
                let tag = field(value, "tag")?.as_str().ok_or("tag is not text")?;
                Self::Block(blocks.tag(tag))
            }
            other => return Err(format!("unsupported rule test {other}")),
        })
    }

    pub fn test(&self, blocks: &Blocks, state: State) -> bool {
        match self {
            Self::Always => true,
            Self::Block(set) => set.contains(blocks, state),
            Self::State(wanted) => *wanted == state,
        }
    }
}
