//! What a typed command line means in the server's command tree: which part of it is an argument,
//! where it goes wrong and what could stand at the cursor. The chat colours the line with it and
//! draws the usage or the error above it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use mako_protocol::v774::play::{
    COMMAND_NODE_ARGUMENT, COMMAND_NODE_LITERAL, CommandNode, CommandProperties,
};
use mako_world_v774::RegistryLookups;

use crate::v774_command_faults::{
    Fault, NOWHERE, Number, components_end, fault, particle_needs, range_end, selector_end,
    word_fault,
};
use crate::v774_command_values::{
    block_end, component_end, compound_end, dialog_end, particle_options, path_end, predicate_end,
    value,
};
use crate::v774_offers::{COLORS, Names, Offers, Properties, full, quote_end};
use crate::v774_suggest::{CommandTree, GAMEMODES, MAX_DEPTH, MAX_VISITS, argument_length};

/// The text before an error's `<--[HERE]` (real frames: `...eative @s <--[HERE]`).
const CONTEXT: usize = 10;
/// The longest player name.
const MAX_NAME: usize = 16;
/// A hostile tree can offer any number of arguments for one word.
const MAX_LINES: usize = 32;

/// The registry names an argument can be checked against, without `minecraft:`.
#[derive(Default)]
pub struct KnownNames {
    registries: HashMap<String, HashSet<String>>,
    block_tags: HashSet<String>,
    properties: Arc<HashMap<String, Properties>>,
}

impl KnownNames {
    /// The items, the blocks and every registry the tree's arguments name.
    pub fn new(nodes: &[CommandNode], lookups: &RegistryLookups) -> Self {
        let named = nodes.iter().filter_map(|node| match &node.properties {
            CommandProperties::Registry(name) if node.parser == Some(46) => Some(name.as_str()),
            _ => None,
        });
        let mut known = HashMap::new();
        for registry in named.chain([
            "minecraft:item",
            "minecraft:block",
            "minecraft:entity_type",
            "minecraft:particle_type",
            "minecraft:data_component_type",
            "minecraft:enchantment",
        ]) {
            if known.contains_key(registry) {
                continue;
            }
            let names: HashSet<String> = (0..lookups.entries(registry))
                .filter_map(|id| lookups.name(registry, i32::try_from(id).ok()?))
                .map(|name| name.strip_prefix("minecraft:").unwrap_or(name).to_string())
                .collect();
            known.insert(registry.to_string(), names);
        }
        let block_tags = lookups
            .tags("minecraft:block")
            .map(|(name, _)| name.strip_prefix("minecraft:").unwrap_or(name).to_string())
            .collect();
        Self {
            registries: known,
            block_tags,
            properties: Arc::default(),
        }
    }

    /// The properties of every block, without which any property is taken.
    pub fn set_properties(&mut self, properties: Arc<HashMap<String, Properties>>) {
        self.properties = properties;
    }

    fn properties_of(&self, block: &str) -> Option<&[(String, Vec<String>)]> {
        (!self.properties.is_empty()).then(|| {
            self.properties
                .get(&full(block))
                .map_or(&[][..], Vec::as_slice)
        })
    }

    fn lacks_block_tag(&self, tag: &str) -> bool {
        !self.block_tags.is_empty()
            && !self
                .block_tags
                .contains(tag.strip_prefix("minecraft:").unwrap_or(tag))
    }

    /// Whether the registry is known and has no such entry.
    fn lacks(&self, registry: &str, name: &str) -> bool {
        self.registries.get(registry).is_some_and(|names| {
            !names.is_empty() && !names.contains(name.strip_prefix("minecraft:").unwrap_or(name))
        })
    }
}

/// One word or argument that was understood.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    range: Range<usize>,
    /// The node whose child this is.
    parent: usize,
    node: usize,
    argument: bool,
    /// How many redirects were followed before it.
    jumps: usize,
}

/// How far a line was understood.
#[derive(Debug, Default, Clone)]
struct Parsed {
    steps: Vec<Step>,
    /// The node whose children come next.
    node: usize,
    jumps: usize,
    /// The end of the last understood word.
    end: usize,
    /// What the arguments that could follow say about the text that does.
    faults: Vec<Fault>,
}

/// What the chat draws for a command line.
#[derive(Debug, Default, PartialEq)]
pub struct CommandLine {
    /// The arguments, with their number since the last redirect.
    pub arguments: Vec<(Range<usize>, usize)>,
    /// Where the part starts that was not understood.
    pub wrong_from: Option<usize>,
    pub hint: Option<Hint>,
}

#[derive(Debug, PartialEq)]
pub enum Hint {
    /// What can stand at the byte `at`, the lowest line first.
    Usage { at: usize, lines: Vec<String> },
    /// The lowest line first.
    Errors(Vec<String>),
}

impl CommandLine {
    /// `line` with its slash, the cursor as a byte offset in it. `offered` says that there are
    /// suggestions for the word at the cursor, also when their list was closed.
    pub fn read(
        tree: &CommandTree,
        known: &KnownNames,
        line: &str,
        cursor: usize,
        offered: bool,
        lang: &HashMap<String, String>,
    ) -> Self {
        if !line.starts_with('/') {
            return Self::default();
        }
        let parsed = tree.read(known, line);
        let mut arguments = Vec::new();
        for step in parsed.steps.iter().filter(|step| step.argument) {
            if step.jumps == parsed.jumps {
                arguments.push((step.range.clone(), arguments.len()));
            }
        }
        let rest = &line[parsed.end..];
        let word = parsed.end + (rest.len() - rest.trim_start_matches(' ').len());
        let wrong = word < line.len();
        let hint = if wrong && cursor == line.len() && !offered {
            // The real client points past one space only (`/ give`, `/execute  as`).
            let at = match parsed.steps.is_empty() {
                true => parsed.end,
                false => word.min(parsed.end + 1),
            };
            Some(Hint::Errors(parsed.errors(line, at, lang)))
        } else {
            let (parent, at) = parsed
                .steps
                .iter()
                .find(|step| step.range.start <= cursor && cursor <= step.range.end)
                .map_or((parsed.node, word), |step| (step.parent, step.range.start));
            let lines = tree.usages(parent);
            // Real frames: `/time ` is an error once its list is closed, `/execute at @s ` is not.
            let jumped = parsed.jumps > parsed.steps.last().map_or(0, |step| step.jumps);
            if !lines.is_empty() {
                Some(Hint::Usage { at, lines })
            } else if wrong || !(rest.is_empty() || jumped) {
                let at = if wrong { word } else { parsed.end };
                Some(Hint::Errors(vec![parsed.unknown(at).text(line, lang)]))
            } else {
                None
            }
        };
        Self {
            arguments,
            wrong_from: wrong.then_some(word),
            hint,
        }
    }
}

