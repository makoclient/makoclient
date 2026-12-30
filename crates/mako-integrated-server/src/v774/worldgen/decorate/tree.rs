use std::collections::{HashMap, VecDeque};

use serde_json::Value;

use super::blocks::{Blocks, State};
use super::level::Pos;
use super::number::{IntProvider, field, int, int_or, kind};
use super::provider::StateProvider;
use super::{Builder, Context, Feature};

#[derive(Clone, Copy)]
struct Side {
    name: &'static str,
    facing: &'static str,
    x: i32,
    z: i32,
}

const fn side(name: &'static str, facing: &'static str, x: i32, z: i32) -> Side {
    Side { name, facing, x, z }
}

const WEST: Side = side("west", "east", -1, 0);
const EAST: Side = side("east", "west", 1, 0);
const NORTH: Side = side("north", "south", 0, -1);
const SOUTH: Side = side("south", "north", 0, 1);
const MAX_HEIGHT: i32 = 80;

enum Foliage {
    Blob {
        radius: IntProvider,
        offset: IntProvider,
        height: i32,
    },
    Spruce {
        radius: IntProvider,
        offset: IntProvider,
        trunk_height: IntProvider,
    },
    Pine {
        radius: IntProvider,
        offset: IntProvider,
        height: IntProvider,
    },
}

struct Size {
    limit: i32,
    upper_limit: Option<i32>,
    lower: i32,
    middle: i32,
    upper: i32,
}

impl Size {
    fn parse(value: &Value) -> Result<Self, String> {
        let three = match kind(value)? {
            "two_layers_feature_size" => false,
            "three_layers_feature_size" => true,
            other => return Err(format!("unsupported feature size {other}")),
        };
        Ok(Self {
            limit: int_or(value, "limit", 1)?,
            upper_limit: if three {
                Some(int_or(value, "upper_limit", 1)?)
            } else {
                None
            },
            lower: int_or(value, "lower_size", 0)?.clamp(0, 16),
            middle: int_or(value, "middle_size", 1)?.clamp(0, 16),
            upper: int_or(value, "upper_size", 1)?.clamp(0, 16),
        })
    }

    fn radius(&self, height: i32, y: i32) -> i32 {
        if y < self.limit {
            return self.lower;
        }
        match self.upper_limit {
            Some(top) if y < height - top => self.middle,
            _ => self.upper,
        }
    }
}

enum Decoration {
    TrunkVine([State; 4]),
    Cocoa(f32, Vec<(Side, [State; 3])>),
    Beehive(f32, State),
}

struct Tree {
    log: State,
    leaves: [State; 7],
    dirt: State,
    force_dirt: bool,
    height: (i32, i32, i32),
    foliage: Foliage,
    size: Size,
    decorations: Vec<Decoration>,
}

fn simple(value: &Value, key: &str, blocks: &mut Blocks) -> Result<State, String> {
    match StateProvider::parse(field(value, key)?, blocks)? {
        StateProvider::Simple(state) => Ok(state),
        _ => Err(format!("unsupported tree {key}")),
    }
}

fn provider(value: &Value, key: &str) -> Result<IntProvider, String> {
    IntProvider::parse(field(value, key)?)
}

fn probability(value: &Value) -> Result<f32, String> {
    super::number::float(value, "probability").map(|p| p as f32)
}

fn foliage(value: &Value) -> Result<Foliage, String> {
    let radius = provider(value, "radius")?;
    let offset = provider(value, "offset")?;
    Ok(match kind(value)? {
        "blob_foliage_placer" => Foliage::Blob {
            radius,
            offset,
            height: int(value, "height")?.clamp(0, 16),
        },
        "spruce_foliage_placer" => Foliage::Spruce {
            radius,
            offset,
            trunk_height: provider(value, "trunk_height")?,
        },
        "pine_foliage_placer" => Foliage::Pine {
            radius,
            offset,
            height: provider(value, "height")?,
        },
        other => return Err(format!("unsupported foliage placer {other}")),
    })
}

