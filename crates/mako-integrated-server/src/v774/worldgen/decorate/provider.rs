use serde_json::Value;

use super::Context;
use super::blocks::{Blocks, State};
use super::level::Pos;
use super::number::{field, int, kind};
use super::predicate::Predicate;

#[derive(Debug, Clone)]
pub enum StateProvider {
    Simple(State),
    Weighted(Vec<(State, i32)>, i32),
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
            "weighted_state_provider" => {
                let mut entries = Vec::new();
                let mut total = 0i32;
                for entry in field(value, "entries")?
                    .as_array()
                    .ok_or("entries is not a list")?
                {
                    let weight = int(entry, "weight")?.max(0);
                    total = total.saturating_add(weight);
                    entries.push((blocks.parse(field(entry, "data")?)?, weight));
                }
                if total < 1 {
                    return Err("weighted states without weight".into());
                }
                Ok(Self::Weighted(entries, total))
            }
            other => Err(format!("unsupported state provider {other}")),
        }
    }

    pub fn intern_upper_halves(&self, blocks: &mut Blocks) {
        let states: Vec<State> = match self {
            Self::Simple(state) => vec![*state],
            Self::Weighted(entries, _) => entries.iter().map(|&(state, _)| state).collect(),
            Self::Rules { fallback, rules } => {
                fallback.intern_upper_halves(blocks);
                for (_, then) in rules {
                    then.intern_upper_halves(blocks);
                }
                return;
            }
        };
        for state in states {
            if blocks.info(state).property("half") == Some("lower") {
                blocks.with(state, "half", "upper");
            }
        }
    }

    pub fn state(&self, cx: &mut Context<'_>, at: Pos) -> State {
        match self {
            Self::Simple(state) => *state,
            Self::Weighted(entries, total) => {
                let mut pick = cx.random.next_int(*total);
                entries
                    .iter()
                    .find(|(_, weight)| {
                        pick -= weight;
                        pick < 0
                    })
                    .map_or(Blocks::AIR, |&(state, _)| state)
            }
            Self::Rules { fallback, rules } => rules
                .iter()
                .find(|(test, _)| test.test(&*cx.level, cx.blocks, at))
                .map_or(&**fallback, |(_, provider)| provider)
                .state(cx, at),
        }
    }
}
