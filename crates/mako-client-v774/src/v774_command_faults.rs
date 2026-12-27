//! Why an argument of a command line does not fit, as the real client words it. The rules and the
//! places the errors point to were read off `1.21.11-chat-line`; the texts are the language file's.

use crate::v774_offers::{
    COLORS, HIDDEN_COMPONENTS, OPTIONS, SORTS, Selector, full, skip_spaces, slots, string, tag_end,
    word_end,
};
use crate::v774_suggest::GAMEMODES;

/// Why an argument does not fit: a line of the language file and where the game points to.
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub key: &'static str,
    pub args: Vec<String>,
    pub at: usize,
}

impl Fault {
    /// Points an error about the whole argument to its start.
    pub fn within(mut self, start: usize) -> Self {
        if self.at == WHOLE {
            self.at = start;
        }
        self
    }
}

pub fn fault<T>(key: &'static str, args: &[&str], at: usize) -> Result<T, Fault> {
    let args = args.iter().map(|arg| (*arg).to_string()).collect();
    Err(Fault { key, args, at })
}

/// Whether a registry is known to have no such entry.
pub type Lacks<'a> = dyn Fn(&str, &str) -> bool + 'a;

/// The end of a selector whose options start at `at`, after the bracket.
pub fn selector_end(kind: char, line: &str, at: usize, lacks: &Lacks) -> Result<usize, Fault> {
    let mut options = Selector::new(kind, line, at);
    loop {
        options.at = skip_spaces(line, options.at);
        let from = options.at;
        if line[from..].starts_with(']') {
            return Ok(from + 1);
        }
        let Some((key, end)) = string(line, from) else {
            return fault("parsing.quote.expected.end", &[], line.len());
        };
        let Some(option) = OPTIONS.into_iter().find(|option| *option == key) else {
            return fault("argument.entity.options.unknown", &[key], from);
        };
        if options.closed.contains(&option) {
            return fault("argument.entity.options.inapplicable", &[key], end);
        }
        let equals = skip_spaces(line, end);
        if !line[equals..].starts_with('=') {
            return fault("argument.entity.options.valueless", &[key], from);
        }
        options.at = skip_spaces(line, equals + 1);
        options.read_value(option, lacks)?;
        let at = skip_spaces(line, options.at);
        match line[at..].chars().next() {
            Some(',') => options.at = at + 1,
            Some(']') => return Ok(at + 1),
            _ => return fault("argument.entity.options.unterminated", &[], options.at),
        }
    }
}

impl Selector<'_> {
    /// Reads the value of `option` at `self.at` and notes which options it rules out.
    pub fn read_value(&mut self, option: &'static str, lacks: &Lacks) -> Result<(), Fault> {
        let line = self.line;
        let from = self.at;
        let not = line[from..].starts_with('!');
        let text = skip_spaces(line, from + usize::from(not));
        if !not && self.ruled_out.contains(&option) && option == "name" {
            return fault("argument.entity.options.inapplicable", &[option], from);
        }
        self.at = match option {
            "name" | "team" | "tag" | "predicate" => match string(line, text) {
                Some((_, end)) => end,
                None => return fault("parsing.quote.expected.end", &[], line.len()),
            },
            "gamemode" => {
                let end = word_end(line, text);
                let word = &line[text..end];
                if !GAMEMODES.contains(&word) {
                    return fault("argument.entity.options.mode.invalid", &[word], from);
                }
                end
            }
            "sort" => {
                let end = word_end(line, from);
                let word = &line[from..end];
                if !SORTS.contains(&word) {
                    return fault("argument.entity.options.sort.irreversible", &[word], from);
                }
                end
            }
            "type" => {
                let tag = line[text..].starts_with('#');
                let id = text + usize::from(tag);
                let end = word_end(line, id);
                let name = full(&line[id..end]);
                if !tag && (id == end || lacks("minecraft:entity_type", &name)) {
                    return fault("argument.entity.options.type.invalid", &[&name], from);
                }
                if tag {
                    self.at = end;
                    return Ok(());
                }
                end
            }
            "nbt" => match tag_end(line, text) {
                Some(end) if line[text..].starts_with('{') => end,
                Some(end) => return fault("argument.nbt.expected.compound", &[], end),
                None if text == line.len() => {
                    return fault("snbt.parser.expected_unquoted_string", &[], text);
                }
                None => return fault("command.unknown.argument", &[], WHOLE),
            },
            "scores" => pairs_end(line, from, &|at| range_end(line, at, Number::Whole))?,
            "advancements" => pairs_end(line, from, &|at| {
                if line[at..].starts_with('{') {
                    pairs_end(line, at, &|at| bool_end(line, at))
                } else {
                    bool_end(line, at)
                }
            })?,
            "limit" => {
                let end = number_end(line, from);
                let number = &line[from..end];
                match number.parse::<i32>() {
                    _ if number.is_empty() => return fault("parsing.int.expected", &[], from),
                    Err(_) => return fault("parsing.int.invalid", &[number], from),
                    Ok(limit) if limit < 1 => {
                        return fault("argument.entity.options.limit.toosmall", &[], from);
                    }
                    Ok(_) => end,
                }
            }
            "level" => {
                let end = range_end(line, from, Number::Whole)?;
                if line[from..end].starts_with('-') {
                    return fault("argument.entity.options.level.negative", &[], from);
                }
                end
            }
            "distance" => {
                let end = range_end(line, from, Number::Double)?;
                if line[from..end].starts_with('-') {
                    return fault("argument.entity.options.distance.negative", &[], from);
                }
                end
            }
            "x_rotation" | "y_rotation" => range_end(line, from, Number::Float)?,
            _ => {
                let end = number_end(line, from);
                let number = &line[from..end];
                if number.is_empty() {
                    return fault("parsing.double.expected", &[], from);
                }
                if number.parse::<f64>().is_err() {
                    return fault("parsing.double.invalid", &[number], from);
                }
                end
            }
        };
        match option {
            "name" | "team" | "gamemode" | "type" if not => self.ruled_out.push(option),
            "tag" | "nbt" | "predicate" => {}
            _ => self.closed.push(option),
        }
        Ok(())
    }
}