impl Parsed {
    /// What is wrong with the text at `at`: one line for each argument that does not take it.
    fn errors(&self, line: &str, at: usize, lang: &HashMap<String, String>) -> Vec<String> {
        if self.faults.is_empty() {
            return vec![self.unknown(at).text(line, lang)];
        }
        let faults = self.faults.iter().take(MAX_LINES);
        faults.map(|fault| fault.text(line, lang)).collect()
    }

    fn unknown(&self, at: usize) -> Fault {
        Fault {
            key: if self.steps.is_empty() {
                "command.unknown.command"
            } else {
                "command.unknown.argument"
            },
            args: Vec::new(),
            at,
        }
    }
}

impl Fault {
    fn text(&self, line: &str, lang: &HashMap<String, String>) -> String {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let message = fill(lang, self.key, &args);
        if self.at == NOWHERE {
            return message;
        }
        let before = &line[..self.at];
        let from = before
            .char_indices()
            .rev()
            .nth(CONTEXT - 1)
            .map_or(0, |(from, _)| from);
        let dots = if from > 0 { "..." } else { "" };
        let here = fill(lang, "command.context.here", &[]);
        let context = format!("{dots}{}{here}", &before[from..]);
        let position = before.encode_utf16().count().to_string();
        fill(
            lang,
            "command.context.parse_error",
            &[&message, &position, &context],
        )
    }
}

/// A line of the language file with its `%s` places filled in order.
fn fill(lang: &HashMap<String, String>, key: &str, args: &[&str]) -> String {
    let mut parts = lang.get(key).map_or(key, String::as_str).split("%s");
    let mut out = parts.next().unwrap_or_default().to_string();
    let mut args = args.iter();
    for part in parts {
        out.push_str(args.next().unwrap_or(&""));
        out.push_str(part);
    }
    out
}

struct Reader<'a> {
    tree: &'a CommandTree,
    known: &'a KnownNames,
    line: &'a str,
    visits: usize,
}

impl Reader<'_> {
    /// Follows the line from the word at `at` on. A branch that takes the whole line wins, else
    /// the first one in the tree's order (real frames: `/tp @s 1 2 3` is a target and a place,
    /// `/tp @s 1 ` stops after the first name).
    fn descend(&mut self, so_far: Parsed, at: usize, depth: usize) -> Parsed {
        self.visits += 1;
        let mut stopped = so_far;
        if self.visits > MAX_VISITS || depth > MAX_DEPTH {
            return stopped;
        }
        let Some(node) = self.tree.nodes.get(stopped.node) else {
            return stopped;
        };
        let children = || {
            node.children
                .iter()
                .filter_map(|&child| usize::try_from(child).ok())
                .filter_map(|index| Some((index, self.tree.nodes.get(index)?)))
        };
        let word = &self.line[at..];
        let word = &word[..word.find(' ').unwrap_or(word.len())];
        let literal = children().find(|(_, child)| {
            child.kind == COMMAND_NODE_LITERAL && child.name.as_deref() == Some(word)
        });
        let mut fits = Vec::new();
        if let Some((index, _)) = literal {
            fits.push((index, false, at + word.len()));
        } else {
            for (index, child) in children().filter(|(_, c)| c.kind == COMMAND_NODE_ARGUMENT) {
                match argument_end(child, self.line, at, self.known) {
                    Ok(end) if self.line[end..].starts_with(|c| c != ' ') => {
                        let key = "command.expected.separator";
                        stopped.faults.push(Fault {
                            key,
                            args: Vec::new(),
                            at: end,
                        });
                    }
                    Ok(end) => fits.push((index, true, end)),
                    Err(fault) => stopped.faults.push(fault),
                }
            }
        }
        let mut first = None;
        for (index, argument, end) in fits {
            let mut next = Parsed {
                faults: Vec::new(),
                ..stopped.clone()
            };
            next.steps.push(Step {
                range: at..end,
                parent: stopped.node,
                node: index,
                argument,
                jumps: stopped.jumps,
            });
            next.end = end;
            next.node = index;
            if end < self.line.len()
                && let Some(target) = self.tree.redirect(index)
            {
                next.node = target;
                next.jumps += 1;
            }
            if end + 1 < self.line.len() {
                next = self.descend(next, end + 1, depth + 1);
            }
            if next.end == self.line.len() {
                return next;
            }
            first.get_or_insert(next);
        }
        first.unwrap_or(stopped)
    }
}

