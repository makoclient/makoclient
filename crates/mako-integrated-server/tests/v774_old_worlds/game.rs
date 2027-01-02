//! The blocks, items and recipes these worlds need. Files name blocks and items, so the numbers
//! given here are free. Only add to the two lists.

use std::sync::Arc;

use mako_integrated_server::v774::RecipeBook;
use mako_world_v774::{BlockRegistry, ItemRegistry};
use serde_json::{Map, Value, json};

/// A block and its properties per line, the default value of each property first.
const BLOCKS: &str = include_str!("blocks.txt");
const ITEMS: &str = include_str!("items.txt");

pub fn blocks() -> Arc<BlockRegistry> {
    let (mut report, mut id) = (Map::new(), 0);
    for line in BLOCKS.lines() {
        let mut words = line.split_whitespace();
        let name = words.next().unwrap();
        let mut states = vec![Map::new()];
        for (key, values) in words.map(|word| word.split_once('=').unwrap()) {
            let with = |state: &Map<String, Value>, value: &str| {
                let mut state = state.clone();
                state.insert(key.into(), value.into());
                state
            };
            states = states
                .iter()
                .flat_map(|state| values.split('|').map(move |value| with(state, value)))
                .collect();
        }
        let states: Vec<Value> = states
            .into_iter()
            .enumerate()
            .map(|(index, state)| {
                id += 1;
                json!({"id": id - 1, "default": index == 0, "properties": state})
            })
            .collect();
        report.insert(format!("minecraft:{name}"), json!({"states": states}));
    }
    let report = serde_json::to_vec(&report).unwrap();
    Arc::new(BlockRegistry::from_blocks_report(&report).unwrap())
}

pub fn items() -> Arc<ItemRegistry> {
    let items: Map<String, Value> = ITEMS
        .lines()
        .map(|name| (format!("minecraft:{name}"), json!({})))
        .collect();
    let report = serde_json::to_vec(&items).unwrap();
    Arc::new(ItemRegistry::from_items_report(&report).unwrap())
}

/// Two recipes. The player of these worlds knows the first one only.
pub fn recipes(items: &ItemRegistry) -> RecipeBook {
    let (mut recipes, mut unlocks) = (Vec::new(), Vec::new());
    for (name, from) in [("oak_planks", "oak_log"), ("stick", "oak_planks")] {
        let name = format!("minecraft:{name}");
        let recipe = json!({
            "type": "minecraft:crafting_shapeless",
            "ingredients": [format!("minecraft:{from}")],
            "result": {"id": name, "count": 1},
        });
        let unlock = json!({
            "criteria": {
                "has": {
                    "trigger": "minecraft:inventory_changed",
                    "conditions": {"items": [{"items": format!("minecraft:{from}")}]},
                },
                "knows": {
                    "trigger": "minecraft:recipe_unlocked",
                    "conditions": {"recipe": name},
                },
            },
            "requirements": [["knows", "has"]],
            "rewards": {"recipes": [name]},
        });
        recipes.push((name, serde_json::to_vec(&recipe).unwrap()));
        unlocks.push(serde_json::to_vec(&unlock).unwrap());
    }
    RecipeBook::load_with_unlocks(items, &recipes, &unlocks, &mut |_| None)
}
