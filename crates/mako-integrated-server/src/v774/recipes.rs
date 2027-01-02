//! Crafting recipes read at runtime from the player's own game data: the
//! shaped, shapeless and transmute crafting recipes of the data pack and the
//! item tags their ingredients name. Four special recipes (decorated pot, repair, armor
//! dyeing, firework rocket) are in `special.rs`; the others (banners and so on) are not loaded. Nothing from the game data is stored in the repository.

use std::collections::HashMap;
use std::sync::Arc;

use mako_protocol::v774::containers::SlotDisplay;
use mako_protocol::v774::recipe_book::{
    CATEGORY_BLAST_FURNACE_BLOCKS, CATEGORY_BLAST_FURNACE_MISC, CATEGORY_CRAFTING_BUILDING,
    CATEGORY_CRAFTING_EQUIPMENT, CATEGORY_CRAFTING_MISC, CATEGORY_CRAFTING_REDSTONE,
    CATEGORY_FURNACE_BLOCKS, CATEGORY_FURNACE_FOOD, CATEGORY_FURNACE_MISC, CATEGORY_SMITHING,
    CATEGORY_SMOKER_FOOD, CATEGORY_STONECUTTER, RecipeBookEntry, RecipeDisplay,
};
use mako_protocol::v774::slot::{
    DataComponent, HolderSet, RegistryHolder, Slot, SuspiciousStewEffect,
};
use mako_world_v774::ItemRegistry;
use serde::Deserialize;

use super::furnace::Cooker;
use super::special::{self, Specials};

const RECIPE_SHAPED: &str = "minecraft:crafting_shaped";
const RECIPE_SHAPELESS: &str = "minecraft:crafting_shapeless";
const RECIPE_TRANSMUTE: &str = "minecraft:crafting_transmute";
const RECIPE_SMELTING: &str = "minecraft:smelting";
const RECIPE_BLASTING: &str = "minecraft:blasting";
const RECIPE_SMOKING: &str = "minecraft:smoking";
const RECIPE_STONECUTTING: &str = "minecraft:stonecutting";
const RECIPE_SMITHING: &str = "minecraft:smithing_transform";
const RECIPE_TRIM: &str = "minecraft:smithing_trim";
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
#[serde(untagged)]
enum RawPattern {
    /// The rows of a shaped recipe.
    Rows(Vec<String>),
    /// The trim pattern of a smithing recipe.
    Trim(String),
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
    pattern: Option<RawPattern>,
    #[serde(default)]
    key: HashMap<String, RawIngredient>,
    #[serde(default)]
    ingredients: Vec<RawIngredient>,
    input: Option<RawIngredient>,
    material: Option<RawIngredient>,
    ingredient: Option<RawIngredient>,
    template: Option<RawIngredient>,
    base: Option<RawIngredient>,
    addition: Option<RawIngredient>,
    cookingtime: Option<i32>,
    experience: Option<f32>,
    category: Option<String>,
    group: Option<String>,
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

/// The item ids that fit one ingredient slot, sorted, and how a recipe book
/// shows the slot.
#[derive(Debug, Clone, PartialEq)]
struct Ingredient(Arc<[i32]>, SlotDisplay);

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
    Transmute {
        input: Ingredient,
        material: Ingredient,
    },
    /// A furnace, blast furnace or smoker recipe: shown in their books, never crafted in a
    /// grid.
    Cooking(Ingredient),
    /// Template, base and addition of a smithing table, and the trim pattern if the base only gets
    /// a trim. Such a recipe has no result of its own.
    Smithing(Box<[Ingredient; 3]>, Option<String>),
}

impl Shape {
    fn requirements(&self) -> Vec<HolderSet> {
        match self {
            Self::Shaped { cells, .. } => cells.iter().flatten().map(requirement).collect(),
            Self::Shapeless(ingredients) => ingredients.iter().map(requirement).collect(),
            Self::Transmute { input, material } => vec![requirement(input), requirement(material)],
            Self::Cooking(ingredient) => vec![requirement(ingredient)],
            Self::Smithing(inputs, _) => inputs.iter().map(requirement).collect(),
        }
    }
}

#[derive(Debug, Clone)]
struct Recipe {
    /// `minecraft:stick`; empty when the book was loaded without names.
    name: String,
    /// What unlocks it (its advancement); empty without advancement data.
    triggers: Vec<Trigger>,
    shape: Shape,
    item_id: i32,
    count: i32,
    added: Vec<DataComponent>,
    entry: RecipeBookEntry,
}

/// Where a recipe puts its ingredients in the crafting grid: `width` by
/// `height` cells, row-major; `None` cells stay empty.
pub struct GridFill<'a> {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<Option<&'a [i32]>>,
    /// Shapeless recipes take the first free cells in any order.
    pub shapeless: bool,
}

