//! Plays the recordings `1.21.11-menu-results` of `mako-difftest` again: what the real client sent
//! goes to our server, and after every click our window has to hold what the real one showed once
//! the real server had answered.

use mako_protocol::codec::read_var_int;
use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::play::serverbound::{ContainerButtonClick, ContainerSlotStateChanged};

use super::*;

const SET: &str = "1.21.11-menu-results";
/// Entry 8 of an item on the ground is its stack (type 7).
const GROUND_STACK: [u8; 2] = [8, 7];
/// A switch of the crafter comes back this many ticks after the click at most.
const ANSWER_TICKS: i64 = 3;
const MOST_LINES: usize = 12;
/// The whole scene: nothing thrown in it is picked up.
pub(super) const TO_THE_END: i64 = i64::MAX;

enum Action {
    Click(ContainerClick),
    Button(i8),
    Switch { slot: i32, on: bool },
    Close,
    Order(String),
}

/// The packet `p` as the real client or server wrote it.
fn read<P: Packet>(p: &Value) -> P {
    let wire = from_hex(p["wire"].as_str().unwrap());
    P::decode_body(&mut Cursor::new(wire)).unwrap()
}

fn packets(tick: &Value) -> impl Iterator<Item = (&str, &Value)> {
    let list = tick["packets"].as_array().into_iter().flatten();
    list.map(|p| (p["type"].as_str().unwrap(), p))
}

fn number_of(tick: &Value) -> i64 {
    tick["tick"].as_i64().unwrap()
}

/// What the client does in every tick. The recordings don't hold the switches of the crafter, only
/// what the server made of them: the client sends one before the click on the same slot.
fn actions(scene: &Value, ticks: &[Value]) -> BTreeMap<i64, Vec<Action>> {
    let mut all: BTreeMap<i64, Vec<Action>> = BTreeMap::new();
    for tick in ticks {
        for (kind, p) in packets(tick) {
            let action = match kind {
                "click_window" => Action::Click(read(p)),
                "container_button" => Action::Button(read::<ContainerButtonClick>(p).button),
                "close_window" => Action::Close,
                _ => continue,
            };
            all.entry(number_of(tick)).or_default().push(action);
        }
    }
    if scene["blocks"].to_string().contains("minecraft:crafter") {
        for tick in ticks {
            for (_, p) in packets(tick).filter(|(kind, _)| *kind == "recv_container_set_data") {
                let sent: ContainerSetData = read(p);
                let at = number_of(tick);
                let click = all.range_mut(at - ANSWER_TICKS..at).next_back();
                if let Some((_, actions)) = click {
                    let slot = i32::from(sent.property);
                    let on = sent.value == 0;
                    actions.insert(0, Action::Switch { slot, on });
                }
            }
        }
    }
    for event in scene["events"].as_array().into_iter().flatten() {
        if let Some(line) = event["command"].as_str() {
            let at = event["tick"].as_i64().unwrap();
            all.entry(at)
                .or_default()
                .push(Action::Order(line.to_owned()));
        }
    }
    all
}

/// A stack of the scene file.
fn stack_of(seat: &Seat, spec: &Value) -> Slot {
    let item = short(spec["item"].as_str().unwrap());
    let mut added = Vec::new();
    if let Some(damage) = spec["damage"].as_i64() {
        added.push(DataComponent::Damage(damage as i32));
    }
    if let Some(id) = spec["map_id"].as_i64() {
        added.push(DataComponent::MapId(id as i32));
    }
    if let Some(list) = spec["ench"].as_array() {
        let names = recording("traces/1.21.11-crafting/enchantments.json");
        let names = names.as_array().unwrap();
        let level = |one: &Value| {
            let id = names.iter().position(|name| *name == one["id"]).unwrap();
            (id as i32, one["level"].as_i64().unwrap() as i32)
        };
        let list = list.iter().map(level).collect();
        added.push(if item == "enchanted_book" {
            DataComponent::StoredEnchantments(list)
        } else {
            DataComponent::Enchantments(list)
        });
    }
    seat.with(item, spec["count"].as_i64().unwrap_or(1) as i32, added)
}

