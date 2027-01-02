//! Nothing that lies at a station or is clicked there gets lost or doubled.

use mako_protocol::v774::play::serverbound::ContainerButtonClick;
use mako_world_v774::menu_click::MODE_QUICK_CRAFT;

use super::super::super::super::guests::Guest as Known;
use super::super::super::super::items::Rng;
use super::super::super::hostile_tests::Guest;
use super::*;

const GUEST: u64 = 2;
const ROUNDS: usize = 12;
const CLICKS: usize = 150;
const NOWHERE: i16 = -999;
/// The buttons that begin a drag with the left button, add a slot and end it.
const DRAG: [i8; 3] = [0, 1, 2];

/// What is made of something is worth as much as that, so the sum only changes when something is
/// lost or doubled.
fn worth(item: &str) -> i64 {
    match short(item) {
        "stone" | "andesite" | "copper_block" | "oak_planks" => 4,
        "stone_button" | "oak_button" | "stone_brick_stairs" | "chiseled_stone_bricks" => 4,
        "stone_slab" | "stone_brick_slab" | "andesite_slab" => 2,
        "copper_grate" | "chiseled_copper" => 1,
        "netherite_upgrade_smithing_template" => 1_000,
        "diamond_sword" => 1_000_000,
        "netherite_ingot" => 1_000_000_000,
        "netherite_sword" => 1_001_001_000,
        other => panic!("{other} has no worth"),
    }
}

/// The worth of all there is: at the player, on the cursor, at the station but for its result, and
/// on the ground.
fn everything(seat: &Seat, own: usize, result: usize) -> i64 {
    let inventory = seat.server.session(OWNER).inventory();
    // The own menu has the grid and its result before the armour.
    let (own, result) = if seat.window == 0 {
        (5, 0)
    } else {
        (own, result)
    };
    let put_in = (0..own).filter(|&slot| slot != result);
    let put_in = put_in.map(|slot| &seat.slots[slot]);
    let carried = inventory.player_slots[5..].iter();
    let items = &seat.server.state.config.items;
    let held = carried
        .chain([&inventory.cursor])
        .chain(put_in)
        .filter(|slot| !slot.is_empty())
        .map(|slot| {
            assert!(slot.count > 0);
            worth(items.name(slot.item_id as u16).unwrap()) * i64::from(slot.count)
        });
    let ground = seat.on_the_ground();
    let ground = ground.iter().map(|(item, count)| worth(item) * count);
    held.sum::<i64>() + ground.sum::<i64>()
}

