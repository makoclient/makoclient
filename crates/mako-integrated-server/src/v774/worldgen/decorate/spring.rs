use serde_json::Value;

use super::blocks::{BlockSet, State};
use super::level::Pos;
use super::number::{field, int_or, text};
use super::{Builder, Context, Feature};

struct Spring {
    state: State,
    valid: BlockSet,
    rocks: i32,
    holes: i32,
    needs_floor: bool,
}

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    let fluid = text(field(value, "state")?, "Name")?;
    let state = builder.blocks.parse(&serde_json::json!({
        "Name": fluid,
        "Properties": {"level": "0"},
    }))?;
    Ok(Box::new(Spring {
        state,
        valid: builder.blocks.set_of(field(value, "valid_blocks")?)?,
        rocks: int_or(value, "rock_count", 4)?,
        holes: int_or(value, "hole_count", 1)?,
        needs_floor: value
            .get("requires_block_below")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }))
}

impl Feature for Spring {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let valid = |spot: Pos| self.valid.contains(cx.blocks, cx.level.state(spot));
        let empty = |spot: Pos| cx.blocks.is_air(cx.level.state(spot));
        if !valid(at.offset(0, 1, 0)) || (self.needs_floor && !valid(at.offset(0, -1, 0))) {
            return false;
        }
        if !empty(at) && !valid(at) {
            return false;
        }
        let around = [(-1, 0, 0), (1, 0, 0), (0, 0, -1), (0, 0, 1), (0, -1, 0)];
        let count = |test: &dyn Fn(Pos) -> bool| {
            around
                .iter()
                .filter(|&&(x, y, z)| test(at.offset(x, y, z)))
                .count() as i32
        };
        if count(&valid) != self.rocks || count(&empty) != self.holes {
            return false;
        }
        cx.set(at, self.state)
    }
}
