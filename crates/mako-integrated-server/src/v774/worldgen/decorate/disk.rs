use serde_json::Value;

use super::level::Pos;
use super::number::{IntProvider, field, int};
use super::predicate::Predicate;
use super::provider::StateProvider;
use super::{Builder, Context, Feature};

struct Disk {
    states: StateProvider,
    target: Predicate,
    radius: IntProvider,
    half_height: i32,
}

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(Disk {
        states: StateProvider::parse(field(value, "state_provider")?, builder.blocks)?,
        target: Predicate::parse(field(value, "target")?, builder.blocks)?,
        radius: IntProvider::parse(field(value, "radius")?)?,
        half_height: int(value, "half_height")?,
    }))
}

impl Feature for Disk {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let radius = self.radius.sample(cx.random);
        let mut placed = false;
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x * x + z * z > radius * radius {
                    continue;
                }
                for y in (-self.half_height..=self.half_height).rev() {
                    let spot = at.offset(x, y, z);
                    if self.target.test(&*cx.level, cx.blocks, spot) {
                        let state = self.states.state(cx, spot);
                        placed |= cx.set(spot, state);
                    }
                }
            }
        }
        placed
    }
}