/// Every kind of click with many buttons on any slot, also on ones that are not there, buttons of the
/// window, old state numbers and wrong claims about what changed.
#[test]
fn random_clicks_neither_lose_nor_double_anything() {
    let cut = ["stone", "andesite", "copper_block", "stone_slab"];
    let smithed = [
        "netherite_upgrade_smithing_template",
        "diamond_sword",
        "netherite_ingot",
        "stone",
    ];
    let crafted = ["stone", "oak_planks", "andesite", "stone_slab"];
    for (block, own, result, items) in [
        (STONECUTTER, 2, 1, cut),
        (SMITHING, 4, 3, smithed),
        (CRAFTING_TABLE, 10, 0, crafted),
    ] {
        let mut seat = Seat::at(block);
        let mut rng = Rng::new(block.into());
        let mut below = move |end: usize| (rng.unit() * end as f64) as usize;
        for round in 0..ROUNDS {
            seat.close();
            seat.order("clear @s");
            seat.server.state.items = ItemEntities::new();
            // Every other round the inventory is full.
            let most = if round % 2 == 0 {
                9
            } else {
                OFF_HAND - FIRST_OWN + 1
            };
            let mut stacks = Vec::new();
            for slot in FIRST_OWN..FIRST_OWN + most {
                let item = items[below(items.len())];
                let single = item == "diamond_sword";
                let count = if single { 1 } else { 1 + below(64) };
                stacks.push((slot, seat.stack(item, count as i32)));
            }
            seat.give(stacks);
            seat.open();
            seat.ask();
            let all = everything(&seat, own, result);
            for step in 0..CLICKS {
                let what = match below(20) {
                    0 => {
                        let button = below(9) as i8 - 2;
                        let container_id = seat.window;
                        seat.send(&ContainerButtonClick {
                            container_id,
                            button,
                        });
                        format!("button {button}")
                    }
                    1 if seat.window != 0 => {
                        seat.close();
                        "close".into()
                    }
                    2 => {
                        seat.open();
                        "open".into()
                    }
                    _ => {
                        let slot = match below(12) {
                            0 => NOWHERE,
                            1 => result as i16,
                            2..5 => below(own) as i16,
                            _ => below(own + 40) as i16 - 1,
                        };
                        let claims = [0, result as i16, 45, 46, -1, 300];
                        let click = ent_sb::ContainerClick {
                            container_id: seat.window,
                            state_id: seat.state - i32::from(below(6) == 0),
                            slot,
                            button: [0, 0, 0, 1, 1, 2, 4, 5, 6, 40][below(10)],
                            mode: below(8) as i32,
                            changed_slots: claims.map(|slot| (slot, None)).into(),
                            cursor: None,
                        };
                        seat.send(&click);
                        format!("{click:?}")
                    }
                };
                let what = format!("{block}, round {round}, step {step}: {what}");
                // What the player was told unasked is all there is to know.
                let (slots, cursor) = (seat.slots.clone(), seat.cursor.clone());
                let numbers = seat.numbers.clone();
                seat.ask();
                assert_eq!(seat.slots, slots, "{what}");
                assert_eq!(seat.cursor, cursor, "{what}");
                assert_eq!(seat.numbers, numbers, "{what}");
                assert_eq!(everything(&seat, own, result), all, "{what}");
            }
        }
    }
}

/// How many there are of each item.
fn sums(stacks: impl IntoIterator<Item = (String, i64)>) -> BTreeMap<String, i64> {
    let mut sums = BTreeMap::new();
    for (item, count) in stacks {
        *sums.entry(item).or_default() += count;
    }
    sums
}

fn named(seat: &Seat, stacks: &[Slot]) -> Vec<(String, i64)> {
    let items = &seat.server.state.config.items;
    let name = |slot: &Slot| items.name(slot.item_id as u16).unwrap().to_owned();
    let stacks = stacks.iter();
    stacks
        .map(|slot| (name(slot), i64::from(slot.count)))
        .collect()
}

fn fill_up(seat: &mut Seat) -> Vec<Slot> {
    let dirt = vec![seat.stack("dirt", 64); OFF_HAND - FIRST_OWN];
    seat.give((FIRST_OWN..).zip(dirt.iter().cloned()));
    dirt
}

#[test]
fn who_dies_at_a_station_drops_what_lies_in_it() {
    for (block, _, _, own, _) in WINDOWS {
        for full in [false, true] {
            let (mut seat, mut all) = filled(block, own);
            if full {
                all.extend(fill_up(&mut seat));
            }
            let window = seat.window;
            seat.order("kill @s");
            let dropped = sums(seat.on_the_ground());
            assert_eq!(dropped, sums(named(&seat, &all)), "{block}, full {full}");
            // The client may still click in it and close it.
            seat.window = window;
            seat.click(0, LEFT, MODE_QUICK_MOVE);
            seat.close();
            seat.send(&ClientCommand {
                action: PERFORM_RESPAWN,
            });
            assert!(hotbar_of(&mut seat).is_empty());
            assert_eq!(sums(seat.on_the_ground()), dropped);
        }
    }
}

