use mako_integrated_server::GameMode;

use super::harness::{ANSWERS, Client, chat, plain, replay, serve};

#[test]
fn commands_answer_like_the_real_server() {
    let counts = ["mode", "time", "items", "world"].map(|scene| replay(ANSWERS, scene));
    assert_eq!(counts, [11, 13, 15, 16]);
    // Run 52177251734 (`1.21.11-setblock-contents`).
    let scenes = [
        ("limits", 4),
        ("setblock_replace", 3),
        ("setblock_explicit", 2),
        ("setblock_destroy", 3),
        ("setblock_destroy_stone", 2),
        ("setblock_keep", 4),
        ("setblock_turned", 5),
        ("setblock_strict", 2),
        ("setblock_turn_destroy", 2),
        ("setblock_same_destroy", 4),
        ("setblock_air_destroy", 2),
    ];
    for (scene, count) in scenes {
        assert_eq!(replay(ANSWERS, scene), count, "{scene}");
    }
}

/// Survival worlds have no commands unless the player allowed them, Creative ones have.
#[test]
fn commands_have_to_be_allowed() {
    for (mode, commands, works) in [
        (GameMode::Survival, None, false),
        (GameMode::Creative, None, true),
        (GameMode::Creative, Some(false), false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let server = serve(temp.path(), mode, commands);
        let client = Client::join(&server);
        let came = client.run("time set day");
        let answer = came.iter().find_map(|payload| chat(payload)).unwrap();
        assert_eq!(plain(&answer).contains("commands.time.set"), works);
        server.shutdown().unwrap();
    }
}