/// Where the argument that starts at `at` ends.
fn argument_end(
    node: &CommandNode,
    line: &str,
    at: usize,
    known: &KnownNames,
) -> Result<usize, Fault> {
    let rest = &line[at..];
    let length = argument_length(node, rest).unwrap_or(rest.len());
    let taken = &rest[..length];
    let id = &taken[..taken.find(['[', '{']).unwrap_or(length)];
    let id_of = || full(id);
    let within = |end: Result<usize, Fault>| end.map_err(|fault| fault.within(at));
    match node.parser {
        Some(5) if node.properties == CommandProperties::StringMode(0) => {
            let run = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
            return Ok(at + run);
        }
        Some(0) => match taken {
            "true" | "false" => {}
            _ => return fault("parsing.bool.invalid", &[taken], at),
        },
        Some(1..=4) => return number_end(&node.properties, line, at),
        Some(6) => return entity_end(node, line, taken, at, known),
        Some(8..=11 | 29) => {
            let (places, incomplete) = match node.parser {
                Some(8 | 10) => (3, "argument.pos3d.incomplete"),
                Some(29) => (2, "argument.rotation.incomplete"),
                _ => (2, "argument.pos2d.incomplete"),
            };
            let whole = matches!(node.parser, Some(8 | 9));
            let mut from = at;
            let local = matches!(node.parser, Some(8 | 10)) && rest.starts_with('^');
            for place in 0..places {
                let word = &line[from..at + length];
                let word = &word[..word.find(' ').unwrap_or(word.len())];
                if word.is_empty() {
                    return fault("parsing.double.expected", &[], from);
                }
                if word.starts_with('^') != local {
                    return fault("argument.pos.mixed", &[], if local { at } else { from });
                }
                let offset = word.strip_prefix(['~', '^']);
                if offset != Some("") {
                    let start = from + word.len() - offset.unwrap_or(word).len();
                    let number = match whole && offset.is_none() {
                        true => CommandProperties::Int {
                            min: None,
                            max: None,
                        },
                        false => CommandProperties::Double {
                            min: None,
                            max: None,
                        },
                    };
                    number_end(&number, line, start)?;
                }
                from += word.len();
                if place + 1 < places {
                    if from == at + length {
                        return fault(incomplete, &[], at);
                    }
                    from += 1;
                }
            }
        }
        Some(parser @ (12 | 13)) => {
            let name = &taken[..taken.find(['[', '{', ']']).unwrap_or(length)];
            let tag = name.strip_prefix('#').filter(|_| parser == 13);
            match tag {
                Some(tag) if known.lacks_block_tag(tag) => {
                    return fault("arguments.block.tag.unknown", &[tag], at);
                }
                None if known.lacks("minecraft:block", name) => {
                    let name = full(name);
                    return fault("argument.block.id.invalid", &[&name], at);
                }
                _ => {}
            }
            let values = tag.map_or_else(|| known.properties_of(name), |_| None);
            return within(block_end(line, at + name.len(), name, values));
        }
        Some(14) if known.lacks("minecraft:item", id) => {
            return fault("argument.item.id.invalid", &[&id_of()], at);
        }
        Some(14) if taken.starts_with(&format!("{id}[")) => {
            let end = components_end(line, at + id.len() + 1, &|registry, name| {
                known.lacks(registry, name)
            });
            return within(end);
        }
        Some(14) if taken.starts_with(&format!("{id}{{")) => return Ok(at + id.len()),
        Some(15) if taken.starts_with(&format!("{id}[")) => {
            return within(predicate_end(line, at + id.len()));
        }
        Some(18) => return within(component_end(line, at, false)),
        Some(19) => return within(component_end(line, at, true)),
        Some(21) => return within(compound_end(line, at)),
        Some(22) => return within(value(line, at).map(|(_, end)| end)),
        Some(23) => return within(path_end(line, at)),
        Some(25) if !criterion(taken) => {
            return fault("argument.criteria.invalid", &[taken], at);
        }
        Some(27) => {
            let name = full(id);
            if known.lacks("minecraft:particle_type", &name) {
                return fault("particle.notFound", &[&name], at + id.len());
            }
            let (needed, missing) = particle_needs(&name);
            if taken.len() > id.len() {
                return within(particle_options(line, at + id.len(), needed, missing));
            }
            if !needed.is_empty() {
                return fault("particle.invalidOptions", &[missing], NOWHERE);
            }
        }
        Some(42) if !GAMEMODES.contains(&taken) => {
            return fault("argument.gamemode.invalid", &[taken], at + length);
        }
        Some(46) if taken.starts_with('#') => {
            return fault("argument.resource.invalid_type", &[taken], at);
        }
        Some(55) if taken.starts_with('{') => return within(dialog_end(line, at)),
        Some(46) => {
            if let CommandProperties::Registry(registry) = &node.properties
                && known.lacks(registry, taken)
            {
                return fault(
                    "argument.resource.not_found",
                    &[&id_of(), registry],
                    at + length,
                );
            }
        }
        // `/random value 1..5`.
        Some(39) => return range_end(line, at, Number::Whole),
        // A number and a unit. Only a wrong unit is recorded; days, seconds and ticks are not checked.
        Some(43) => {
            let digits = taken
                .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')))
                .unwrap_or(length);
            let (number, unit) = taken.split_at(digits);
            if number.is_empty() {
                return fault("parsing.float.expected", &[], at);
            }
            if number.parse::<f32>().is_err() {
                return fault("parsing.float.invalid", &[number], at);
            }
            if !matches!(unit, "" | "d" | "s" | "t") {
                return fault("argument.time.invalid_unit", &[], at + length);
            }
        }
        Some(parser) => word_fault(parser, taken, at, &|registry, name| {
            known.lacks(registry, name)
        })?,
        None => {}
    }
    Ok(at + length)
}

