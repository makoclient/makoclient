//! Types the command lines of `1.21.11-chat-line` (oracle runs 52117085203 and 52119385422) into
//! our chat and compares, line by line, what it offers and which lines it asks the server about.
//! The real client's questions are packets, so they must be the same ones in the same order.

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use mako_client_v774::v774_chat::{ChatLook, ChatOverlay, ClickOutcome, Doubt, Send};
use mako_protocol::Packet;
use mako_protocol::codec::read_var_int;
use mako_protocol::v774::configuration::clientbound::UpdateTags;
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::hud::clientbound::CommandCompletions;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::Commands;
use mako_render::Ui;
use mako_world_v774::{BlockRegistry, RegistryLookups};
use serde_json::{Map, Value, json};
use winit::keyboard::KeyCode;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-chat-line";
/// Rows of a list that reaches the middle of the window.
const LONG_LIST: usize = 10;
/// The lines whose usage or error still points somewhere else than the real client's.
const KNOWN_WRONG_LINES: &str = include_str!("chat_line_1211_wrong.txt");

fn folder(kind: &str, set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(set)
}

fn read(path: &Path) -> Result<Value> {
    let text = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(serde_json::from_slice(&text)?)
}

fn packet<P: Packet>(trace: &Value, name: &str) -> Result<P> {
    let traffic = trace["traffic"].as_array().ok_or("traffic")?;
    let packet = traffic.iter().rev().find(|packet| packet["name"] == name);
    let wire = packet.ok_or(name.to_owned())?["wire"].as_str();
    let mut bytes = vec![u8::try_from(P::ID)?];
    bytes.extend(from_hex(wire.ok_or("wire")?)?);
    Ok(P::decode(&bytes)?)
}

fn from_hex(wire: &str) -> Result<Vec<u8>> {
    let pairs = (0..wire.len()).step_by(2);
    let bytes = pairs.map(|at| u8::from_str_radix(&wire[at..at + 2], 16));
    Ok(bytes.collect::<std::result::Result<_, _>>()?)
}

fn strings(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|name| name.as_str().map(str::to_owned))
        .collect()
}

/// The names the recording's client had, and the tags of a real server.
fn lookups(names: &Value) -> Result<RegistryLookups> {
    let registries: Vec<Registry> = names
        .as_object()
        .ok_or("names")?
        .iter()
        .filter(|(key, _)| *key != "block_properties")
        .map(|(key, list)| registry(&format!("minecraft:{key}"), strings(list)))
        .collect();
    let players = read(&folder("traces", "1.21.11-tab-state").join("player_list.json"))?;
    let tags: UpdateTags = packet(&players, "minecraft:update_tags")?;
    Ok(RegistryLookups::from_registries(
        &registries,
        &tags.registries,
    )?)
}

fn registry(id: &str, names: Vec<String>) -> Registry {
    Registry {
        id: id.into(),
        entries: names
            .into_iter()
            .map(|id| RegistryEntry { id, data: None })
            .collect(),
    }
}

/// A block report with one state for every value of a property.
fn blocks(names: &Value) -> Result<BlockRegistry> {
    let mut report = Map::new();
    let mut id = 0;
    for name in strings(&names["block"]) {
        let mut states = Vec::new();
        let properties = names["block_properties"][&name].as_object();
        let most = properties
            .into_iter()
            .flatten()
            .filter_map(|(_, values)| values.as_array().map(Vec::len))
            .max();
        for at in 0..most.unwrap_or(1) {
            let mut state = Map::new();
            for (key, values) in properties.into_iter().flatten() {
                let values = values.as_array().ok_or("values")?;
                state.insert(key.clone(), values[at.min(values.len() - 1)].clone());
            }
            states.push(json!({ "id": id, "default": at == 0, "properties": state }));
            id += 1;
        }
        report.insert(name, json!({ "states": states }));
    }
    Ok(BlockRegistry::from_blocks_report(&serde_json::to_vec(
        &report,
    )?)?)
}