/// The commands of the scenes: they fill the inventory anew while the window is open.
fn order(seat: &mut Seat, line: &str) {
    if let Some(rest) = line.strip_prefix("item replace entity @p container.") {
        let (place, item) = rest.split_once(" with ").unwrap();
        let place: usize = place.parse().unwrap();
        let (item, count) = item.rsplit_once(' ').unwrap();
        let (item, map) = match item.split_once("[map_id=") {
            Some((item, map)) => (item, map.trim_end_matches(']').parse().ok()),
            None => (item, None),
        };
        let added = map.map(DataComponent::MapId).into_iter().collect();
        let stack = seat.with(short(item), count.parse().unwrap(), added);
        let slot = if place < FIRST_OWN {
            HOTBAR + place
        } else {
            place
        };
        seat.give([(slot, stack)]);
    } else if line == "clear @p" {
        seat.order("clear @s");
    } else if line == "kill @e[type=item]" {
        seat.server.state.items = ItemEntities::new();
    }
}

fn shown(seat: &Seat, slot: &Slot) -> Option<String> {
    let id = u16::try_from(slot.item_id).unwrap();
    let name = seat.server.state.config.items.name(id);
    (!slot.is_empty()).then(|| format!("{}*{}", name.unwrap(), slot.count))
}

fn ground_of(ticks: &[Value], items: &ItemRegistry) -> Vec<(String, i64)> {
    let (mut fresh, mut stacks) = (Vec::new(), Vec::new());
    for (kind, p) in ticks.iter().flat_map(packets) {
        if !matches!(kind, "recv_add_entity" | "recv_set_entity_data") {
            continue;
        }
        let wire = from_hex(p["wire"].as_str().unwrap());
        let mut r = &wire[..];
        let id = read_var_int(&mut r).unwrap();
        if kind == "recv_add_entity" {
            fresh.push(id);
        } else if let Some(at) = fresh.iter().position(|&other| other == id)
            && let Some(mut stack) = r.strip_prefix(&GROUND_STACK)
        {
            fresh.remove(at);
            let stack = Slot::read(&mut stack).unwrap();
            let name = items.name(stack.item_id as u16).unwrap();
            stacks.push((name.to_owned(), i64::from(stack.count)));
        }
    }
    stacks.sort_unstable();
    stacks
}

/// The components but for the numbers of maps, which count on from scene to scene.
fn data_of(slot: &Slot) -> (Vec<String>, Option<i32>) {
    let mut map = None;
    let mut all = Vec::new();
    for component in &slot.added {
        match component {
            DataComponent::MapId(id) => map = Some(*id),
            other => all.push(format!("{other:?}")),
        }
    }
    all.sort_unstable();
    (all, map)
}

/// The sound of a taken result by its number in the game's registry, which the recordings have.
fn sound_name(id: i32) -> Option<&'static str> {
    Some(match id {
        1603 => "minecraft:ui.loom.take_result",
        1604 => "minecraft:ui.cartography_table.take_result",
        1605 => "minecraft:ui.stonecutter.take_result",
        _ => return None,
    })
}