/// A selector, a name or a UUID.
fn entity_end(
    node: &CommandNode,
    line: &str,
    taken: &str,
    at: usize,
    known: &KnownNames,
) -> Result<usize, Fault> {
    let end = at + taken.len();
    if let Some(quote) = taken.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        return match quote_end(line, at, quote) {
            Some(end) => Ok(end),
            None => fault("parsing.quote.expected.end", &[], line.len()),
        };
    }
    let Some(selector) = taken.strip_prefix('@') else {
        let uuid = taken.len() == 36
            && taken
                .bytes()
                .all(|byte| byte == b'-' || byte.is_ascii_hexdigit());
        // What stands after the name is the error of a missing space.
        let name = taken.find(|c: char| !name_char(c)).unwrap_or(taken.len());
        return match () {
            () if uuid => Ok(end),
            () if (1..=MAX_NAME).contains(&name) => Ok(at + name),
            () => fault("argument.entity.invalid", &[], at),
        };
    };
    let (kind, options) = selector.split_at(selector.find('[').unwrap_or(selector.len()));
    if kind.is_empty() {
        return fault("argument.entity.selector.missing", &[], at);
    }
    if !matches!(kind, "a" | "e" | "n" | "p" | "r" | "s") {
        let kind = format!("@{kind}");
        return fault("argument.entity.selector.unknown", &[&kind], at);
    }
    if !options.is_empty() {
        let kind = kind.chars().next().unwrap_or_default();
        let lacks = |registry: &str, name: &str| known.lacks(registry, name);
        let end = selector_end(kind, line, at + 3, &lacks);
        return end.map_err(|fault| fault.within(at));
    }
    // The flags as minecraft-data describes them: 1 for one target, 2 for players only.
    let CommandProperties::Entity(flags) = node.properties else {
        return Ok(end);
    };
    let (single, players) = (flags & 1 != 0, flags & 2 != 0);
    match kind {
        "a" | "e" if single && players => fault("argument.player.toomany", &[], at),
        "a" | "e" if single => fault("argument.entity.toomany", &[], at),
        "e" | "n" if players => fault("argument.player.entities", &[], at),
        _ => Ok(end),
    }
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

/// Whether a scoreboard can count this. Statistics are not checked past their namespace.
fn criterion(word: &str) -> bool {
    const PLAIN: [&str; 11] = [
        "air",
        "armor",
        "deathCount",
        "dummy",
        "food",
        "health",
        "level",
        "playerKillCount",
        "totalKillCount",
        "trigger",
        "xp",
    ];
    let team = word
        .strip_prefix("teamkill.")
        .or_else(|| word.strip_prefix("killedByTeam."));
    PLAIN.contains(&word)
        || team.is_some_and(|color| COLORS.contains(&color))
        || (word.starts_with("minecraft.") && word.contains(':'))
}

fn number_end(properties: &CommandProperties, line: &str, at: usize) -> Result<usize, Fault> {
    let rest = &line[at..];
    let digits = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')))
        .unwrap_or(rest.len());
    let text = &rest[..digits];
    let (expected, invalid, low, big) = match properties {
        CommandProperties::Float { .. } => (
            "parsing.float.expected",
            "parsing.float.invalid",
            "argument.float.low",
            "argument.float.big",
        ),
        CommandProperties::Double { .. } => (
            "parsing.double.expected",
            "parsing.double.invalid",
            "argument.double.low",
            "argument.double.big",
        ),
        CommandProperties::Long { .. } => (
            "parsing.long.expected",
            "parsing.long.invalid",
            "argument.long.low",
            "argument.long.big",
        ),
        _ => (
            "parsing.int.expected",
            "parsing.int.invalid",
            "argument.integer.low",
            "argument.integer.big",
        ),
    };
    if text.is_empty() {
        return fault(expected, &[], at);
    }
    /// The bound the value breaks, if any.
    fn check<T: PartialOrd + Copy>(value: T, min: Option<T>, max: Option<T>) -> Option<(bool, T)> {
        match (min, max) {
            (Some(min), _) if value < min => Some((true, min)),
            (_, Some(max)) if value > max => Some((false, max)),
            _ => None,
        }
    }
    macro_rules! bounds {
        ($kind:ty, $min:expr, $max:expr, $show:expr) => {
            match text.parse::<$kind>() {
                Ok(value) => check(value, $min, $max)
                    .map(|(is_low, bound)| (is_low, $show(bound), $show(value))),
                Err(_) => return fault(invalid, &[text], at),
            }
        };
    }
    let broken = match *properties {
        CommandProperties::Float { min, max } => bounds!(f32, min, max, |v| format!("{v:?}")),
        CommandProperties::Double { min, max } => bounds!(f64, min, max, |v| format!("{v:?}")),
        CommandProperties::Long { min, max } => bounds!(i64, min, max, |v: i64| v.to_string()),
        CommandProperties::Int { min, max } => bounds!(i32, min, max, |v: i32| v.to_string()),
        _ => None,
    };
    if let Some((is_low, bound, value)) = broken {
        return fault(if is_low { low } else { big }, &[&bound, &value], at);
    }
    let end = at + digits;
    if line[end..].starts_with(|c| c != ' ') {
        return fault("command.expected.separator", &[], end);
    }
    Ok(end)
}

/// Why the real client asks before it runs a command that was clicked, not typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// The server does not know such a command, or not with these arguments.
    Unknown,
    /// It would send a chat message in the player's name; only a typed command may.
    Signed,
    /// It needs operator rights.
    Elevated,
}

const MESSAGE_PARSER: i32 = 20;

impl CommandTree {
    /// What speaks against running `command`, which has no slash (`1.21.11-chat-clicks`).
    pub fn doubt(&self, known: &KnownNames, command: &str) -> Option<Doubt> {
        let line = format!("/{command}");
        let parsed = self.read(known, &line);
        let node = |index: usize| self.nodes.get(index);
        let whole = parsed.end == line.len() && node(parsed.node).is_some_and(|n| n.executable);
        if parsed.steps.is_empty() || !whole {
            return Some(Doubt::Unknown);
        }
        let used = || parsed.steps.iter().filter_map(|step| node(step.node));
        if used().any(|node| node.parser == Some(MESSAGE_PARSER)) {
            Some(Doubt::Signed)
        } else {
            used()
                .any(|node| node.restricted)
                .then_some(Doubt::Elevated)
        }
    }

