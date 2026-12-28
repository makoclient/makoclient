//! What can stand at the end of a command line, as far as the client knows it itself. The real client
//! asks the server only for a few arguments (`1.21.11-chat-line`); everything else it completes from
//! its registries, the player list and fixed words. Every rule here was read off those recordings.

use std::collections::HashMap;
use std::sync::Arc;

use mako_protocol::v774::play::{CommandNode, CommandProperties};
use mako_world_v774::{BlockRegistry, RegistryLookups};

use crate::v774_suggest::GAMEMODES;

const SOUNDS: &str = "minecraft:available_sounds";
/// The registered sound that no sounds.json has.
const SILENCE: &str = "minecraft:intentionally_empty";
const SUMMONABLE: &str = "minecraft:summonable_entities";
const NOT_SUMMONABLE: [&str; 2] = ["minecraft:fishing_bobber", "minecraft:player"];
const ENTITY_TYPE: &str = "minecraft:entity_type";
const BLOCK: &str = "minecraft:block";
const ITEM: &str = "minecraft:item";
const COMPONENT: &str = "minecraft:data_component_type";
/// The components that are never written to a stack.
pub(crate) const HIDDEN_COMPONENTS: [&str; 2] = [
    "minecraft:creative_slot_lock",
    "minecraft:map_post_processing",
];
/// The registries whose names a local argument can offer.
const OFFERED: [&str; 11] = [
    BLOCK,
    ITEM,
    ENTITY_TYPE,
    COMPONENT,
    "minecraft:particle_type",
    "minecraft:sound_event",
    "minecraft:custom_stat",
    "minecraft:point_of_interest_type",
    "minecraft:worldgen/biome",
    "minecraft:dialog",
    "minecraft:test_instance",
];
pub(crate) const COLORS: [&str; 16] = [
    "aqua",
    "black",
    "blue",
    "dark_aqua",
    "dark_blue",
    "dark_gray",
    "dark_green",
    "dark_purple",
    "dark_red",
    "gold",
    "gray",
    "green",
    "light_purple",
    "red",
    "white",
    "yellow",
];
const SELECTORS: [&str; 6] = ["@a", "@e", "@n", "@p", "@r", "@s"];
pub(crate) const OPTIONS: [&str; 21] = [
    "advancements",
    "distance",
    "dx",
    "dy",
    "dz",
    "gamemode",
    "level",
    "limit",
    "name",
    "nbt",
    "predicate",
    "scores",
    "sort",
    "tag",
    "team",
    "type",
    "x",
    "x_rotation",
    "y",
    "y_rotation",
    "z",
];
pub(crate) const SORTS: [&str; 4] = ["arbitrary", "furthest", "nearest", "random"];
/// The numbered inventory slots a command can name: the group and how many it has.
const SLOT_GROUPS: [(&str, u32); 7] = [
    ("container", 54),
    ("enderchest", 27),
    ("horse", 15),
    ("hotbar", 9),
    ("inventory", 27),
    ("player.crafting", 4),
    ("villager", 8),
];
const SINGLE_SLOTS: [&str; 12] = [
    "armor.body",
    "armor.chest",
    "armor.feet",
    "armor.head",
    "armor.legs",
    "contents",
    "horse.chest",
    "player.cursor",
    "saddle",
    "weapon",
    "weapon.mainhand",
    "weapon.offhand",
];

/// What fits at one place of a line.
#[derive(Debug, Default, PartialEq)]
pub struct Offers {
    /// Byte offset of the text the items replace.
    pub start: usize,
    pub items: Vec<String>,
    /// Only the server knows more.
    pub ask: bool,
}

impl Offers {
    /// Adds what fits from the byte `start` of `line` on; an earlier start takes the text between.
    pub fn add(&mut self, line: &str, start: usize, items: impl IntoIterator<Item = String>) {
        let mut items: Vec<String> = items.into_iter().collect();
        if items.is_empty() {
            return;
        }
        if self.items.is_empty() {
            self.start = start;
        } else if start > self.start {
            let between = &line[self.start..start];
            items
                .iter_mut()
                .for_each(|item| item.insert_str(0, between));
        } else if start < self.start {
            let between = &line[start..self.start];
            self.items
                .iter_mut()
                .for_each(|item| item.insert_str(0, between));
            self.start = start;
        }
        self.items.append(&mut items);
    }

