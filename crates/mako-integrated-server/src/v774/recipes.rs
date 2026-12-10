//! Crafting and smelting recipes read at runtime from the player's own game
//! data: the shaped and shapeless crafting recipes and the furnace recipes of
//! the data pack, and the item tags their ingredients name. Special recipes
//! (dyeing, fireworks, banners and so on) are not loaded. Nothing from the
//! game data is stored in the repository.

use std::collections::HashMap;
use std::sync::Arc;

use mako_world_v774::ItemRegistry;
use serde::Deserialize;

const RECIPE_SHAPED: &str = "minecraft:crafting_shaped";
const RECIPE_SHAPELESS: &str = "minecraft:crafting_shapeless";
const RECIPE_SMELTING: &str = "minecraft:smelting";
const DEFAULT_COOK_TICKS: i32 = 200;
const MAX_COOK_TICKS: i32 = 72_000;
const MAX_TAG_DEPTH: u32 = 8;
const MAX_PATTERN: usize = 3;
const MAX_INGREDIENTS: usize = 9;
const MAX_RESULT_COUNT: i32 = 99;

#[derive(Deserialize)]
#[serde(untagged)]
enum RawIngredient {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct RawResult {
    id: String,
    #[serde(default = "one")]
    count: i32,
    components: Option<serde_json::Value>,
}

fn one() -> i32 {
    1
}

#[derive(Deserialize)]
struct RawRecipe {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    pattern: Vec<String>,
    #[serde(default)]
    key: HashMap<String, RawIngredient>,
    #[serde(default)]
    ingredients: Vec<RawIngredient>,
    ingredient: Option<RawIngredient>,
    cookingtime: Option<i32>,
    result: Option<RawResult>,
}

#[derive(Deserialize)]
struct RawTag {
    #[serde(default)]
    values: Vec<RawTagEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawTagEntry {
    Name(String),
    Object { id: String },
}

/// The item ids that fit one ingredient slot, sorted.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ingredient(Arc<[i32]>);

impl Ingredient {
    fn accepts(&self, item_id: i32) -> bool {
        self.0.binary_search(&item_id).is_ok()
    }
}

#[derive(Debug, Clone)]
enum Shape {
    Shaped {
        width: usize,
        height: usize,
        cells: Vec<Option<Ingredient>>,
    },
    Shapeless(Vec<Ingredient>),
}

#[derive(Debug, Clone)]
struct Recipe {
    shape: Shape,
    item_id: i32,
    count: i32,
}

/// What a matching recipe makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crafted {
    pub item_id: i32,
    pub count: i32,
}

/// What a furnace makes from one input item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Smelted {
    pub item_id: i32,
    pub count: i32,
    pub cook_ticks: i32,
}

#[derive(Debug, Clone)]
struct Smelting {
    ingredient: Ingredient,
    result: Smelted,
}

#[derive(Debug, Clone, Default)]
pub struct RecipeBook {
    recipes: Vec<Recipe>,
    smelting: Vec<Smelting>,
}

struct Resolver<'a> {
    items: &'a ItemRegistry,
    read_tag: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    tags: HashMap<String, Arc<[i32]>>,
}

