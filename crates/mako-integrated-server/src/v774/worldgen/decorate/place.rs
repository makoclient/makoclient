use serde_json::Value;

use super::blocks::Blocks;
use super::level::{Heightmap, Pos};
use super::number::{HeightProvider, IntProvider, field, float, int, int_or, kind, text};
use super::predicate::Predicate;
use super::{Context, FeatureId};

pub enum Modifier {
    Biome,
    BlockPredicate(Predicate),
    Count(IntProvider),
    NoiseThresholdCount {
        level: f64,
        below: i32,
        above: i32,
    },
    NoiseBasedCount {
        ratio: i32,
        factor: f64,
        offset: f64,
    },
    EnvironmentScan {
        up: bool,
        steps: i32,
        target: Predicate,
        allowed: Predicate,
    },
    Fixed(Vec<Pos>),
    HeightRange(HeightProvider),
    Heightmap(Heightmap),
    InSquare,
    RandomOffset {
        xz: IntProvider,
        y: IntProvider,
    },
    Rarity(i32),
    SurfaceRelative {
        kind: Heightmap,
        min: i32,
        max: i32,
    },
    WaterDepth(i32),
}

fn heightmap(value: &Value) -> Result<Heightmap, String> {
    let name = text(value, "heightmap")?;
    Heightmap::from_name(name).ok_or_else(|| format!("unknown heightmap {name}"))
}

impl Modifier {
    pub fn parse(value: &Value, blocks: &Blocks) -> Result<Self, String> {
        Ok(match kind(value)? {
            "biome" => Self::Biome,
            "block_predicate_filter" => {
                Self::BlockPredicate(Predicate::parse(field(value, "predicate")?, blocks)?)
            }
            "count" => Self::Count(IntProvider::parse(field(value, "count")?)?),
            "noise_threshold_count" => Self::NoiseThresholdCount {
                level: float(value, "noise_level")?,
                below: int(value, "below_noise")?,
                above: int(value, "above_noise")?,
            },
            "noise_based_count" => Self::NoiseBasedCount {
                ratio: int(value, "noise_to_count_ratio")?,
                factor: float(value, "noise_factor")?,
                offset: value
                    .get("noise_offset")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            },
            "environment_scan" => Self::EnvironmentScan {
                up: match text(value, "direction_of_search")? {
                    "up" => true,
                    "down" => false,
                    other => return Err(format!("unknown scan direction {other}")),
                },
                steps: int(value, "max_steps")?,
                target: Predicate::parse(field(value, "target_condition")?, blocks)?,
                allowed: match value.get("allowed_search_condition") {
                    Some(condition) => Predicate::parse(condition, blocks)?,
                    None => Predicate::True,
                },
            },
            "fixed_placement" => {
                let mut positions = Vec::new();
                for entry in field(value, "positions")?
                    .as_array()
                    .ok_or("positions is not a list")?
                {
                    let part = |i: usize| {
                        entry
                            .get(i)
                            .and_then(Value::as_i64)
                            .map(|n| n as i32)
                            .ok_or("position needs three whole numbers")
                    };
                    positions.push(Pos::new(part(0)?, part(1)?, part(2)?));
                }
                Self::Fixed(positions)
            }
            "height_range" => Self::HeightRange(HeightProvider::parse(field(value, "height")?)?),
            "heightmap" => Self::Heightmap(heightmap(value)?),
            "in_square" => Self::InSquare,
            "random_offset" => Self::RandomOffset {
                xz: IntProvider::parse(field(value, "xz_spread")?)?,
                y: IntProvider::parse(field(value, "y_spread")?)?,
            },
            "rarity_filter" => Self::Rarity(int(value, "chance")?.max(1)),
            "surface_relative_threshold_filter" => Self::SurfaceRelative {
                kind: heightmap(value)?,
                min: int_or(value, "min_inclusive", i32::MIN)?,
                max: int_or(value, "max_inclusive", i32::MAX)?,
            },
            "surface_water_depth_filter" => Self::WaterDepth(int(value, "max_water_depth")?),
            other => return Err(format!("unsupported placement modifier {other}")),
        })
    }
}