    /// In the order of the list, without what already stands there.
    pub fn finish(mut self, line: &str) -> Self {
        let typed = line.get(self.start..).unwrap_or_default();
        self.items.retain(|item| item != typed);
        self.items.sort_by_key(|item| item.to_lowercase());
        self.items.dedup();
        self
    }
}

pub(crate) type Properties = Vec<(String, Vec<String>)>;

/// The names the arguments offer. Those of the server's registries and tags change with it.
#[derive(Default)]
pub struct Names {
    registries: HashMap<String, Vec<String>>,
    /// The tags of the blocks, items, entity types and what a tree's arguments name.
    tags: HashMap<String, Vec<String>>,
    /// The blocks of each block tag.
    tagged_blocks: HashMap<String, Vec<String>>,
    pub properties: Arc<HashMap<String, Properties>>,
    pub players: Vec<String>,
    pub teams: Vec<String>,
    pub levels: Vec<String>,
}

/// Every property of every block with its values.
pub fn block_properties(blocks: &BlockRegistry) -> HashMap<String, Properties> {
    let mut out: HashMap<String, Properties> = HashMap::new();
    for state in 0..blocks.state_count() {
        let Ok(state) = state.try_into() else {
            break;
        };
        let (Some(info), Some(name)) = (blocks.state(state), blocks.block_name(state)) else {
            continue;
        };
        if info.properties.is_empty() {
            continue;
        }
        let known = out.entry(name.to_string()).or_default();
        for (key, value) in info.properties.iter() {
            let at = known.iter().position(|(name, _)| **name == **key);
            let at = at.unwrap_or_else(|| {
                known.push((key.to_string(), Vec::new()));
                known.len() - 1
            });
            let values = &mut known[at].1;
            if !values.iter().any(|known| **known == **value) {
                values.push(value.to_string());
            }
        }
    }
    out
}

impl Names {
    /// Reads the registries and tags again that the arguments of `nodes` offer.
    pub fn read(&mut self, nodes: &[CommandNode], lookups: &RegistryLookups) {
        self.registries.clear();
        self.tags.clear();
        let named = nodes.iter().filter_map(|node| match &node.properties {
            CommandProperties::Registry(name) => Some(name.as_str()),
            _ => None,
        });
        for registry in named.chain(OFFERED) {
            if self.registries.contains_key(registry) {
                continue;
            }
            let mut names: Vec<String> = (0..lookups.entries(registry))
                .filter_map(|id| lookups.name(registry, i32::try_from(id).ok()?))
                .map(full)
                .collect();
            names.sort_unstable();
            self.registries.insert(registry.to_string(), names);
            let mut tags: Vec<String> =
                lookups.tags(registry).map(|(name, _)| full(name)).collect();
            tags.sort_unstable();
            self.tags.insert(registry.to_string(), tags);
        }
        self.tagged_blocks = lookups
            .tags(BLOCK)
            .map(|(name, ids)| {
                let blocks = ids.iter().filter_map(|&id| lookups.name(BLOCK, id));
                (full(name), blocks.map(full).collect())
            })
            .collect();
    }

    fn registry(&self, registry: &str) -> &[String] {
        self.registries.get(registry).map_or(&[], Vec::as_slice)
    }

    fn tags(&self, registry: &str) -> &[String] {
        self.tags.get(registry).map_or(&[], Vec::as_slice)
    }

    fn has(&self, registry: &str, name: &str) -> bool {
        self.registry(registry)
            .binary_search_by(|known| known.as_str().cmp(&full(name)))
            .is_ok()
    }

    fn components(&self) -> impl Iterator<Item = &String> {
        self.registry(COMPONENT)
            .iter()
            .filter(|name| !HIDDEN_COMPONENTS.contains(&name.as_str()))
    }