fn decoration(value: &Value, blocks: &mut Blocks) -> Result<Decoration, String> {
    Ok(match kind(value)? {
        "trunk_vine" => Decoration::TrunkVine([WEST, EAST, NORTH, SOUTH].map(|to| {
            let flag = |name: &str| to.facing == name;
            blocks.intern(&format!(
                "minecraft:vine[east={},north={},south={},up=false,west={}]",
                flag("east"),
                flag("north"),
                flag("south"),
                flag("west")
            ))
        })),
        "cocoa" => Decoration::Cocoa(
            probability(value)?,
            [NORTH, EAST, SOUTH, WEST]
                .into_iter()
                .map(|to| {
                    let ages = [0, 1, 2].map(|age| {
                        blocks.intern(&format!("minecraft:cocoa[age={age},facing={}]", to.name))
                    });
                    (to, ages)
                })
                .collect(),
        ),
        "beehive" => Decoration::Beehive(
            probability(value)?,
            blocks.intern("minecraft:bee_nest[facing=south,honey_level=0]"),
        ),
        other => return Err(format!("unsupported tree decorator {other}")),
    })
}

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    if value.get("root_placer").is_some() {
        return Err("unsupported root placer".into());
    }
    let trunk = field(value, "trunk_placer")?;
    if kind(trunk)? != "straight_trunk_placer" {
        return Err(format!("unsupported trunk placer {}", kind(trunk)?));
    }
    let foliage = foliage(field(value, "foliage_placer")?)?;
    let blocks = &mut *builder.blocks;
    let log = simple(value, "trunk_provider", blocks)?;
    let leaf = simple(value, "foliage_provider", blocks)?;
    let leaves = [1, 2, 3, 4, 5, 6, 7].map(|d| blocks.with(leaf, "distance", &d.to_string()));
    let dirt = simple(value, "dirt_provider", blocks)?;
    let decorations = field(value, "decorators")?
        .as_array()
        .ok_or("decorators is not a list")?
        .iter()
        .map(|entry| decoration(entry, blocks))
        .collect::<Result<_, _>>()?;
    let part = |key: &str| int(trunk, key).map(|n| n.clamp(0, 32));
    Ok(Box::new(Tree {
        log,
        leaves,
        dirt,
        force_dirt: value.get("force_dirt") == Some(&Value::Bool(true)),
        height: (
            part("base_height")?,
            part("height_rand_a")?,
            part("height_rand_b")?,
        ),
        foliage,
        size: Size::parse(field(value, "minimum_size")?)?,
        decorations,
    }))
}

fn replaceable(cx: &Context<'_>, at: Pos) -> bool {
    let state = cx.level.state(at);
    cx.blocks.is_air(state)
        || cx.blocks.in_tag(state, "minecraft:replaceable_by_trees")
        || cx.blocks.in_tag(state, "minecraft:leaves")
}

fn air(cx: &Context<'_>, at: Pos) -> bool {
    cx.blocks.is_air(cx.level.state(at))
}

fn square(out: &mut Vec<Pos>, center: Pos, radius: i32) {
    for x in -radius..=radius {
        for z in -radius..=radius {
            if radius == 0 || x.abs() != radius || z.abs() != radius {
                out.push(center.offset(x, 0, z));
            }
        }
    }
}

impl Tree {
    fn crown(&self, cx: &mut Context<'_>, top: Pos, height: i32) -> Vec<Pos> {
        let mut out = Vec::new();
        match &self.foliage {
            Foliage::Blob {
                radius,
                offset,
                height: layers,
            } => {
                let radius = radius.sample(cx.random).clamp(0, 16);
                let offset = offset.sample(cx.random).clamp(0, 16);
                for y in (offset - layers..=offset).rev() {
                    let r = (radius - 1 - y / 2).max(0);
                    for x in -r..=r {
                        for z in -r..=r {
                            if x.abs() == r
                                && z.abs() == r
                                && (cx.random.next_int(2) == 0 || y == 0)
                            {
                                continue;
                            }
                            out.push(top.offset(x, y, z));
                        }
                    }
                }
            }
            Foliage::Spruce {
                radius,
                offset,
                trunk_height,
            } => {
                let layers = (height - trunk_height.sample(cx.random)).max(4);
                let widest = radius.sample(cx.random).clamp(0, 16);
                let offset = offset.sample(cx.random).clamp(0, 16);
                let mut r = cx.random.next_int(2);
                let mut limit = 1;
                let mut low = 0;
                for y in (-layers..=offset).rev() {
                    square(&mut out, top.offset(0, y, 0), r);
                    if r >= limit {
                        r = low;
                        low = 1;
                        limit = (limit + 1).min(widest);
                    } else {
                        r += 1;
                    }
                }
            }
            Foliage::Pine {
                radius,
                offset,
                height: layers,
            } => {
                let layers = layers.sample(cx.random).clamp(0, 32);
                let widest = radius.sample(cx.random).clamp(0, 16)
                    + cx.random.next_int((height - layers + 1).max(1));
                let offset = offset.sample(cx.random).clamp(0, 16);
                let mut r = 0;
                for y in (offset - layers..=offset).rev() {
                    square(&mut out, top.offset(0, y, 0), r);
                    if r >= 1 && y == offset - layers + 1 {
                        r -= 1;
                    } else if r < widest {
                        r += 1;
                    }
                }
            }
        }
        out
    }