    /// Reads `line`, which starts with a slash.
    fn read(&self, known: &KnownNames, line: &str) -> Parsed {
        let start = Parsed {
            node: self.root,
            end: 1,
            ..Parsed::default()
        };
        Reader {
            tree: self,
            known,
            line,
            visits: 0,
        }
        .descend(start, 1, 0)
    }

    /// What can stand at the end of `line`, the text before the cursor with its slash.
    pub fn offers(&self, known: &KnownNames, names: &Names, line: &str) -> Offers {
        let mut out = Offers::default();
        if !line.starts_with('/') {
            return out;
        }
        let parsed = self.read(known, line);
        let step = parsed
            .steps
            .iter()
            .find(|step| step.range.end == line.len());
        let (parent, at) = match step {
            Some(step) => (step.parent, step.range.start),
            None if parsed.steps.is_empty() => (self.root, 1),
            None if line[parsed.end..].starts_with(' ') => (parsed.node, parsed.end + 1),
            None => return out,
        };
        let typed = line[at..].to_lowercase();
        for child in self.children(parent) {
            match child.kind {
                COMMAND_NODE_LITERAL => {
                    let word = child.name.as_deref().unwrap_or_default();
                    if word.to_lowercase().starts_with(&typed) {
                        out.add(line, at, [word.to_string()]);
                    }
                }
                COMMAND_NODE_ARGUMENT => names.offer(child, line, at, &mut out),
                _ => {}
            }
        }
        out.finish(line)
    }

    /// The node that stands in for a childless `node`.
    fn redirect(&self, node: usize) -> Option<usize> {
        let node = self.nodes.get(node)?;
        let target = usize::try_from(node.redirect?).ok()?;
        (node.children.is_empty() && target < self.nodes.len()).then_some(target)
    }

    fn children(&self, node: usize) -> impl Iterator<Item = &CommandNode> {
        let children = self.nodes.get(node).map_or(&[][..], |node| &node.children);
        children
            .iter()
            .filter_map(|&child| self.nodes.get(usize::try_from(child).ok()?))
    }

    /// One line for each argument that can follow `parent`.
    fn usages(&self, parent: usize) -> Vec<String> {
        let optional = self.nodes.get(parent).is_some_and(|node| node.executable);
        self.children(parent)
            .filter(|child| child.kind == COMMAND_NODE_ARGUMENT)
            .take(MAX_LINES)
            .map(|child| self.usage(child, optional, 0))
            .collect()
    }

    fn usage(&self, node: &CommandNode, optional: bool, depth: usize) -> String {
        let mut out = shown(node, optional);
        if depth > MAX_DEPTH {
            return out;
        }
        let children = || {
            node.children
                .iter()
                .filter_map(|&child| self.nodes.get(usize::try_from(child).ok()?))
        };
        if let Some(name) = node
            .redirect
            .and_then(|target| {
                self.nodes
                    .get(usize::try_from(target).ok()?)?
                    .name
                    .as_deref()
            })
            .filter(|name| !name.is_empty())
        {
            out.push_str(" -> ");
            out.push_str(name);
            return out;
        }
        let mut rest = children();
        match (rest.next(), rest.next()) {
            (Some(only), None) => {
                out.push(' ');
                if optional || node.executable {
                    out.push_str(&shown(only, node.executable));
                } else {
                    out.push_str(&self.usage(only, false, depth + 1));
                }
            }
            (Some(_), Some(_)) => {
                let names: Vec<String> = children().map(|child| shown(child, false)).collect();
                let (open, close) = if node.executable {
                    ('[', ']')
                } else {
                    ('(', ')')
                };
                out.push(' ');
                out.push(open);
                out.push_str(&names.join("|"));
                out.push(close);
            }
            _ => {}
        }
        out
    }
}

fn shown(node: &CommandNode, optional: bool) -> String {
    let name = node.name.as_deref().unwrap_or_default();
    match (node.kind == COMMAND_NODE_ARGUMENT, optional) {
        (true, true) => format!("[<{name}>]"),
        (true, false) => format!("<{name}>"),
        (false, true) => format!("[{name}]"),
        (false, false) => name.to_string(),
    }
}