    /// Adds what the argument offers for `line` from the byte `at` on.
    pub fn offer(&self, node: &CommandNode, line: &str, at: usize, out: &mut Offers) {
        let typed = &line[at..];
        let words = |out: &mut Offers, words: &[&str]| {
            let fits = words.iter().filter(|word| starts_in(&lower(typed), word));
            out.add(line, at, fits.map(|word| (*word).to_string()));
        };
        let registry = match &node.properties {
            CommandProperties::Registry(name) => name.as_str(),
            _ => "",
        };
        match node.suggestion.as_deref() {
            Some(SOUNDS) => {
                let names = self.registry("minecraft:sound_event").iter();
                let names = names.filter(|name| *name != SILENCE);
                return out.add(line, at, ids(typed, names));
            }
            Some(SUMMONABLE) => {
                let names = self.registry(ENTITY_TYPE).iter();
                let names = names.filter(|name| !NOT_SUMMONABLE.contains(&name.as_str()));
                return out.add(line, at, ids(typed, names));
            }
            Some(_) => {
                out.ask = true;
                return;
            }
            None => {}
        }
        match node.parser.unwrap_or(-1) {
            0 => words(out, &["false", "true"]),
            6 => self.entity(line, at, out),
            8 | 10 => coordinates(line, at, 3, out),
            9 | 11 => coordinates(line, at, 2, out),
            12 => self.block(line, at, false, out),
            13 => self.block(line, at, true, out),
            14 => self.item(line, at, false, out),
            15 => self.item(line, at, true, out),
            16 => {
                words(out, &COLORS);
                words(out, &["reset"]);
            }
            17 => words(out, &["F00", "FF0000"]),
            18 | 19 | 22 => {
                let _ = tag_offers(line, at, false, out);
            }
            24 | 45 | 47 | 52..=54 => out.ask = true,
            25 => {
                let typed = lower(typed);
                let fits = self.criteria();
                out.add(line, at, fits.filter(|word| starts_in(&typed, word)));
            }
            26 => words(out, &["%=", "*=", "+=", "-=", "/=", "<", "=", ">", "><"]),
            27 => out.add(
                line,
                at,
                ids(typed, self.registry("minecraft:particle_type")),
            ),
            30 => {
                words(out, &["below_name", "list", "sidebar"]);
                let teams = COLORS.map(|color| format!("sidebar.team.{color}"));
                let teams: Vec<&str> = teams.iter().map(String::as_str).collect();
                words(out, &teams);
            }
            33 => {
                let typed = lower(typed);
                let teams = self.teams.iter().filter(|team| starts_in(&typed, team));
                out.add(line, at, teams.cloned());
            }
            34 | 35 => {
                let typed = lower(typed);
                let slots = slots(node.parser == Some(35));
                out.add(line, at, slots.filter(|slot| starts_in(&typed, slot)));
            }
            38 => words(out, &["eyes", "feet"]),
            41 => out.add(line, at, ids(typed, &self.levels)),
            42 => words(out, &GAMEMODES),
            43 => {
                let number = typed
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-'));
                if number && typed.parse::<f32>().is_ok() {
                    out.add(line, line.len(), ["d", "s", "t"].map(String::from));
                }
            }
            44 => {
                let tags = self.tags(registry).iter().filter(|tag| {
                    let typed = typed.strip_prefix('#').or(typed.is_empty().then_some(""));
                    typed.is_some_and(|typed| fits(&lower(typed), tag))
                });
                out.add(line, at, tags.map(|tag| format!("#{tag}")));
                out.add(line, at, ids(typed, self.registry(registry)));
            }
            46 | 48 => out.add(line, at, ids(typed, self.registry(registry))),
            49 => words(out, &["front_back", "left_right", "none"]),
            50 => words(out, &["180", "clockwise_90", "counterclockwise_90", "none"]),
            51 => words(
                out,
                &[
                    "motion_blocking",
                    "motion_blocking_no_leaves",
                    "ocean_floor",
                    "world_surface",
                ],
            ),
            55 => out.add(line, at, ids(typed, self.registry("minecraft:dialog"))),
            _ => {}
        }
    }