impl GridFill<'_> {
    pub fn fits(&self, grid_width: usize) -> bool {
        if self.shapeless {
            self.cells.len() <= grid_width * grid_width
        } else {
            self.width <= grid_width && self.height <= grid_width
        }
    }

    /// The grid cell (row-major, `grid_width` per row) of ingredient `index`.
    pub fn cell(&self, index: usize, grid_width: usize) -> usize {
        if self.shapeless {
            index
        } else {
            // A recipe smaller than the grid sits in the middle, rounded towards the
            // top left (real server: a 1 wide recipe in the middle column, a 3x1 in the
            // middle row, a 2 wide one at the left; oracle scenarios b02 and p02).
            let row = (grid_width - self.height) / 2 + index / self.width;
            let col = (grid_width - self.width) / 2 + index % self.width;
            row * grid_width + col
        }
    }
}

/// What a matching recipe makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Crafted {
    pub item_id: i32,
    pub count: i32,
    /// Components the recipe's result carries (the suspicious stew's effects).
    pub added: Vec<DataComponent>,
    /// Grid cell (row-major) whose item components the result keeps.
    pub components_from: Option<usize>,
    /// The book index of the recipe, for awarding it when the result is taken.
    pub recipe: usize,
}

/// What a smithing recipe makes of the base.
pub(super) enum Smithed<'a> {
    /// Another item, with the components of this stack on top of the base's.
    Item(Slot),
    /// The same piece with a trim of this pattern.
    Trim(&'a str),
}

/// What a stonecutter makes of one item.
#[derive(Debug, Clone)]
pub(super) struct Cut {
    /// The book index of the recipe.
    pub recipe: usize,
    inputs: Ingredient,
    pub result: Slot,
}

impl Cut {
    /// The items it is made of, sorted.
    pub fn inputs(&self) -> &[i32] {
        &self.inputs.0
    }
}

/// One way to unlock a recipe, from the criteria of its advancement
/// (`data/minecraft/advancement/recipes/..`; real files, oracle run 50585581486).
#[derive(Debug, Clone)]
enum Trigger {
    /// `minecraft:tick`: right away (the crafting table).
    Tick,
    /// `minecraft:enter_block` water (boats).
    Water,
    /// `minecraft:inventory_changed` with an item or tag.
    Items(Arc<[i32]>),
    /// `inventory_changed` with `slots.occupied.min` (the chest: ten slots in use).
    Occupied(usize),
}

/// What happened that can unlock recipes.
#[derive(Debug, Clone, Copy)]
pub enum UnlockEvent<'a> {
    Tick,
    Water,
    /// The item id of every occupied slot of the player's inventory.
    Inventory(&'a [i32]),
}

#[derive(Deserialize)]
struct RawAdvancement {
    #[serde(default)]
    criteria: HashMap<String, RawCriterion>,
    #[serde(default)]
    requirements: Vec<Vec<String>>,
    rewards: Option<RawRewards>,
}

#[derive(Deserialize)]
struct RawRewards {
    #[serde(default)]
    recipes: Vec<String>,
}

#[derive(Deserialize)]
struct RawCriterion {
    trigger: String,
    conditions: Option<RawConditions>,
}

#[derive(Deserialize)]
struct RawConditions {
    #[serde(default)]
    items: Vec<RawItemPredicate>,
    slots: Option<RawSlots>,
}

#[derive(Deserialize)]
struct RawSlots {
    occupied: Option<RawRange>,
}

#[derive(Deserialize)]
struct RawRange {
    min: Option<usize>,
}

#[derive(Deserialize)]
struct RawItemPredicate {
    items: Option<RawIngredient>,
}

#[derive(Debug, Clone, Default)]
pub struct RecipeBook {
    recipes: Vec<Recipe>,
    /// The first recipe of each name.
    by_name: HashMap<String, usize>,
    /// By the names of the recipes, the order in which the real server lists them.
    cuts: Vec<Cut>,
    specials: Specials,
}

