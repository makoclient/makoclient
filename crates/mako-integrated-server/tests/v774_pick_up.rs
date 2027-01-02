//! Where items go that a player picks up, is given or gets back from a window
//! (`1.21.11-own-pick-up`, run 53168524547).
#![allow(clippy::unwrap_used)]

mod own_player;

use std::time::Duration;

use mako_integrated_server::v774::{LocalServer, SavedItemV774, read_item_entities};
use mako_protocol::v774::entities::clientbound::RemoveEntities;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::menu_index_to_player_inventory_slot;
use own_player::{AT, Came, HOME, HOTBAR, OFF_HAND, Place, Player, all, ground, recorded};
use serde_json::Value;

const ANSWERS: &str = "1.21.11-own-pick-up/answers.json";
const STATES: [&str; 2] = [
    "chest[facing=north,type=single,waterlogged=false]",
    "crafting_table",
];
/// A stack on the ground can be taken after ten ticks.
const LIES: Duration = Duration::from_millis(750);

fn scene(name: &str) -> Value {
    recorded(ANSWERS)[name].clone()
}

fn numbers(value: &Value) -> Vec<(usize, i32)> {
    let entries = value.as_object().unwrap().iter();
    entries
        .map(|(slot, count)| (slot.parse().unwrap(), count.as_i64().unwrap() as i32))
        .collect()
}

/// A player who holds what the recorded one held.
fn start(place: &Place, server: &LocalServer, scene: &Value) -> Player {
    let player = Player::join(server, 1);
    for (slot, count) in numbers(&scene["layout"]) {
        let item = scene["item"].as_str().unwrap();
        player.put(slot as i16, &place.item(item, count));
    }
    player.select(scene["selected"].as_i64().unwrap() as i16);
    player.run("gamemode survival");
    player
}

fn holds(player: &Player) -> Vec<(usize, i32)> {
    let slots = (9..=45).map(|slot| (slot, player.own(slot).count));
    slots.filter(|&(_, count)| count > 0).collect()
}

/// What the recorded player held after each step.
fn steps(scene: &Value) -> Vec<(i32, Vec<(usize, i32)>)> {
    let mut held = numbers(&scene["layout"]);
    let mut steps = Vec::new();
    for step in scene["steps"].as_array().unwrap() {
        for (slot, count) in numbers(&step["slots"]) {
            held.retain(|&(at, _)| at != slot);
            if count > 0 {
                held.push((slot, count));
            }
        }
        held.sort_unstable();
        steps.push((step["adds"].as_i64().unwrap() as i32, held.clone()));
    }
    steps
}

/// Puts a stack on the floor: out of a chest that is broken in Creative and leaves nothing of itself.
fn lay_down(helper: &Player, item: &Slot) {
    helper.run(HOME);
    helper.run("setblock 0 -60 2 chest");
    helper.put(HOTBAR, item);
    helper.click_block(AT);
    helper.click(27 + 27, 0, 1);
    helper.close();
    assert_eq!(ground(&helper.break_block(AT)), std::slice::from_ref(item));
    helper.run("tp 6.5 -60 6.5");
    std::thread::sleep(LIES);
}

fn walk_over(player: &Player) -> Came {
    let mut came = player.run("tp 0.5 -60 2.5");
    std::thread::sleep(Duration::from_millis(200));
    came.extend(player.rest());
    came.extend(player.run(HOME));
    came
}

#[test]
fn what_is_picked_up_goes_to_the_stack_in_the_hand_first() {
    for name in ["70_pick_up", "78_pick_up_sixteen"] {
        let scene = scene(name);
        let place = Place::new(&STATES);
        let server = place.open();
        let player = start(&place, &server, &scene);
        let helper = Player::join(&server, 2);
        let item = scene["item"].as_str().unwrap();
        for (round, (adds, after)) in steps(&scene).into_iter().enumerate() {
            lay_down(&helper, &place.item(item, adds));
            walk_over(&player);
            assert_eq!(holds(&player), after, "{name}, step {round}");
        }
        drop((player, helper));
        server.shutdown().unwrap();
    }
}

#[test]
fn what_is_given_goes_the_same_way() {
    let scene = scene("71_give");
    let place = Place::new(&STATES);
    let server = place.open();
    let player = start(&place, &server, &scene);
    for (round, (adds, after)) in steps(&scene).into_iter().enumerate() {
        player.run(&format!("give @s minecraft:stone {adds}"));
        assert_eq!(holds(&player), after, "step {round}");
    }
    drop(player);
    server.shutdown().unwrap();
}

/// The stack on the cursor and the ones in the grid, when a window closes.
#[test]
fn what_a_window_hands_back_goes_the_same_way() {
    for (name, block, first, grid) in [
        ("72_close_chest", Some("chest"), 27, false),
        ("73_close_table_grid", Some("crafting_table"), 10, true),
        ("74_close_own", None, 9, false),
        ("75_close_own_grid", None, 9, true),
    ] {
        let scene = scene(name);
        let place = Place::new(&STATES);
        let server = place.open();
        let player = start(&place, &server, &scene);
        if let Some(block) = block {
            player.run(&format!("setblock 0 -60 2 {block}"));
        }
        for (round, (_, after)) in steps(&scene).into_iter().enumerate() {
            if block.is_some() {
                player.click_block(AT);
            }
            player.click(first + 20 + round as i16, 0, 0);
            if grid {
                player.click(1, 0, 0);
            }
            player.close();
            assert_eq!(holds(&player), after, "{name}, step {round}");
        }
        drop(player);
        server.shutdown().unwrap();
    }
}

