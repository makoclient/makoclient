//! Where the arguments with their own syntax (SNBT, block states, item predicates and NBT paths)
//! go wrong. The places were read off `1.21.11-chat-line`.

use crate::v774_command_faults::{Fault, NOWHERE, WHOLE, fault};
use crate::v774_offers::{COLORS, quote_end, skip_spaces, string};

const MAX_DEPTH: usize = 64;

pub enum Value {
    Compound(Vec<(String, Value)>),
    List(Vec<Value>),
    Quoted(String),
    Word(String),
}

impl Value {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Quoted(text) | Self::Word(text) => Some(text),
            _ => None,
        }
    }

    fn whole(&self) -> Option<i64> {
        match self {
            Self::Word(word) => word.parse().ok(),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Compound(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }
}

fn word_run(line: &str, at: usize) -> usize {
    line[at..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-')))
        .map_or(line.len(), |length| at + length)
}

fn broken<T>(sign: &str) -> Result<T, Fault> {
    fault("parsing.expected", &[sign], WHOLE)
}

fn unterminated<T>(line: &str) -> Result<T, Fault> {
    fault("parsing.quote.expected.end", &[], line.len())
}

/// An SNBT value at `at` and its end. A missing value and an open string point where they are,
/// every other error at the whole argument.
pub fn value(line: &str, at: usize) -> Result<(Value, usize), Fault> {
    nested(line, at, 0)
}

fn nested(line: &str, at: usize, depth: usize) -> Result<(Value, usize), Fault> {
    let at = skip_spaces(line, at);
    if depth > MAX_DEPTH {
        return broken("}");
    }
    match line[at..].chars().next() {
        Some('{') => compound(line, at, depth),
        Some('[') => list(line, at, depth),
        Some(quote @ ('"' | '\'')) => match quote_end(line, at, quote) {
            Some(end) => Ok((Value::Quoted(line[at + 1..end - 1].to_string()), end)),
            None => unterminated(line),
        },
        _ => {
            let end = word_run(line, at);
            if end == at {
                return fault("snbt.parser.expected_unquoted_string", &[], at);
            }
            Ok((Value::Word(line[at..end].to_string()), end))
        }
    }
}

fn compound(line: &str, at: usize, depth: usize) -> Result<(Value, usize), Fault> {
    let mut at = at + 1;
    let mut entries = Vec::new();
    loop {
        at = skip_spaces(line, at);
        if line[at..].starts_with('}') {
            return Ok((Value::Compound(entries), at + 1));
        }
        let (key, end) = match line[at..].chars().next() {
            Some(quote @ ('"' | '\'')) => match quote_end(line, at, quote) {
                Some(end) => (&line[at + 1..end - 1], end),
                None => return unterminated(line),
            },
            _ => (&line[at..word_run(line, at)], word_run(line, at)),
        };
        if end == at {
            return broken("}");
        }
        at = skip_spaces(line, end);
        if !line[at..].starts_with(':') {
            return broken(":");
        }
        let (value, end) = nested(line, at + 1, depth + 1)?;
        entries.push((key.to_string(), value));
        at = skip_spaces(line, end);
        match line[at..].chars().next() {
            Some(',') => at += 1,
            Some('}') => return Ok((Value::Compound(entries), at + 1)),
            _ => return broken("}"),
        }
    }
}

fn list(line: &str, at: usize, depth: usize) -> Result<(Value, usize), Fault> {
    let mut at = skip_spaces(line, at + 1);
    let typed = ["B;", "I;", "L;"]
        .iter()
        .any(|start| line[at..].starts_with(start));
    if typed {
        at += 2;
    }
    let mut entries = Vec::new();
    loop {
        at = skip_spaces(line, at);
        if line[at..].starts_with(']') {
            return Ok((Value::List(entries), at + 1));
        }
        let (value, end) = nested(line, at, depth + 1)?;
        if typed
            && !value.text().is_some_and(|word| {
                word.trim_end_matches(['b', 'B', 'l', 'L'])
                    .parse::<i64>()
                    .is_ok()
            })
        {
            return broken("]");
        }
        entries.push(value);
        at = skip_spaces(line, end);
        match line[at..].chars().next() {
            Some(',') => at += 1,
            Some(']') => return Ok((Value::List(entries), at + 1)),
            _ => return broken("]"),
        }
    }
}

fn color(value: &Value) -> bool {
    value
        .text()
        .is_some_and(|name| match name.strip_prefix('#') {
            Some(hex) => hex.len() <= 6 && u32::from_str_radix(hex, 16).is_ok(),
            None => COLORS.contains(&name),
        })
}

fn text_component(value: &Value) -> bool {
    match value {
        Value::Quoted(_) | Value::Word(_) => true,
        Value::List(parts) => !parts.is_empty() && parts.iter().all(text_component),
        Value::Compound(_) => {
            const CONTENT: [&str; 9] = [
                "text",
                "translate",
                "score",
                "selector",
                "keybind",
                "nbt",
                "sprite",
                "player",
                "type",
            ];
            let words = ["text", "translate", "selector", "keybind"]
                .iter()
                .filter_map(|key| value.get(key))
                .all(|part| match part {
                    Value::Quoted(_) => true,
                    Value::Word(word) => word.parse::<f64>().is_err(),
                    _ => false,
                });
            CONTENT.iter().any(|key| value.get(key).is_some())
                && words
                && value.get("color").is_none_or(color)
                && value.get("extra").is_none_or(text_component)
        }
    }
}

/// A text component (parser 18) or a style (19).
pub fn component_end(line: &str, at: usize, style: bool) -> Result<usize, Fault> {
    let (value, end) = value(line, at)?;
    let fits = match style {
        true => matches!(value, Value::Compound(_)) && value.get("color").is_none_or(color),
        false => text_component(&value),
    };
    match fits {
        true => Ok(end),
        false => fault("argument.component.invalid", &[&line[at..end]], at),
    }
}

/// A dialog written out in the line.
pub fn dialog_end(line: &str, at: usize) -> Result<usize, Fault> {
    const TYPES: [&str; 5] = [
        "confirmation",
        "dialog_list",
        "multi_action",
        "notice",
        "server_links",
    ];
    let (value, end) = value(line, at)?;
    let kind = value.get("type").and_then(Value::text);
    match kind.is_some_and(|kind| TYPES.contains(&kind.trim_start_matches("minecraft:"))) {
        true => Ok(end),
        false => fault(
            "argument.resource_or_id.failed_to_parse",
            &[&line[at..end]],
            end,
        ),
    }
}

/// An NBT compound (parser 21).
pub fn compound_end(line: &str, at: usize) -> Result<usize, Fault> {
    let (value, end) = value(line, at)?;
    match value {
        Value::Compound(_) => Ok(end),
        _ => fault("argument.nbt.expected.compound", &[], end),
    }
}

/// What a particle's options lack, in the game's own words.
pub fn particle_options(
    line: &str,
    at: usize,
    needed: &[&str],
    missing: &str,
) -> Result<usize, Fault> {
    let (value, end) = value(line, at)?;
    match needed.iter().all(|key| value.get(key).is_some()) {
        true => Ok(end),
        false => fault("particle.invalidOptions", &[missing], NOWHERE),
    }
}

/// An NBT path such as `a.b[0]{c:1}`.
pub fn path_end(line: &str, mut at: usize) -> Result<usize, Fault> {
    let node = |at| fault("arguments.nbtpath.node.invalid", &[], at);
    let mut first = true;
    loop {
        match line[at..].chars().next() {
            Some('{') if first => at = compound(line, at, 0)?.1,
            Some(quote @ ('"' | '\'')) => match quote_end(line, at, quote) {
                Some(end) => at = end,
                None => return unterminated(line),
            },
            _ => {
                let end = line[at..]
                    .find([' ', '"', '\'', '[', ']', '.', '{', '}'])
                    .map_or(line.len(), |length| at + length);
                if end == at {
                    return node(at);
                }
                at = end;
            }
        }
        first = false;
        if line[at..].starts_with('{') {
            at = compound(line, at, 0)?.1;
        }
        while line[at..].starts_with('[') {
            at += 1;
            if line[at..].starts_with('{') {
                at = compound(line, at, 0)?.1;
            } else if !line[at..].starts_with(']') {
                let end = line[at..]
                    .find(|c: char| !(c.is_ascii_digit() || c == '-'))
                    .map_or(line.len(), |length| at + length);
                if line[at..end].parse::<i32>().is_err() {
                    return node(at);
                }
                at = end;
            }
            if !line[at..].starts_with(']') {
                return node(at);
            }
            at += 1;
        }
        if !line[at..].starts_with('.') {
            return Ok(at);
        }
        at += 1;
    }
}

/// The brackets and the data after a block's name. `values` is `None` for a name that takes any
/// property: a tag, or a client without its block report.
pub fn block_end(
    line: &str,
    mut at: usize,
    block: &str,
    values: Option<&[(String, Vec<String>)]>,
) -> Result<usize, Fault> {
    if line[at..].starts_with('[') {
        at += 1;
        let mut used: Vec<&str> = Vec::new();
        loop {
            at = skip_spaces(line, at);
            if line[at..].starts_with(']') {
                at += 1;
                break;
            }
            let Some((key, end)) = string(line, at) else {
                return unterminated(line);
            };
            if used.contains(&key) {
                return fault("argument.block.property.duplicate", &[key, block], at);
            }
            let allowed = match values {
                Some(values) => match values.iter().find(|(name, _)| name == key) {
                    Some((_, allowed)) => Some(allowed),
                    None => return fault("argument.block.property.unknown", &[block, key], at),
                },
                None => None,
            };
            used.push(key);
            at = skip_spaces(line, end);
            if !line[at..].starts_with('=') {
                return fault("argument.block.property.novalue", &[key, block], end);
            }
            at = skip_spaces(line, at + 1);
            let Some((value, end)) = string(line, at) else {
                return unterminated(line);
            };
            if allowed.is_some_and(|allowed| !allowed.iter().any(|known| known == value)) {
                let key_of_value = [block, value, key];
                return fault("argument.block.property.invalid", &key_of_value, at);
            }
            at = skip_spaces(line, end);
            match line[at..].chars().next() {
                Some(',') => at += 1,
                Some(']') => {
                    at += 1;
                    break;
                }
                _ => return fault("argument.block.property.unclosed", &[], at),
            }
        }
    }
    if line[at..].starts_with('{') {
        at = compound(line, at, 0)?.1;
    }
    Ok(at)
}

/// The tests after an item predicate's name, from its bracket on.
pub fn predicate_end(line: &str, mut at: usize) -> Result<usize, Fault> {
    at += 1;
    loop {
        at = skip_spaces(line, at);
        if line[at..].starts_with(']') {
            return Ok(at + 1);
        }
        if line[at..].starts_with('!') {
            at += 1;
        }
        let end = line[at..]
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '/' | '-'))
            })
            .map_or(line.len(), |length| at + length);
        if end == at {
            return fault("arguments.item.component.expected", &[], at);
        }
        at = skip_spaces(line, end);
        if line[at..].starts_with(['=', '~']) {
            at = skip_spaces(line, value(line, at + 1)?.1);
        }
        match line[at..].chars().next() {
            Some(',' | '|') => at += 1,
            Some(']') => return Ok(at + 1),
            _ => return broken("]"),
        }
    }
}

