use mako_protocol::v774::entities::serverbound::PlayerAction;

use super::chest::{CHEST, chest_after, closes, container_click, spawns, with_chest};
use super::harness::Client;

/// Whatever takes the chest away, a stack that was on the cursor must not be lost.
#[test]
fn a_carried_stack_without_room_falls_out_when_the_chest_goes() {
    let (left, came) = with_chest(|_, client| {
        let id = client.open_chest();
        client.send(&container_click(id, 4));
        client.run("give @s diamond 2304");
        let came = client.run("setblock 3 -60 3 air");
        assert!(closes(&came, id));
        came
    });
    assert_eq!((left, spawns(&came)), (0, 1));
}

#[test]
fn a_window_closes_when_somebody_else_breaks_the_chest() {
    let (left, ()) = with_chest(|server, client| {
        let id = client.open_chest();
        client.send(&container_click(id, 4));
        let other = Client::join_as(server, "Other", 7);
        other.run("tp 2 -60 2");
        other.send(&PlayerAction {
            status: 0,
            location: CHEST,
            face: 1,
            sequence: 1,
        });
        other.run("seed");
        assert!(closes(&client.run("seed"), id));
        // Too late: nothing may be stored at the empty place.
        client.send(&container_click(id, 5));
        client.run("seed");
    });
    assert_eq!(left, 0);
}

#[test]
fn a_replaced_chest_leaves_nothing_for_the_next_one() {
    assert_eq!(chest_after("seed").0, 1);
    // What stays in the place, and how many stacks drop (`1.21.11-setblock-contents`, run
    // 52177251734).
    for (typed, left, dropped) in [
        ("air", 0, 0),
        ("stone replace", 0, 0),
        ("air strict", 0, 0),
        ("air destroy", 0, 2),
        ("stone keep", 1, 0),
        ("chest[facing=east]", 1, 0),
        // Run 52183053259 (`1.21.11-chest-gone`): it breaks even when only a turned one or the same
        // one comes.
        ("chest[facing=east] destroy", 0, 2),
        ("chest destroy", 0, 2),
    ] {
        let (chests, came) = chest_after(&format!("setblock 3 -60 3 {typed}"));
        assert_eq!((chests, spawns(&came)), (left, dropped), "{typed}");
    }
}
