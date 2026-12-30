use serde_json::Value;

use super::Context;
use super::blocks::{Blocks, State};
use super::level::Pos;
use super::number::{field, kind};
use super::predicate::Predicate;

#[derive(Debug, Clone)]
pub enum StateProvider {
    Simple(State),
    Rules {
        fallback: Box<StateProvider>,
        rules: Vec<(Predicate, StateProvider)>,
    },
}

impl StateProvider {
    pub fn parse(value: &Value, blocks: &mut Blocks) -> Result<Self, String> {
        if value.get("type").is_none() && value.get("fallback").is_some() {
            let mut rules = Vec::new();
            for rule in field(value, "rules")?
                .as_array()
                .ok_or("rules is not a list")?
            {
                rules.push((
                    Predicate::parse(field(rule, "if_true")?, blocks)?,
                    Self::parse(field(rule, "then")?, blocks)?,
                ));
            }
            return Ok(Self::Rules {
                fallback: Box::new(Self::parse(field(value, "fallback")?, blocks)?),
                rules,
            });
        }
        match kind(value)? {
            "simple_state_provider" => Ok(Self::Simple(blocks.parse(field(value, "state")?)?)),
            other => Err(format!("unsupported state provider {other}")),
        }
    }

    pub fn state(&self, cx: &mut Context<'_>, at: Pos) -> State {
        match self {
            Self::Simple(state) => *state,
            Self::Rules { fallback, rules } => rules
                .iter()
                .find(|(test, _)| test.test(&*cx.level, cx.blocks, at))
                .map_or(&**fallback, |(_, provider)| provider)
                .state(cx, at),
        }
    }
}
