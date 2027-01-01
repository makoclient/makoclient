//! What a furnace and a dead player leave.

use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    ItemPatch, SavedContainerV774, SavedItemV774, SavedSlotV774, SavedStoveV774, write_containers,
};
use mako_protocol::v774::play::BlockPos;

use super::client::{Client, World, all_taken, orbs, points, recording, values};

const FURNACE: [i32; 3] = [3, -60, 2];

/// A world with a furnace whose finished work is worth `amount` points.
fn with_furnace(mode: GameMode, amount: i64) -> World {
    let world = World::new(mode, 0);
    // The block comes first: one put into the world later would be empty.
    let server = world.serve();
    let [x, y, z] = FURNACE;
    let at = BlockPos { x, y, z };
    server.set_block(at, world.state("furnace")).unwrap();
    server.shutdown().unwrap();
    let furnace = SavedStoveV774 {
        lit_left: 0,
        lit_total: 0,
        cook: 0,
        cook_total: 0,
        experience_hundredths: amount * 100,
    };
    let container = SavedContainerV774 {
        position: FURNACE,
        items: vec![SavedSlotV774 {
            slot: 2,
            stack: SavedItemV774 {
                item: "minecraft:diamond".into(),
                count: 10,
                patch: ItemPatch::default(),
            },
        }],
        furnace: Some(furnace),
    };
    write_containers(&world.dir(), &[container]).unwrap();
    world
}

/// The orbs a broken furnace with `amount` points leaves, and what the player has in the end.
fn broken(mode: GameMode, amount: i64) -> (Vec<i32>, i32) {
    let world = with_furnace(mode, amount);
    let server = world.serve();
    let player = Client::join(&server);
    player.hold("netherite_pickaxe");
    player.dig(FURNACE);
    let heard = match mode {
        GameMode::Creative => player.listen(),
        _ => player.take_all(),
    };
    let [x, y, z] = FURNACE;
    assert_eq!(server.block(x, y, z).unwrap(), Some(0));
    server.shutdown().unwrap();
    for (place, ..) in orbs(&heard) {
        assert_eq!(place, [3.5, -59.5, 2.5]);
    }
    assert!(mode == GameMode::Creative || all_taken(&heard), "{heard:?}");
    (values(&heard), points(&heard).unwrap_or(0))
}

/// The real server made the same orbs of an amount each of two times, for 1,584 amounts. Here those
/// without two orbs of one size: such a pair is one orb from the beginning now and then.
#[test]
fn a_broken_furnace_leaves_its_experience_in_orbs_of_fixed_sizes() {
    let recording = recording();
    let splits: Vec<(i64, Vec<i32>)> = serde_json::from_value(recording["splits"].clone()).unwrap();
    let apart = |orbs: &[i32]| orbs.windows(2).all(|pair| pair[0] > pair[1]);
    let splits: Vec<_> = splits.into_iter().filter(|(_, orbs)| apart(orbs)).collect();
    assert!(splits.len() > 40, "{} amounts", splits.len());
    let step = splits.len() / 16;
    let mut wrong = Vec::new();
    std::thread::scope(|scope| {
        let some = splits.iter().step_by(step);
        let threads: Vec<_> = some
            .map(|(amount, orbs)| {
                let broken = scope.spawn(|| broken(GameMode::Survival, *amount));
                (*amount, orbs, broken)
            })
            .collect();
        for (amount, real, thread) in threads {
            let (ours, total) = thread.join().unwrap();
            if ours != *real || i64::from(total) != amount {
                wrong.push(format!("{amount} points: {ours:?} ({total}), not {real:?}"));
            }
        }
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Not like an ore.
#[test]
fn a_furnace_broken_in_creative_leaves_its_experience_too() {
    assert_eq!(broken(GameMode::Creative, 10).0, [7, 3]);
}

/// Not recorded for commands. The real furnace leaves it by hand, in Creative and after a blast.
#[test]
fn a_furnace_that_a_command_destroys_leaves_its_experience_too() {
    for command in [
        "setblock 3 -60 2 stone destroy",
        "fill 3 -60 2 3 -60 2 stone destroy",
    ] {
        let world = with_furnace(GameMode::Survival, 10);
        let server = world.serve();
        let player = Client::join(&server);
        player.command(command);
        let heard = player.take_all();
        server.shutdown().unwrap();
        assert_eq!(
            (values(&heard), points(&heard)),
            (vec![7, 3], Some(10)),
            "{command}"
        );
        for (place, ..) in orbs(&heard) {
            assert_eq!(place, [3.5, -59.5, 2.5]);
        }
    }
}

/// The real server pays for the whole work at once, whatever part is taken and however (seven ways
/// of a click), and as orbs at the player's feet.
#[test]
fn who_takes_a_part_of_the_output_gets_orbs_for_all_of_it() {
    let world = with_furnace(GameMode::Survival, 10);
    let server = world.serve();
    let player = Client::join(&server);
    let window = player.open(FURNACE);
    player.take_half(window, 2);
    let heard = player.listen();
    assert_eq!(points(&heard), Some(10));
    let found = orbs(&heard);
    assert_eq!(values(&heard), [7, 3]);
    assert!(found.iter().all(|(place, ..)| *place == [0.5, -60.0, 0.5]));
    let window = player.open(FURNACE);
    player.take_half(window, 2);
    let heard = player.listen();
    server.shutdown().unwrap();
    assert_eq!((values(&heard), points(&heard)), (Vec::new(), None));
}

/// Recorded for levels from 0 to 100: seven points for each, and never more than 100. The orbs begin where
/// the player stood.
#[test]
fn a_dead_player_leaves_orbs_of_fixed_sizes() {
    for (total, real) in [
        (6, vec![]),
        (7, vec![7]),
        (15, vec![7]),
        (280, vec![73, 17, 7, 1]),
        (352, vec![73, 17, 7, 3]),
        (1500, vec![73, 17, 7, 3]),
    ] {
        let world = World::new(GameMode::Survival, total);
        let server = world.serve();
        let player = Client::join(&server);
        player.command("kill");
        let heard = player.listen();
        server.shutdown().unwrap();
        assert_eq!(values(&heard), real, "with {total} points");
        for (place, motion, _) in orbs(&heard) {
            assert_eq!(place, [0.5, -60.0, 0.5]);
            assert!(motion[0].abs() < 0.201 && motion[2].abs() < 0.201);
            assert!((-0.001..0.401).contains(&motion[1]), "{motion:?}");
        }
    }
}