fn key_of(code: i64) -> Result<KeyCode> {
    Ok(match code {
        65 => KeyCode::KeyA,
        256 => KeyCode::Escape,
        257 => KeyCode::Enter,
        258 => KeyCode::Tab,
        259 => KeyCode::Backspace,
        262 => KeyCode::ArrowRight,
        263 => KeyCode::ArrowLeft,
        264 => KeyCode::ArrowDown,
        265 => KeyCode::ArrowUp,
        268 => KeyCode::Home,
        269 => KeyCode::End,
        other => return Err(format!("key {other}").into()),
    })
}

/// The id and text of a question of the real client.
type Question = (i32, String);

/// The lines the real client asked the server about, by tick.
fn questions(trace: &Value) -> Result<HashMap<i64, Vec<Question>>> {
    let mut out: HashMap<i64, Vec<Question>> = HashMap::new();
    for packet in trace["traffic"].as_array().ok_or("traffic")? {
        if packet["name"] != "minecraft:command_suggestion" {
            continue;
        }
        let bytes = from_hex(packet["wire"].as_str().ok_or("wire")?)?;
        // The transaction id and the length of the text, both VarInts.
        let mut rest = bytes.as_slice();
        let id = read_var_int(&mut rest)?;
        read_var_int(&mut rest)?;
        let tick = packet["tick"].as_i64().ok_or("tick")?;
        let text = String::from_utf8(rest.to_vec())?;
        out.entry(tick).or_default().push((id, text));
    }
    Ok(out)
}

/// The server's answers with their ticks.
fn answers(trace: &Value) -> Result<Vec<(i64, CommandCompletions)>> {
    let mut out = Vec::new();
    for packet in trace["traffic"].as_array().ok_or("traffic")? {
        let wire = packet["wire"].as_str();
        if packet["name"] == "minecraft:command_suggestions"
            && let Some(wire) = wire
        {
            let mut bytes = vec![u8::try_from(CommandCompletions::ID)?];
            bytes.extend(from_hex(wire)?);
            let tick = packet["tick"].as_i64().ok_or("tick")?;
            out.push((tick, CommandCompletions::decode(&bytes)?));
        }
    }
    Ok(out)
}

/// An error without its words, which the repository does not have: where it points to.
fn place(line: &str) -> &str {
    line.find(" at position ").map_or(line, |at| &line[at..])
}

/// Whether a line above the box is an error. A usage starts with a place for an argument.
fn is_error(line: &str) -> bool {
    !line.starts_with(['<', '[', '('])
}

/// Clicks a chat line that runs this command.
fn click_command(chat: &mut ChatOverlay, ui: &mut Ui, command: &str) -> ClickOutcome {
    const WINDOW: (u32, u32) = (854, 480);
    const NEWEST_LINE: (f32, f32) = (8.5, 195.5);
    let text = |text: &str| Nbt::String(text.into());
    let event = Nbt::Compound(vec![
        ("action".into(), text("run_command")),
        ("command".into(), text(command)),
    ]);
    let message = Nbt::Compound(vec![
        ("text".into(), text("click")),
        ("click_event".into(), event),
    ]);
    let now = Instant::now();
    chat.clear_messages();
    chat.system(&message, false, now);
    ui.begin(WINDOW.0, WINDOW.1, 2.0);
    chat.draw(ui, now, NEWEST_LINE);
    chat.press(NEWEST_LINE, false)
}