    fn fits(&self, cx: &Context<'_>, at: Pos, height: i32) -> bool {
        (0..=height + 1).all(|y| {
            let r = self.size.radius(height, y);
            (-r..=r).all(|x| {
                (-r..=r).all(|z| {
                    let spot = at.offset(x, y, z);
                    cx.level.contains_y(spot.y)
                        && (replaceable(cx, spot)
                            || cx.blocks.in_tag(cx.level.state(spot), "minecraft:logs"))
                })
            })
        })
    }

    fn distances(&self, cx: &mut Context<'_>, logs: &[Pos], leaves: &[Pos]) {
        let mut open: HashMap<Pos, usize> = leaves.iter().map(|&at| (at, 6)).collect();
        let mut queue: VecDeque<(Pos, usize)> = logs.iter().map(|&at| (at, 0)).collect();
        while let Some((at, distance)) = queue.pop_front() {
            if distance >= 6 {
                continue;
            }
            for next in at.sides() {
                if let Some(best) = open.get_mut(&next)
                    && distance < *best
                {
                    *best = distance;
                    cx.set(next, self.leaves[distance]);
                    queue.push_back((next, distance + 1));
                }
            }
        }
    }

    fn decorate(cx: &mut Context<'_>, decoration: &Decoration, trunk: &[Pos], leaves: &[Pos]) {
        let Some(&base) = trunk.first() else {
            return;
        };
        match decoration {
            Decoration::TrunkVine(states) => {
                for &log in trunk {
                    for (to, &state) in [WEST, EAST, NORTH, SOUTH].iter().zip(states) {
                        let spot = log.offset(to.x, 0, to.z);
                        if cx.random.next_int(3) > 0 && air(cx, spot) {
                            cx.set(spot, state);
                        }
                    }
                }
            }
            Decoration::Cocoa(chance, sides) => {
                if cx.random.next_float() >= *chance {
                    return;
                }
                for &log in trunk.iter().filter(|log| log.y - base.y <= 2) {
                    for (to, ages) in sides {
                        if cx.random.next_float() <= 0.25 {
                            let spot = log.offset(-to.x, 0, -to.z);
                            if air(cx, spot) {
                                let age = cx.random.next_int(3) as usize;
                                cx.set(spot, ages[age]);
                            }
                        }
                    }
                }
            }
            Decoration::Beehive(chance, nest) => {
                if cx.random.next_float() >= *chance {
                    return;
                }
                let Some(lowest) = leaves.iter().map(|at| at.y).min() else {
                    return;
                };
                let y = (lowest - 1).max(base.y);
                let mut spots: Vec<Pos> = trunk
                    .iter()
                    .filter(|log| log.y == y)
                    .flat_map(|log| [EAST, SOUTH, WEST].map(|to| log.offset(to.x, 0, to.z)))
                    .collect();
                for i in (2..=spots.len()).rev() {
                    let j = cx.random.next_int(i as i32) as usize;
                    spots.swap(i - 1, j);
                }
                if let Some(spot) = spots
                    .into_iter()
                    .find(|&at| air(cx, at) && air(cx, at.offset(0, 0, 1)))
                {
                    cx.set(spot, *nest);
                }
            }
        }
    }
}

impl Feature for Tree {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let (base, a, b) = self.height;
        let height = (base + cx.random.next_int(a + 1) + cx.random.next_int(b + 1)).min(MAX_HEIGHT);
        let top = at.offset(0, height, 0);
        let crown = self.crown(cx, top, height);
        if !self.fits(cx, at, height) {
            return false;
        }
        let mut trunk = Vec::new();
        let below = at.offset(0, -1, 0);
        let ground = cx.level.state(below);
        let name = cx.blocks.info(ground).block.as_str();
        let keeps = cx.blocks.in_tag(ground, "minecraft:dirt")
            && name != "minecraft:grass_block"
            && name != "minecraft:mycelium";
        if (self.force_dirt || !keeps) && cx.set(below, self.dirt) {
            trunk.push(below);
        }
        let mut logs = Vec::new();
        for y in 0..height {
            let spot = at.offset(0, y, 0);
            if replaceable(cx, spot) && cx.set(spot, self.log) {
                logs.push(spot);
            }
        }
        trunk.extend_from_slice(&logs);
        let mut leaves = Vec::new();
        for spot in crown {
            if replaceable(cx, spot) && cx.set(spot, self.leaves[6]) {
                leaves.push(spot);
            }
        }
        if logs.is_empty() && leaves.is_empty() {
            return false;
        }
        self.distances(cx, &logs, &leaves);
        for decoration in &self.decorations {
            Self::decorate(cx, decoration, &trunk, &leaves);
        }
        true
    }
}