impl Resolver<'_> {
    fn ingredient(&mut self, raw: &RawIngredient) -> Option<Ingredient> {
        let mut ids = Vec::new();
        match raw {
            RawIngredient::One(name) => self.entry(name, &mut ids, 0),
            RawIngredient::Many(names) => {
                for name in names {
                    self.entry(name, &mut ids, 0);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        (!ids.is_empty()).then(|| Ingredient(ids.into()))
    }

    fn entry(&mut self, name: &str, out: &mut Vec<i32>, depth: u32) {
        match name.strip_prefix('#') {
            Some(tag) => out.extend(self.tag(tag, depth).iter().copied()),
            None => out.extend(self.items.index(name).map(i32::from)),
        }
    }

    fn tag(&mut self, name: &str, depth: u32) -> Arc<[i32]> {
        if let Some(known) = self.tags.get(name) {
            return known.clone();
        }
        if depth >= MAX_TAG_DEPTH {
            return Arc::from([]);
        }
        let raw = (self.read_tag)(name)
            .and_then(|bytes| serde_json::from_slice::<RawTag>(&bytes).ok())
            .unwrap_or(RawTag { values: Vec::new() });
        let mut ids = Vec::new();
        for value in &raw.values {
            let (RawTagEntry::Name(entry) | RawTagEntry::Object { id: entry }) = value;
            self.entry(entry, &mut ids, depth + 1);
        }
        ids.sort_unstable();
        ids.dedup();
        let ids: Arc<[i32]> = ids.into();
        self.tags.insert(name.to_string(), ids.clone());
        ids
    }

    fn recipe(&mut self, raw: RawRecipe) -> Option<Recipe> {
        let result = raw.result?;
        if result.components.is_some() || !(1..=MAX_RESULT_COUNT).contains(&result.count) {
            return None;
        }
        let item_id = i32::from(self.items.index(&result.id)?);
        let shape = match raw.kind.as_str() {
            RECIPE_SHAPED => self.shaped(&raw.pattern, &raw.key)?,
            RECIPE_SHAPELESS => {
                if raw.ingredients.is_empty() || raw.ingredients.len() > MAX_INGREDIENTS {
                    return None;
                }
                let ingredients = raw
                    .ingredients
                    .iter()
                    .map(|ingredient| self.ingredient(ingredient))
                    .collect::<Option<Vec<_>>>()?;
                Shape::Shapeless(ingredients)
            }
            _ => return None,
        };
        Some(Recipe {
            shape,
            item_id,
            count: result.count,
        })
    }

    fn smelting(&mut self, raw: RawRecipe) -> Option<Smelting> {
        let result = raw.result?;
        if result.components.is_some() || !(1..=MAX_RESULT_COUNT).contains(&result.count) {
            return None;
        }
        let cook_ticks = raw.cookingtime.unwrap_or(DEFAULT_COOK_TICKS);
        if !(1..=MAX_COOK_TICKS).contains(&cook_ticks) {
            return None;
        }
        Some(Smelting {
            ingredient: self.ingredient(raw.ingredient.as_ref()?)?,
            result: Smelted {
                item_id: i32::from(self.items.index(&result.id)?),
                count: result.count,
                cook_ticks,
            },
        })
    }

    fn shaped(
        &mut self,
        pattern: &[String],
        key: &HashMap<String, RawIngredient>,
    ) -> Option<Shape> {
        let height = pattern.len();
        let width = pattern.first()?.chars().count();
        if height == 0 || height > MAX_PATTERN || width == 0 || width > MAX_PATTERN {
            return None;
        }
        let mut cells = Vec::with_capacity(width * height);
        for row in pattern {
            if row.chars().count() != width {
                return None;
            }
            for symbol in row.chars() {
                if symbol == ' ' {
                    cells.push(None);
                    continue;
                }
                let raw = key.get(symbol.to_string().as_str())?;
                cells.push(Some(self.ingredient(raw)?));
            }
        }
        cells.iter().any(Option::is_some).then_some(Shape::Shaped {
            width,
            height,
            cells,
        })
    }
}

impl Recipe {
    fn matches(&self, cells: &[Option<i32>], width: usize) -> bool {
        let Some(area) = Area::of(cells, width) else {
            return false;
        };
        match &self.shape {
            Shape::Shaped {
                width: w,
                height: h,
                cells: pattern,
            } => {
                area.width == *w
                    && area.height == *h
                    && [false, true].into_iter().any(|mirrored| {
                        (0..*h).all(|row| {
                            (0..*w).all(|col| {
                                let pattern_col = if mirrored { w - 1 - col } else { col };
                                let placed = area.cell(cells, width, row, col);
                                match (&pattern[row * w + pattern_col], placed) {
                                    (None, None) => true,
                                    (Some(ingredient), Some(id)) => ingredient.accepts(id),
                                    _ => false,
                                }
                            })
                        })
                    })
            }
            Shape::Shapeless(ingredients) => {
                let present: Vec<i32> = cells.iter().flatten().copied().collect();
                present.len() == ingredients.len() && assign(ingredients, &present, 0, 0)
            }
        }
    }
}

fn assign(ingredients: &[Ingredient], present: &[i32], next: usize, used: u16) -> bool {
    let Some(ingredient) = ingredients.get(next) else {
        return true;
    };
    present.iter().enumerate().any(|(index, &id)| {
        used & (1 << index) == 0
            && ingredient.accepts(id)
            && assign(ingredients, present, next + 1, used | (1 << index))
    })
}

/// The smallest rectangle of the grid that holds every item.
struct Area {
    first_row: usize,
    first_col: usize,
    width: usize,
    height: usize,
}

impl Area {
    fn of(cells: &[Option<i32>], width: usize) -> Option<Self> {
        if width == 0 {
            return None;
        }
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        for (index, cell) in cells.iter().enumerate() {
            if cell.is_none() {
                continue;
            }
            let (row, col) = (index / width, index % width);
            bounds = Some(match bounds {
                None => (row, row, col, col),
                Some((r0, r1, c0, c1)) => (r0.min(row), r1.max(row), c0.min(col), c1.max(col)),
            });
        }
        let (r0, r1, c0, c1) = bounds?;
        Some(Self {
            first_row: r0,
            first_col: c0,
            width: c1 - c0 + 1,
            height: r1 - r0 + 1,
        })
    }

    fn cell(&self, cells: &[Option<i32>], width: usize, row: usize, col: usize) -> Option<i32> {
        cells[(self.first_row + row) * width + self.first_col + col]
    }
}

impl RecipeBook {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Builds the book from recipe files. `read_tag` returns the JSON of an
    /// item tag by its full name, such as `minecraft:logs`.
    pub fn load(
        items: &ItemRegistry,
        recipe_files: &[Vec<u8>],
        read_tag: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Self {
        let mut resolver = Resolver {
            items,
            read_tag,
            tags: HashMap::new(),
        };
        let mut recipes = Vec::new();
        let mut smelting = Vec::new();
        for raw in recipe_files
            .iter()
            .filter_map(|bytes| serde_json::from_slice::<RawRecipe>(bytes).ok())
        {
            match raw.kind.as_str() {
                RECIPE_SHAPED | RECIPE_SHAPELESS => recipes.extend(resolver.recipe(raw)),
                RECIPE_SMELTING => smelting.extend(resolver.smelting(raw)),
                _ => {}
            }
        }
        Self { recipes, smelting }
    }

    /// What a furnace makes from `item_id`, if it smelts.
    pub fn smelt(&self, item_id: i32) -> Option<Smelted> {
        self.smelting
            .iter()
            .find(|recipe| recipe.ingredient.accepts(item_id))
            .map(|recipe| recipe.result)
    }

    pub fn len(&self) -> usize {
        self.recipes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }

    /// The first recipe that fits the grid (row-major, `width` cells per
    /// row). Shaped recipes match anywhere in the grid and mirrored.
    pub fn find(&self, cells: &[Option<i32>], width: usize) -> Option<Crafted> {
        self.recipes
            .iter()
            .find(|recipe| recipe.matches(cells, width))
            .map(|recipe| Crafted {
                item_id: recipe.item_id,
                count: recipe.count,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: &str = r#"{
        "minecraft:air": {},
        "minecraft:oak_log": {}, "minecraft:birch_log": {},
        "minecraft:oak_planks": {}, "minecraft:birch_planks": {},
        "minecraft:stick": {}, "minecraft:coal": {}, "minecraft:charcoal": {},
        "minecraft:torch": {}, "minecraft:crafting_table": {},
        "minecraft:wooden_pickaxe": {}, "minecraft:cobblestone": {},
        "minecraft:diamond": {}, "minecraft:flint": {}, "minecraft:flint_and_steel": {}
    }"#;

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(ITEMS.as_bytes()).unwrap()
    }

    fn id(items: &ItemRegistry, name: &str) -> i32 {
        i32::from(items.index(name).unwrap())
    }

    fn read_tag(name: &str) -> Option<Vec<u8>> {
        let json = match name {
            "minecraft:logs" => {
                r###"{"values": ["#minecraft:oak_logs", {"id": "minecraft:birch_log"}]}"###
            }
            "minecraft:oak_logs" => r#"{"values": ["minecraft:oak_log"]}"#,
            "minecraft:planks" => {
                r#"{"values": ["minecraft:oak_planks", "minecraft:birch_planks"]}"#
            }
            "minecraft:loop_a" => r###"{"values": ["#minecraft:loop_b"]}"###,
            "minecraft:loop_b" => r###"{"values": ["#minecraft:loop_a", "minecraft:coal"]}"###,
            _ => return None,
        };
        Some(json.as_bytes().to_vec())
    }

    fn book(recipes: &[&str]) -> RecipeBook {
        let files: Vec<Vec<u8>> = recipes.iter().map(|r| r.as_bytes().to_vec()).collect();
        RecipeBook::load(&items(), &files, &mut read_tag)
    }

    const PLANKS: &str = r###"{"type":"minecraft:crafting_shapeless","ingredients":["#minecraft:logs"],"result":{"id":"minecraft:oak_planks","count":4}}"###;
    const TABLE: &str = r###"{"type":"minecraft:crafting_shaped","key":{"#":"#minecraft:planks"},"pattern":["##","##"],"result":{"id":"minecraft:crafting_table"}}"###;
    const STICKS: &str = r###"{"type":"minecraft:crafting_shaped","key":{"#":"#minecraft:planks"},"pattern":["#","#"],"result":{"id":"minecraft:stick","count":4}}"###;
    const PICKAXE: &str = r####"{"type":"minecraft:crafting_shaped","key":{"#":"#minecraft:planks","S":"minecraft:stick"},"pattern":["###"," S "," S "],"result":{"id":"minecraft:wooden_pickaxe"}}"####;
    const FLINT_AND_STEEL: &str = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:coal","minecraft:flint"],"result":{"id":"minecraft:flint_and_steel"}}"#;
    const TORCH: &str = r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:stick","X":["minecraft:coal","minecraft:charcoal"]},"pattern":["X","#"],"result":{"id":"minecraft:torch","count":4}}"###;

    fn crafted(book: &RecipeBook, cells: &[Option<i32>], width: usize) -> Option<(i32, i32)> {
        book.find(cells, width).map(|c| (c.item_id, c.count))
    }

    #[test]
    fn a_tag_ingredient_resolves_nested_tags_and_object_entries() {
        let items = items();
        let book = book(&[PLANKS]);
        for log in ["minecraft:oak_log", "minecraft:birch_log"] {
            assert_eq!(
                crafted(&book, &[Some(id(&items, log)), None, None, None], 2),
                Some((id(&items, "minecraft:oak_planks"), 4)),
                "{log}"
            );
        }
        assert_eq!(
            crafted(
                &book,
                &[Some(id(&items, "minecraft:coal")), None, None, None],
                2
            ),
            None
        );
    }

    #[test]
    fn tag_loops_end_and_unknown_tags_are_empty() {
        let items = items();
        let looped = r###"{"type":"minecraft:crafting_shapeless","ingredients":["#minecraft:loop_a"],"result":{"id":"minecraft:torch"}}"###;
        let unknown = r###"{"type":"minecraft:crafting_shapeless","ingredients":["#minecraft:nothing"],"result":{"id":"minecraft:torch"}}"###;
        let book = book(&[looped, unknown]);
        assert_eq!(book.len(), 1, "a tag with no items drops its recipe");
        assert_eq!(
            crafted(&book, &[Some(id(&items, "minecraft:coal"))], 1),
            Some((id(&items, "minecraft:torch"), 1))
        );
    }

    #[test]
    fn shaped_recipes_match_anywhere_in_the_grid() {
        let items = items();
        let book = book(&[TABLE]);
        let plank = Some(id(&items, "minecraft:oak_planks"));
        let table = Some((id(&items, "minecraft:crafting_table"), 1));
        assert_eq!(crafted(&book, &[plank, plank, plank, plank], 2), table);
        #[rustfmt::skip]
        let offset = [
            None, None, None,
            None, plank, plank,
            None, plank, plank,
        ];
        assert_eq!(crafted(&book, &offset, 3), table);
        #[rustfmt::skip]
        let spread = [
            plank, None, plank,
            plank, None, plank,
            None, None, None,
        ];
        assert_eq!(crafted(&book, &spread, 3), None);
        #[rustfmt::skip]
        let extra = [
            plank, plank, None,
            plank, plank, plank,
            None, None, None,
        ];
        assert_eq!(
            crafted(&book, &extra, 3),
            None,
            "a stray item breaks the match"
        );
    }

    #[test]
    fn shaped_recipes_match_mirrored() {
        let items = items();
        let book = book(&[TORCH, PICKAXE]);
        let coal = Some(id(&items, "minecraft:coal"));
        let stick = Some(id(&items, "minecraft:stick"));
        let plank = Some(id(&items, "minecraft:birch_planks"));
        assert_eq!(
            crafted(&book, &[coal, None, stick, None], 2),
            Some((id(&items, "minecraft:torch"), 4))
        );
        let asymmetric = r###"{"type":"minecraft:crafting_shaped","key":{"A":"minecraft:diamond","B":"minecraft:flint"},"pattern":["AB"," B"],"result":{"id":"minecraft:torch"}}"###;
        let book2 = RecipeBook::load(&items, &[asymmetric.as_bytes().to_vec()], &mut read_tag);
        let diamond = Some(id(&items, "minecraft:diamond"));
        let flint = Some(id(&items, "minecraft:flint"));
        let torch = Some((id(&items, "minecraft:torch"), 1));
        assert_eq!(crafted(&book2, &[diamond, flint, None, flint], 2), torch);
        assert_eq!(crafted(&book2, &[flint, diamond, flint, None], 2), torch);
        assert_eq!(crafted(&book2, &[flint, diamond, None, flint], 2), None);
        #[rustfmt::skip]
        let pickaxe = [
            plank, plank, plank,
            None, stick, None,
            None, stick, None,
        ];
        assert_eq!(
            crafted(&book, &pickaxe, 3),
            Some((id(&items, "minecraft:wooden_pickaxe"), 1))
        );
        assert_eq!(
            crafted(&book, &pickaxe[..4], 2),
            None,
            "too big for a 2x2 grid"
        );
    }

    #[test]
    fn a_pattern_needs_the_exact_size() {
        let items = items();
        let book = book(&[STICKS]);
        let plank = Some(id(&items, "minecraft:oak_planks"));
        let sticks = Some((id(&items, "minecraft:stick"), 4));
        assert_eq!(crafted(&book, &[plank, None, plank, None], 2), sticks);
        assert_eq!(crafted(&book, &[None, plank, None, plank], 2), sticks);
        assert_eq!(crafted(&book, &[plank, plank, None, None], 2), None);
        assert_eq!(crafted(&book, &[plank, None, None, None], 2), None);
        assert_eq!(crafted(&book, &[None, None, None, None], 2), None);
    }

    #[test]
    fn shapeless_recipes_ignore_the_order() {
        let items = items();
        let book = book(&[FLINT_AND_STEEL]);
        let coal = Some(id(&items, "minecraft:coal"));
        let flint = Some(id(&items, "minecraft:flint"));
        let result = Some((id(&items, "minecraft:flint_and_steel"), 1));
        assert_eq!(crafted(&book, &[coal, None, None, flint], 2), result);
        assert_eq!(crafted(&book, &[None, flint, coal, None], 2), result);
        assert_eq!(crafted(&book, &[coal, coal, None, None], 2), None);
        assert_eq!(crafted(&book, &[coal, flint, coal, None], 2), None);
        assert_eq!(crafted(&book, &[coal, None, None, None], 2), None);
    }

    #[test]
    fn alternatives_in_one_slot_are_all_accepted() {
        let items = items();
        let book = book(&[TORCH]);
        let stick = Some(id(&items, "minecraft:stick"));
        for fuel in ["minecraft:coal", "minecraft:charcoal"] {
            assert_eq!(
                crafted(&book, &[Some(id(&items, fuel)), stick], 1),
                Some((id(&items, "minecraft:torch"), 4)),
                "{fuel}"
            );
        }
    }

    #[test]
    fn special_and_broken_recipes_are_skipped() {
        let special = r#"{"type":"minecraft:crafting_special_firework_rocket","category":"misc"}"#;
        let smelting = r#"{"type":"minecraft:smelting","ingredient":"minecraft:oak_log","result":{"id":"minecraft:charcoal"}}"#;
        let unknown_item = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_log"],"result":{"id":"minecraft:bedrock_sword"}}"#;
        let missing_key = r###"{"type":"minecraft:crafting_shaped","key":{},"pattern":["#"],"result":{"id":"minecraft:torch"}}"###;
        let ragged = r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:coal"},"pattern":["##","#"],"result":{"id":"minecraft:torch"}}"###;
        let wide = r#####"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:coal"},"pattern":["####"],"result":{"id":"minecraft:torch"}}"#####;
        let blank = r#"{"type":"minecraft:crafting_shaped","key":{},"pattern":["  "],"result":{"id":"minecraft:torch"}}"#;
        let components = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:coal"],"result":{"id":"minecraft:torch","components":{"minecraft:custom_name":"x"}}}"#;
        let huge = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:coal"],"result":{"id":"minecraft:torch","count":500}}"#;
        let book = book(&[
            special,
            smelting,
            unknown_item,
            missing_key,
            ragged,
            wide,
            blank,
            huge,
            components,
            "not json",
            TABLE,
        ]);
        assert_eq!(book.len(), 1);
        assert!(!book.is_empty());
    }

    #[test]
    fn the_first_matching_recipe_wins_and_an_empty_book_matches_nothing() {
        let items = items();
        let plank = Some(id(&items, "minecraft:oak_planks"));
        let first = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:stick","count":2}}"#;
        let second = r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:torch"}}"#;
        let book = book(&[first, second]);
        assert_eq!(
            crafted(&book, &[plank], 1),
            Some((id(&items, "minecraft:stick"), 2))
        );
        assert_eq!(crafted(&RecipeBook::empty(), &[plank], 1), None);
        assert_eq!(crafted(&book, &[], 0), None);
    }

    #[test]
    fn smelting_recipes_map_one_input_to_a_result_and_a_cook_time() {
        let items = items();
        let log = id(&items, "minecraft:oak_log");
        let charcoal = id(&items, "minecraft:charcoal");
        let plain = r#"{"type":"minecraft:smelting","ingredient":"minecraft:oak_log","result":{"id":"minecraft:charcoal"}}"#;
        let quick = r###"{"type":"minecraft:smelting","cookingtime":100,"ingredient":"#minecraft:planks","result":{"id":"minecraft:coal","count":2}}"###;
        let blasting = r#"{"type":"minecraft:blasting","ingredient":"minecraft:flint","result":{"id":"minecraft:diamond"}}"#;
        let book = book(&[plain, quick, blasting]);
        assert_eq!(
            book.smelt(log),
            Some(Smelted {
                item_id: charcoal,
                count: 1,
                cook_ticks: 200
            })
        );
        assert_eq!(
            book.smelt(id(&items, "minecraft:birch_planks")),
            Some(Smelted {
                item_id: id(&items, "minecraft:coal"),
                count: 2,
                cook_ticks: 100
            })
        );
        assert_eq!(
            book.smelt(id(&items, "minecraft:flint")),
            None,
            "blast furnace only"
        );
        assert_eq!(book.smelt(id(&items, "minecraft:coal")), None);
        assert_eq!(book.len(), 0, "smelting recipes are not crafting recipes");
    }

    #[test]
    fn broken_smelting_recipes_are_skipped() {
        let items = items();
        let no_input = r#"{"type":"minecraft:smelting","result":{"id":"minecraft:charcoal"}}"#;
        let zero_time = r#"{"type":"minecraft:smelting","cookingtime":0,"ingredient":"minecraft:oak_log","result":{"id":"minecraft:charcoal"}}"#;
        let unknown = r#"{"type":"minecraft:smelting","ingredient":"minecraft:oak_log","result":{"id":"minecraft:nothing"}}"#;
        let book = book(&[no_input, zero_time, unknown]);
        assert_eq!(book.smelt(id(&items, "minecraft:oak_log")), None);
    }
}