#[test]
fn the_chat_offers_and_asks_what_the_real_client_does() -> Result {
    let names = read(&folder("traces", SET).join("command-names.json"))?;
    let lookups = lookups(&names)?;
    let blocks = blocks(&names)?;
    let (mut offered, mut asked) = (0, 0);
    let mut failures = Vec::new();
    let mut drawn = Ui::new();
    let (mut wrong_lines, mut wrong_keys) = (Vec::new(), Vec::new());
    let (mut unasked, mut other_reason, mut needless) = (Vec::new(), Vec::new(), Vec::new());
    let mut files: Vec<PathBuf> = fs::read_dir(folder("scenarios", SET))?
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<_>>()?;
    files.sort();
    let first = read(&folder("traces", SET).join("01_players.json"))?;
    for path in files {
        let name = path.file_stem().and_then(|n| n.to_str()).ok_or("name")?;
        let scenario = read(&path)?;
        let trace = read(&folder("traces", SET).join(format!("{name}.json")))?;
        let context = [
            ("command.context.parse_error", "%s at position %s: %s"),
            ("command.context.here", "<--[HERE]"),
            (
                "particle.invalidOptions",
                "Can't parse particle options: %s",
            ),
            (
                "arguments.item.component.repeated",
                "Item component '%s' was repeated, but only one value can be specified",
            ),
        ];
        let context = context.map(|(key, text)| (key.to_owned(), text.to_owned()));
        let mut chat = ChatOverlay::new(HashMap::from(context));
        let mut answers = answers(&trace)?.into_iter().peekable();
        // Our numbers for the real client's questions.
        let mut numbers: HashMap<i32, i32> = HashMap::new();
        let tree: Commands = packet(&first, "minecraft:commands")?;
        let mut clicked = ChatOverlay::new(HashMap::new());
        clicked.set_chat_session(0, true);
        clicked.set_commands(tree.nodes.clone(), tree.root, &lookups, &blocks);
        clicked.open("", Instant::now());
        chat.set_commands(tree.nodes, tree.root, &lookups, &blocks);
        let mut players = vec!["MakoOracle".to_owned()];
        if name == "10_two_players" {
            players.push("Alex".into());
        }
        chat.set_players(players);
        chat.set_look(ChatLook {
            suggest: scenario["options"]["autoSuggestions"] != 0,
            ..ChatLook::default()
        });
        chat.set_teams(vec!["reds".into()]);
        chat.set_levels(vec!["minecraft:overworld".into()]);
        // The scene before it had sent two commands and left a line in the box, whose name Tab
        // had completed (`13_keys`).
        let mut draft = "";
        if name == "14_keys_off" {
            for sent in ["/recipe give @s nothing", "/gamemode survival"] {
                chat.open(sent, Instant::now());
                chat.key(KeyCode::Enter, None, false, false, false);
            }
            draft = "/tp @s MakoOracle";
        }
        chat.open(draft, Instant::now());
        while chat.take_request().is_some() {}
        let questions = questions(&trace)?;
        let mut shown: HashMap<i64, Value> = HashMap::new();
        let mut last = Value::Null;
        for tick in trace["ticks"].as_array().ok_or("ticks")? {
            if tick["chat_line"].is_object() {
                last = tick["chat_line"].clone();
            }
            shown.insert(tick["tick"].as_i64().ok_or("tick")?, last.clone());
        }
        let events: Vec<(i64, &Value)> = scenario["events"]
            .as_array()
            .ok_or("events")?
            .iter()
            .filter(|event| event["ui"].is_object())
            .filter_map(|event| Some((event["tick"].as_i64()?, &event["ui"])))
            .collect();
        let mut line = draft.to_owned();
        let mut tabbed = false;
        for (index, &(tick, ui)) in events.iter().enumerate() {
            while let Some((_, mut answer)) = answers.next_if(|(at, _)| *at < tick) {
                if let Some(&id) = numbers.get(&answer.transaction_id) {
                    answer.transaction_id = id;
                    chat.completions(&answer);
                }
            }
            let typed = ui["text"].as_str();
            if let Some(text) = typed {
                for c in text.chars() {
                    chat.key(KeyCode::F24, Some(&c.to_string()), false, false, false);
                }
                line.push_str(text);
            } else {
                let code = key_of(ui["key"].as_i64().ok_or("key")?)?;
                let ctrl = ui["ctrl"] == true;
                // The pointer of the recording lay on the second row of a long list, which chose it
                // (oracle run 52126861617: short lists start with the first row).
                let long = scenario["options"]["autoSuggestions"] != 0
                    && chat
                        .offered()
                        .is_some_and(|(_, _, items)| items.len() > LONG_LIST);
                if code == KeyCode::Tab && !tabbed && long {
                    chat.key(KeyCode::ArrowDown, None, false, false, false);
                }
                tabbed = code == KeyCode::Tab;
                if chat.key(code, None, ctrl, false, false).closed {
                    chat.open("", Instant::now());
                }
                line.clear();
            }
            let mut ours = Vec::new();
            while let Some(send) = chat.take_request() {
                if let Send::TabComplete { id, text } = send {
                    ours.push((id, text));
                }
            }
            let real = questions.get(&tick).cloned().unwrap_or_default();
            asked += real.len();
            numbers.extend(real.iter().zip(&ours).map(|(real, ours)| (real.0, ours.0)));
            let ours: Vec<&String> = ours.iter().map(|(_, text)| text).collect();
            let real: Vec<&String> = real.iter().map(|(_, text)| text).collect();
            if ours != real {
                failures.push(format!("{name} {tick} {ui}: asks {ours:?}, real {real:?}"));
            }
            // What the server offered is its own business.
            // Two scenes began with a line that the scene before them had left in the box.
            let left = index == 0 && matches!(name, "12_more" | "13_keys");
            if typed.is_none() || !real.is_empty() || !line.starts_with('/') || left {
                continue;
            }
            let real = &shown[&(tick + 2)];
            let texts = strings(&real["texts"]);
            let count = real["count"].as_u64().unwrap_or(0) as usize;
            let range = |key: &str| real[key].as_u64().unwrap_or(0) as usize;
            let (start, end, mut items) = match chat.offered() {
                Some((start, length, items)) => (start, start + length, items.to_vec()),
                None => (0, 0, Vec::new()),
            };
            items.sort_by_key(|item| item.to_lowercase());
            offered += 1;
            let hints = chat.hints();
            let hints: Vec<&str> = hints.iter().map(|line| place(line)).collect();
            let lines = strings(&real["lines"]);
            let lines: Vec<&str> = lines.iter().map(|line| place(line)).collect();
            if hints != lines {
                wrong_keys.push(format!("{name} {line}"));
                wrong_lines.push(format!("{name} {line:?}: {hints:?}, real {lines:?}"));
            }
            // A clicked command is judged by the same reader.
            let outcome = click_command(&mut clicked, &mut drawn, &line);
            let real_error = lines.iter().any(|line| is_error(line));
            match (&outcome.ask_command, real_error) {
                (Some((Doubt::Unknown, _)), true) => {}
                (Some((doubt, _)), true) => other_reason.push(format!("{line:?} {doubt:?}")),
                (None, true) => unasked.push(format!("{line:?} {lines:?}")),
                (_, false) if hints.iter().any(|line| is_error(line)) => {
                    needless.push(format!("{line:?} {hints:?}, real {lines:?}"));
                }
                _ => {}
            }
            let same = items.len() == count
                && (start, end) == (range("start"), range("end"))
                && items.iter().take(texts.len()).eq(&texts);
            if !same {
                let few = |items: &[String]| items.iter().take(8).cloned().collect::<Vec<_>>();
                failures.push(format!(
                    "{name} {line:?}: {start}..{end} {} {:?}, real {}..{} {count} {:?}",
                    items.len(),
                    few(&items),
                    range("start"),
                    range("end"),
                    few(&texts),
                ));
            }
        }
    }
    println!("{offered} lines and {asked} questions compared");
    for (what, list) in [
        ("run unasked", &unasked),
        ("ask for another reason", &other_reason),
        ("ask without need", &needless),
    ] {
        println!("{} commands would {what}:\n{}", list.len(), list.join("\n"));
    }
    println!(
        "{} usage lines differ:\n{}",
        wrong_lines.len(),
        wrong_lines.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        wrong_keys.iter().eq(KNOWN_WRONG_LINES.lines()),
        "the list of wrong lines is another one"
    );
    assert!(unasked.is_empty() && needless.is_empty());
    // An operator command asks because it needs rights; the real client says that it is wrong.
    assert_eq!(other_reason.len(), 76);
    assert!(offered > 800 && asked > 280, "{offered} {asked}");
    Ok(())
}
