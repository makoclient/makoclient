//! The stonecutter: the player chooses one of the cuts of what lies in it.

use mako_protocol::v774::slot::Slot;
use mako_world_v774::MenuKind;

use super::{Bench, Station, Taken};
use crate::v774::items::Rng;
use crate::v774::recipes::Cut;
use crate::v774::session::ServerConfig;

const INPUT: usize = 0;
const RESULT: usize = 1;
/// The place of the chosen cut in the list, among the window's numbers.
const CHOSEN: usize = 0;
const NOTHING_CHOSEN: i16 = -1;

#[derive(Debug)]
pub(super) struct Stonecutter;

fn item(stack: &Slot) -> Option<i32> {
    (!stack.is_empty()).then_some(stack.item_id)
}

/// The cut in the place `chosen` of the list for what lies in the input.
fn cut<'a>(bench: &Bench, config: &'a ServerConfig, chosen: i32) -> Option<&'a Cut> {
    let chosen = usize::try_from(chosen).ok()?;
    let input = item(&bench.slots[INPUT])?;
    config.recipes.cuts_of(input).nth(chosen)
}

impl Station for Stonecutter {
    fn kind(&self) -> MenuKind {
        MenuKind::Stonecutter
    }

    fn title(&self) -> &'static str {
        "container.stonecutter"
    }

    fn numbers(&self) -> &'static [i16] {
        &[0]
    }

    fn follow(&mut self, bench: &mut Bench, config: &ServerConfig, before: &[Slot]) {
        if item(&before[INPUT]) != item(&bench.slots[INPUT]) {
            bench.numbers[CHOSEN] = NOTHING_CHOSEN;
        }
        let chosen = cut(bench, config, bench.numbers[CHOSEN].into());
        bench.slots[RESULT] = chosen.map_or_else(Slot::empty, |cut| cut.result.clone());
    }

    fn button(&mut self, bench: &mut Bench, config: &ServerConfig, button: i32) {
        if let Some(cut) = cut(bench, config, button)
            && let Ok(number) = i16::try_from(button)
        {
            bench.numbers[CHOSEN] = number;
            bench.slots[RESULT] = cut.result.clone();
        }
    }

    fn take(
        &mut self,
        bench: &mut Bench,
        config: &ServerConfig,
        _: &mut Slot,
        _: &mut Rng,
        taken: &mut Taken,
    ) {
        let chosen = cut(bench, config, bench.numbers[CHOSEN].into());
        taken.recipe = chosen.map(|cut| cut.recipe);
        taken.sound = Some("ui.stonecutter.take_result");
        bench.use_up(INPUT..RESULT);
    }
}
