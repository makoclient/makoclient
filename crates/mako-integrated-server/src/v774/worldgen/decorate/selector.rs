use serde_json::Value;

use super::level::Pos;
use super::number::{field, float};
use super::{Builder, Context, Feature, PlacedId};

struct Chances {
    features: Vec<(f32, PlacedId)>,
    fallback: PlacedId,
}

pub fn build_chances(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let mut features = Vec::new();
    for entry in field(value, "features")?
        .as_array()
        .ok_or("features is not a list")?
    {
        features.push((
            float(entry, "chance")? as f32,
            builder.placed(field(entry, "feature")?)?,
        ));
    }
    Ok(Box::new(Chances {
        features,
        fallback: builder.placed(field(value, "default")?)?,
    }))
}

impl Feature for Chances {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        for &(chance, feature) in &self.features {
            if cx.random.next_float() < chance {
                return cx.place(feature, at);
            }
        }
        cx.place(self.fallback, at)
    }
}

struct OneOf(Vec<PlacedId>);

pub fn build_one_of(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let features = field(value, "features")?
        .as_array()
        .ok_or("features is not a list")?
        .iter()
        .map(|entry| builder.placed(entry))
        .collect::<Result<Vec<_>, _>>()?;
    if features.is_empty() {
        return Err("empty selector".into());
    }
    Ok(Box::new(OneOf(features)))
}

impl Feature for OneOf {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let pick = cx.random.next_int(self.0.len() as i32);
        cx.place(self.0[pick as usize], at)
    }
}

struct Coin(PlacedId, PlacedId);

pub fn build_coin(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(Coin(
        builder.placed(field(value, "feature_true")?)?,
        builder.placed(field(value, "feature_false")?)?,
    )))
}

impl Feature for Coin {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let feature = if cx.random.next_bool() {
            self.0
        } else {
            self.1
        };
        cx.place(feature, at)
    }
}