/// A component of an item stack, from its value on. Only the components with a rule that was
/// recorded are checked past their syntax.
pub fn stack_value_end(
    line: &str,
    at: usize,
    component: &str,
    lacks: &dyn Fn(&str, &str) -> bool,
) -> Result<usize, Fault> {
    let (value, end) = value(line, at)?;
    let within = |low, high| {
        value
            .whole()
            .is_some_and(|number| (low..=high).contains(&number))
    };
    let fits = match component.trim_start_matches("minecraft:") {
        "damage" | "max_damage" | "repair_cost" => within(0, i64::from(i32::MAX)),
        "max_stack_size" => within(1, 99),
        "rarity" => value
            .text()
            .is_some_and(|name| ["common", "uncommon", "rare", "epic"].contains(&name)),
        "custom_data" => matches!(value, Value::Compound(_) | Value::Quoted(_)),
        "enchantments" | "stored_enchantments" => match &value {
            Value::Compound(entries) => entries.iter().all(|(name, level)| {
                !lacks("minecraft:enchantment", name)
                    && level
                        .whole()
                        .is_some_and(|level| (1..=255).contains(&level))
            }),
            _ => false,
        },
        _ => true,
    };
    match fits {
        true => Ok(end),
        false => fault(
            "arguments.item.component.malformed",
            &[component, &line[at..end]],
            at,
        ),
    }
}
