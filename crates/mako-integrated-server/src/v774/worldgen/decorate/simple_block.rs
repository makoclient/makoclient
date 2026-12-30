use serde_json::Value;

use super::level::Pos;
use super::number::field;
use super::provider::StateProvider;
use super::survive::survives;
use super::{Builder, Context, Feature};

struct SimpleBlock(StateProvider);

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let states = StateProvider::parse(field(value, "to_place")?, builder.blocks)?;
    states.intern_upper_halves(builder.blocks);
    Ok(Box::new(SimpleBlock(states)))
}

impl Feature for SimpleBlock {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let state = self.0.state(cx, at);
        let info = cx.blocks.info(state);
        if !survives(&*cx.level, cx.blocks, at, &info.block) {
            return false;
        }
        if info.property("half") != Some("lower") {
            return cx.set(at, state);
        }
        let above = at.offset(0, 1, 0);
        let Some(upper) = cx
            .blocks
            .find(&info.text.replace("half=lower", "half=upper"))
        else {
            return false;
        };
        cx.blocks.is_air(cx.level.state(above)) && cx.set(at, state) && cx.set(above, upper)
    }
}
