use std::collections::HashMap;

use serde_json::Value;

use super::super::data::full_id;

pub type State = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fluid {
    Water,
    FlowingWater,
    Lava,
    FlowingLava,
}

impl Fluid {
    pub fn id(self) -> &'static str {
        match self {
            Self::Water => "minecraft:water",
            Self::FlowingWater => "minecraft:flowing_water",
            Self::Lava => "minecraft:lava",
            Self::FlowingLava => "minecraft:flowing_lava",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BlockInfo {
    pub text: String,
    pub block: String,
    pub air: bool,
    pub solid: bool,
    pub leaves: bool,
    pub fluid: Option<Fluid>,
}

impl BlockInfo {
    pub fn property(&self, key: &str) -> Option<&str> {
        properties(&self.text).find_map(|(k, v)| (k == key).then_some(v))
    }
}

fn properties(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split_once('[')
        .map(|(_, rest)| rest.trim_end_matches(']'))
        .unwrap_or_default()
        .split(',')
        .filter_map(|pair| pair.split_once('='))
}

#[derive(Debug, Default, Clone)]
pub struct Blocks {
    infos: Vec<BlockInfo>,
    index: HashMap<String, State>,
    tags: HashMap<String, Vec<String>>,
}

const NON_SOLID: [&str; 57] = [
    "air",
    "cave_air",
    "void_air",
    "water",
    "lava",
    "bubble_column",
    "fire",
    "soul_fire",
    "short_grass",
    "tall_grass",
    "fern",
    "large_fern",
    "bush",
    "dead_bush",
    "short_dry_grass",
    "tall_dry_grass",
    "firefly_bush",
    "seagrass",
    "tall_seagrass",
    "kelp",
    "kelp_plant",
    "sea_pickle",
    "snow",
    "vine",
    "glow_lichen",
    "sculk_vein",
    "resin_clump",
    "cave_vines",
    "cave_vines_plant",
    "spore_blossom",
    "hanging_roots",
    "pale_hanging_moss",
    "small_dripleaf",
    "big_dripleaf_stem",
    "dandelion",
    "golden_dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
    "torchflower",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "brown_mushroom",
    "red_mushroom",
    "sugar_cane",
    "sweet_berry_bush",
    "nether_sprouts",
    "pink_petals",
    "wildflowers",
    "leaf_litter",
];

const NON_SOLID_ENDINGS: [&str; 11] = [
    "_tulip",
    "_sapling",
    "_propagule",
    "_eyeblossom",
    "_roots",
    "_vines",
    "_vines_plant",
    "_torch",
    "_coral",
    "_coral_fan",
    "_coral_wall_fan",
];

fn is_solid(short: &str) -> bool {
    if matches!(short, "mangrove_roots" | "muddy_mangrove_roots") {
        return true;
    }
    !NON_SOLID.contains(&short) && !NON_SOLID_ENDINGS.iter().any(|end| short.ends_with(end))
}

fn describe(text: &str) -> BlockInfo {
    let block = text.split('[').next().unwrap_or(text).to_owned();
    let short = block.trim_start_matches("minecraft:");
    let property = |key: &str| properties(text).find_map(|(k, v)| (k == key).then_some(v));
    let source = property("level").is_none_or(|level| level == "0");
    let fluid = match short {
        "water" if source => Some(Fluid::Water),
        "water" => Some(Fluid::FlowingWater),
        "lava" if source => Some(Fluid::Lava),
        "lava" => Some(Fluid::FlowingLava),
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" | "bubble_column" => {
            Some(Fluid::Water)
        }
        _ if property("waterlogged") == Some("true") => Some(Fluid::Water),
        _ => None,
    };
    BlockInfo {
        air: matches!(short, "air" | "cave_air" | "void_air"),
        solid: is_solid(short),
        leaves: short.ends_with("_leaves"),
        fluid,
        text: text.to_owned(),
        block,
    }
}

impl Blocks {
    pub fn new(tags: HashMap<String, Vec<String>>) -> Self {
        let mut blocks = Self {
            tags,
            ..Self::default()
        };
        blocks.intern("minecraft:air");
        blocks
    }

    pub const AIR: State = 0;

    pub fn intern(&mut self, text: &str) -> State {
        if let Some(&state) = self.index.get(text) {
            return state;
        }
        let state = self.infos.len() as State;
        self.infos.push(describe(text));
        self.index.insert(text.to_owned(), state);
        state
    }

