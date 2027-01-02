//! What the blocks with a window for work make of the items in it. Clicks, drags and shift clicks are
//! the same for all of them and lie in `crafting.rs`; a station only works out its result.

pub(super) mod smithing;
mod stonecutter;

use std::fmt::Debug;
use std::ops::Range;

use mako_protocol::v774::slot::Slot;
use mako_world_v774::MenuKind;

use super::items::Rng;
use super::session::ServerConfig;

/// What lies in an open window besides the player's own slots, and the window's numbers (Container
/// Set Data) by index.
#[derive(Debug)]
pub(super) struct Bench {
    pub slots: Box<[Slot]>,
    pub numbers: Box<[i16]>,
}

impl Bench {
    /// Takes one item out of each of these slots.
    pub fn use_up(&mut self, slots: Range<usize>) {
        for slot in self.slots.get_mut(slots).into_iter().flatten() {
            if slot.count > 1 {
                slot.count -= 1;
            } else {
                *slot = Slot::empty();
            }
        }
    }
}

/// What follows from taken results besides the stacks, once per click, however many were taken.
#[derive(Debug, Default)]
pub(super) struct Taken {
    /// Heard at the block, such as `ui.stonecutter.take_result`.
    pub sound: Option<&'static str>,
    /// The number of a Level Event at the block.
    pub event: Option<i32>,
    /// The recipe the player knows from now on.
    pub recipe: Option<usize>,
}

pub(super) trait Station: Debug + Send {
    fn kind(&self) -> MenuKind;

    /// The key of the window's title in the language files.
    fn title(&self) -> &'static str;

    /// The numbers the window opens with.
    fn numbers(&self) -> &'static [i16] {
        &[]
    }

    /// The slot that only gives. It never comes back to the player.
    fn result(&self) -> Option<usize> {
        self.kind().container_slots().checked_sub(1)
    }

    /// The slots were `before` and may have changed: works out the result slot, whatever lies in it
    /// now, and the numbers.
    fn follow(&mut self, bench: &mut Bench, config: &ServerConfig, before: &[Slot]);

    /// A button of the window. The number is the client's and can be anything.
    fn button(&mut self, _bench: &mut Bench, _config: &ServerConfig, _button: i32) {}

    /// One `result` leaves the window: uses up what it was made of, here one item of each slot before
    /// the result. [`Self::follow`] comes after it.
    fn take(
        &mut self,
        bench: &mut Bench,
        _config: &ServerConfig,
        _result: &mut Slot,
        _rng: &mut Rng,
        _taken: &mut Taken,
    ) {
        bench.use_up(0..self.result().unwrap_or_default());
    }
}

/// The station a block is, by the block's name.
pub(super) fn station(block: &str) -> Option<Box<dyn Station>> {
    let idle = |kind, title, numbers| {
        Some(Box::new(Idle {
            kind,
            title,
            numbers,
        }) as Box<dyn Station>)
    };
    match block {
        "stonecutter" => Some(Box::new(stonecutter::Stonecutter)),
        "smithing_table" => Some(Box::new(smithing::Smithing)),
        "grindstone" => idle(MenuKind::Grindstone, "container.grindstone_title", &[]),
        "loom" => idle(MenuKind::Loom, "container.loom", &[0]),
        "cartography_table" => idle(
            MenuKind::CartographyTable,
            "container.cartography_table",
            &[],
        ),
        _ => None,
    }
}

/// A station that takes items and gives them back, but makes nothing yet.
#[derive(Debug)]
struct Idle {
    kind: MenuKind,
    title: &'static str,
    numbers: &'static [i16],
}

impl Station for Idle {
    fn kind(&self) -> MenuKind {
        self.kind
    }

