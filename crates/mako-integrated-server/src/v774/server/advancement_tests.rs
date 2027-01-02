//! Advancements in a world with several players.

use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::{SetExperience, SystemChat};
use mako_protocol::v774::screens::clientbound::{SelectAdvancementsTab, UpdateAdvancements};
use mako_protocol::v774::screens::serverbound::AdvancementTab;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use serde_json::json;

use super::super::advancements::{Advancements, SavedAdvancements};
use super::super::guests::Guest as Known;
use super::super::save::{SavesV774, WorldTypeV774, read_player};
use super::hostile_tests::{Guest, OWNER, Server, command, config};
use super::*;
use crate::save::GameMode;

const GUEST: u64 = 2;
/// The score among the entity data of a player.
const SCORE: u8 = 18;
const TASK: &str = "chat.type.advancement.task";

fn with_advancements() -> ServerConfig {
    let config = config();
    let file = |parent: Option<&str>, item: &str, experience: i32| {
        let criterion = json!({
            "trigger": "minecraft:inventory_changed",
            "conditions": {"items": [{"items": item}]}
        });
        let mut file = json!({
            "criteria": {"c": criterion},
            "display": {"icon": {"id": item}, "title": "t", "description": "d"},
            "rewards": {"experience": experience}
        });
        if let Some(parent) = parent {
            file["parent"] = parent.into();
        }
        file.to_string().into_bytes()
    };
    let files = [
        ("a:root".to_owned(), file(None, "minecraft:stone", 0)),
        (
            "a:child".to_owned(),
            file(Some("a:root"), "minecraft:stick", 12),
        ),
    ];
    let all = Advancements::read(&files, &config.items, &mut |_| None);
    assert_eq!(all.len(), 2);
    ServerConfig {
        advancements: Arc::new(all),
        ..config
    }
}

/// Chat lines about advancements, updates, experience and tabs, in the order they came.
fn heard(packets: &Receiver<Vec<u8>>) -> Vec<String> {
    let name = |payload: Vec<u8>| match packet_id(&payload).unwrap() {
        SystemChat::ID => {
            let content = SystemChat::decode(&payload).unwrap().content;
            let key = content.get("translate")?.as_str()?;
            key.contains("advancement").then(|| key.to_owned())
        }
        UpdateAdvancements::ID => {
            let update = UpdateAdvancements::decode(&payload).unwrap();
            let added = update.added.iter().map(|entry| entry.id.as_str());
            let added: Vec<&str> = added.collect();
            Some(format!("{} {}", update.reset, added.join(" ")))
        }
        SetEntityData::ID => {
            let data = SetEntityData::decode(&payload).unwrap();
            let score = data
                .entries
                .into_iter()
                .find(|entry| entry.index == SCORE)?;
            (score.value != EntityDataValue::Int(0)).then(|| format!("{:?}", score.value))
        }
        SetExperience::ID => {
            let total = SetExperience::decode(&payload).unwrap().total;
            (total > 0).then(|| format!("{total} points"))
        }
        SelectAdvancementsTab::ID => {
            let tab = SelectAdvancementsTab::decode(&payload).unwrap();
            Some(format!("tab {:?}", tab.id))
        }
        _ => None,
    };
    packets.try_iter().filter_map(name).collect()
}

#[test]
fn everybody_hears_of_it_and_only_the_player_gets_it() {
    let mut server = Server::new(with_advancements());
    let known = Known::new("Guest".into(), None);
    let guest = server.guest_known(known, GUEST, PlayerMode::Survival, true);
    server.state.tick();
    assert_eq!(heard(&server.owner), ["true "]);
    assert_eq!(heard(&guest.rx), ["true "]);

    server.send(OWNER, &command("give Guest minecraft:stone"));
    server.state.tick();
    assert_eq!(heard(&server.owner), [TASK]);
    assert_eq!(heard(&guest.rx), [TASK, "false a:root a:child"]);

    server.send(OWNER, &command("give Guest minecraft:stick"));
    server.state.tick();
    assert_eq!(heard(&server.owner), [TASK, "Int(12)"]);
    let real_order = [TASK, "Int(12)", "false ", "12 points"];
    assert_eq!(heard(&guest.rx), real_order);

    server.send(OWNER, &command("give Owner minecraft:stone"));
    server.state.tick();
    assert_eq!(heard(&server.owner), [TASK, "false a:root a:child"]);
    assert_eq!(heard(&guest.rx), [TASK]);

    server.state.tick();
    assert!(heard(&server.owner).is_empty() && heard(&guest.rx).is_empty());
}