    /// The scoreboard criteria: the plain ones, two for each team colour and every statistic.
    fn criteria(&self) -> impl Iterator<Item = String> {
        let plain = [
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
        let colors = COLORS
            .iter()
            .flat_map(|color| [format!("killedByTeam.{color}"), format!("teamkill.{color}")]);
        let kinds = [
            ("mined", BLOCK),
            ("broken", ITEM),
            ("crafted", ITEM),
            ("dropped", ITEM),
            ("picked_up", ITEM),
            ("used", ITEM),
            ("killed", ENTITY_TYPE),
            ("killed_by", ENTITY_TYPE),
            ("custom", "minecraft:custom_stat"),
        ];
        let statistics = kinds.into_iter().flat_map(|(kind, registry)| {
            let names = self.registry(registry).iter();
            names.map(move |name| format!("minecraft.{kind}:{}", name.replace(':', ".")))
        });
        plain
            .into_iter()
            .map(String::from)
            .chain(colors)
            .chain(statistics)
    }

    fn entity(&self, line: &str, at: usize, out: &mut Offers) {
        let typed = &line[at..];
        let Some(selector) = typed.strip_prefix('@') else {
            let lower = lower(typed);
            if typed.is_empty() {
                out.add(line, at, SELECTORS.map(String::from));
            }
            let players = self.players.iter();
            let players = players.filter(|name| name.to_lowercase().starts_with(&lower));
            return out.add(line, at, players.cloned());
        };
        let kind = match selector.chars().next() {
            Some(kind) if "aenprs".contains(kind) => kind,
            _ => return out.add(line, at, SELECTORS.map(String::from)),
        };
        match &selector[1..] {
            "" => out.add(line, line.len(), ["[".to_string()]),
            rest if rest.starts_with('[') => {
                Selector::new(kind, line, at + 3).offer(self, out);
            }
            _ => {}
        }
    }

    fn block(&self, line: &str, at: usize, predicate: bool, out: &mut Offers) {
        let typed = &line[at..];
        let open = typed.find(['[', '{']);
        let id = &typed[..open.unwrap_or(typed.len())];
        let tag = id.strip_prefix('#').filter(|_| predicate);
        let known = match tag {
            Some(tag) => self.tags(BLOCK).binary_search(&full(tag)).is_ok(),
            None => self.has(BLOCK, id),
        };
        let properties = match tag {
            Some(tag) if known => self.tag_properties(&full(tag)),
            _ => self.properties.get(&full(id)).cloned().unwrap_or_default(),
        };
        let holds_data = tag.is_none() && has_block_entity(id);
        match open {
            None if known => {
                if !properties.is_empty() {
                    out.add(line, line.len(), ["[".to_string()]);
                }
                if holds_data {
                    out.add(line, line.len(), ["{".to_string()]);
                }
            }
            None => {
                if predicate && let Some(typed) = typed.strip_prefix('#').or(empty(typed)) {
                    let tags = ids(typed, self.tags(BLOCK));
                    out.add(line, at, tags.map(|tag| format!("#{tag}")));
                }
                if !typed.starts_with('#') {
                    out.add(line, at, ids(typed, self.registry(BLOCK)));
                }
            }
            Some(open) if known && typed[open..].starts_with('[') => {
                if block_state(line, at + open + 1, &properties, tag.is_some(), out) && holds_data {
                    out.add(line, line.len(), ["{".to_string()]);
                }
            }
            Some(_) => {}
        }
    }

    /// What the blocks of a tag have between them.
    fn tag_properties(&self, tag: &str) -> Properties {
        let mut out: Properties = Vec::new();
        for block in self.tagged_blocks.get(tag).into_iter().flatten() {
            for (key, values) in self.properties.get(block).into_iter().flatten() {
                match out.iter_mut().find(|(name, _)| name == key) {
                    Some((_, known)) => {
                        for value in values {
                            if !known.contains(value) {
                                known.push(value.clone());
                            }
                        }
                    }
                    None => out.push((key.clone(), values.clone())),
                }
            }
        }
        out
    }

    fn item(&self, line: &str, at: usize, predicate: bool, out: &mut Offers) {
        let typed = &line[at..];
        let open = typed.find('[');
        let id = &typed[..open.unwrap_or(typed.len())];
        let tag = id.strip_prefix('#').filter(|_| predicate);
        let known = match tag {
            Some(tag) => self.tags(ITEM).binary_search(&full(tag)).is_ok(),
            None => (predicate && id == "*") || self.has(ITEM, id),
        };
        match (open, tag) {
            (None, _) if known => out.add(line, line.len(), ["[".to_string()]),
            (None, Some(tag)) => out.add(line, at + 1, ids(tag, self.tags(ITEM))),
            (None, None) => {
                if predicate && typed.is_empty() {
                    out.add(line, at, ["#", "*"].map(String::from));
                }
                out.add(line, at, ids(typed, self.registry(ITEM)));
            }
            (Some(open), _) if known && predicate => {
                self.item_tests(line, at + open + 1, out);
            }
            (Some(open), _) if known => self.item_components(line, at + open + 1, out),
            _ => {}
        }
    }

    /// The components in the brackets of a stack.
    fn item_components(&self, line: &str, mut at: usize, out: &mut Offers) {
        let mut used: Vec<String> = Vec::new();
        loop {
            at = skip_spaces(line, at);
            let removed = line[at..].starts_with('!');
            let from = at + usize::from(removed);
            let end = word_end(line, from);
            let name = &line[from..end];
            let known = full(name);
            let is_component = self.components().any(|component| *component == known);
            if !removed && name.is_empty() && line[at..].starts_with(']') {
                return;
            }
            if used.contains(&known) {
                let next = (!removed).then(|| "!".to_string());
                return out.add(line, end, next);
            }
            if end == line.len() || !is_component {
                if !removed && is_component {
                    return out.add(line, end, ["=".to_string()]);
                }
                if !removed {
                    out.add(line, from, ["!".to_string()]);
                }
                if end == line.len() {
                    let suffix = if removed { "" } else { "=" };
                    let names = ids(name, self.components());
                    out.add(line, from, names.map(|name| format!("{name}{suffix}")));
                }
                return;
            }
            used.push(known);
            at = skip_spaces(line, end);
            if !removed {
                if at == line.len() {
                    return out.add(line, at, ["=".to_string()]);
                }
                if !line[at..].starts_with('=') {
                    return;
                }
                let Some(end) = tag_end(line, skip_spaces(line, at + 1)) else {
                    return;
                };
                at = skip_spaces(line, end);
            }
            match line[at..].chars().next() {
                None => return out.add(line, at, [",", "]"].map(String::from)),
                Some(',') => at += 1,
                Some(_) => return,
            }
        }
    }

    /// The tests in the brackets of an item predicate.
    fn item_tests(&self, line: &str, mut at: usize, out: &mut Offers) {
        let mut first = true;
        loop {
            at = skip_spaces(line, at);
            let negated = line[at..].starts_with('!');
            let from = at + usize::from(negated);
            let end = word_end(line, from);
            let name = &line[from..end];
            let known = name == "count" || self.components().any(|known| *known == full(name));
            if !known {
                if end == line.len() {
                    if name.is_empty() && !negated {
                        out.add(line, from, ["!".to_string()]);
                        if first {
                            out.add(line, from, ["]".to_string()]);
                        }
                    }
                    out.add(line, from, ids(name, self.components()));
                    if fits(&lower(name), "minecraft:count") {
                        out.add(line, from, ["minecraft:count".to_string()]);
                    }
                }
                return;
            }
            at = skip_spaces(line, end);
            match line[at..].chars().next() {
                None => {
                    let next = [",", "=", "]", "|", "~"].map(String::from);
                    return out.add(line, at, next);
                }
                Some('=' | '~') => {
                    let Some(end) = tag_end(line, skip_spaces(line, at + 1)) else {
                        return;
                    };
                    at = skip_spaces(line, end);
                }
                Some(_) => {}
            }
            match line[at..].chars().next() {
                None => return out.add(line, at, [",", "]", "|"].map(String::from)),
                Some(',' | '|') => at += 1,
                Some(_) => return,
            }
            first = false;
        }
    }
}

/// The options in the brackets of an entity selector.
pub(crate) struct Selector<'a> {
    pub line: &'a str,
    pub at: usize,
    /// The options that cannot be given (any more).
    pub closed: Vec<&'static str>,
    /// The options that were given with a `!`.
    pub ruled_out: Vec<&'static str>,
}

