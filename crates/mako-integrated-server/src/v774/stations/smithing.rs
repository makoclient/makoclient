//! The smithing table: upgrades a piece or trims it.

use mako_protocol::v774::containers::SlotDisplay;
use mako_protocol::v774::recipe_book::{RecipeBookEntry, RecipeDisplay};
use mako_protocol::v774::slot::{ArmorTrim, DataComponent, RegistryHolder, Slot};
use mako_world_v774::MenuKind;

use super::{Bench, Station, Taken};
use crate::v774::items::Rng;
use crate::v774::recipes::Smithed;
use crate::v774::session::ServerConfig;

const INPUTS: usize = 3;
const RESULT: usize = 3;
/// Among the window's numbers: 1 while the client crosses out the arrow.
const CROSSED_OUT: usize = 0;
/// The level event of a taken result (`tools/server-probe/stations.py`, scene `smith`).
const SMITHED: i32 = 1044;
const TRIM_PATTERN: &str = "minecraft:trim_pattern";
const TRIM_MATERIAL: &str = "minecraft:trim_material";
/// The component of an item that is a material for trims.
const PROVIDES_MATERIAL: &str = "minecraft:provides_trim_material";

#[derive(Debug)]
pub(super) struct Smithing;

/// The number under which clients know an entry of a registry that the host sent them.
fn number(config: &ServerConfig, registry: &str, name: &str) -> Option<i32> {
    let registries = &config.data.as_ref()?.registries;
    let registry = registries.iter().find(|known| known.id == registry)?;
    let index = registry.entries.iter().position(|entry| entry.id == name)?;
    i32::try_from(index).ok()
}

fn trim(config: &ServerConfig, pattern: &str, addition: &Slot) -> Option<DataComponent> {
    let addition = config.items.item(u16::try_from(addition.item_id).ok()?)?;
    let material = addition.components.get(PROVIDES_MATERIAL)?.as_str()?;
    Some(DataComponent::Trim(Box::new(ArmorTrim {
        material: RegistryHolder::Registry(number(config, TRIM_MATERIAL, material)?),
        pattern: RegistryHolder::Registry(number(config, TRIM_PATTERN, pattern)?),
    })))
}

/// The recipe for what lies at the table, and the piece it makes: the base with everything it had,
/// but for the item itself or the trim.
fn piece(bench: &Bench, config: &ServerConfig) -> Option<(usize, Slot)> {
    let [template, base, addition] = bench.slots.first_chunk::<INPUTS>()?;
    if template.is_empty() || base.is_empty() || addition.is_empty() {
        return None;
    }
    let inputs = [template, base, addition].map(|stack| stack.item_id);
    let (recipe, smithed) = config.recipes.smithed(inputs)?;
    let mut piece = Slot {
        count: 1,
        ..base.clone()
    };
    let new = match smithed {
        Smithed::Item(result) => {
            piece.item_id = result.item_id;
            result.added
        }
        Smithed::Trim(pattern) => {
            let trim = trim(config, pattern, addition)?;
            if base.added.contains(&trim) {
                return None;
            }
            vec![trim]
        }
    };
    for component in new {
        piece.added.retain(|old| old.id() != component.id());
        piece.removed.retain(|&old| old != component.id());
        piece.added.push(component);
    }
    Some((recipe, piece))
}

/// Recipe book entries with the numbers of the trim patterns, which the recipes only name. Without
/// the game's data there are no numbers and no trims.
pub(in crate::v774) fn with_patterns(
    mut entries: Vec<RecipeBookEntry>,
    config: &ServerConfig,
) -> Vec<RecipeBookEntry> {
    entries.retain_mut(|entry| {
        let RecipeDisplay::Smithing {
            result: SlotDisplay::SmithingTrim { pattern, .. },
            ..
        } = &mut entry.display
        else {
            return true;
        };
        let index = usize::try_from(entry.display_id).ok();
        let name = index.and_then(|index| config.recipes.pattern_of(index));
        let known = name.and_then(|name| number(config, TRIM_PATTERN, name));
        *pattern = RegistryHolder::Registry(known.unwrap_or_default());
        known.is_some()
    });
    entries
}

impl Station for Smithing {
    fn kind(&self) -> MenuKind {
        MenuKind::Smithing
    }

    fn title(&self) -> &'static str {
        "container.upgrade"
    }

    fn numbers(&self) -> &'static [i16] {
        &[0]
    }

    fn follow(&mut self, bench: &mut Bench, config: &ServerConfig, _: &[Slot]) {
        let piece = piece(bench, config);
        let full = bench.slots[..INPUTS].iter().all(|slot| !slot.is_empty());
        bench.numbers[CROSSED_OUT] = i16::from(full && piece.is_none());
        bench.slots[RESULT] = piece.map_or_else(Slot::empty, |(_, piece)| piece);
    }

    fn take(
        &mut self,
        bench: &mut Bench,
        config: &ServerConfig,
        _: &mut Slot,
        _: &mut Rng,
        taken: &mut Taken,
    ) {
        taken.recipe = piece(bench, config).map(|(recipe, _)| recipe);
        taken.event = Some(SMITHED);
        bench.use_up(0..INPUTS);
    }
}
