use mako_integrated_server::GameMode;
use mako_integrated_server::v774::ServerConfig;
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::play::clientbound as play_cb;

use super::harness::{Client, chat, create, open, plain, serve};

#[test]
fn a_game_mode_reaches_the_client_as_recorded() {
    let temp = tempfile::tempdir().unwrap();
    let server = serve(temp.path(), GameMode::Survival, Some(true));
    let client = Client::join(&server);
    for (name, flags, id) in [
        ("creative", 0x0d, 1.0),
        ("spectator", 0x07, 3.0),
        ("adventure", 0, 2.0),
    ] {
        let came = client.run(&format!("gamemode {name}"));
        let abilities = came
            .iter()
            .find(|p| packet_id(p).unwrap() == play_cb::PlayerAbilities::ID)
            .map(|p| play_cb::PlayerAbilities::decode(p).unwrap().flags);
        assert_eq!(abilities, Some(flags), "{name}");
        let event = came
            .iter()
            .filter(|p| packet_id(p).unwrap() == play_cb::GameEvent::ID)
            .map(|p| play_cb::GameEvent::decode(p).unwrap())
            .find(|event| event.reason == 3)
            .unwrap();
        assert_eq!(event.value, id, "{name}");
    }
    server.shutdown().unwrap();
}

/// Worlds from before there was a choice follow their game mode, but only once.
#[test]
fn a_new_default_game_mode_leaves_the_commands_alone() {
    let temp = tempfile::tempdir().unwrap();
    let folder = create(temp.path(), GameMode::Creative, None);
    for typed in ["defaultgamemode survival", "time set day"] {
        let server = open(temp.path(), &folder, ServerConfig::default());
        let client = Client::join(&server);
        let came = client.run(typed);
        let answer = came.iter().find_map(|payload| chat(payload)).unwrap();
        assert!(!plain(&answer).contains("unknown"), "/{typed}: {answer:?}");
        drop(client);
        server.shutdown().unwrap();
    }
}
