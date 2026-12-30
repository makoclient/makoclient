use serde_json::Value;

use super::level::Pos;
use super::number::{IntProvider, field, int_or, text};
use super::predicate::Predicate;
use super::provider::StateProvider;
use super::{Builder, Context, Feature, PlacedId};

struct RandomPatch {
    tries: i32,
    xz: i32,
    y: i32,
    feature: PlacedId,
}

pub fn build_patch(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(RandomPatch {
        tries: int_or(value, "tries", 128)?.clamp(0, 4096),
        xz: int_or(value, "xz_spread", 7)?.clamp(0, 16),
        y: int_or(value, "y_spread", 3)?.clamp(0, 64),
        feature: builder.placed(field(value, "feature")?)?,
    }))
}

impl Feature for RandomPatch {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let mut placed = false;
        for _ in 0..self.tries {
            let x = cx.random.next_int(self.xz + 1) - cx.random.next_int(self.xz + 1);
            let y = cx.random.next_int(self.y + 1) - cx.random.next_int(self.y + 1);
            let z = cx.random.next_int(self.xz + 1) - cx.random.next_int(self.xz + 1);
            placed |= cx.place(self.feature, at.offset(x, y, z));
        }
        placed
    }
}

struct Column {
    layers: Vec<(IntProvider, StateProvider)>,
    step: i32,
    allowed: Predicate,
    keep_tip: bool,
}

pub fn build_column(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let mut layers = Vec::new();
    for layer in field(value, "layers")?
        .as_array()
        .ok_or("layers is not a list")?
    {
        layers.push((
            IntProvider::parse(field(layer, "height")?)?,
            StateProvider::parse(field(layer, "provider")?, builder.blocks)?,
        ));
    }
    Ok(Box::new(Column {
        layers,
        step: match text(value, "direction")? {
            "up" => 1,
            "down" => -1,
            other => return Err(format!("unsupported column direction {other}")),
        },
        allowed: Predicate::parse(field(value, "allowed_placement")?, builder.blocks)?,
        keep_tip: value.get("prioritize_tip") == Some(&Value::Bool(true)),
    }))
}

impl Feature for Column {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let mut heights: Vec<i32> = self
            .layers
            .iter()
            .map(|(height, _)| height.sample(cx.random).clamp(0, 384))
            .collect();
        let total: i32 = heights.iter().sum();
        if total == 0 {
            return false;
        }
        let room = (1..total)
            .find(|&i| {
                !self
                    .allowed
                    .test(&*cx.level, cx.blocks, at.offset(0, self.step * i, 0))
            })
            .unwrap_or(total);
        let mut excess = total - room;
        let count = heights.len();
        for i in 0..count {
            let layer = if self.keep_tip { i } else { count - 1 - i };
            let cut = excess.min(heights[layer]);
            heights[layer] -= cut;
            excess -= cut;
        }
        let mut spot = at;
        for ((_, provider), height) in self.layers.iter().zip(heights) {
            for _ in 0..height {
                let state = provider.state(cx, spot);
                cx.set(spot, state);
                spot = spot.offset(0, self.step, 0);
            }
        }
        true
    }
}
