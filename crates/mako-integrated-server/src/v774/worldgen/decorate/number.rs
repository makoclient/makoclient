use serde_json::Value;

use super::level::Level;
use super::random::FeatureRandom;

pub fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value.get(key).ok_or_else(|| format!("missing {key}"))
}

pub fn int(value: &Value, key: &str) -> Result<i32, String> {
    field(value, key)?
        .as_i64()
        .map(|n| n as i32)
        .ok_or_else(|| format!("{key} is not a whole number"))
}

pub fn int_or(value: &Value, key: &str, default: i32) -> Result<i32, String> {
    if value.get(key).is_none() {
        return Ok(default);
    }
    int(value, key)
}

pub fn float(value: &Value, key: &str) -> Result<f64, String> {
    field(value, key)?
        .as_f64()
        .ok_or_else(|| format!("{key} is not a number"))
}

pub fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    field(value, key)?
        .as_str()
        .ok_or_else(|| format!("{key} is not text"))
}

pub fn kind(value: &Value) -> Result<&str, String> {
    Ok(text(value, "type")?.trim_start_matches("minecraft:"))
}

#[derive(Debug, Clone)]
pub enum IntProvider {
    Constant(i32),
    Uniform(i32, i32),
    BiasedToBottom(i32, i32),
    Clamped(Box<IntProvider>, i32, i32),
    ClampedNormal {
        mean: f64,
        deviation: f64,
        min: i32,
        max: i32,
    },
    WeightedList(Vec<(IntProvider, i32)>, i32),
}

impl IntProvider {
    pub fn parse(value: &Value) -> Result<Self, String> {
        if let Some(n) = value.as_i64() {
            return Ok(Self::Constant(n as i32));
        }
        let range = || -> Result<(i32, i32), String> {
            let (low, high) = (int(value, "min_inclusive")?, int(value, "max_inclusive")?);
            if low > high {
                return Err(format!("empty range {low}..={high}"));
            }
            Ok((low, high))
        };
        Ok(match kind(value)? {
            "constant" => Self::Constant(int(value, "value")?),
            "uniform" => {
                let (low, high) = range()?;
                Self::Uniform(low, high)
            }
            "biased_to_bottom" => {
                let (low, high) = range()?;
                Self::BiasedToBottom(low, high)
            }
            "clamped" => {
                let (low, high) = range()?;
                Self::Clamped(Box::new(Self::parse(field(value, "source")?)?), low, high)
            }
            "clamped_normal" => {
                let (min, max) = range()?;
                Self::ClampedNormal {
                    mean: float(value, "mean")?,
                    deviation: float(value, "deviation")?,
                    min,
                    max,
                }
            }
            "weighted_list" => {
                let mut entries = Vec::new();
                let mut total = 0;
                for entry in field(value, "distribution")?
                    .as_array()
                    .ok_or("distribution is not a list")?
                {
                    let weight = int(entry, "weight")?.max(0);
                    entries.push((Self::parse(field(entry, "data")?)?, weight));
                    total += weight;
                }
                if total < 1 {
                    return Err("weighted list without weight".into());
                }
                Self::WeightedList(entries, total)
            }
            other => return Err(format!("unknown int provider {other}")),
        })
    }