    pub fn parse(&mut self, value: &Value) -> Result<State, String> {
        let name = value
            .get("Name")
            .and_then(Value::as_str)
            .ok_or("block state without Name")?;
        let mut pairs: Vec<(&str, &str)> = value
            .get("Properties")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
                    .collect()
            })
            .unwrap_or_default();
        pairs.sort_unstable();
        let name = full_id(name);
        if pairs.is_empty() {
            return Ok(self.intern(&name));
        }
        let inner: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
        Ok(self.intern(&format!("{name}[{}]", inner.join(","))))
    }

    pub fn with(&mut self, state: State, key: &str, value: &str) -> State {
        let info = self.info(state);
        let mut pairs: Vec<(String, String)> = properties(&info.text)
            .filter(|(k, _)| *k != key)
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        pairs.push((key.to_owned(), value.to_owned()));
        pairs.sort_unstable();
        let inner: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let text = format!("{}[{}]", info.block, inner.join(","));
        self.intern(&text)
    }

    pub fn info(&self, state: State) -> &BlockInfo {
        &self.infos[usize::from(state)]
    }

    pub fn find(&self, text: &str) -> Option<State> {
        self.index.get(text).copied()
    }

    pub fn is_air(&self, state: State) -> bool {
        self.info(state).air
    }

    pub fn is_solid(&self, state: State) -> bool {
        self.info(state).solid
    }

    pub fn is_liquid(&self, state: State) -> bool {
        matches!(
            self.info(state).block.as_str(),
            "minecraft:water" | "minecraft:lava"
        )
    }

    fn expand(&self, tag: &str, out: &mut Vec<String>, depth: usize) {
        if depth > 16 {
            return;
        }
        for entry in self.tags.get(tag).into_iter().flatten() {
            match entry.strip_prefix('#') {
                Some(inner) => self.expand(&full_id(inner), out, depth + 1),
                None => out.push(full_id(entry)),
            }
        }
    }

    pub fn in_tag(&self, state: State, tag: &str) -> bool {
        self.tag_holds(tag, &self.info(state).block, 0)
    }

    fn tag_holds(&self, tag: &str, block: &str, depth: usize) -> bool {
        depth <= 16
            && self
                .tags
                .get(tag)
                .into_iter()
                .flatten()
                .any(|entry| match entry.strip_prefix('#') {
                    Some(inner) => self.tag_holds(inner, block, depth + 1),
                    None => entry == block,
                })
    }

    pub fn set_of(&self, value: &Value) -> Result<BlockSet, String> {
        let mut names = Vec::new();
        let mut add = |text: &str| match text.strip_prefix('#') {
            Some(tag) => self.expand(&full_id(tag), &mut names, 0),
            None => names.push(full_id(text)),
        };
        match value {
            Value::String(text) => add(text),
            Value::Array(list) => {
                for entry in list {
                    add(entry.as_str().ok_or("block list entry is not text")?);
                }
            }
            _ => return Err("expected a block, a tag or a list".into()),
        }
        names.sort_unstable();
        names.dedup();
        Ok(BlockSet { names })
    }

    pub fn tag(&self, tag: &str) -> BlockSet {
        let mut names = Vec::new();
        self.expand(&full_id(tag), &mut names, 0);
        names.sort_unstable();
        names.dedup();
        BlockSet { names }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BlockSet {
    names: Vec<String>,
}

impl BlockSet {
    pub fn contains(&self, blocks: &Blocks, state: State) -> bool {
        let block = &blocks.info(state).block;
        self.names.binary_search(block).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_canonical_text() {
        let mut blocks = Blocks::new(HashMap::new());
        let json = serde_json::json!({"Name": "test_log", "Properties": {"b": "2", "a": "1"}});
        let state = blocks.parse(&json).expect("state");
        assert_eq!(blocks.info(state).text, "minecraft:test_log[a=1,b=2]");
        assert_eq!(blocks.info(state).property("b"), Some("2"));
        let changed = blocks.with(state, "a", "3");
        assert_eq!(blocks.info(changed).text, "minecraft:test_log[a=3,b=2]");
    }

    #[test]
    fn tags_expand_through_other_tags() {
        let tags = HashMap::from([
            (
                "minecraft:outer".to_owned(),
                vec!["#minecraft:inner".to_owned(), "minecraft:a".to_owned()],
            ),
            ("minecraft:inner".to_owned(), vec!["b".to_owned()]),
        ]);
        let mut blocks = Blocks::new(tags);
        let b = blocks.intern("minecraft:b");
        let c = blocks.intern("minecraft:c");
        let set = blocks.tag("outer");
        assert!(set.contains(&blocks, b));
        assert!(!set.contains(&blocks, c));
    }

    #[test]
    fn fluids_and_solids_come_from_the_name() {
        let mut blocks = Blocks::new(HashMap::new());
        let water = blocks.intern("minecraft:water[level=0]");
        let flowing = blocks.intern("minecraft:water[level=3]");
        let stone = blocks.intern("minecraft:stone");
        assert_eq!(blocks.info(water).fluid, Some(Fluid::Water));
        assert_eq!(blocks.info(flowing).fluid, Some(Fluid::FlowingWater));
        assert!(!blocks.is_solid(water) && blocks.is_solid(stone));
    }
}