/// Stands for the start of the argument, which only its reader knows.
pub const WHOLE: usize = usize::MAX;

fn number_end(line: &str, at: usize) -> usize {
    line[at..]
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')))
        .map_or(line.len(), |length| at + length)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Number {
    Whole,
    Float,
    Double,
}

/// The end of a value or a range (`1`, `..5`, `1..5`), which stops at a second `..`.
pub fn range_end(line: &str, at: usize, kind: Number) -> Result<usize, Fault> {
    let part = |from: usize| {
        let mut end = from;
        while let Some(c) = line[end..].chars().next() {
            let dots = line[end..].starts_with("..");
            if dots || !(c.is_ascii_digit() || matches!(c, '.' | '-')) {
                break;
            }
            end += 1;
        }
        end
    };
    let low_end = part(at);
    let (high, end) = match line[low_end..].starts_with("..") {
        true => (Some(low_end + 2), part(low_end + 2)),
        false => (None, low_end),
    };
    let read = |text: &str| -> Result<Option<f64>, Fault> {
        let number = match kind {
            _ if text.is_empty() => return Ok(None),
            Number::Whole => text.parse::<i32>().ok().map(f64::from),
            Number::Float | Number::Double => text.parse::<f64>().ok(),
        };
        let key = match kind {
            Number::Whole => "parsing.int.invalid",
            Number::Float => "parsing.float.invalid",
            Number::Double => "parsing.double.invalid",
        };
        number.map_or_else(|| fault(key, &[text], at), |number| Ok(Some(number)))
    };
    let low = read(&line[at..low_end])?;
    let high = match high {
        Some(from) => read(&line[from..end])?,
        None => None,
    };
    match (low, high) {
        (None, None) => fault("argument.range.empty", &[], at),
        (Some(low), Some(high)) if low > high => fault("argument.range.swapped", &[], at),
        _ => Ok(end),
    }
}

fn bool_end(line: &str, at: usize) -> Result<usize, Fault> {
    let end = word_end(line, at);
    match &line[at..end] {
        "true" | "false" => Ok(end),
        "" => fault("parsing.bool.expected", &[], at),
        word => fault("parsing.bool.invalid", &[word], at),
    }
}

/// `{name=value,...}`.
fn pairs_end(
    line: &str,
    at: usize,
    value: &dyn Fn(usize) -> Result<usize, Fault>,
) -> Result<usize, Fault> {
    let expect = |at: usize, sign: char| match line[at..].starts_with(sign) {
        true => Ok(at + 1),
        false => fault("parsing.expected", &[&sign.to_string()], at),
    };
    let mut at = skip_spaces(line, expect(at, '{')?);
    while at < line.len() && !line[at..].starts_with('}') {
        at = skip_spaces(line, word_end(line, at));
        at = skip_spaces(line, expect(at, '=')?);
        at = skip_spaces(line, value(at)?);
        if line[at..].starts_with(',') {
            at = skip_spaces(line, at + 1);
        } else {
            break;
        }
    }
    expect(at, '}')
}

/// Checks the arguments that are one word out of a fixed set.
pub fn word_fault(parser: i32, word: &str, at: usize, lacks: &Lacks) -> Result<(), Fault> {
    let end = at + word.len();
    let known = |words: &[&str]| words.contains(&word.to_lowercase().as_str());
    match parser {
        16 if !known(&COLORS) && word != "reset" => fault("argument.color.invalid", &[word], end),
        17 if !matches!(word.len(), 3 | 6) || u32::from_str_radix(word, 16).is_err() => {
            fault("argument.hexcolor.invalid", &[word], end)
        }
        26 if !["%=", "*=", "+=", "-=", "/=", "<", "=", ">", "><"].contains(&word) => {
            fault("arguments.operation.invalid", &[], NOWHERE)
        }
        27 => particle_fault(word, at, lacks),
        30 => {
            let team = word.strip_prefix("sidebar.team.");
            let team = team.is_some_and(|color| COLORS.contains(&color));
            match team || ["below_name", "list", "sidebar"].contains(&word) {
                true => Ok(()),
                false => fault("argument.scoreboardDisplaySlot.invalid", &[word], end),
            }
        }
        32 => {
            // The letters may stand in any order, each once.
            for (index, c) in word.char_indices() {
                if !"xyz".contains(c) || word[..index].contains(c) {
                    return fault("arguments.swizzle.invalid", &[], at + index + c.len_utf8());
                }
            }
            Ok(())
        }
        34 | 35 if !slots(parser == 35).any(|slot| slot == word) => {
            fault("slot.unknown", &[word], end)
        }
        38 if !["eyes", "feet"].contains(&word) => fault("argument.anchor.invalid", &[word], at),
        _ => Ok(()),
    }
}

/// Stands for an error that points nowhere: only its message is shown.
pub const NOWHERE: usize = usize::MAX - 1;

fn particle_fault(word: &str, at: usize, lacks: &Lacks) -> Result<(), Fault> {
    let id = &word[..word.find('{').unwrap_or(word.len())];
    let name = full(id);
    if lacks("minecraft:particle_type", &name) {
        return fault("particle.notFound", &[&name], at + id.len());
    }
    // What a particle needs is the game's own wording; these were recorded.
    let missing = match name.trim_start_matches("minecraft:") {
        "block" | "block_crumble" | "block_marker" | "dust_pillar" | "falling_dust" => {
            "No key block_state in MapLike[{}]"
        }
        "dust" => "No key scale in MapLike[{}]; No key color in MapLike[{}]",
        _ => return Ok(()),
    };
    match id.len() == word.len() {
        true => fault("particle.invalidOptions", &[missing], NOWHERE),
        false => Ok(()),
    }
}

/// Checks the components in the brackets of a stack, from the byte after the bracket on. What a
/// component may hold is not checked.
pub fn components_end(line: &str, mut at: usize, lacks: &Lacks) -> Result<usize, Fault> {
    let mut used: Vec<String> = Vec::new();
    loop {
        at = skip_spaces(line, at);
        if line[at..].starts_with(']') {
            return Ok(at + 1);
        }
        let removed = line[at..].starts_with('!');
        let from = at + usize::from(removed);
        let end = word_end(line, from);
        if end == from {
            return fault("arguments.item.component.expected", &[], from);
        }
        let name = full(&line[from..end]);
        let hidden = HIDDEN_COMPONENTS.contains(&name.as_str());
        if hidden || lacks("minecraft:data_component_type", &name) {
            return fault("arguments.item.component.unknown", &[&name], from);
        }
        if used.contains(&name) {
            return fault("arguments.item.component.repeated", &[&name], NOWHERE);
        }
        used.push(name);
        at = skip_spaces(line, end);
        if !removed {
            if !line[at..].starts_with('=') {
                return fault("parsing.expected", &["="], at);
            }
            let value = skip_spaces(line, at + 1);
            at = match tag_end(line, value) {
                Some(end) => skip_spaces(line, end),
                None if value == line.len() => {
                    return fault("snbt.parser.expected_unquoted_string", &[], value);
                }
                None => return fault("command.unknown.argument", &[], WHOLE),
            };
        }
        match line[at..].chars().next() {
            Some(',') => at += 1,
            Some(']') => return Ok(at + 1),
            _ => return fault("parsing.expected", &["]"], at),
        }
    }
}