impl<'a> Selector<'a> {
    pub fn new(kind: char, line: &'a str, at: usize) -> Self {
        let closed = match kind {
            's' => vec!["limit", "sort"],
            'a' | 'p' | 'r' => vec!["type"],
            _ => Vec::new(),
        };
        Self {
            line,
            at,
            closed,
            ruled_out: Vec::new(),
        }
    }

    fn options(&self) -> impl Iterator<Item = &'static str> {
        OPTIONS
            .into_iter()
            .filter(|option| !self.closed.contains(option))
    }

    fn offer(mut self, names: &Names, out: &mut Offers) {
        let line = self.line;
        let lacks = |registry: &str, name: &str| !names.has(registry, name);
        loop {
            self.at = skip_spaces(line, self.at);
            let from = self.at;
            let Some((key, end)) = string(line, from) else {
                return;
            };
            if end == line.len() {
                // A known option that cannot be given here lists all that can, after itself.
                let refused = self.closed.contains(&key);
                let options = self
                    .options()
                    .filter(|option| refused || option.starts_with(&lower(key)));
                let start = if refused { end } else { from };
                return out.add(line, start, options.map(|name| format!("{name}=")));
            }
            let Some(option) = self.options().find(|option| *option == key) else {
                return;
            };
            let equals = skip_spaces(line, end);
            if !line[equals..].starts_with('=') {
                return;
            }
            self.at = skip_spaces(line, equals + 1);
            if self.read_value(option, &lacks).is_err() {
                return self.offer_value(option, names, out);
            }
            self.at = skip_spaces(line, self.at);
            match line[self.at..].chars().next() {
                Some(',') => self.at += 1,
                Some(']') => return,
                _ => return out.add(line, self.at, [",", "]"].map(String::from)),
            }
        }
    }

    /// Offers what fits for a value that is not whole yet, if the line ends in it.
    fn offer_value(&self, option: &str, names: &Names, out: &mut Offers) {
        let line = self.line;
        let typed = &line[self.at..];
        let not = typed.starts_with('!');
        let from = self.at + usize::from(not);
        let word = &line[from..];
        if word_end(line, from) != line.len() {
            return;
        }
        let words = |words: &[&str]| -> Vec<String> {
            let fits = words.iter().filter(|name| name.starts_with(word));
            fits.map(|name| (*name).to_string()).collect()
        };
        let (values, tags) = match option {
            "sort" => return out.add(line, self.at, words(&SORTS)),
            "gamemode" => (words(&GAMEMODES), Vec::new()),
            "type" => {
                let tags = ids(word, names.tags(ENTITY_TYPE));
                let tags = tags.map(|tag| format!("#{tag}")).collect();
                (ids(word, names.registry(ENTITY_TYPE)).collect(), tags)
            }
            _ => return,
        };
        // Both kinds while nothing is typed, and only the excluded ones after another of those.
        let excluded = not || word.is_empty();
        let plain = !not && !self.ruled_out.contains(&option);
        if excluded {
            let all = values.iter().chain(&tags);
            out.add(line, self.at, all.map(|value| format!("!{value}")));
        }
        if plain {
            out.add(line, self.at, values);
            if excluded {
                out.add(line, self.at, tags);
            }
        }
    }
}