/// Plays the scene `name` in front of `block` until the tick `until`: later the real player picks up
/// what it threw. Returns what differs.
pub(super) fn replay(block: u32, name: &str, until: i64) -> Vec<String> {
    let scene = recording(&format!("scenarios/{SET}/{name}.json"));
    let trace = recording(&format!("traces/{SET}/{name}.json"));
    let ticks = trace["ticks"].as_array().unwrap();
    let mut seat = Seat::at(block);
    // The map 0 of the scenes.
    seat.server.state.config.maps.lock().unwrap().zoom_out(-1);
    let mut stacks = Vec::new();
    for (list, first) in [("inventory", FIRST_OWN), ("hotbar", HOTBAR)] {
        for spec in scene[list].as_array().into_iter().flatten() {
            let slot = first + spec["slot"].as_u64().unwrap() as usize;
            stacks.push((slot, stack_of(&seat, spec)));
        }
    }
    if scene["offhand"].is_object() {
        stacks.push((OFF_HAND, stack_of(&seat, &scene["offhand"])));
    }
    seat.give(stacks);
    seat.open();

    let all = actions(&scene, ticks);
    let mut differs = Vec::new();
    let mut maps: HashMap<i32, i32> = HashMap::new();
    let mut ground = Vec::new();
    let mut compared = i64::MIN;
    for (at, actions) in &all {
        let next = all.range(at + 1..).next().map(|(next, _)| next - 1);
        let settled = next.unwrap_or_else(|| number_of(ticks.last().unwrap()));
        if settled > until {
            break;
        }
        for action in actions {
            match action {
                Action::Click(click) => seat.click_as(click.clone()),
                Action::Button(button) => seat.button(*button),
                Action::Switch { slot, on } => {
                    let container_id = seat.window;
                    seat.send(&ContainerSlotStateChanged {
                        slot_id: *slot,
                        container_id,
                        state: *on,
                    });
                }
                Action::Close => seat.close(),
                Action::Order(line) => order(&mut seat, line),
            }
        }
        // The next click came before the answer, so both are compared after it.
        if settled == *at {
            continue;
        }
        seat.ask();
        let before = std::mem::replace(&mut compared, settled);
        if matches!(actions[..], [Action::Order(_), ..]) {
            ground = seat.on_the_ground();
            seat.told.clear();
            continue;
        }

        let mut wrong = |what: String| differs.push(format!("{name}, tick {at}: {what}"));
        let new = |tick: &&Value| (before + 1..=settled).contains(&number_of(tick));
        let since: Vec<Value> = ticks.iter().filter(new).cloned().collect();
        let real = &since.last().unwrap()["ui"];
        let slots = real["slots"].as_array().unwrap();
        if slots.len() != seat.slots.len() {
            wrong(format!("{} slots, real {}", seat.slots.len(), slots.len()));
        }
        for (slot, (ours, real)) in seat.slots.iter().zip(slots).enumerate() {
            let ours = shown(&seat, ours);
            if ours.as_deref() != real.as_str() {
                wrong(format!("slot {slot} has {ours:?}, real {real}"));
            }
        }
        let cursor = shown(&seat, &seat.cursor);
        if cursor.as_deref() != real["cursor"].as_str() {
            wrong(format!("cursor {cursor:?}, real {}", real["cursor"]));
        }

        let mut sounds = Vec::new();
        let mut last = BTreeMap::new();
        let mut numbers = BTreeMap::new();
        for (kind, p) in since.iter().flat_map(packets) {
            match kind {
                "recv_container_set_slot" => {
                    let sent: ContainerSetSlot = read(p);
                    if sent.container_id != 0 {
                        last.insert(sent.slot, sent.item);
                    }
                }
                "recv_set_cursor_item" => {
                    last.insert(OUTSIDE, read::<SetCursorItem>(p).item);
                }
                "recv_container_set_data" => {
                    let sent: ContainerSetData = read(p);
                    numbers.insert(sent.property, sent.value);
                }
                "recv_sound" => {
                    let sent: Sound = read(p);
                    if let SoundHolder::Registry(id) = sent.sound
                        && let Some(name) = sound_name(id)
                    {
                        sounds.push((name.to_owned(), sent.source, sent.volume, sent.pitch));
                    }
                }
                _ => {}
            }
        }
        for (index, real) in numbers {
            let ours = seat.numbers.get(&index);
            if ours != Some(&real) {
                wrong(format!("number {index} is {ours:?}, real {real}"));
            }
        }
        for (slot, real) in last {
            let ours = match usize::try_from(slot) {
                Ok(slot) => &seat.slots[slot],
                Err(_) => &seat.cursor,
            };
            // Another count or item is named above.
            if real.is_empty() || (real.item_id, real.count) != (ours.item_id, ours.count) {
                continue;
            }
            let ((ours, our_map), (real, real_map)) = (data_of(ours), data_of(&real));
            let same_map = match (our_map, real_map) {
                (Some(ours), Some(real)) => *maps.entry(real).or_insert(ours) == ours,
                (ours, real) => ours == real,
            };
            if ours != real || !same_map {
                wrong(format!(
                    "slot {slot} is {ours:?} map {our_map:?}, real {real:?} map {real_map:?}"
                ));
            }
        }
        let heard: Vec<_> = std::mem::take(&mut seat.told)
            .into_iter()
            .filter_map(|told| match told {
                Told::Sound {
                    name,
                    category,
                    volume,
                    pitch,
                    ..
                } => Some((name, category, volume, pitch)),
                _ => None,
            })
            .collect();
        if heard != sounds {
            wrong(format!("sounds {heard:?}, real {sounds:?}"));
        }
        let mut thrown = seat.on_the_ground();
        for before in std::mem::replace(&mut ground, thrown.clone()) {
            thrown.remove(thrown.iter().position(|stack| *stack == before).unwrap());
        }
        let real = ground_of(&since, &seat.server.state.config.items);
        if thrown != real {
            wrong(format!("threw {thrown:?}, real {real:?}"));
        }
    }
    differs
}

/// Plays scenes and fails with the first differences.
pub(super) fn plays_like_the_real_one(block: u32, scenes: &[(&str, i64)]) {
    let differs: Vec<String> = scenes
        .iter()
        .flat_map(|(name, until)| replay(block, name, *until))
        .collect();
    let lines = differs.len().min(MOST_LINES);
    assert!(
        differs.is_empty(),
        "{} differences:\n{}",
        differs.len(),
        differs[..lines].join("\n")
    );
}