#[test]
fn what_lies_at_a_station_is_saved_when_the_player_leaves() {
    for (block, _, _, own, _) in WINDOWS {
        for (full, shutdown) in [(false, false), (false, true), (true, false), (true, true)] {
            let temp = tempfile::tempdir().unwrap();
            let saves = SavesV774::new(Some(temp.path().join("saves")));
            let (folder, _) = saves
                .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
                .unwrap();
            let (mut seat, mut all) = filled(block, own);
            let config = seat.server.state.config.clone();
            let open = || {
                let (blocks, items) = (config.blocks.clone(), config.items.clone());
                saves.open_locked(&folder, blocks, items).unwrap()
            };
            seat.server.state.save = Some(open());
            if full {
                all.extend(fill_up(&mut seat));
            }
            let wanted = sums(named(&seat, &all));
            let file = seat.server.session(OWNER).file();
            seat.server.state.handle(if shutdown {
                Inbound::Shutdown
            } else {
                Inbound::Close(OWNER)
            });
            assert!(seat.server.state.save_error.is_none());
            drop(seat);

            let saved = open();
            let inventory = saved.load_player(file).unwrap().unwrap().inventory;
            let carried = inventory.iter().map(|slot| &slot.stack);
            let ground = saved.item_entities.iter().map(|item| &item.stack);
            assert_eq!(saved.item_entities.is_empty(), !full);
            let kept = carried.chain(ground);
            let kept = sums(kept.map(|stack| (stack.item.clone(), stack.count)));
            assert_eq!(kept, wanted, "{block}, full {full}, shutdown {shutdown}");
        }
    }
}

/// Each has a window of their own (scene `two`), and both shut when the block goes away.
#[test]
fn two_players_at_a_station_do_not_share_it() {
    let shown = |guest: &Guest| {
        let content = guest.rx.try_iter();
        let content = content.filter_map(|p| ContainerSetContent::decode(&p).ok());
        content.last().unwrap()
    };
    let (x, z) = AT;
    for (block, _, _, own, _) in WINDOWS {
        let (mut seat, back) = filled(block, own);
        let (slots, y) = (seat.slots.clone(), seat.server.y);
        let known = Known::new("Guest".into(), None);
        let server = &mut seat.server;
        let guest = server.guest_known(known, GUEST, PlayerMode::Survival, false);
        seat.order(&format!("tp Guest 1.5 {y} 0.5"));
        seat.order("clear Guest");
        seat.server.send(GUEST, &use_on(x, y, z));
        let content = shown(&guest);
        assert_eq!(content.items.len(), own + 36);
        assert!(content.items.iter().all(Slot::is_empty), "{block}");
        let click = ContainerClick {
            container_id: content.container_id,
            state_id: content.state_id,
            slot: 0,
            button: LEFT,
            mode: MODE_QUICK_MOVE,
            changed_slots: vec![(0, None)],
            cursor: None,
        };
        seat.server.send(GUEST, &click);
        seat.ask();
        assert_eq!(seat.slots, slots, "{block}");

        seat.order(&format!("setblock {x} {y} {z} air"));
        let content = shown(&guest);
        assert_eq!(content.container_id, 0);
        assert!(content.items.iter().all(Slot::is_empty), "{block}");
        assert_eq!(hotbar_of(&mut seat), back, "{block}");
    }
}

/// The own menu has more slots than a station.
#[test]
fn a_drag_ends_with_the_window_it_began_in() {
    for block in [STONECUTTER, CRAFTING_TABLE] {
        let mut seat = Seat::at(block);
        let stone = seat.stack("stone", 5);
        seat.give([(HOTBAR, stone.clone())]);
        seat.click(HOTBAR as i16, LEFT, MODE_PICKUP);
        let [start, add, end] = DRAG;
        seat.click(NOWHERE, start, MODE_QUICK_CRAFT);
        for slot in [OFF_HAND, OFF_HAND - 1] {
            seat.click(slot as i16, add, MODE_QUICK_CRAFT);
        }
        seat.open();
        seat.click(NOWHERE, end, MODE_QUICK_CRAFT);
        seat.close();
        assert_eq!(hotbar_of(&mut seat), [stone]);
    }
}