    pub fn sample(&self, random: &mut FeatureRandom) -> i32 {
        match self {
            Self::Constant(n) => *n,
            Self::Uniform(low, high) => random.between(*low, *high),
            Self::BiasedToBottom(low, high) => {
                let bound = random.next_int(high - low + 1) + 1;
                low + random.next_int(bound)
            }
            Self::Clamped(source, low, high) => source.sample(random).clamp(*low, *high),
            Self::ClampedNormal {
                mean,
                deviation,
                min,
                max,
            } => {
                let value = mean + random.next_gaussian() * deviation;
                value.clamp(f64::from(*min), f64::from(*max)) as i32
            }
            Self::WeightedList(entries, total) => {
                let mut pick = random.next_int(*total);
                for (provider, weight) in entries {
                    pick -= weight;
                    if pick < 0 {
                        return provider.sample(random);
                    }
                }
                0
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Anchor {
    Absolute(i32),
    AboveBottom(i32),
    BelowTop(i32),
}

impl Anchor {
    pub fn parse(value: &Value) -> Result<Self, String> {
        if value.get("absolute").is_some() {
            return Ok(Self::Absolute(int(value, "absolute")?));
        }
        if value.get("above_bottom").is_some() {
            return Ok(Self::AboveBottom(int(value, "above_bottom")?));
        }
        Ok(Self::BelowTop(int(value, "below_top")?))
    }

    pub fn y(self, level: &dyn Level) -> i32 {
        match self {
            Self::Absolute(n) => n,
            Self::AboveBottom(n) => level.min_y() + n,
            Self::BelowTop(n) => level.min_y() + level.height() - 1 - n,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Spread {
    Uniform,
    Trapezoid { plateau: i32 },
    Biased { inner: i32 },
    VeryBiased { inner: i32 },
}

#[derive(Debug, Clone, Copy)]
pub enum HeightProvider {
    Constant(Anchor),
    Range(RangeProvider),
}

#[derive(Debug, Clone, Copy)]
pub struct RangeProvider {
    low: Anchor,
    high: Anchor,
    spread: Spread,
}

impl HeightProvider {
    pub fn parse(value: &Value) -> Result<Self, String> {
        if value.get("type").is_none() {
            return Ok(Self::Constant(Anchor::parse(value)?));
        }
        let spread = match kind(value)? {
            "constant" => return Ok(Self::Constant(Anchor::parse(field(value, "value")?)?)),
            "uniform" => Spread::Uniform,
            "trapezoid" => Spread::Trapezoid {
                plateau: int_or(value, "plateau", 0)?,
            },
            "biased_to_bottom" => Spread::Biased {
                inner: int_or(value, "inner", 1)?,
            },
            "very_biased_to_bottom" => Spread::VeryBiased {
                inner: int_or(value, "inner", 1)?,
            },
            other => return Err(format!("unknown height provider {other}")),
        };
        Ok(Self::Range(RangeProvider {
            low: Anchor::parse(field(value, "min_inclusive")?)?,
            high: Anchor::parse(field(value, "max_inclusive")?)?,
            spread,
        }))
    }

    pub fn sample(&self, random: &mut FeatureRandom, level: &dyn Level) -> i32 {
        match self {
            Self::Constant(anchor) => anchor.y(level),
            Self::Range(range) => {
                let low = range.low.y(level);
                let size = range.high.y(level) - low;
                if size < 0 {
                    return low;
                }
                low + range.spread.sample(random, size)
            }
        }
    }
}

impl Spread {
    fn sample(self, random: &mut FeatureRandom, size: i32) -> i32 {
        match self {
            Self::Trapezoid { plateau } if plateau < size => {
                let slope = (size - plateau) / 2;
                random.next_int(size - slope + 1) + random.next_int(slope + 1)
            }
            Self::Uniform | Self::Trapezoid { .. } => random.next_int(size + 1),
            Self::Biased { inner } | Self::VeryBiased { inner } if inner > size => 0,
            Self::Biased { inner } => {
                let bound = random.next_int(size - inner + 1) + inner;
                random.next_int(bound)
            }
            Self::VeryBiased { inner } => {
                let outer = random.next_int(size - inner + 1) + inner;
                let bound = random.next_int(outer) + inner;
                random.next_int(bound)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_stay_in_their_range() {
        let mut random = FeatureRandom::from_seed(9);
        let spreads = [
            Spread::Uniform,
            Spread::Trapezoid { plateau: 0 },
            Spread::Trapezoid { plateau: 7 },
            Spread::Trapezoid { plateau: 99 },
            Spread::Biased { inner: 1 },
            Spread::VeryBiased { inner: 8 },
            Spread::VeryBiased { inner: 50 },
        ];
        for spread in spreads {
            for size in [0, 1, 20, 21] {
                for _ in 0..200 {
                    let value = spread.sample(&mut random, size);
                    assert!((0..=size).contains(&value), "{spread:?} {size} {value}");
                }
            }
        }
    }

    #[test]
    fn constants_draw_nothing_and_uniform_always_draws() {
        let mut a = FeatureRandom::from_seed(3);
        let mut b = a.clone();
        assert_eq!(IntProvider::Constant(4).sample(&mut a), 4);
        assert_eq!(a.next_long(), b.next_long());
        assert_eq!(IntProvider::Uniform(4, 4).sample(&mut a), 4);
        b.next_int(1);
        assert_eq!(a.next_long(), b.next_long());
    }

    #[test]
    fn bad_providers_are_errors() {
        for json in [
            serde_json::json!({"type": "uniform", "min_inclusive": 3, "max_inclusive": 1}),
            serde_json::json!({"type": "weighted_list", "distribution": []}),
            serde_json::json!({"type": "nope"}),
            serde_json::json!("text"),
        ] {
            assert!(IntProvider::parse(&json).is_err());
        }
    }
}
