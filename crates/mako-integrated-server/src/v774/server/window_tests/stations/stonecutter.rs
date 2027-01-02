//! What a stonecutter cuts.

use mako_protocol::v774::containers::SlotDisplay;
use mako_protocol::v774::slot::HolderSet;
use mako_world_v774::menu_click::MODE_SWAP;

use super::super::super::super::guests::Guest as Known;
use super::replay::{TO_THE_END, plays_like_the_real_one};
use super::*;

#[test]
fn a_stonecutter_cuts_like_the_real_one() {
    let scenes = [
        ("s1_stonecutter", 168),
        ("s2_stonecutter_rules", TO_THE_END),
        ("s3_same_again", TO_THE_END),
    ];
    plays_like_the_real_one(STONECUTTER, &scenes);
}

/// The client lists the cuts in the order in which the server names them: that of the recipes'
/// names (all 254 in `traces/1.21.11-sound/join.json` against the names in the jar).
#[test]
fn the_client_gets_the_cuts_in_the_order_of_their_names() {
    let seat = Seat::at(STONECUTTER);
    let cuts = [
        ("andesite", "andesite_slab", 2),
        ("copper_block", "chiseled_copper", 4),
        ("stone", "chiseled_stone_bricks", 1),
        ("copper_block", "copper_grate", 4),
        ("stone", "stone_brick_slab", 2),
        ("stone", "stone_brick_stairs", 1),
        ("stone", "stone_slab", 2),
    ];
    let sent = &seat.recipes.as_ref().unwrap().stonecutter;
    assert_eq!(sent.len(), cuts.len());
    for (sent, (from, to, count)) in sent.iter().zip(cuts) {
        assert_eq!(
            sent.input,
            HolderSet::Ids(vec![seat.stack(from, 1).item_id])
        );
        assert_eq!(sent.result, SlotDisplay::ItemStack(seat.stack(to, count)));
    }
}

/// Two slabs of each cut, and room for one more: it is cut once, and the other slab falls.
#[test]
fn a_shift_click_cuts_as_long_as_something_fits() {
    let mut seat = Seat::at(STONECUTTER);
    let (stone, dirt) = (seat.stack("stone", 5), seat.stack("dirt", 64));
    seat.give([(HOTBAR, stone)]);
    seat.open();
    seat.click(29, LEFT, MODE_QUICK_MOVE);
    seat.button(1);
    seat.give((FIRST_OWN..OFF_HAND).map(|slot| (slot, dirt.clone())));
    let slabs = seat.stack("stone_brick_slab", 63);
    seat.give([(20, slabs)]);
    seat.click(1, LEFT, MODE_QUICK_MOVE);
    seat.ask();
    assert_eq!(seat.slots[0].count, 4);
    assert_eq!(seat.slots[1], seat.stack("stone_brick_slab", 2));
    assert_eq!(seat.slots[2 + 20 - FIRST_OWN].count, 64);
    let fallen = [("minecraft:stone_brick_slab".to_owned(), 1)];
    assert_eq!(seat.on_the_ground(), fallen);
}

#[test]
fn a_button_that_is_not_there_does_nothing() {
    let mut seat = Seat::at(STONECUTTER);
    let stone = seat.stack("stone", 5);
    seat.give([(HOTBAR, stone)]);
    seat.open();
    seat.click(29, LEFT, MODE_QUICK_MOVE);
    assert_eq!(seat.numbers[&0], -1);
    for button in [4, 99, -1] {
        seat.button(button);
        seat.ask();
        assert!(seat.slots[1].is_empty(), "button {button}");
        assert_eq!(seat.numbers[&0], -1);
    }
    seat.button(3);
    seat.ask();
    assert_eq!(seat.slots[1], seat.stack("stone_slab", 2));
    assert_eq!(seat.numbers[&0], 3);
}

/// The second click was sent before the client heard what the first one did.
#[test]
fn a_cut_of_what_just_left_the_input_is_not_given() {
    let mut seat = Seat::at(STONECUTTER);
    let (stone, andesite) = (seat.stack("stone", 5), seat.stack("andesite", 3));
    seat.give([(HOTBAR, stone.clone()), (HOTBAR + 1, andesite.clone())]);
    seat.open();
    seat.click(29, LEFT, MODE_QUICK_MOVE);
    seat.button(3);
    seat.ask();
    assert_eq!(seat.slots[1], seat.stack("stone_slab", 2));
    let (container_id, state_id) = (seat.window, seat.state);
    for (slot, button, mode) in [(0, 1, MODE_SWAP), (1, LEFT, MODE_PICKUP)] {
        seat.send(&ent_sb::ContainerClick {
            container_id,
            state_id,
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        });
    }
    seat.ask();
    assert!(seat.cursor.is_empty() && seat.slots[1].is_empty());
    assert_eq!(seat.slots[0], andesite);
    assert_eq!(seat.slots[30], stone);
    assert_eq!(seat.numbers[&0], -1, "the choice is gone with the stone");
}

#[test]
fn a_cut_is_heard_once_by_everybody_and_stands_in_the_recipe_book() {
    let mut seat = Seat::at(STONECUTTER);
    let known = Known::new("Guest".into(), None);
    let server = &mut seat.server;
    let guest = server.guest_known(known, 2, PlayerMode::Survival, false);
    let stone = seat.stack("stone", 5);
    seat.give([(HOTBAR, stone)]);
    seat.open();
    seat.click(29, LEFT, MODE_QUICK_MOVE);
    seat.button(3);
    guest.rx.try_iter().for_each(drop);
    seat.click(1, LEFT, MODE_QUICK_MOVE);
    let heard = guest
        .rx
        .try_iter()
        .filter(|payload| Sound::decode(payload).is_ok());
    assert_eq!(heard.count(), 1, "for five cuts");

    let recipes = &seat.server.state.config.recipes;
    let cut = recipes.cuts_of(seat.stack("stone", 1).item_id).nth(3);
    let name = cut.and_then(|cut| recipes.name_of(cut.recipe));
    assert_eq!(name, Some("minecraft:stone_slab_from_stone_stonecutting"));
}
