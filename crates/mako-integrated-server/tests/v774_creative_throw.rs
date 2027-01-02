//! A stack thrown out of the creative inventory (`1.21.11-own-creative-throw`, run 53168524547; how
//! many a guest may throw: runs 53170578890 and 53175521891, whose script comes in a pull request of
//! its own).
#![allow(clippy::unwrap_used)]

mod own_player;

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use own_player::{Came, HOTBAR, Place, Player, ground, sorted};

const OUTSIDE: i16 = -1;

fn throw(player: &Player, item: &Slot) -> Came {
    player.send(&SetCreativeModeSlot {
        slot: OUTSIDE,
        item: item.clone(),
    });
    player.rest()
}

fn sword(place: &Place) -> Slot {
    Slot {
        added: vec![
            DataComponent::CustomName(Nbt::String("Mine".into())),
            DataComponent::Damage(7),
        ],
        ..place.item("iron_sword", 1)
    }
}

/// Scene `80_creative_throw`.
#[test]
fn what_is_thrown_out_lies_on_the_ground() {
    let place = Place::new(&[]);
    let server = place.open();
    let player = Player::join(&server, 1);
    player.put(HOTBAR, &place.item("dirt", 3));
    for item in [
        place.item("stone", 40),
        sword(&place),
        place.item("gravel", 1),
    ] {
        assert_eq!(ground(&throw(&player, &item)), [sorted(&item)]);
    }
    assert_eq!(player.own(HOTBAR as usize), place.item("dirt", 3));
    assert!(ground(&throw(&player, &Slot::empty())).is_empty());
    drop(player);
    server.shutdown().unwrap();
}

#[test]
fn nobody_throws_items_out_of_nothing_in_survival() {
    let place = Place::new(&[]);
    let server = place.open();
    let player = Player::join(&server, 1);
    player.run("gamemode survival");
    assert!(ground(&throw(&player, &sword(&place))).is_empty());
    drop(player);
    server.shutdown().unwrap();
}

/// Two swords in one stack, 65 stones, 17 pearls: run 53170578890.
#[test]
fn a_stack_larger_than_its_item_allows_is_refused() {
    let place = Place::new(&[]);
    let server = place.open();
    let player = Player::join(&server, 1);
    for (name, most) in [("iron_sword", 1), ("stone", 64), ("ender_pearl", 16)] {
        let fits = place.item(name, most);
        assert_eq!(ground(&throw(&player, &fits)), [fits]);
        let too_many = place.item(name, most + 1);
        assert!(ground(&throw(&player, &too_many)).is_empty(), "{name}");
    }
    drop(player);
    server.shutdown().unwrap();
}

/// Who has thrown nothing yet may throw 75 stacks at once (runs 53175521891, both players), and one
/// more for every second that passes (run 53170578890: 2, 3, 6, 11 and 21 after 1, 2, 5, 10 and 20).
#[test]
fn nobody_floods_the_world_with_stacks() {
    let place = Place::new(&[]);
    let server = place.open();
    let player = Player::join(&server, 1);
    let burst = || {
        for _ in 0..300 {
            player.send(&SetCreativeModeSlot {
                slot: OUTSIDE,
                item: place.item("iron_sword", 1),
            });
        }
        ground(&player.rest()).len()
    };
    // A slow machine gives back one or two while it still works on the first ones.
    let first = burst();
    assert!((75..=77).contains(&first), "{first}");
    std::thread::sleep(std::time::Duration::from_secs(4));
    let second = burst();
    assert!((3..=7).contains(&second), "{second}");
    drop(player);
    server.shutdown().unwrap();
}