/// The properties in the brackets of a block. A tag's do not have to exist. True when the line
/// ends right after the brackets.
fn block_state(
    line: &str,
    mut at: usize,
    properties: &Properties,
    tag: bool,
    out: &mut Offers,
) -> bool {
    let mut used: Vec<&str> = Vec::new();
    loop {
        at = skip_spaces(line, at);
        let Some((key, end)) = string(line, at) else {
            return false;
        };
        if line[end..].starts_with(']') {
            return key.is_empty() && end + 1 == line.len();
        }
        let known = properties.iter().find(|(name, _)| name == key);
        if end == line.len() {
            if !tag && known.is_some() && !used.contains(&key) {
                out.add(line, end, ["=".to_string()]);
                return false;
            }
            if key.is_empty() && used.is_empty() {
                out.add(line, at, ["]".to_string()]);
            }
            let left = properties.iter().map(|(name, _)| name.as_str());
            let left = left.filter(|name| !used.contains(name) && name.starts_with(&lower(key)));
            out.add(line, at, left.map(|name| format!("{name}=")));
            return false;
        }
        if used.contains(&key) || (known.is_none() && !tag) {
            return false;
        }
        used.push(key);
        at = skip_spaces(line, end);
        if !line[at..].starts_with('=') {
            return false;
        }
        at = skip_spaces(line, at + 1);
        let Some((value, end)) = string(line, at) else {
            return false;
        };
        let values = known.map_or(&[][..], |(_, values)| values.as_slice());
        let more = properties
            .iter()
            .any(|(name, _)| !used.contains(&name.as_str()));
        let next = [",", "]"].into_iter().filter(|next| more || *next == "]");
        if tag && end == line.len() {
            out.add(line, at, next.map(String::from));
            out.add(line, at, values.iter().cloned());
            return false;
        }
        if !tag && !values.iter().any(|known| known == value) {
            out.add(line, at, values.iter().cloned());
            return false;
        }
        at = skip_spaces(line, end);
        match line[at..].chars().next() {
            None => {
                out.add(line, at, next.map(String::from));
                return false;
            }
            Some(',') => at += 1,
            Some(']') => return at + 1 == line.len(),
            Some(_) => return false,
        }
    }
}