/// A command tree as a scenario's `harness_commands` spells it, the root first. A node without
/// `parser` is a word, `run` marks one that a command may end with.
#[cfg(any(test, feature = "dev"))]
pub fn nodes_from_json(list: &serde_json::Value) -> Vec<CommandNode> {
    use mako_protocol::v774::play::COMMAND_NODE_ROOT;
    let index = |value: &serde_json::Value| value.as_i64().and_then(|at| i32::try_from(at).ok());
    let nodes = list.as_array().map_or(&[][..], Vec::as_slice);
    let node = |(at, node): (usize, &serde_json::Value)| {
        let parser = index(&node["parser"]);
        let (min, max) = (&node["min"], &node["max"]);
        CommandNode {
            kind: match (at, parser) {
                (0, _) => COMMAND_NODE_ROOT,
                (_, None) => COMMAND_NODE_LITERAL,
                _ => COMMAND_NODE_ARGUMENT,
            },
            executable: node["run"].as_bool() == Some(true),
            restricted: false,
            children: node["children"]
                .as_array()
                .map(|children| children.iter().filter_map(index).collect())
                .unwrap_or_default(),
            redirect: index(&node["redirect"]),
            name: node["name"].as_str().map(str::to_string),
            parser,
            properties: match parser {
                Some(1) => CommandProperties::Float {
                    min: min.as_f64().map(|v| v as f32),
                    max: max.as_f64().map(|v| v as f32),
                },
                Some(3) => CommandProperties::Int {
                    min: index(min),
                    max: index(max),
                },
                Some(6) => CommandProperties::Entity(node["flags"].as_u64().unwrap_or(0) as u8),
                Some(46) => CommandProperties::Registry(
                    node["registry"].as_str().unwrap_or_default().to_string(),
                ),
                _ => CommandProperties::None,
            },
            suggestion: None,
        }
    };
    nodes.iter().enumerate().map(node).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str =
        include_str!("../../mako-difftest/scenarios/1.21.11-shots-command-line/parsing.json");

    fn nodes() -> Vec<CommandNode> {
        let scene: serde_json::Value = serde_json::from_str(SCENE).unwrap();
        nodes_from_json(&scene["events"][0]["harness_commands"])
    }

    fn lang() -> HashMap<String, String> {
        [
            ("command.context.here", "<--[HERE]"),
            ("command.context.parse_error", "%s at position %s: %s"),
            ("command.expected.separator", "separator"),
            ("command.unknown.argument", "Incorrect argument for command"),
            ("command.unknown.command", "Unknown command"),
            ("argument.gamemode.invalid", "Unknown game mode: %s"),
            ("argument.item.id.invalid", "Unknown item '%s'"),
            ("argument.block.id.invalid", "Unknown block type '%s'"),
            ("argument.entity.invalid", "Invalid name or UUID"),
            ("argument.integer.low", "less than %s: found %s"),
            ("argument.resource.not_found", "No '%s' in '%s'"),
            ("argument.time.invalid_unit", "Invalid unit"),
            ("parsing.bool.invalid", "Invalid boolean '%s'"),
            ("parsing.double.expected", "Expected double"),
            ("parsing.int.expected", "Expected integer"),
            ("parsing.int.invalid", "Invalid integer '%s'"),
        ]
        .map(|(key, text)| (key.to_string(), text.to_string()))
        .into()
    }

    fn read_at(line: &str, cursor: usize, offered: bool) -> CommandLine {
        let nodes = nodes();
        let mut lookups = RegistryLookups::empty();
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
        lookups.set_names("minecraft:item", &names(&["minecraft:diamond"]));
        lookups.set_names("minecraft:mob_effect", &names(&["minecraft:speed"]));
        lookups.set_names("minecraft:block", &names(&["minecraft:stone"]));
        let known = KnownNames::new(&nodes, &lookups);
        CommandLine::read(
            &CommandTree::new(nodes, 0),
            &known,
            line,
            cursor,
            offered,
            &lang(),
        )
    }

    /// A `|` in the line is the cursor, a `^` at its end says that suggestions were offered.
    /// Returns the arguments with their numbers, the part not understood, and the lines above the box.
    fn read(line: &str) -> (Vec<(String, usize)>, String, Vec<String>) {
        let (typed, offered) = (line.trim_end_matches('^'), line.ends_with('^'));
        let cursor = typed.find('|').unwrap_or(typed.len());
        let line = &typed.replace('|', "");
        let read = read_at(line, cursor, offered);
        let arguments = read.arguments.iter();
        (
            arguments
                .map(|(range, number)| (line[range.clone()].to_string(), *number))
                .collect(),
            read.wrong_from.map_or("", |at| &line[at..]).to_string(),
            match read.hint {
                Some(Hint::Errors(lines)) => lines,
                Some(Hint::Usage { at, lines }) => {
                    let lines = lines.iter().map(|text| format!("{at} {text}"));
                    lines.collect()
                }
                None => Vec::new(),
            },
        )
    }

    /// The parsers of the Command Data page end at 56; a server can send any number.
    const PARSERS: Range<i32> = -1..64;

    fn properties(parser: i32) -> Vec<CommandProperties> {
        let registry = |name: &str| CommandProperties::Registry(name.into());
        match parser {
            1 => vec![CommandProperties::Float {
                min: Some(1.0),
                max: Some(9.0),
            }],
            2 => vec![CommandProperties::Double {
                min: Some(1.0),
                max: Some(9.0),
            }],
            3 => vec![CommandProperties::Int {
                min: Some(1),
                max: Some(9),
            }],
            4 => vec![CommandProperties::Long {
                min: Some(1),
                max: Some(9),
            }],
            5 => (0..3).map(CommandProperties::StringMode).collect(),
            6 => (0..4).map(CommandProperties::Entity).collect(),
            31 => (0..2).map(CommandProperties::ScoreHolder).collect(),
            43 => vec![CommandProperties::Time(0)],
            44..=48 => vec![registry("minecraft:item"), registry("minecraft:nothing")],
            _ => vec![CommandProperties::None],
        }
    }

    /// `/x` with this argument, twice in a row.
    fn small_tree(parser: i32, properties: &CommandProperties) -> CommandTree {
        let node = |kind, name: Option<&str>, parser, children: Vec<i32>| CommandNode {
            kind,
            executable: true,
            restricted: false,
            children,
            redirect: None,
            name: name.map(str::to_string),
            parser,
            properties: match parser {
                Some(_) => properties.clone(),
                None => CommandProperties::None,
            },
            suggestion: None,
        };
        let nodes = vec![
            node(0, None, None, vec![1]),
            node(COMMAND_NODE_LITERAL, Some("x"), None, vec![2]),
            node(COMMAND_NODE_ARGUMENT, Some("a"), Some(parser), vec![3]),
            node(COMMAND_NODE_ARGUMENT, Some("b"), Some(parser), vec![]),
        ];
        CommandTree::new(nodes, 0)
    }

    /// Letters of two, three and four bytes, and nothing, at every place of the texts an argument
    /// can hold, also with the rest cut off: an error may not point into a letter.
    #[test]
    fn letters_of_any_length_are_read_at_every_place() {
        const TEXTS: [&str; 22] = [
            "xyz",
            "~1.5 ^-2 3",
            "@e[type=!cow,limit=1,scores={a=1..5}] x",
            "@a[nbt={a:[1,2]},distance=..5,name=\"b c\"]",
            "@p[advancements={a:b={c=true}},gamemode=!creative]",
            "@s[sort=nearest,x_rotation=1..2,level=3,tag=a]",
            "diamond[damage=1,!lore] 5",
            "diamond[custom_name={text:\"a\"}]",
            "#minecraft:logs[axis=x]{a:1b}",
            "stone[a=b]{c:'d'} 1",
            "*[count=1|damage~{a:1}]",
            "{a:[I;1,2],\"b\":\"c\",d:1.5f}",
            "a.b[0].\"c d\"[{e:1}]",
            "minecraft:dust{color:[1,0,0],scale:1}",
            "\"quoted \\\" text\" next",
            "1..5",
            "-5 10",
            "sidebar.team.red",
            "weapon.mainhand",
            "ff00aa",
            "true 5t",
            "survival eyes",
        ];
        let mut lookups = RegistryLookups::empty();
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
        lookups.set_names("minecraft:item", &names(&["minecraft:diamond"]));
        lookups.set_names("minecraft:block", &names(&["minecraft:stone"]));
        let mut offered = Names::default();
        offered.players = names(&["Zo\u{eb}", "Alex"]);
        let lang = lang();
        let mut ended = std::collections::BTreeMap::new();
        for parser in PARSERS {
            for properties in properties(parser) {
                let tree = small_tree(parser, &properties);
                let known = KnownNames::new(&tree.nodes, &lookups);
                offered.read(&tree.nodes, &lookups);
                for text in TEXTS {
                    for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
                        for letter in ["", "\u{e4}", "\u{20ac}", "\u{1f988}"] {
                            for rest in ["", &text[at..]] {
                                let line = format!("/x {}{letter}{rest}", &text[..at]);
                                let run = || {
                                    CommandLine::read(
                                        &tree,
                                        &known,
                                        &line,
                                        line.len(),
                                        false,
                                        &lang,
                                    );
                                    tree.offers(&known, &offered, &line);
                                    tree.doubt(&known, &line[1..]);
                                };
                                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                                    .is_err()
                                {
                                    ended.entry(parser).or_insert(line);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(ended.is_empty(), "{ended:?}");
    }

    /// Lines of the oracle runs 51062826608 (`suggest`), 51077339595 (`colours`) and 51201583581
    /// (`parsing`) as the real client drew them, some error texts shortened. Usages stand lowest line first,
    /// with the offset of the text they start above.
    #[test]
    fn lines_read_like_the_real_client() {
        type Row<'a> = (&'a str, &'a [&'a str], &'a str, &'a [&'a str]);
        let rows: &[Row] = &[
            (
                "/effect give @s speed 10 1 true",
                &["@s", "speed", "10", "1", "true"],
                "",
                &["27 [<hideParticles>]"],
            ),
            (
                "/playsound minecraft:block.anvil.use master @s 1 2 3 1 1 0.5",
                &["minecraft:block.anvil.use", "@s", "1 2 3", "1", "1", "0.5"],
                "",
                &["57 [<minVolume>]"],
            ),
            (
                "/tp @s 1 2 3",
                &["@s", "1 2 3"],
                "",
                &["7 <location> [<rotation>|facing]", "7 <destination>"],
            ),
            (
                "/tp ^",
                &[],
                "",
                &[
                    "4 <location>",
                    "4 <destination>",
                    "4 <targets> (<location>|<destination>)",
                ],
            ),
            (
                "/tp @s 1 ",
                &["@s"],
                "1 ",
                &["Incorrect argument for command at position 7: /tp @s <--[HERE]"],
            ),
            (
                "/give @s diamond 5",
                &["@s", "diamond", "5"],
                "",
                &["17 [<count>]"],
            ),
            (
                "/give @s notanitem 5",
                &["@s"],
                "notanitem 5",
                &["Unknown item 'minecraft:notanitem' at position 9: /give @s <--[HERE]"],
            ),
            (
                "/effect give @s speed ten",
                &["@s", "speed"],
                "ten",
                &["Expected integer at position 22: ... @s speed <--[HERE]"],
            ),
            (
                "/gamemode creative @s extra",
                &["creative", "@s"],
                "extra",
                &["Incorrect argument for command at position 22: ...eative @s <--[HERE]"],
            ),
            (
                "/gamemode wrong",
                &[],
                "wrong",
                &["Unknown game mode: wrong at position 15: ...mode wrong<--[HERE]"],
            ),
            (
                "/time sett",
                &[],
                "sett",
                &["Incorrect argument for command at position 6: /time <--[HERE]"],
            ),
            (
                "/time ^",
                &[],
                "",
                &["Incorrect argument for command at position 5: /time<--[HERE]"],
            ),
            (
                "/effect ^",
                &[],
                "",
                &["Incorrect argument for command at position 7: /effect<--[HERE]"],
            ),
            (
                "/foo bar",
                &[],
                "foo bar",
                &["Unknown command at position 1: /<--[HERE]"],
            ),
            (
                "/gam ",
                &[],
                "gam ",
                &["Unknown command at position 1: /<--[HERE]"],
            ),
            (
                "/gamemode creative ^",
                &["creative"],
                "",
                &["19 [<target>]"],
            ),
            (
                "/effect give @s speed ^",
                &["@s", "speed"],
                "",
                &["22 [<seconds>] [<amplifier>]"],
            ),
            ("/weather clear ", &[], "", &["15 [<duration>]"]),
            ("/xp add @s ", &["@s"], "", &["11 <amount> [points|levels]"]),
            ("/execute at @s run say hi", &["hi"], "", &["23 <message>"]),
            ("/say hello", &["hello"], "", &["5 <message>"]),
            ("/difficulty", &[], "", &[]),
            (
                "/setblock ^",
                &[],
                "",
                &["10 <pos> <block> [destroy|keep|replace|strict]"],
            ),
            (
                "/fill ^",
                &[],
                "",
                &["6 <from> <to> <block> [outline|hollow|destroy|strict|replace|keep]"],
            ),
            ("/give ^", &[], "", &["6 <targets> <item> [<count>]"]),
            ("/execute as ^", &[], "", &["12 <targets> -> execute"]),
            ("/execute at @s ^", &[], "", &[]),
            ("/execute run ^", &[], "", &[]),
            (
                "/execute run foo",
                &[],
                "foo",
                &["Incorrect argument for command at position 13: ...ecute run <--[HERE]"],
            ),
            (
                "/xp add @s 5 ^",
                &["@s", "5"],
                "",
                &["Incorrect argument for command at position 12: ...p add @s 5<--[HERE]"],
            ),
            (
                "/gam^",
                &[],
                "gam",
                &["Unknown command at position 1: /<--[HERE]"],
            ),
            ("/give @s diam^", &["@s"], "diam", &["9 <item> [<count>]"]),
            (
                "/give @s notan|item 5",
                &["@s"],
                "notanitem 5",
                &["9 <item> [<count>]"],
            ),
            (
                "/give @s diamond 1.5",
                &["@s", "diamond"],
                "1.5",
                &["Invalid integer '1.5' at position 17: ...s diamond <--[HERE]"],
            ),
            (
                "/give @s diamond 0",
                &["@s", "diamond"],
                "0",
                &["less than 1: found 0 at position 17: ...s diamond <--[HERE]"],
            ),
            (
                "/give @s diamond 5x",
                &["@s", "diamond"],
                "5x",
                &["separator at position 18: ... diamond 5<--[HERE]"],
            ),
            (
                "/effect give @s speed 10 1 maybe",
                &["@s", "speed", "10", "1"],
                "maybe",
                &["Invalid boolean 'maybe' at position 27: ...peed 10 1 <--[HERE]"],
            ),
            (
                "/effect give @s nospeed 1",
                &["@s"],
                "nospeed 1",
                &[
                    "No 'minecraft:nospeed' in 'minecraft:mob_effect' at position 23: ...@s nospeed<--[HERE]",
                ],
            ),
            (
                "/setblock 1 2 3 nostone destroy",
                &["1 2 3"],
                "nostone destroy",
                &["Unknown block type 'minecraft:nostone' at position 16: ...ock 1 2 3 <--[HERE]"],
            ),
            (
                "/setblock a b c",
                &[],
                "a b c",
                &["Expected integer at position 10: /setblock <--[HERE]"],
            ),
            (
                "/give abcdefghijklmnopqrstuvwxyz diamond",
                &[],
                "abcdefghijklmnopqrstuvwxyz diamond",
                &["Invalid name or UUID at position 6: /give <--[HERE]"],
            ),
            (
                "/time set 5x",
                &[],
                "5x",
                &["Invalid unit at position 12: ...ime set 5x<--[HERE]"],
            ),
            ("/time set day", &[], "", &["10 <time>"]),
            (
                "/tp !!",
                &[],
                "!!",
                &[
                    "Expected double at position 4: /tp <--[HERE]",
                    "Invalid name or UUID at position 4: /tp <--[HERE]",
                    "Invalid name or UUID at position 4: /tp <--[HERE]",
                ],
            ),
            (
                "/gamerule nosuchrule 1",
                &[],
                "nosuchrule 1",
                &["Incorrect argument for command at position 10: /gamerule <--[HERE]"],
            ),
            (
                "/playsound minecraft:block.anvil.use master @s 10000.5 20000.5 30000.5 1.25",
                &[
                    "minecraft:block.anvil.use",
                    "@s",
                    "10000.5 20000.5 30000.5",
                    "1.25",
                ],
                "",
                &["71 [<volume>] [<pitch>]"],
            ),
            (
                "/give @s diamo|nd 5",
                &["@s", "diamond", "5"],
                "",
                &["9 <item> [<count>]"],
            ),
        ];
        for (line, arguments, wrong, hint) in rows {
            let numbered = arguments.iter().enumerate();
            let numbered: Vec<_> = numbered.map(|(n, text)| (text.to_string(), n)).collect();
            let hint: Vec<_> = hint.iter().map(|text| text.to_string()).collect();
            assert_eq!(read(line), (numbered, wrong.to_string(), hint), "{line}");
        }
    }

    /// The real client drew these red under an open list, so the lines above the box are not known.
    #[test]
    fn unfinished_places_and_wrong_selectors_are_red() {
        for line in ["/setblock |1 2", "/give |@x diamond", "/give |@e diamond 1"] {
            let (arguments, wrong, _) = read(&format!("{line}^"));
            let (_, tail) = line.split_once('|').unwrap();
            assert_eq!((arguments, wrong.as_str()), (Vec::new(), tail), "{line}");
        }
    }

    #[test]
    fn a_hostile_tree_or_line_ends() {
        let loops = serde_json::json!([
            {"name": "", "children": [1, 1, 9, -1], "redirect": 0},
            {"name": "a", "parser": 5, "children": [1, 1], "redirect": 7},
            {"name": "b", "redirect": 2}
        ]);
        let read = |line: &str, root| {
            let tree = CommandTree::new(nodes_from_json(&loops), root);
            CommandLine::read(&tree, &KnownNames::default(), line, 0, true, &lang())
        };
        for root in [0, 1, 2, -1, 9] {
            for line in ["/", "/ ", "/é ü  [", "/a a a a a a a a a a a a a a", "no"] {
                read(line, root);
            }
        }
    }
}
