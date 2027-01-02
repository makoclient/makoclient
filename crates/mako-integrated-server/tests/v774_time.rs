#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    FlatBlocks, HostConfig, LocalServer, SavesV774, ServerConfig, TcpHost, WorldTypeV774,
    read_meta, write_meta,
};
use mako_protocol::v774::{ConnectOptions, PlayEvent, connect};
use mako_world_v774::{BlockRegistry, ItemRegistry};

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn the_day_runs_and_players_hear_about_it_every_second() {
    let server = LocalServer::spawn(ServerConfig::default(), FlatBlocks::default()).unwrap();
    let host = TcpHost::start(server, HostConfig::localhost(0)).unwrap();
    let addr = host.local_addr();
    let options = ConnectOptions::default();
    let configured = connect(
        &addr.ip().to_string(),
        addr.port(),
        "Clock",
        7,
        None,
        &options,
    )
    .unwrap();
    let mut play = configured.play().unwrap();
    let mut times = Vec::new();
    let deadline = Instant::now() + WAIT;
    while times.len() < 3 {
        assert!(Instant::now() < deadline, "timed out waiting for the time");
        if let PlayEvent::Time(time) = play.next_event(&options).unwrap() {
            assert!(time.tick_day_time, "the day clock runs");
            times.push((time.world_age, time.time_of_day));
        }
    }
    assert!(
        times.windows(2).all(|w| w[1].1 > w[0].1 && w[1].0 > w[0].0),
        "time moves forward: {times:?}"
    );
    let step = times[2].1 - times[1].1;
    assert!(
        (15..=25).contains(&step),
        "about one sync per second: {times:?}"
    );
}

/// The age and the time of day that the first player of a saved world hears of. `saved` is the time
/// in the file, or the one a new world gets.
fn first_time(saved: Option<i64>) -> (i64, i64) {
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves")));
    let (folder, _) = saves
        .create("New", 7, GameMode::Survival, WorldTypeV774::Flat, 1000)
        .unwrap();
    if let Some(time_of_day) = saved {
        let dir = saves.dir(&folder).unwrap();
        let mut meta = read_meta(&dir).unwrap();
        meta.time_of_day = time_of_day;
        write_meta(&dir, &meta).unwrap();
    }
    let (blocks, items) = (BlockRegistry::empty(), ItemRegistry::empty());
    let target = saves.open_locked(&folder, Arc::new(blocks), Arc::new(items));
    let server = LocalServer::spawn_saved(
        ServerConfig::default(),
        FlatBlocks::default(),
        target.unwrap(),
    );
    let host = TcpHost::start(server.unwrap(), HostConfig::localhost(0)).unwrap();
    let options = ConnectOptions::default();
    let port = host.local_addr().port();
    let configured = connect("127.0.0.1", port, "Clock", 7, None, &options);
    let mut play = configured.unwrap().play().unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for the time");
        if let PlayEvent::Time(time) = play.next_event(&options).unwrap() {
            return (time.world_age, time.time_of_day);
        }
    }
}

/// The real server stopped three new worlds (normal, flat, another seed) at age 1: `time query
/// daytime` said 1 as well, and both were 1 in `level.dat` (run 53166985983).
#[test]
fn the_first_day_of_a_new_world_begins_with_the_world() {
    let (age, time) = first_time(None);
    assert_eq!(time, age);
}

#[test]
fn a_world_goes_on_at_the_time_it_was_saved_at() {
    let (age, time) = first_time(Some(6000));
    assert_eq!(time, 6000 + age);
}