/// The blocks with a block entity (Minecraft Wiki, Block entity).
fn has_block_entity(id: &str) -> bool {
    const NAMES: [&str; 45] = [
        "barrel",
        "beacon",
        "bee_nest",
        "beehive",
        "bell",
        "blast_furnace",
        "brewing_stand",
        "calibrated_sculk_sensor",
        "campfire",
        "chain_command_block",
        "chest",
        "chiseled_bookshelf",
        "command_block",
        "comparator",
        "conduit",
        "crafter",
        "creaking_heart",
        "daylight_detector",
        "decorated_pot",
        "dispenser",
        "dropper",
        "enchanting_table",
        "end_gateway",
        "end_portal",
        "furnace",
        "hopper",
        "jigsaw",
        "jukebox",
        "lectern",
        "moving_piston",
        "repeating_command_block",
        "sculk_catalyst",
        "sculk_sensor",
        "sculk_shrieker",
        "shulker_box",
        "smoker",
        "soul_campfire",
        "spawner",
        "structure_block",
        "suspicious_gravel",
        "suspicious_sand",
        "test_block",
        "test_instance_block",
        "trial_spawner",
        "vault",
    ];
    const ENDS: [&str; 10] = [
        "_sign",
        "_banner",
        "_shulker_box",
        "_bed",
        "_chest",
        "_golem_statue",
        "_head",
        "_shelf",
        "_skull",
        "_wall_head",
    ];
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    NAMES.contains(&id) || (id != "piston_head" && ENDS.iter().any(|end| id.ends_with(end)))
}

/// What can follow in a value in the text form of NBT, as the text component and NBT value
/// arguments offer it. `Ok` is the end of a whole value.
fn tag_offers(line: &str, at: usize, in_array: bool, out: &mut Offers) -> Result<usize, ()> {
    let at = skip_spaces(line, at);
    let add = |out: &mut Offers, next: &str| {
        out.add(line, line.len(), next.chars().map(String::from));
        Err(())
    };
    match line[at..].chars().next() {
        None => Err(()),
        Some(quote @ ('"' | '\'')) => match quote_end(line, at, quote) {
            Some(end) => Ok(end),
            None => add(out, "\"'\\"),
        },
        Some(open @ ('{' | '[')) => {
            let compound = open == '{';
            let close = if compound { '}' } else { ']' };
            let mut from = at + 1;
            let typed_array = !compound
                && line[from..].starts_with(['B', 'I', 'L'])
                && line[from + 1..].starts_with(';');
            if typed_array {
                from += 2;
            }
            loop {
                from = skip_spaces(line, from);
                match line[from..].chars().next() {
                    None if typed_array => return add(out, "+-0]"),
                    None if compound => return add(out, "\"'}"),
                    None if from == at + 1 => return add(out, "]BIL"),
                    None => return add(out, "]"),
                    Some(c) if c == close => return Ok(from + 1),
                    Some(_) => {}
                }
                if compound {
                    let Some((_, end)) = string(line, from) else {
                        return add(out, "\"'\\");
                    };
                    from = skip_spaces(line, end);
                    match line[from..].chars().next() {
                        None => return add(out, ":"),
                        Some(':') => from += 1,
                        Some(_) => return Err(()),
                    }
                }
                from = tag_offers(line, from, typed_array, out)?;
                let ended = from == line.len();
                from = skip_spaces(line, from);
                match line[from..].chars().next() {
                    None => {
                        out.add(line, from, [",".to_string(), close.to_string()]);
                        let array = !compound && ended && from == at + 2;
                        if array && line[at + 1..].starts_with(['B', 'I', 'L']) {
                            out.add(line, from, [";".to_string()]);
                        }
                        return Err(());
                    }
                    Some(',') => from += 1,
                    Some(c) if c == close => return Ok(from + 1),
                    Some(_) => return Err(()),
                }
            }
        }
        Some(_) => {
            let Some((word, end)) = string(line, at).filter(|(word, _)| !word.is_empty()) else {
                return Err(());
            };
            if end == line.len() {
                let digits = word.trim_start_matches(['+', '-']);
                let whole = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
                let next = if whole && in_array {
                    "bBiIlLsSuU"
                } else if whole {
                    ".bBdDeEfFiIlLsSuU"
                } else if digits.starts_with(|c: char| c.is_ascii_digit()) {
                    let fraction = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.');
                    if fraction { "dDeEfF" } else { "" }
                } else {
                    "("
                };
                out.add(line, end, next.chars().map(String::from));
                return Ok(end);
            }
            if line[end..].starts_with('(') {
                let mut from = end + 1;
                loop {
                    from = skip_spaces(line, from);
                    match line[from..].chars().next() {
                        None => return add(out, ")"),
                        Some(')') => return Ok(from + 1),
                        Some(',') => from += 1,
                        Some(_) => from = tag_offers(line, from, false, out)?,
                    }
                }
            }
            Ok(end)
        }
    }
}