    fn title(&self) -> &'static str {
        self.title
    }

    fn numbers(&self) -> &'static [i16] {
        self.numbers
    }

    fn follow(&mut self, bench: &mut Bench, _: &ServerConfig, _: &[Slot]) {
        if let Some(result) = self.result().and_then(|slot| bench.slots.get_mut(slot)) {
            *result = Slot::empty();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_world_v774::inventory::{CLICK_LEFT, PLAYER_MENU_SLOTS};
    use mako_world_v774::menu_click::{
        MODE_PICKUP, MODE_QUICK_MOVE, MODE_SWAP, MODE_THROW, OFFHAND_BUTTON,
    };
    use mako_world_v774::{InventoryState, ItemRegistry};

    use super::super::crafting::Crafting;
    use super::*;

    const STONE: i32 = 1;
    const SLAB: i32 = 2;
    const DIRT: i32 = 3;

    /// Makes slabs of stone, as many of each as the last button said.
    #[derive(Debug)]
    struct Saw;

    impl Station for Saw {
        fn kind(&self) -> MenuKind {
            MenuKind::Stonecutter
        }

        fn title(&self) -> &'static str {
            "saw"
        }

        fn numbers(&self) -> &'static [i16] {
            &[2]
        }

        fn follow(&mut self, bench: &mut Bench, _: &ServerConfig, _: &[Slot]) {
            bench.slots[1] = if bench.slots[0].is_empty() {
                Slot::empty()
            } else {
                stack(SLAB, bench.numbers[0].into())
            };
        }

        fn button(&mut self, bench: &mut Bench, config: &ServerConfig, button: i32) {
            bench.numbers[0] = button as i16;
            self.follow(bench, config, &[]);
        }

        fn take(
            &mut self,
            bench: &mut Bench,
            _: &ServerConfig,
            _: &mut Slot,
            _: &mut Rng,
            taken: &mut Taken,
        ) {
            bench.use_up(0..1);
            taken.sound = Some("saw");
            taken.recipe = Some(7);
        }
    }

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            ..Slot::empty()
        }
    }

    struct Work {
        config: ServerConfig,
        inventory: InventoryState,
        crafting: Crafting,
    }

    impl Work {
        /// Five stones lie in the saw.
        fn new() -> Self {
            let items =
                br#"{"minecraft:air": {}, "minecraft:stone": {}, "minecraft:stone_slab": {},
                "minecraft:dirt": {}}"#;
            let items = ItemRegistry::from_items_report(items).unwrap();
            let mut work = Self {
                config: ServerConfig {
                    items: Arc::new(items),
                    ..Default::default()
                },
                inventory: InventoryState::default(),
                crafting: Crafting::default(),
            };
            assert_eq!(work.crafting.open_table((1, 2, 3), Some(Box::new(Saw))), 1);
            let before = work.slots();
            work.crafting.lend(&mut work.inventory);
            let open = work.inventory.open_container.as_mut().unwrap();
            open.slots[0] = stack(STONE, 5);
            let changed = work
                .crafting
                .settle(&mut work.inventory, &work.config, &before);
            assert_eq!(changed, [0, 1]);
            work
        }

        fn slots(&self) -> Vec<Slot> {
            self.crafting.contents(&self.inventory)
        }

        fn take(&mut self, button: i8, mode: i32) -> Vec<usize> {
            let mut changed = self.crafting.take_result(
                &mut self.inventory,
                &self.config,
                &mut Rng::new(1),
                button,
                mode,
            );
            changed.sort_unstable();
            changed
        }
    }

    #[test]
    fn a_result_is_taken_one_at_a_time_or_as_long_as_there_is_something() {
        let mut work = Work::new();
        assert_eq!(work.slots().len(), 38);
        assert_eq!(work.slots()[1], stack(SLAB, 2));
        assert_eq!(work.take(CLICK_LEFT, MODE_PICKUP), [0, 1]);
        assert_eq!(work.take(CLICK_LEFT, MODE_PICKUP), [0, 1]);
        assert_eq!(work.inventory.cursor, stack(SLAB, 4));
        assert!(
            work.take(CLICK_LEFT, MODE_THROW).is_empty(),
            "the cursor is full"
        );
        work.inventory.cursor = Slot::empty();
        assert_eq!(work.take(OFFHAND_BUTTON, MODE_SWAP), [0, 1]);
        assert_eq!(work.inventory.player_slots[45], stack(SLAB, 2));
        assert!(
            work.take(OFFHAND_BUTTON, MODE_SWAP).is_empty(),
            "it is full"
        );
        assert_eq!(work.take(0, MODE_SWAP), [0, 1, 29]);
        assert_eq!(work.take(1, MODE_THROW), [0, 1]);
        assert_eq!(work.crafting.take_thrown(), [stack(SLAB, 2)]);
        assert!(work.slots()[..2].iter().all(Slot::is_empty));
        assert_eq!(work.crafting.take_taken().sound, Some("saw"));
        assert_eq!(work.crafting.take_taken().sound, None);
        assert_eq!(work.crafting.take_awarded(), [7; 5]);
    }

    #[test]
    fn a_shift_click_goes_on_until_nothing_fits_and_the_rest_falls() {
        let mut work = Work::new();
        work.inventory.player_slots = vec![stack(DIRT, 64); PLAYER_MENU_SLOTS];
        work.inventory.player_slots[20] = stack(SLAB, 61);
        assert_eq!(work.take(CLICK_LEFT, MODE_QUICK_MOVE), [0, 1, 13]);
        assert_eq!(work.slots()[0], stack(STONE, 3));
        assert_eq!(work.slots()[1], stack(SLAB, 2));
        assert_eq!(work.slots()[13], stack(SLAB, 64));
        assert_eq!(work.crafting.take_thrown(), [stack(SLAB, 1)]);
        work.take(CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(work.slots()[0], stack(STONE, 3), "nothing fits");
        assert_eq!(work.crafting.take_awarded(), [7; 2]);
    }

    #[test]
    fn a_button_changes_slots_and_numbers_and_the_result_never_comes_back() {
        let mut work = Work::new();
        assert_eq!(work.crafting.press(&work.config, 4), [1]);
        assert_eq!(work.crafting.numbers(), [4]);
        assert_eq!(work.slots()[1], stack(SLAB, 4));
        assert!(
            work.crafting.press(&work.config, 4).is_empty(),
            "the same again"
        );
        let rest = work.crafting.close(&mut work.inventory, &work.config.items);
        assert!(rest.is_empty());
        let kept = work.inventory.player_slots.iter();
        let kept: Vec<&Slot> = kept.filter(|slot| !slot.is_empty()).collect();
        assert_eq!(kept, [&stack(STONE, 5)]);
        assert!(work.crafting.numbers().is_empty() && work.crafting.table().is_none());
        assert!(work.crafting.press(&work.config, 4).is_empty());
    }
}