/// Walks over the recorded stacks with no empty slot, each in a world of its own, and compares what
/// stays on the ground.
fn with_full_rows(name: &str) {
    let scene = scene(name);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let number = |value: &Value| value.as_i64().unwrap() as i32;
    for (round, step) in scene["steps"].as_array().unwrap().iter().enumerate() {
        let place = Place::new(&STATES);
        let server = place.open();
        let player = Player::join(&server, 1);
        let helper = Player::join(&server, 2);
        let rows = place.item(&text(&scene["full_of"]), 64);
        for slot in 9..HOTBAR + 9 {
            player.put(slot, &rows);
        }
        if let Some(off_hand) = step.get("off_hand") {
            let held = place.item(&text(&off_hand["item"]), number(&off_hand["count"]));
            player.put(OFF_HAND, &held);
        }
        player.run(&format!("gamemode {}", text(&scene["mode"])));
        let mut off_hand = player.own(OFF_HAND as usize);
        if let Some(count) = step["slots"].get("45") {
            off_hand.count = number(count);
        }
        let item = place.item(&text(&scene["item"]), number(&step["adds"]));
        lay_down(&helper, &item);
        let came = walk_over(&player);
        let lies = if all::<RemoveEntities>(&came).is_empty() {
            ground(&came).iter().map(|stack| stack.count).sum()
        } else {
            0
        };
        assert_eq!(lies, number(&step["lies"]), "{name}, step {round}");
        assert_eq!(player.own(OFF_HAND as usize), off_hand, "{name}, {round}");
        assert!((9..HOTBAR + 9).all(|slot| player.own(slot as usize) == rows));
        drop((player, helper));
        server.shutdown().unwrap();
    }
}

/// The off hand takes what matches it, and is no empty place.
#[test]
fn a_full_player_fills_only_the_off_hand() {
    with_full_rows("76_pick_up_full");
}

/// Who has no room in Creative takes it all the same, and it is gone.
#[test]
fn a_full_creative_player_makes_items_vanish() {
    with_full_rows("77_pick_up_full_creative");
}

/// Several stacks in one tick, one of them with data, for a player with hardly any room: each item is
/// in the inventory or still on the ground, and the client knows what the server saves.
#[test]
fn nothing_is_lost_or_doubled() {
    let place = Place::new(&STATES);
    let server = place.open();
    let player = Player::join(&server, 1);
    let helper = Player::join(&server, 2);
    let named = Slot {
        added: vec![DataComponent::CustomName(Nbt::String("Mine".into()))],
        ..place.item("apple", 3)
    };
    for slot in 9..HOTBAR + 9 {
        player.put(slot, &place.item("dirt", 64));
    }
    player.put(12, &place.item("apple", 60));
    player.put(20, &Slot::empty());
    player.put(OFF_HAND, &place.item("apple", 62));
    player.run("gamemode survival");
    helper.run("setblock 0 -60 2 chest");
    let stacks = [
        named.clone(),
        place.item("apple", 9),
        place.item("stone", 7),
    ];
    for (slot, stack) in (HOTBAR..).zip(&stacks) {
        helper.put(slot, stack);
    }
    helper.click_block(AT);
    for slot in 54..57 {
        helper.click(slot, 0, 1);
    }
    helper.close();
    assert_eq!(ground(&helper.break_block(AT)), stacks);
    helper.run("tp 6.5 -60 6.5");
    std::thread::sleep(LIES);
    walk_over(&player);

    assert_eq!(player.own(20), named);
    assert_eq!(player.own(12), place.item("apple", 64));
    assert_eq!(player.own(OFF_HAND as usize), place.item("apple", 64));
    let told: Vec<(usize, Slot)> = (5..=45).map(|slot| (slot, player.own(slot))).collect();
    // Both came in as the owner and have one file: the last to leave writes it.
    drop((helper, player));
    server.shutdown().unwrap();

    let count = |name: &str, stacks: &[SavedItemV774]| -> i64 {
        let of = stacks.iter().filter(|stack| stack.item == name);
        of.map(|stack| stack.count).sum()
    };
    let left = read_item_entities(&place.dir()).unwrap();
    let left: Vec<SavedItemV774> = left.into_iter().map(|item| item.stack).collect();
    assert_eq!(count("minecraft:apple", &left), 3);
    assert_eq!(count("minecraft:stone", &left), 7);
    let mut saved = place.player_file(1).inventory;
    for (menu, stack) in told.into_iter().filter(|(_, stack)| !stack.is_empty()) {
        let slot = menu_index_to_player_inventory_slot(menu).unwrap();
        let at = saved.iter().position(|saved| saved.slot == i64::from(slot));
        let saved = saved.swap_remove(at.unwrap()).stack;
        let name = place.items.name(stack.item_id as u16).unwrap();
        assert_eq!(
            (saved.item.as_str(), saved.count),
            (name, stack.count.into())
        );
        assert_eq!(saved.patch.data.is_some(), !stack.added.is_empty());
    }
    assert!(saved.is_empty(), "{saved:?}");
}