fn lower(text: &str) -> String {
    text.to_lowercase()
}

fn empty(text: &str) -> Option<&str> {
    text.is_empty().then_some(text)
}

pub(crate) fn full(name: &str) -> String {
    match name.contains(':') {
        true => name.to_string(),
        false => format!("minecraft:{name}"),
    }
}

/// Whether `text` or a part of it after a `_`, `.` or `/` starts with `typed`.
fn starts_in(typed: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    text.starts_with(typed)
        || text
            .match_indices(['_', '.', '/'])
            .any(|(at, _)| text[at + 1..].starts_with(typed))
}

/// Whether an id is offered for `typed`: without a `:` its namespace or its path may fit.
fn fits(typed: &str, id: &str) -> bool {
    match id.split_once(':') {
        Some((namespace, path)) if !typed.contains(':') => {
            starts_in(typed, namespace) || starts_in(typed, path)
        }
        _ => starts_in(typed, id),
    }
}

fn ids<'a>(
    typed: &str,
    names: impl IntoIterator<Item = &'a String>,
) -> impl Iterator<Item = String> {
    let typed = lower(typed);
    names
        .into_iter()
        .filter(move |name| fits(&typed, name))
        .cloned()
}

pub(crate) fn slots(groups: bool) -> impl Iterator<Item = String> {
    let numbered = SLOT_GROUPS
        .into_iter()
        .flat_map(|(group, count)| (0..count).map(move |at| format!("{group}.{at}")));
    let whole = SLOT_GROUPS
        .into_iter()
        .map(|(group, _)| group)
        .chain(["armor", "weapon"])
        .filter(move |_| groups)
        .map(|group| format!("{group}.*"));
    SINGLE_SLOTS
        .into_iter()
        .map(String::from)
        .chain(numbered)
        .chain(whole)
}

/// `~` for every coordinate that is still missing.
fn coordinates(line: &str, at: usize, places: usize, out: &mut Offers) {
    let typed = &line[at..];
    let words: Vec<&str> = typed.split(' ').filter(|word| !word.is_empty()).collect();
    let local = typed.starts_with('^');
    let number = |word: &&str| {
        let word = word
            .strip_prefix(if local { '^' } else { '~' })
            .unwrap_or(word);
        word.is_empty() || word.parse::<f64>().is_ok()
    };
    if words.len() >= places || !words.iter().all(number) || (local && places == 2) {
        return;
    }
    let mut text = words.join(" ");
    for _ in words.len()..places {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push(if local { '^' } else { '~' });
        out.add(line, at, [text.clone()]);
    }
}

pub(crate) fn skip_spaces(line: &str, at: usize) -> usize {
    line.len() - line[at..].trim_start_matches(' ').len()
}

/// The end of a resource name.
pub(crate) fn word_end(line: &str, at: usize) -> usize {
    line[at..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '/' | '.' | '-')))
        .map_or(line.len(), |length| at + length)
}

/// A quoted string or an unquoted one, which may be empty, and its end. `None` for an open quote.
pub(crate) fn string(line: &str, at: usize) -> Option<(&str, usize)> {
    let rest = &line[at..];
    if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let end = quote_end(line, at, quote)?;
        return Some((&line[at + 1..end - 1], end));
    }
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')))
        .map_or(line.len(), |length| at + length);
    Some((&line[at..end], end))
}

pub(crate) fn quote_end(line: &str, at: usize, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (offset, c) in line[at + 1..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return Some(at + 1 + offset + 1),
            _ => {}
        }
    }
    None
}

/// The end of the NBT value at `at`: closed brackets, a closed string or a word.
pub(crate) fn tag_end(line: &str, at: usize) -> Option<usize> {
    if !line[at..].starts_with(['{', '[']) {
        let (_, end) = string(line, at)?;
        return (end > at).then_some(end);
    }
    let mut open = Vec::new();
    let mut from = at;
    while let Some(c) = line[from..].chars().next() {
        match c {
            '{' => open.push('}'),
            '[' => open.push(']'),
            '}' | ']' if open.pop() != Some(c) => return None,
            '"' | '\'' => {
                from = quote_end(line, from, c)?;
                continue;
            }
            _ => {}
        }
        from += c.len_utf8();
        if open.is_empty() {
            return Some(from);
        }
    }
    None
}