#[test]
fn a_tab_is_answered_when_another_one_is_chosen() {
    let mut server = Server::new(with_advancements());
    server.state.tick();
    heard(&server.owner);
    let mut open = |id: &str| {
        server.send(OWNER, &AdvancementTab::Open(id.into()));
        server.send(OWNER, &AdvancementTab::Close);
        heard(&server.owner)
    };
    assert!(open("a:nowhere").is_empty());
    assert_eq!(open("a:root"), [r#"tab Some("a:root")"#]);
    assert!(open("a:root").is_empty());
    assert!(open("a:nowhere").is_empty());
    assert_eq!(open("a:child"), ["tab None"]);
    assert_eq!(open("a:root"), [r#"tab Some("a:root")"#]);
}

#[test]
fn without_files_nothing_is_sent() {
    let mut server = Server::new(config());
    server.send(OWNER, &command("give Owner minecraft:stone"));
    server.state.tick();
    assert!(heard(&server.owner).is_empty());
}

#[test]
fn what_was_reached_is_told_once_and_an_old_file_counts_what_is_there() {
    let (_root, mut server) = saved_world();
    let visit = |server: &mut Server| {
        let known = Known::new("Guest".into(), None);
        server.guest_known(known, GUEST, PlayerMode::Survival, true)
    };
    let told = |guest: &Guest| {
        let mut told = heard(&guest.rx);
        told.retain(|what| !what.ends_with("points") && !what.starts_with("Int"));
        told
    };
    let all = "true a:root a:child";

    let guest = visit(&mut server);
    server.send(OWNER, &command("give Guest minecraft:stone"));
    server.send(OWNER, &command("give Guest minecraft:stick"));
    server.state.tick();
    assert_eq!(told(&guest), [TASK, TASK, all]);
    let file = server.session(GUEST).file();
    server.state.leave(GUEST);

    let guest = visit(&mut server);
    server.state.tick();
    assert_eq!(told(&guest), [all], "nothing is told twice");
    server.state.leave(GUEST);

    let save = server.state.save.as_ref().unwrap();
    let mut data = save.load_player(file).unwrap().unwrap();
    let reached = data.advancements.take().unwrap();
    assert!(reached.keys().eq(["a:child", "a:root"]));
    save.write_player(file, &data).unwrap();
    let guest = visit(&mut server);
    server.state.tick();
    assert_eq!(told(&guest), [TASK, TASK, all], "as on the first visit");

    server.send(OWNER, &command("kill Guest"));
    for _ in 0..5 {
        server.state.tick();
    }
    let session = server.session(GUEST);
    assert!(session.vitals().dead);
    let mut slots = session.inventory().player_slots.iter();
    assert!(slots.all(Slot::is_empty));
    let saved = session.saved_advancements().unwrap();
    assert!(saved.keys().eq(["a:child", "a:root"]));
    assert!(told(&guest).is_empty());
}

fn saved_world() -> (tempfile::TempDir, Server) {
    let root = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(root.path().to_owned()));
    let kind = WorldTypeV774::Flat;
    let (folder, _) = saves
        .create("World", 1, GameMode::Survival, kind, 1)
        .unwrap();
    let config = with_advancements();
    let (blocks, items) = (config.blocks.clone(), config.items.clone());
    let target = saves.open_locked(&folder, blocks, items).unwrap();
    let mut server = Server::new(config);
    server.state.save = Some(target);
    (root, server)
}

/// A player file over 1 MiB would not open any more.
#[test]
fn strange_entries_and_a_full_inventory_fit_into_the_player_file() {
    let (_root, mut server) = saved_world();
    let dir = server.state.save.as_ref().unwrap().dir().to_owned();
    let stone = server.state.config.items.index("minecraft:stone").unwrap();
    let join = |server: &mut Server| {
        let known = Known::new("Guest".into(), None);
        server.guest_known(known, GUEST, PlayerMode::Creative, true)
    };
    let guest = join(&mut server);
    let file = server.session(GUEST).file();
    server.state.leave(GUEST);
    drop(guest);

    let mut data = read_player(&dir, file).unwrap().unwrap();
    let strange = (0..9_000).map(|number| {
        let id = format!("a:{number:05}{}", "x".repeat(60));
        (id, [("c".to_owned(), 1_798_821_956_448)].into())
    });
    let mut strange: SavedAdvancements = strange.collect();
    strange.insert("a:root".into(), [("c".to_owned(), 5)].into());
    data.advancements = Some(strange);
    write_player(&dir, file, &data).unwrap();
    assert!(
        read_player(&dir, file).unwrap().is_some(),
        "it is no larger"
    );

    let _guest = join(&mut server);
    const SLOTS: std::ops::Range<i16> = 9..46;
    for slot in SLOTS {
        let name = Nbt::String("n".repeat(15_500));
        let item = Slot {
            count: 1,
            item_id: i32::from(stone),
            added: vec![DataComponent::CustomName(name)],
            removed: Vec::new(),
        };
        server.send(GUEST, &SetCreativeModeSlot { slot, item });
    }
    server.state.tick();
    server.state.leave(GUEST);
    let data = read_player(&dir, file).unwrap().unwrap();
    assert_eq!(data.inventory.len(), SLOTS.len());
    let whole = |slot: &SavedSlotV774| slot.stack.patch.data.is_some();
    assert!(
        data.inventory.iter().all(whole),
        "with everything they have"
    );
    let saved = data.advancements.unwrap();
    assert_eq!(saved["a:root"]["c"], 5, "what the files know stays");
    assert!((1_000..2_000).contains(&saved.len()), "{}", saved.len());
}
