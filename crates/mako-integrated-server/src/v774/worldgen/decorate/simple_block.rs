use serde_json::Value;

use super::level::Pos;
use super::number::field;
use super::provider::StateProvider;
use super::{Builder, Context, Feature};

struct SimpleBlock(StateProvider);

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let states = StateProvider::parse(field(value, "to_place")?, builder.blocks)?;
    Ok(Box::new(SimpleBlock(states)))
}

impl Feature for SimpleBlock {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let state = self.0.state(cx, at);
        cx.set(at, state)
    }
}
