//! Advancements of our own worlds against the real 1.21.11 server: `tools/server-probe/advance.py`,
//! run 53168052459. The definitions of `trees.json` and `inventory.json` are our own data pack, which
//! the real server read there; `vanilla.json` holds what it sent of its own files.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_client_v774::v774_host;
use mako_integrated_server::v774::{
    Advancements, HostConfig, PlayerDataV774, Progress, read_player, write_player,
};
use mako_protocol::packet::Packet;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::SystemChat;
use mako_protocol::v774::screens::clientbound::UpdateAdvancements;
use mako_protocol::v774::screens::serverbound::AdvancementTab;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySession, connect};
use mako_world_v774::ItemRegistry;
use serde_json::{Value, json};

const NOW: i64 = 1_798_821_956_448;

fn trace(set: &str, name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("traces/{set}/{name}.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn recorded(name: &str) -> Value {
    trace("1.21.11-advancements", name)
}

/// Every item of the game under its own number.
fn items() -> ItemRegistry {
    let list = trace("1.21.11-crafting", "items");
    ItemRegistry::from_listing(list.as_array().unwrap().iter().map(|item| {
        let max = i32::try_from(item["max"].as_i64().unwrap()).unwrap();
        (text(&item["name"]), max, serde_json::Map::new())
    }))
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn read(files: &[(String, Value)]) -> Arc<Advancements> {
    let files: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(name, value)| (name.clone(), value.to_string().into_bytes()))
        .collect();
    Arc::new(Advancements::read(&files, &items(), &mut |_| None))
}

fn nobody_earns(parent: Option<String>, display: Option<Value>) -> Value {
    let mut file = json!({
        "criteria": {"c": {"trigger": "minecraft:impossible"}},
        "requirements": [["c"]]
    });
    if let Some(parent) = parent {
        file["parent"] = parent.into();
    }
    if let Some(display) = display {
        file["display"] = display;
    }
    file
}

fn display(hidden: bool) -> Value {
    json!({
        "icon": {"id": "minecraft:stone"}, "title": "t", "description": "d", "hidden": hidden
    })
}

struct Entry {
    id: String,
    place: Option<[f32; 2]>,
}

/// The entries `[name, parent, hidden, x, y, ..]` of a recording as files.
fn tree(rows: &Value) -> (Vec<Entry>, Arc<Advancements>) {
    let rows = rows.as_array().unwrap();
    let name = |row: &Value| match text(&row[0]) {
        name if name.contains(':') => name,
        name => format!("mako:{name}"),
    };
    let files: Vec<(String, Value)> = rows
        .iter()
        .map(|row| {
            let parent = row[1].as_u64().map(|_| name(&rows[number(&row[1])]));
            let shown = (!row[3].is_null()).then(|| display(row[2].as_bool().unwrap()));
            (name(row), nobody_earns(parent, shown))
        })
        .collect();
    let entries = rows
        .iter()
        .map(|row| Entry {
            id: name(row),
            place: row[3]
                .as_f64()
                .map(|x| [x as f32, row[4].as_f64().unwrap() as f32]),
        })
        .collect();
    (entries, read(&files))
}

fn places_match(entries: &[Entry], all: &Advancements) {
    for entry in entries {
        assert_eq!(all.place(&entry.id), entry.place, "{}", entry.id);
    }
}

#[test]
fn every_entry_has_the_place_the_real_server_gives_it() {
    for (number, rows) in recorded("trees")["trees"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (entries, all) = tree(&rows["nodes"]);
        println!("tree {number}");
        places_match(&entries, &all);
    }
    let (entries, all) = tree(&recorded("vanilla")["entries"]);
    assert_eq!(entries.len(), 125);
    places_match(&entries, &all);
}

/// What a client has after the updates so far.
#[derive(Default)]
struct Client(BTreeSet<String>);

impl Client {
    /// Gives back the entries whose progress came.
    fn hear(&mut self, progress: &mut Progress) -> BTreeSet<String> {
        let Some(update) = progress.update() else {
            return BTreeSet::new();
        };
        if update.reset {
            self.0.clear();
        }
        for id in &update.removed {
            assert!(self.0.remove(id), "{id} was never there");
        }
        for added in &update.added {
            assert!(self.0.insert(added.id.clone()), "{} came twice", added.id);
            let told = update.progress.iter().any(|entry| entry.id == added.id);
            assert!(told, "{} came without its progress", added.id);
        }
        for entry in &update.progress {
            assert!(self.0.contains(&entry.id), "{} is not there", entry.id);
        }
        let told = update.progress.into_iter().map(|entry| entry.id);
        told.collect()
    }
}

fn set(entries: &[Entry], numbers: &Value) -> BTreeSet<String> {
    let numbers = numbers.as_array().unwrap().iter();
    numbers.map(|at| entries[number(at)].id.clone()).collect()
}

#[test]
fn the_client_sees_the_entries_the_real_server_shows() {
    for (number, rows) in recorded("trees")["trees"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (entries, all) = tree(&rows["nodes"]);
        let mut progress = Progress::new(all, Default::default());
        let mut client = Client::default();
        let mut done = BTreeSet::new();
        for (step, row) in rows["done_and_shown"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let next = set(&entries, &row[0]);
            for id in done.difference(&next) {
                progress.revoke(id, None);
            }
            for id in next.difference(&done) {
                progress.grant(id, None, NOW);
            }
            let shown = set(&entries, &row[1]);
            let mut news: BTreeSet<String> = shown.difference(&client.0).cloned().collect();
            news.extend(next.symmetric_difference(&done).cloned());
            news.retain(|id| shown.contains(id));
            done = next;
            let told = client.hear(&mut progress);
            assert_eq!(client.0, shown, "tree {number} step {step}");
            assert_eq!(told, news, "tree {number} step {step}: new or changed");
        }
    }
    let rows = recorded("vanilla");
    let (entries, all) = tree(&rows["entries"]);
    for (entry, row) in entries.iter().zip(rows["entries"].as_array().unwrap()) {
        let mut progress = Progress::new(all.clone(), Default::default());
        let mut client = Client::default();
        progress.grant(&entry.id, None, NOW);
        client.hear(&mut progress);
        assert_eq!(client.0, set(&entries, &row[5]), "only {}", entry.id);
    }
}

fn inventory_files() -> Vec<(String, Value)> {
    let trace = recorded("inventory");
    let files = trace["advancements"].as_object().unwrap().iter();
    files
        .map(|(name, file)| (format!("mako:inv/{name}"), file.clone()))
        .collect()
}

/// The recording also has conditions no file of the game uses outside the recipes. Ours may leave
/// those out, but must not hand them out wrongly.
#[test]
fn having_items_counts_when_it_counts_on_the_real_server() {
    const NEEDED: [&str; 4] = ["none", "one", "two", "two_same"];
    let items = items();
    let trace = recorded("inventory");
    let all = read(&inventory_files());
    let mut progress = Progress::new(all.clone(), Default::default());
    let mut menu = vec![Slot::empty(); 46];
    let mut counted = 0;
    for step in trace["steps"].as_array().unwrap() {
        let changed = step["changed"].as_array().unwrap();
        for change in changed {
            let mut stack = Slot::empty();
            if let Some(name) = change[1][0].as_str() {
                stack.item_id = i32::from(items.index(name).unwrap());
                stack.count = i32::try_from(change[1][1].as_i64().unwrap()).unwrap();
            }
            menu[number(&change[0])] = stack;
        }
        let mut earned = BTreeSet::new();
        for change in changed {
            for entry in progress.inventory_changed(&menu, number(&change[0]), NOW) {
                let name = entry.id.strip_prefix("mako:inv/").unwrap().to_owned();
                assert!(earned.insert(name), "{} twice", entry.id);
            }
        }
        if !step["then"].is_null() {
            progress = Progress::new(all.clone(), Default::default());
            continue;
        }
        let real: BTreeSet<String> = step["earned"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert!(earned.is_subset(&real), "{}: {earned:?}", step["do"]);
        for name in NEEDED {
            assert_eq!(
                earned.contains(name),
                real.contains(name),
                "{}: {name}",
                step["do"]
            );
            counted += usize::from(real.contains(name));
        }
    }
    assert_eq!(counted, 36);
}

#[test]
fn a_tag_stands_for_its_items() {
    let file = json!({
        "criteria": {"c": {
            "trigger": "minecraft:inventory_changed",
            "conditions": {"items": [{"items": "#minecraft:outer"}]}
        }},
        "display": display(false)
    });
    let items = items();
    let files = [("mako:tag".to_owned(), file.to_string().into_bytes())];
    let all = Advancements::read(&files, &items, &mut |tag| match tag {
        "minecraft:outer" => Some(br##"{"values": ["#minecraft:inner"]}"##.to_vec()),
        "minecraft:inner" => Some(br#"{"values": ["minecraft:cobblestone"]}"#.to_vec()),
        _ => None,
    });
    let mut progress = Progress::new(Arc::new(all), Default::default());
    let mut menu = vec![Slot::empty(); 46];
    for (name, count) in [("minecraft:dirt", 0), ("minecraft:cobblestone", 1)] {
        menu[9].item_id = i32::from(items.index(name).unwrap());
        menu[9].count = 1;
        assert_eq!(progress.inventory_changed(&menu, 9, NOW).len(), count);
    }
}

/// The iron boots after the iron helmet gave no update, and the saved file held only the helmet
/// (`base/First.jsonl`, lines 135 to 145). A command still meets every criterion.
#[test]
fn a_finished_entry_counts_no_more() {
    let has = |item: &str| {
        json!({
            "trigger": "minecraft:inventory_changed",
            "conditions": {"items": [{"items": item}]}
        })
    };
    let pieces = ["minecraft:iron_helmet", "minecraft:iron_boots"];
    let id = "minecraft:story/obtain_armor";
    let file = json!({
        "criteria": {"helmet": has(pieces[0]), "boots": has(pieces[1])},
        "requirements": [["helmet", "boots"]],
        "display": display(false)
    });
    let all = read(&[(id.to_owned(), file)]);
    let mut progress = Progress::new(all.clone(), Default::default());
    progress.update();
    let items = items();
    let mut menu = vec![Slot::empty(); 46];
    for (at, piece) in (36..).zip(pieces) {
        menu[at].item_id = i32::from(items.index(piece).unwrap());
        menu[at].count = 1;
    }
    assert_eq!(progress.inventory_changed(&menu, 36, NOW).len(), 1);
    assert!(progress.update().is_some());
    assert!(progress.inventory_changed(&menu, 37, NOW).is_empty());
    assert!(progress.update().is_none());
    let helmet: BTreeMap<String, i64> = [("helmet".to_owned(), NOW)].into();
    assert_eq!(progress.saved()[id], helmet);

    let mut progress = Progress::new(all, progress.saved());
    progress.update();
    for at in [36, 37] {
        assert!(progress.inventory_changed(&menu, at, NOW).is_empty());
    }
    assert_eq!(progress.saved()[id], helmet, "nor at the next visit");
    assert!(progress.update().is_none());
    assert!(progress.grant(id, None, NOW).is_none());
    assert_eq!(progress.saved()[id].len(), 2);
    assert!(progress.update().is_some());
}

fn packet(what: &str) -> Cursor<Vec<u8>> {
    let trace = recorded("packets");
    let rows = trace["packets"].as_array().unwrap();
    let row = rows.iter().find(|row| row[0] == what).unwrap();
    let hex = row[1].as_str().unwrap().as_bytes();
    let bytes = hex
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    Cursor::new(bytes)
}

/// The fields of a text come in no fixed order.
fn sorted(value: &Nbt) -> Nbt {
    match value {
        Nbt::Compound(fields) => {
            let mut fields: Vec<(String, Nbt)> = fields
                .iter()
                .map(|(key, value)| (key.clone(), sorted(value)))
                .collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            Nbt::Compound(fields)
        }
        Nbt::List(list) => Nbt::List(list.iter().map(sorted).collect()),
        value => value.clone(),
    }
}

fn same_chat(all: &Advancements, id: &str, what: &str) {
    let real = SystemChat::decode_body(&mut packet(what)).unwrap().content;
    let Nbt::Compound(fields) = &real else {
        panic!("{what}");
    };
    let with = fields.iter().find(|(key, _)| key == "with").unwrap();
    let Nbt::List(with) = &with.1 else {
        panic!("{what}");
    };
    let chat = SystemChat {
        content: all.announcement(id, with[0].clone()).unwrap(),
        action_bar: false,
    };
    let wire = chat.encode().unwrap();
    let ours = SystemChat::decode(&wire).unwrap().content;
    assert_eq!(sorted(&ours), sorted(&real), "{what}");
}

/// Both updates without the recipes, in the same order, and without the height: the real server gives
/// the children another order each time it starts. Nobody compares the time.
fn comparable(mut update: UpdateAdvancements) -> UpdateAdvancements {
    update.added.retain(|entry| !entry.id.contains("recipes/"));
    update.added.sort_by(|a, b| a.id.cmp(&b.id));
    for display in update.added.iter_mut().filter_map(|a| a.display.as_mut()) {
        display.y = 0.0;
    }
    update
        .progress
        .retain(|entry| !entry.id.contains("recipes/"));
    update.progress.sort_by(|a, b| a.id.cmp(&b.id));
    for entry in &mut update.progress {
        entry.criteria.sort_by(|a, b| a.criterion.cmp(&b.criterion));
        for criterion in &mut entry.criteria {
            criterion.obtained = criterion.obtained.map(|_| 0);
        }
    }
    update
}

fn same_update(progress: &mut Progress, what: &str) {
    let real = UpdateAdvancements::decode_body(&mut packet(what)).unwrap();
    let wire = progress.update().unwrap().encode().unwrap();
    let ours = UpdateAdvancements::decode(&wire).unwrap();
    assert_eq!(comparable(ours), comparable(real), "{what}");
}

/// `criterion`: an item to have, or a name nobody can earn.
fn game_file(id: &str, parent: Option<&str>, icon: &str, criterion: &str, more: Value) -> Value {
    let key = format!("advancements.{}", id.replace('/', "."));
    let mut file = json!({
        "criteria": {criterion: {"trigger": "minecraft:impossible"}},
        "display": {
            "title": {"translate": format!("{key}.title")},
            "description": {"translate": format!("{key}.description")},
            "icon": {"id": format!("minecraft:{icon}"), "count": 1}
        },
        "requirements": [[criterion]],
        "sends_telemetry_event": true
    });
    if let Some(parent) = parent {
        file["parent"] = format!("minecraft:{parent}").into();
    }
    for (key, value) in more.as_object().unwrap() {
        if key == "rewards" {
            file["rewards"] = value.clone();
        } else {
            file["display"][key] = value.clone();
        }
    }
    file
}

#[test]
fn update_and_chat_line_are_those_of_the_real_server() {
    let all = read(&inventory_files());
    let mut progress = Progress::new(all.clone(), Default::default());
    assert!(progress.update().unwrap().reset);
    let mut menu = vec![Slot::empty(); 46];
    menu[36].item_id = 1;
    menu[36].count = 1;
    let earned = progress.inventory_changed(&menu, 36, NOW);
    assert_eq!(earned.len(), 3);
    same_update(
        &mut progress,
        "a player with the name Inv gets a stone: update",
    );
    same_chat(
        &all,
        "mako:inv/one",
        "a player with the name Inv gets a stone: chat",
    );
    assert!(all.announcement("mako:inv/root", Nbt::Int(0)).is_some());

    let background = "minecraft:gui/advancements/backgrounds/end";
    let root = json!({"announce_to_chat": false, "show_toast": false, "background": background});
    let files: Vec<(String, Value)> = [
        ("end/root", None, "end_stone", "entered_end", root),
        (
            "end/kill_dragon",
            Some("end/root"),
            "dragon_head",
            "killed_dragon",
            json!({}),
        ),
        (
            "end/enter_end_gateway",
            Some("end/kill_dragon"),
            "ender_pearl",
            "entered_end_gateway",
            json!({}),
        ),
        (
            "end/find_end_city",
            Some("end/enter_end_gateway"),
            "purpur_block",
            "in_city",
            json!({}),
        ),
        (
            "end/elytra",
            Some("end/find_end_city"),
            "elytra",
            "elytra",
            json!({"frame": "goal"}),
        ),
        (
            "nether/netherite_armor",
            None,
            "netherite_chestplate",
            "netherite_armor",
            json!({"frame": "challenge", "rewards": {"experience": 100}}),
        ),
    ]
    .into_iter()
    .map(|(id, parent, icon, criterion, more)| {
        (
            format!("minecraft:{id}"),
            game_file(id, parent, icon, criterion, more),
        )
    })
    .collect();
    let all = read(&files);
    let mut progress = Progress::new(all.clone(), Default::default());
    progress.update();
    let earned = progress.grant("minecraft:end/elytra", None, NOW).unwrap();
    assert_eq!(earned.experience, 0);
    same_update(
        &mut progress,
        "a player with the name First gets an elytra: update",
    );
    assert!(progress.update().is_none(), "nothing new");
    same_chat(
        &all,
        "minecraft:end/elytra",
        "a player with the name First gets an elytra: chat",
    );
    let armour = "minecraft:nether/netherite_armor";
    same_chat(
        &all,
        armour,
        "a player with the name First wears the last piece of netherite: chat",
    );
    assert!(
        all.announcement("minecraft:end/root", Nbt::Int(0))
            .is_none()
    );
    assert_eq!(progress.grant(armour, None, NOW).unwrap().experience, 100);
    assert!(progress.grant(armour, None, NOW).is_none(), "only once");
}

/// Two of many: no chat, no experience and, as the client does not have the entry, no update.
#[test]
fn progress_outlives_the_visit() {
    let many = json!({
        "criteria": {
            "a": {"trigger": "minecraft:impossible"},
            "b": {"trigger": "minecraft:impossible"},
            "c": {"trigger": "minecraft:impossible"}
        },
        "requirements": [["a"], ["b", "c"]],
        "display": display(false)
    });
    let all = read(&[("mako:many".to_owned(), many)]);
    let mut progress = Progress::new(all.clone(), Default::default());
    let first = progress.update().unwrap();
    assert!(first.reset && first.added.is_empty() && first.progress.is_empty());
    assert!(progress.grant("mako:many", Some("b"), NOW).is_none());
    assert!(progress.update().is_none());

    let mut saved = progress.saved();
    let other = [("x".to_owned(), 5)].into();
    saved.insert("other:gone".to_owned(), other);
    let mut progress = Progress::new(all, saved.clone());
    assert!(progress.update().unwrap().added.is_empty());
    assert_eq!(
        progress.saved(),
        saved,
        "also what belongs to no file of today"
    );
    assert!(progress.grant("mako:many", Some("a"), NOW + 1).is_some());
    let update = progress.update().unwrap();
    assert_eq!(update.added.len(), 1);
    let times: Vec<Option<i64>> = update.progress[0]
        .criteria
        .iter()
        .map(|criterion| criterion.obtained)
        .collect();
    assert_eq!(times.iter().flatten().count(), 2);
    assert!(times.contains(&None), "the third is listed as well");
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mako-advancements-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_player_file_keeps_advancements_and_an_old_one_still_opens() {
    let dir = temp("file");
    write_player(&dir, 7, &PlayerDataV774::new()).unwrap();
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .flat_map(|entry| std::fs::read_dir(entry.unwrap().path()).unwrap())
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap();
    let mut old: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("advancements");
    std::fs::write(&file, old.to_string()).unwrap();
    assert!(read_player(&dir, 7).unwrap().is_some());

    let reached = json!({"minecraft:story/root": {"crafting_table": NOW}});
    old["advancements"] = reached.clone();
    std::fs::write(&file, old.to_string()).unwrap();
    let data = read_player(&dir, 7).unwrap().unwrap();
    write_player(&dir, 7, &data).unwrap();
    let new: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(new["advancements"], reached);
}

/// A zip file without compression.
fn jar(files: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, text) in files {
        let mut crc = flate2::Crc::new();
        crc.update(text.as_bytes());
        let size = u32::try_from(text.len()).unwrap();
        let mut head = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        head.extend(crc.sum().to_le_bytes());
        head.extend(size.to_le_bytes());
        head.extend(size.to_le_bytes());
        head.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        head.extend([0, 0]);
        let at = u32::try_from(out.len()).unwrap();
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(text.as_bytes());
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&head);
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = u32::try_from(out.len()).unwrap();
    let count = u16::try_from(files.len()).unwrap().to_le_bytes();
    out.extend(&list);
    out.extend(b"PK\x05\x06\x00\x00\x00\x00");
    out.extend(count);
    out.extend(count);
    out.extend(u32::try_from(list.len()).unwrap().to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// The host reads the jar of the game, so it gets a made up one: our data pack under the names where
/// the game has its own files.
#[test]
fn an_own_world_tells_what_the_player_reached() {
    let dir = temp("jar");
    let version = dir.join("versions/1.21.11");
    std::fs::create_dir_all(version.join("reports")).unwrap();
    let files: Vec<(String, String)> = inventory_files()
        .into_iter()
        .map(|(id, mut file)| {
            if file["parent"].is_string() {
                file["parent"] = "minecraft:inv/root".into();
            }
            let name = id.strip_prefix("mako:").unwrap();
            (
                format!("data/minecraft/advancement/{name}.json"),
                file.to_string(),
            )
        })
        .collect();
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(name, file)| (name.as_str(), file.clone()))
        .collect();
    std::fs::write(version.join("1.21.11.jar"), jar(&files)).unwrap();
    std::fs::write(version.join("1.21.11.json"), "{}").unwrap();
    let names = ["air", "stone", "grass_block", "dirt", "bedrock"];
    let blocks: serde_json::Map<String, Value> = (0..)
        .zip(names)
        .map(|(id, name)| {
            let states = json!({"states": [{"id": id, "default": true}]});
            (format!("minecraft:{name}"), states)
        })
        .collect();
    let items: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| (format!("minecraft:{name}"), json!({"components": {}})))
        .collect();
    let reports = version.join("reports");
    std::fs::write(
        reports.join("blocks.json"),
        Value::Object(blocks).to_string(),
    )
    .unwrap();
    std::fs::write(reports.join("items.json"), Value::Object(items).to_string()).unwrap();

    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "joins_the_made_up_game", "--ignored"])
        .args(["--nocapture", "--test-threads=1"])
        .env("MAKO_MINECRAFT_DIR", &dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("1 passed"), "{said}");
}

fn wait<T>(session: &mut PlaySession, what: &str, pick: impl Fn(PlayEvent) -> Option<T>) -> T {
    let options = ConnectOptions::default();
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        if let Some(found) = pick(session.next_event(&options).unwrap()) {
            return found;
        }
    }
    panic!("{what}: nothing came");
}

fn update(event: PlayEvent) -> Option<UpdateAdvancements> {
    match event {
        PlayEvent::UpdateAdvancements(update) => Some(*update),
        _ => None,
    }
}

#[test]
#[ignore = "an_own_world_tells_what_the_player_reached runs it with a made up game"]
fn joins_the_made_up_game() {
    let host = v774_host::start(HostConfig::localhost(0)).unwrap();
    let port = host.address().port();
    let options = ConnectOptions::default();
    let joined = connect("127.0.0.1", port, "Guest", 7, None, &options).unwrap();
    let mut session = joined.play().unwrap();
    let first = wait(&mut session, "the join", update);
    assert!(first.reset && first.added.is_empty());

    let mut item = Slot::empty();
    // The items report is read in the order of the names.
    (item.item_id, item.count) = (4, 1);
    session
        .send(&SetCreativeModeSlot { slot: 36, item })
        .unwrap();
    let line = wait(&mut session, "the chat line", |event| match event {
        PlayEvent::Chat { content, .. } => Some(content),
        _ => None,
    });
    assert!(format!("{line:?}").contains("chat.type.advancement.task"));
    let next = wait(&mut session, "the stone", update);
    assert!(!next.reset && next.show);
    let ids: BTreeSet<&str> = next.added.iter().map(|entry| entry.id.as_str()).collect();
    let real = ["none", "one", "root", "two_same"].map(|name| format!("minecraft:inv/{name}"));
    assert_eq!(ids, real.iter().map(String::as_str).collect());

    let tab = "minecraft:inv/root".to_owned();
    session.send(&AdvancementTab::Open(tab.clone())).unwrap();
    let chosen = wait(&mut session, "the tab", |event| match event {
        PlayEvent::SelectAdvancementsTab(tab) => Some(tab.id),
        _ => None,
    });
    assert_eq!(chosen, Some(tab));
}