pub fn run(cx: &mut Context<'_>, modifiers: &[Modifier], feature: FeatureId, at: Pos) -> bool {
    let Some((modifier, rest)) = modifiers.split_first() else {
        return cx.place_configured(feature, at);
    };
    let next = match modifier {
        Modifier::Count(count) => {
            let count = count.sample(cx.random);
            return repeat(cx, count, rest, feature, at);
        }
        Modifier::NoiseThresholdCount {
            level,
            below,
            above,
        } => {
            let noise = cx.patch_noise(f64::from(at.x) / 200.0, f64::from(at.z) / 200.0);
            let count = if noise < *level { *below } else { *above };
            return repeat(cx, count, rest, feature, at);
        }
        Modifier::NoiseBasedCount {
            ratio,
            factor,
            offset,
        } => {
            let noise = cx.patch_noise(f64::from(at.x) / factor, f64::from(at.z) / factor);
            let count = ((noise + offset) * f64::from(*ratio)).ceil() as i32;
            return repeat(cx, count, rest, feature, at);
        }
        Modifier::Fixed(positions) => {
            let mut placed = false;
            for &spot in positions {
                if spot.x >> 4 == at.x >> 4 && spot.z >> 4 == at.z >> 4 {
                    placed |= run(cx, rest, feature, spot);
                }
            }
            return placed;
        }
        Modifier::Biome => cx.biome_allows(at).then_some(at),
        Modifier::BlockPredicate(test) => test.test(&*cx.level, cx.blocks, at).then_some(at),
        Modifier::EnvironmentScan {
            up,
            steps,
            target,
            allowed,
        } => scan(cx, if *up { 1 } else { -1 }, *steps, target, allowed, at),
        Modifier::HeightRange(height) => {
            Some(Pos::new(at.x, height.sample(cx.random, &*cx.level), at.z))
        }
        Modifier::Heightmap(kind) => {
            let y = cx.level.surface(*kind, at.x, at.z);
            (y > cx.level.min_y()).then_some(Pos::new(at.x, y, at.z))
        }
        Modifier::InSquare => {
            let x = cx.random.next_int(16);
            let z = cx.random.next_int(16);
            Some(at.offset(x, 0, z))
        }
        Modifier::RandomOffset { xz, y } => {
            let dx = xz.sample(cx.random);
            let dy = y.sample(cx.random);
            let dz = xz.sample(cx.random);
            Some(at.offset(dx, dy, dz))
        }
        Modifier::Rarity(chance) => (cx.random.next_float() < 1.0 / *chance as f32).then_some(at),
        Modifier::SurfaceRelative { kind, min, max } => {
            let surface = i64::from(cx.level.surface(*kind, at.x, at.z));
            let y = i64::from(at.y);
            (surface + i64::from(*min) <= y && y <= surface + i64::from(*max)).then_some(at)
        }
        Modifier::WaterDepth(depth) => {
            let floor = cx.level.surface(Heightmap::OceanFloor, at.x, at.z);
            let top = cx.level.surface(Heightmap::WorldSurface, at.x, at.z);
            (top - floor <= *depth).then_some(at)
        }
    };
    next.is_some_and(|next| run(cx, rest, feature, next))
}

fn repeat(
    cx: &mut Context<'_>,
    count: i32,
    rest: &[Modifier],
    feature: FeatureId,
    at: Pos,
) -> bool {
    let mut placed = false;
    for _ in 0..count {
        placed |= run(cx, rest, feature, at);
    }
    placed
}

fn scan(
    cx: &Context<'_>,
    direction: i32,
    steps: i32,
    target: &Predicate,
    allowed: &Predicate,
    at: Pos,
) -> Option<Pos> {
    let level = &*cx.level;
    if !allowed.test(level, cx.blocks, at) {
        return None;
    }
    let mut spot = at;
    for _ in 0..steps {
        if target.test(level, cx.blocks, spot) {
            return Some(spot);
        }
        spot = spot.offset(0, direction, 0);
        if !level.contains_y(spot.y) {
            return None;
        }
        if !allowed.test(level, cx.blocks, spot) {
            break;
        }
    }
    target.test(level, cx.blocks, spot).then_some(spot)
}