struct Resolver<'a> {
    items: &'a ItemRegistry,
    station: SlotDisplay,
    groups: HashMap<String, i32>,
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
        if ids.is_empty() {
            return None;
        }
        Some(Ingredient(ids.into(), self.display(raw)))
    }

    fn display(&self, raw: &RawIngredient) -> SlotDisplay {
        let one = |name: &str| match name.strip_prefix('#') {
            Some(tag) => Some(SlotDisplay::Tag(tag.to_string())),
            None => self
                .items
                .index(name)
                .map(|id| SlotDisplay::Item(i32::from(id))),
        };
        match raw {
            RawIngredient::One(name) => one(name).unwrap_or(SlotDisplay::Empty),
            RawIngredient::Many(names) => {
                SlotDisplay::Composite(names.iter().filter_map(|name| one(name)).collect())
            }
        }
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

    fn smithing(&mut self, raw: RawRecipe) -> Option<Recipe> {
        let inputs = [raw.template?, raw.base?, raw.addition?];
        let [template, base, addition] = inputs.each_ref().map(|input| self.ingredient(input));
        let inputs = [template?, base?, addition?];
        // One item comes as a list of one, a tag as it is (`1.21.11-menu-results/m3_full_template`).
        let shown = inputs.each_ref().map(|input| match &input.1 {
            SlotDisplay::Item(_) => SlotDisplay::Composite(vec![input.1.clone()]),
            other => other.clone(),
        });
        let (pattern, result) = match (raw.kind.as_str(), raw.pattern, raw.result) {
            (RECIPE_TRIM, Some(RawPattern::Trim(pattern)), _) => (Some(pattern), Slot::empty()),
            (RECIPE_SMITHING, _, Some(result)) => {
                let added = match &result.components {
                    None => Vec::new(),
                    Some(components) => stew_components(components)?,
                };
                let result = Slot {
                    count: 1,
                    item_id: i32::from(self.items.index(&result.id)?),
                    added,
                    removed: Vec::new(),
                };
                (None, result)
            }
            _ => return None,
        };
        let shape = Shape::Smithing(Box::new(inputs), pattern);
        let requirements = shape.requirements();
        let [template, base, addition] = shown;
        let display = RecipeDisplay::Smithing {
            result: if result.is_empty() {
                SlotDisplay::SmithingTrim {
                    base: Box::new(base.clone()),
                    material: Box::new(addition.clone()),
                    // The number is only known where the registries are (`smithing.rs`).
                    pattern: RegistryHolder::Registry(0),
                }
            } else {
                SlotDisplay::ItemStack(result.clone())
            },
            template,
            base,
            addition,
            station: self
                .items
                .index("minecraft:smithing_table")
                .map_or(SlotDisplay::Empty, |id| SlotDisplay::Item(i32::from(id))),
        };
        Some(Recipe {
            name: String::new(),
            triggers: Vec::new(),
            shape,
            item_id: result.item_id,
            count: result.count,
            added: result.added,
            entry: RecipeBookEntry {
                display_id: 0,
                display,
                group: None,
                category: CATEGORY_SMITHING,
                requirements: Some(requirements),
                flags: 0,
            },
        })
    }

    fn recipe(&mut self, raw: RawRecipe) -> Option<Recipe> {
        if matches!(raw.kind.as_str(), RECIPE_SMITHING | RECIPE_TRIM) {
            return self.smithing(raw);
        }
        let result = raw.result?;
        if !(1..=MAX_RESULT_COUNT).contains(&result.count) {
            return None;
        }
        let added = match &result.components {
            None => Vec::new(),
            Some(components) => stew_components(components)?,
        };
        let item_id = i32::from(self.items.index(&result.id)?);
        let shape = match raw.kind.as_str() {
            RECIPE_SHAPED => match &raw.pattern {
                Some(RawPattern::Rows(rows)) => self.shaped(rows, &raw.key)?,
                _ => return None,
            },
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
            RECIPE_TRANSMUTE => Shape::Transmute {
                input: self.ingredient(raw.input.as_ref()?)?,
                material: self.ingredient(raw.material.as_ref()?)?,
            },
            RECIPE_SMELTING | RECIPE_BLASTING | RECIPE_SMOKING | RECIPE_STONECUTTING => {
                Shape::Cooking(self.ingredient(raw.ingredient.as_ref()?)?)
            }
            _ => return None,
        };
        let result_display = SlotDisplay::ItemStack(Slot {
            count: result.count,
            item_id,
            added: added.clone(),
            removed: Vec::new(),
        });
        let display = match &shape {
            Shape::Shaped {
                width,
                height,
                cells,
            } => RecipeDisplay::Shaped {
                width: *width as i32,
                height: *height as i32,
                ingredients: cells
                    .iter()
                    .map(|cell| cell.as_ref().map_or(SlotDisplay::Empty, |i| i.1.clone()))
                    .collect(),
                result: result_display,
                station: self.station.clone(),
            },
            Shape::Shapeless(ingredients) => RecipeDisplay::Shapeless {
                ingredients: ingredients.iter().map(|i| i.1.clone()).collect(),
                result: result_display,
                station: self.station.clone(),
            },
            Shape::Transmute { input, material } => RecipeDisplay::Shapeless {
                ingredients: vec![input.1.clone(), material.1.clone()],
                result: result_display,
                station: self.station.clone(),
            },
            Shape::Cooking(ingredient) if raw.kind == RECIPE_STONECUTTING => {
                RecipeDisplay::Stonecutter {
                    // A composite of one, as in the real packets (cobblestone slab).
                    ingredient: match &ingredient.1 {
                        SlotDisplay::Composite(_) => ingredient.1.clone(),
                        single => SlotDisplay::Composite(vec![single.clone()]),
                    },
                    result: result_display,
                    station: self
                        .items
                        .index("minecraft:stonecutter")
                        .map_or(SlotDisplay::Empty, |id| SlotDisplay::Item(i32::from(id))),
                }
            }
            Shape::Smithing(..) => return None,
            Shape::Cooking(ingredient) => {
                let (station, default_time) = match raw.kind.as_str() {
                    RECIPE_BLASTING => ("minecraft:blast_furnace", 100),
                    RECIPE_SMOKING => ("minecraft:smoker", 100),
                    _ => ("minecraft:furnace", 200),
                };
                RecipeDisplay::Furnace {
                    // The real packet lists even one item as a composite of one (the
                    // oracle's furnace entries, `recipe-book-furnaces-1211.hex`).
                    ingredient: match &ingredient.1 {
                        SlotDisplay::Composite(_) => ingredient.1.clone(),
                        single => SlotDisplay::Composite(vec![single.clone()]),
                    },
                    fuel: SlotDisplay::AnyFuel,
                    result: result_display,
                    station: self
                        .items
                        .index(station)
                        .map_or(SlotDisplay::Empty, |id| SlotDisplay::Item(i32::from(id))),
                    duration: raw.cookingtime.unwrap_or(default_time).clamp(1, 1_000_000),
                    experience: raw.experience.filter(|xp| xp.is_finite()).unwrap_or(0.0),
                }
            }
        };
        let requirements = shape.requirements();
        let group = raw.group.filter(|group| !group.is_empty()).map(|group| {
            let next = self.groups.len() as i32;
            *self.groups.entry(group).or_insert(next)
        });
        Some(Recipe {
            name: String::new(),
            triggers: Vec::new(),
            shape,
            item_id,
            count: result.count,
            added,
            entry: RecipeBookEntry {
                display_id: 0,
                display,
                group,
                category: match raw.kind.as_str() {
                    RECIPE_SMELTING => match raw.category.as_deref() {
                        Some("food") => CATEGORY_FURNACE_FOOD,
                        Some("blocks") => CATEGORY_FURNACE_BLOCKS,
                        _ => CATEGORY_FURNACE_MISC,
                    },
                    RECIPE_BLASTING => match raw.category.as_deref() {
                        Some("blocks") => CATEGORY_BLAST_FURNACE_BLOCKS,
                        _ => CATEGORY_BLAST_FURNACE_MISC,
                    },
                    RECIPE_SMOKING => CATEGORY_SMOKER_FOOD,
                    RECIPE_STONECUTTING => CATEGORY_STONECUTTER,
                    _ => category_of(raw.category.as_deref()),
                },
                requirements: Some(requirements),
                flags: 0,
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

/// Mob effect network ids of the effects the suspicious stew recipes use (Wiki: Effect, ID table).
const STEW_EFFECTS: [(&str, i32); 10] = [
    ("minecraft:jump_boost", 7),
    ("minecraft:nausea", 8),
    ("minecraft:regeneration", 9),
    ("minecraft:fire_resistance", 11),
    ("minecraft:blindness", 14),
    ("minecraft:night_vision", 15),
    ("minecraft:weakness", 17),
    ("minecraft:poison", 18),
    ("minecraft:wither", 19),
    ("minecraft:saturation", 22),
];

/// The result components of the data pack's suspicious stew recipes; any other
/// component makes the recipe unsupported.
fn stew_components(components: &serde_json::Value) -> Option<Vec<DataComponent>> {
    let object = components.as_object()?;
    if object.len() != 1 {
        return None;
    }
    let effects = object
        .get("minecraft:suspicious_stew_effects")?
        .as_array()?;
    let effects = effects
        .iter()
        .map(|effect| {
            let name = effect.get("id")?.as_str()?;
            Some(SuspiciousStewEffect {
                effect_id: STEW_EFFECTS.iter().find(|(n, _)| *n == name)?.1,
                duration: i32::try_from(effect.get("duration")?.as_i64()?).ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(vec![DataComponent::SuspiciousStewEffects(effects)])
}

fn requirement(ingredient: &Ingredient) -> HolderSet {
    HolderSet::Ids(ingredient.0.to_vec())
}

fn category_of(name: Option<&str>) -> i32 {
    match name {
        Some("building") => CATEGORY_CRAFTING_BUILDING,
        Some("redstone") => CATEGORY_CRAFTING_REDSTONE,
        Some("equipment") => CATEGORY_CRAFTING_EQUIPMENT,
        _ => CATEGORY_CRAFTING_MISC,
    }
}

impl Recipe {
    fn result(&self) -> Slot {
        Slot {
            count: self.count,
            item_id: self.item_id,
            added: self.added.clone(),
            removed: Vec::new(),
        }
    }

    fn placement(&self) -> GridFill<'_> {
        match &self.shape {
            Shape::Shaped {
                width,
                height,
                cells,
            } => GridFill {
                width: *width,
                height: *height,
                cells: cells
                    .iter()
                    .map(|cell| cell.as_ref().map(|i| &*i.0))
                    .collect(),
                shapeless: false,
            },
            Shape::Shapeless(ingredients) => GridFill {
                width: ingredients.len(),
                height: 1,
                cells: ingredients.iter().map(|i| Some(&*i.0)).collect(),
                shapeless: true,
            },
            Shape::Transmute { input, material } => GridFill {
                width: 2,
                height: 1,
                cells: vec![Some(&*input.0), Some(&*material.0)],
                shapeless: true,
            },
            Shape::Cooking(_) | Shape::Smithing(..) => GridFill {
                width: 1,
                height: 1,
                cells: Vec::new(),
                shapeless: true,
            },
        }
    }

    /// `Some(source)` when the grid fits; `source` is the cell whose
    /// components the result keeps.
    fn fit(&self, grid: &Grid<'_>) -> Option<Option<usize>> {
        if let Shape::Transmute { input, material } = &self.shape {
            return self.transmute(input, material, grid.cells).map(Some);
        }
        self.matches(grid).then_some(None)
    }

    fn transmute(
        &self,
        input: &Ingredient,
        material: &Ingredient,
        cells: &[Option<i32>],
    ) -> Option<usize> {
        let mut present = cells
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| cell.map(|id| (index, id)));
        let (a, b) = (present.next()?, present.next()?);
        if present.next().is_some() {
            return None;
        }
        [(a, b), (b, a)]
            .into_iter()
            .find(|((_, first), (_, second))| {
                *first != self.item_id && input.accepts(*first) && material.accepts(*second)
            })
            .map(|((index, _), _)| index)
    }

    fn matches(&self, grid: &Grid<'_>) -> bool {
        let Grid {
            cells,
            width,
            ref area,
            ref present,
        } = *grid;
        let Some(area) = area else {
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
                present.len() == ingredients.len() && assign(ingredients, present, 0, 0)
            }
            Shape::Transmute { .. } | Shape::Cooking(_) | Shape::Smithing(..) => false,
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

/// A crafting grid with what every recipe asks of it, worked out once.
struct Grid<'a> {
    cells: &'a [Option<i32>],
    width: usize,
    area: Option<Area>,
    present: Vec<i32>,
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

pub struct Cooked {
    pub result: Slot,
    pub ticks: i32,
    pub experience: f32,
}

fn cooks(cooker: Cooker, category: i32) -> bool {
    let categories: &[i32] = match cooker {
        Cooker::Furnace => &[
            CATEGORY_FURNACE_FOOD,
            CATEGORY_FURNACE_BLOCKS,
            CATEGORY_FURNACE_MISC,
        ],
        Cooker::BlastFurnace => &[CATEGORY_BLAST_FURNACE_BLOCKS, CATEGORY_BLAST_FURNACE_MISC],
        Cooker::Smoker => &[CATEGORY_SMOKER_FOOD],
    };
    categories.contains(&category)
}

impl RecipeBook {
    pub(super) fn cooked(&self, cooker: Cooker, input: i32) -> Option<Cooked> {
        self.recipes.iter().find_map(|recipe| {
            let Shape::Cooking(ingredient) = &recipe.shape else {
                return None;
            };
            let RecipeDisplay::Furnace {
                duration,
                experience,
                ..
            } = &recipe.entry.display
            else {
                return None;
            };
            (cooks(cooker, recipe.entry.category) && ingredient.accepts(input)).then(|| Cooked {
                result: recipe.result(),
                ticks: *duration,
                experience: *experience,
            })
        })
    }

    pub(super) fn cooking_placement(
        &self,
        cooker: Cooker,
        display_id: i32,
    ) -> Option<(&[i32], &RecipeDisplay)> {
        let recipe = self.recipes.get(usize::try_from(display_id).ok()?)?;
        match &recipe.shape {
            Shape::Cooking(ingredient) if cooks(cooker, recipe.entry.category) => {
                Some((&ingredient.0, &recipe.entry.display))
            }
            _ => None,
        }
    }

    pub(super) fn cooking_inputs(&self, cooker: Cooker) -> Vec<i32> {
        let mut inputs: Vec<i32> = self
            .recipes
            .iter()
            .filter(|recipe| cooks(cooker, recipe.entry.category))
            .filter_map(|recipe| match &recipe.shape {
                Shape::Cooking(ingredient) => Some(ingredient.0.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        inputs.sort_unstable();
        inputs.dedup();
        inputs
    }

    /// Everything a stonecutter cuts, in the order of its buttons.
    pub(super) fn cuts(&self) -> &[Cut] {
        &self.cuts
    }

    /// The cuts of one item. Button n of the stonecutter is the nth.
    pub(super) fn cuts_of(&self, item_id: i32) -> impl Iterator<Item = &Cut> {
        let cuts = self.cuts.iter();
        cuts.filter(move |cut| cut.inputs.accepts(item_id))
    }

    /// The smithing recipe for these three items by its book index, and what it makes.
    pub(super) fn smithed(&self, inputs: [i32; 3]) -> Option<(usize, Smithed<'_>)> {
        let mut recipes = self.recipes.iter().enumerate();
        recipes.find_map(|(index, recipe)| {
            let Shape::Smithing(accepted, pattern) = &recipe.shape else {
                return None;
            };
            let fits = accepted.iter().zip(inputs).all(|(one, id)| one.accepts(id));
            fits.then(|| {
                let made = match pattern {
                    Some(pattern) => Smithed::Trim(pattern),
                    None => Smithed::Item(recipe.result()),
                };
                (index, made)
            })
        })
    }

    /// The items a smithing table takes as template, base and addition, sorted.
    pub(super) fn smithing_inputs(&self) -> [Vec<i32>; 3] {
        let mut inputs: [Vec<i32>; 3] = Default::default();
        for recipe in &self.recipes {
            if let Shape::Smithing(accepted, _) = &recipe.shape {
                for (all, one) in inputs.iter_mut().zip(accepted.iter()) {
                    all.extend_from_slice(&one.0);
                }
            }
        }
        for all in &mut inputs {
            all.sort_unstable();
            all.dedup();
        }
        inputs
    }

    /// The trim pattern of the recipe at `index`.
    pub(super) fn pattern_of(&self, index: usize) -> Option<&str> {
        match &self.recipes.get(index)?.shape {
            Shape::Smithing(_, pattern) => pattern.as_deref(),
            _ => None,
        }
    }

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
        let named: Vec<(String, Vec<u8>)> = recipe_files
            .iter()
            .map(|bytes| (String::new(), bytes.clone()))
            .collect();
        Self::load_with_unlocks(items, &named, &[], read_tag)
    }

    /// Like `load`, with the recipe names (`minecraft:stick`) and the recipe advancement
    /// files, which say when each recipe unlocks.
    pub fn load_with_unlocks(
        items: &ItemRegistry,
        recipe_files: &[(String, Vec<u8>)],
        advancements: &[Vec<u8>],
        read_tag: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Self {
        let station = items
            .index("minecraft:crafting_table")
            .map_or(SlotDisplay::Empty, |id| SlotDisplay::Item(i32::from(id)));
        let mut resolver = Resolver {
            items,
            station,
            groups: HashMap::new(),
            read_tag,
            tags: HashMap::new(),
        };
        let kinds: Vec<String> = recipe_files
            .iter()
            .filter_map(|(_, bytes)| serde_json::from_slice::<RawRecipe>(bytes).ok())
            .map(|raw| raw.kind)
            .filter(|kind| special::is_special(kind))
            .collect();
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        let dyeable = resolver.tag("minecraft:dyeable", 0);
        let pot_items = resolver.tag("minecraft:decorated_pot_ingredients", 0);
        let specials = Specials::new(items, &kinds, dyeable, pot_items);
        let mut recipes: Vec<Recipe> = recipe_files
            .iter()
            .filter_map(|(name, bytes)| {
                serde_json::from_slice::<RawRecipe>(bytes)
                    .ok()
                    .map(|raw| (name, raw))
            })
            .filter(|(_, raw)| {
                [
                    RECIPE_SHAPED,
                    RECIPE_SHAPELESS,
                    RECIPE_TRANSMUTE,
                    RECIPE_SMELTING,
                    RECIPE_BLASTING,
                    RECIPE_SMOKING,
                    RECIPE_STONECUTTING,
                    RECIPE_SMITHING,
                    RECIPE_TRIM,
                ]
                .contains(&raw.kind.as_str())
            })
            .filter_map(|(name, raw)| {
                let mut recipe = resolver.recipe(raw)?;
                recipe.name = name.clone();
                Some(recipe)
            })
            .collect();
        let mut by_name = HashMap::with_capacity(recipes.len());
        for (index, recipe) in recipes.iter().enumerate() {
            by_name.entry(recipe.name.clone()).or_insert(index);
        }
        for bytes in advancements {
            let Ok(advancement) = serde_json::from_slice::<RawAdvancement>(bytes) else {
                continue;
            };
            let Some(name) = advancement
                .rewards
                .and_then(|rewards| rewards.recipes.into_iter().next())
            else {
                continue;
            };
            let mut triggers = Vec::new();
            for group in &advancement.requirements {
                for key in group {
                    let Some(criterion) = advancement.criteria.get(key) else {
                        continue;
                    };
                    match criterion.trigger.as_str() {
                        "minecraft:tick" => triggers.push(Trigger::Tick),
                        "minecraft:enter_block" => triggers.push(Trigger::Water),
                        "minecraft:inventory_changed" => {
                            if let Some(min) = criterion
                                .conditions
                                .as_ref()
                                .and_then(|c| c.slots.as_ref())
                                .and_then(|s| s.occupied.as_ref())
                                .and_then(|r| r.min)
                            {
                                triggers.push(Trigger::Occupied(min));
                                continue;
                            }
                            let predicate = criterion
                                .conditions
                                .as_ref()
                                .and_then(|c| c.items.first())
                                .and_then(|p| p.items.as_ref());
                            let names: Vec<&String> = match predicate {
                                Some(RawIngredient::One(one)) => vec![one],
                                Some(RawIngredient::Many(many)) => many.iter().collect(),
                                None => continue,
                            };
                            let mut ids: Vec<i32> = Vec::new();
                            for entry in names {
                                if let Some(tag) = entry.strip_prefix('#') {
                                    ids.extend(resolver.tag(tag, 0).iter());
                                } else if let Some(id) = items.index(entry) {
                                    ids.push(i32::from(id));
                                }
                            }
                            ids.sort_unstable();
                            ids.dedup();
                            if !ids.is_empty() {
                                triggers.push(Trigger::Items(ids.into()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(recipe) = by_name.get(&name).and_then(|&index| recipes.get_mut(index)) {
                recipe.triggers = triggers;
            }
        }
        for (index, recipe) in recipes.iter_mut().enumerate() {
            recipe.entry.display_id = index as i32;
        }
        let mut cuts: Vec<Cut> = recipes
            .iter()
            .enumerate()
            .filter(|(_, recipe)| recipe.entry.category == CATEGORY_STONECUTTER)
            .filter_map(|(index, recipe)| match &recipe.shape {
                Shape::Cooking(inputs) => Some(Cut {
                    recipe: index,
                    inputs: inputs.clone(),
                    result: recipe.result(),
                }),
                _ => None,
            })
            .collect();
        cuts.sort_by(|a, b| recipes[a.recipe].name.cmp(&recipes[b.recipe].name));
        Self {
            recipes,
            by_name,
            cuts,
            specials,
        }
    }

    /// Whether the book knows when recipes unlock; without it every recipe starts unlocked.
    pub fn has_unlock_rules(&self) -> bool {
        self.recipes.iter().any(|r| !r.triggers.is_empty())
    }

    /// The book index of a recipe by name (`minecraft:stick`).
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// The name of the recipe at `index`.
    pub fn name_of(&self, index: usize) -> Option<&str> {
        self.recipes.get(index).map(|r| r.name.as_str())
    }

    /// The still locked recipes (`unlocked[i]` false) that `event` unlocks, in book order.
    pub fn unlocked_by(&self, unlocked: &[bool], event: UnlockEvent<'_>) -> Vec<usize> {
        let mut out = Vec::new();
        for (index, recipe) in self.recipes.iter().enumerate() {
            if unlocked.get(index).copied().unwrap_or(true) {
                continue;
            }
            let hit = recipe
                .triggers
                .iter()
                .any(|trigger| match (trigger, event) {
                    (Trigger::Tick, UnlockEvent::Tick) | (Trigger::Water, UnlockEvent::Water) => {
                        true
                    }
                    (Trigger::Occupied(min), UnlockEvent::Inventory(have)) => have.len() >= *min,
                    (Trigger::Items(ids), UnlockEvent::Inventory(have)) => {
                        have.iter().any(|id| ids.binary_search(id).is_ok())
                    }
                    _ => false,
                });
            if hit {
                out.push(index);
            }
        }
        out
    }

    /// The entries of the unlocked recipes (`unlocked[i]`), with `flags` on each.
    pub fn entries_of(&self, unlocked: &[bool], flags: u8) -> Vec<RecipeBookEntry> {
        self.recipes
            .iter()
            .enumerate()
            .filter(|(index, _)| unlocked.get(*index).copied().unwrap_or(true))
            .map(|(_, recipe)| RecipeBookEntry {
                flags,
                ..recipe.entry.clone()
            })
            .collect()
    }

    /// One recipe as a book entry with `flags`.
    pub fn entry(&self, index: usize, flags: u8) -> Option<RecipeBookEntry> {
        self.recipes.get(index).map(|recipe| RecipeBookEntry {
            flags,
            ..recipe.entry.clone()
        })
    }

    pub fn len(&self) -> usize {
        self.recipes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }

    /// Every recipe as a recipe book entry, with `flags` on each.
    pub fn entries(&self, flags: u8) -> Vec<RecipeBookEntry> {
        self.recipes
            .iter()
            .map(|recipe| RecipeBookEntry {
                flags,
                ..recipe.entry.clone()
            })
            .collect()
    }

    /// The recipe the book showed under `display_id`.
    pub fn placement(&self, display_id: i32) -> Option<(GridFill<'_>, &RecipeDisplay)> {
        let recipe = self.recipes.get(usize::try_from(display_id).ok()?)?;
        if matches!(recipe.shape, Shape::Cooking(_) | Shape::Smithing(..)) {
            return None;
        }
        Some((recipe.placement(), &recipe.entry.display))
    }

    /// The result of a special recipe (pot, repair, dye, rocket) for these grid stacks.
    /// The grid cell a copy recipe gives back (index in the grid, not the menu).
    pub fn special_kept(&self, grid: &[&Slot], width: usize) -> Option<usize> {
        self.specials.kept(grid, width)
    }

    pub fn find_special(&self, grid: &[&Slot], width: usize) -> Option<Slot> {
        self.specials.craft(grid, width)
    }

    /// The first recipe that fits the grid (row-major, `width` cells per
    /// row). Shaped recipes match anywhere in the grid and mirrored.
    pub fn find(&self, cells: &[Option<i32>], width: usize) -> Option<Crafted> {
        let grid = Grid {
            cells,
            width,
            area: Area::of(cells, width),
            present: cells.iter().flatten().copied().collect(),
        };
        if grid.present.is_empty() {
            return None;
        }
        self.recipes.iter().find_map(|recipe| {
            recipe.fit(&grid).map(|components_from| Crafted {
                recipe: recipe.entry.display_id as usize,
                item_id: recipe.item_id,
                count: recipe.count,
                added: recipe.added.clone(),
                components_from,
            })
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
    fn a_boat_unlocks_when_the_player_enters_water() {
        let items = items();
        let named = vec![(
            "minecraft:torch".to_string(),
            br###"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:coal"],"result":{"id":"minecraft:torch"}}"###.to_vec(),
        )];
        let advancement = br#"{"criteria":{"in_water":{"trigger":"minecraft:enter_block","conditions":{"block":"minecraft:water"}},"has_the_recipe":{"trigger":"minecraft:recipe_unlocked","conditions":{"recipe":"minecraft:torch"}}},"requirements":[["has_the_recipe","in_water"]],"rewards":{"recipes":["minecraft:torch"]}}"#.to_vec();
        let book = RecipeBook::load_with_unlocks(&items, &named, &[advancement], &mut |_| None);
        assert!(book.unlocked_by(&[false], UnlockEvent::Tick).is_empty());
        assert!(
            book.unlocked_by(&[false], UnlockEvent::Inventory(&[1, 2]))
                .is_empty()
        );
        assert_eq!(book.unlocked_by(&[false], UnlockEvent::Water), vec![0]);
        assert!(book.unlocked_by(&[true], UnlockEvent::Water).is_empty());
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
    fn smelting_recipes_fill_the_furnace_books_only() {
        let smelting = r#"{"type":"minecraft:smelting","category":"misc","ingredient":"minecraft:oak_log","experience":0.15,"cookingtime":150,"result":{"id":"minecraft:charcoal"}}"#;
        let blasting = r#"{"type":"minecraft:blasting","category":"blocks","ingredient":["minecraft:coal"],"result":{"id":"minecraft:charcoal"}}"#;
        let smoking = r#"{"type":"minecraft:smoking","ingredient":"minecraft:birch_log","result":{"id":"minecraft:charcoal"}}"#;
        let book = book(&[TABLE, smelting, blasting, smoking]);
        let entries = book.entries(0);
        let cats: Vec<i32> = entries.iter().map(|e| e.category).collect();
        assert_eq!(cats, [3, 6, 7, 9]);
        match &entries[1].display {
            RecipeDisplay::Furnace {
                duration,
                experience,
                ingredient,
                fuel,
                ..
            } => {
                assert_eq!((*duration, *experience), (150, 0.15));
                assert!(matches!(ingredient, SlotDisplay::Composite(v) if v.len() == 1));
                assert_eq!(*fuel, SlotDisplay::AnyFuel);
            }
            other => panic!("not a furnace display: {other:?}"),
        }
        assert!(matches!(
            entries[2].display,
            RecipeDisplay::Furnace { duration: 100, .. }
        ));
        // They never craft in a grid and never place into one.
        let log = Some(id(&items(), "minecraft:oak_log"));
        assert_eq!(crafted(&book, &[log], 1), None);
        assert!(book.placement(1).is_none());
        assert!(book.placement(0).is_some());
    }

    #[test]
    fn special_and_broken_recipes_are_skipped() {
        let special = r#"{"type":"minecraft:crafting_special_firework_rocket","category":"misc"}"#;
        let smelting = r#"{"type":"minecraft:smithing_transform","ingredient":"minecraft:oak_log","result":{"id":"minecraft:charcoal"}}"#;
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
    fn transmute_recipes_take_the_input_and_the_material_in_any_cell() {
        let items = items();
        let transmute = r#"{"type":"minecraft:crafting_transmute","input":"minecraft:oak_log","material":"minecraft:coal","result":{"id":"minecraft:charcoal"}}"#;
        let book = book(&[transmute]);
        let log = Some(id(&items, "minecraft:oak_log"));
        let coal = Some(id(&items, "minecraft:coal"));
        let found = |cells: &[Option<i32>]| book.find(cells, 2).map(|c| c.components_from);
        assert_eq!(found(&[log, coal, None, None]), Some(Some(0)));
        assert_eq!(found(&[None, coal, log, None]), Some(Some(2)));
        assert_eq!(found(&[log, log, None, None]), None);
        assert_eq!(found(&[log, coal, coal, None]), None);
        assert_eq!(found(&[log, None, None, None]), None);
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
}
