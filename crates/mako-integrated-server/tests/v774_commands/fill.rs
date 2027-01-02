use mako_integrated_server::GameMode;
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::play::clientbound::SectionBlocksUpdate;

use super::chest::{chest_after, spawns};
use super::harness::{Client, replay, serve};

#[test]
fn fill_answers_like_the_real_server() {
    assert_eq!(replay("1.21.11-own-worlds/fill.json", "fill"), 21);
}

#[test]
fn a_fill_reaches_the_client_section_by_section() {
    let temp = tempfile::tempdir().unwrap();
    let server = serve(temp.path(), GameMode::Creative, None);
    let client = Client::join(&server);
    // Across the corner of eight sections, with one block inside the walls.
    client.run("fill -1 -1 -1 1 1 1 stone");
    let came = client.run("fill -1 -1 -1 1 1 1 dirt replace stone hollow");
    let sections: Vec<SectionBlocksUpdate> = came
        .iter()
        .filter(|p| packet_id(p).unwrap() == SectionBlocksUpdate::ID)
        .map(|p| SectionBlocksUpdate::decode(p).unwrap())
        .collect();
    assert_eq!(sections.len(), 8);
    let blocks = sections.iter().map(|section| section.records.len());
    assert_eq!(blocks.sum::<usize>(), 27);
    let state = |at: i32| server.block(at, at, at).unwrap().unwrap();
    assert_eq!([-1, 0, 1].map(state), [3, 0, 3]);
    server.shutdown().unwrap();
}

#[test]
fn a_fill_takes_what_a_chest_holds_like_setblock() {
    for (how, left, dropped) in [
        ("stone", 0, 0),
        ("stone keep", 1, 0),
        ("air destroy", 0, 2),
        ("stone replace chest[facing=east]", 1, 0),
        ("stone replace chest[facing=north]", 0, 0),
    ] {
        let (chests, came) = chest_after(&format!("fill 3 -60 3 4 -59 4 {how}"));
        assert_eq!((chests, spawns(&came)), (left, dropped), "{how}");
    }
}
