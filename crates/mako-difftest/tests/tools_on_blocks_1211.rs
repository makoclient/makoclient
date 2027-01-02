//! What hoes, axes, shovels, shears and honeycomb do to blocks in an own world, against the real
//! 1.21.11 server (`traces/1.21.11-tools-on-blocks`, asked by `tools/server-probe/hands.py`).

use mako_integrated_server::v774::Output;
use mako_physics_v774::click;
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::serverbound::{CloseContainer, ContainerClick};
use mako_protocol::v774::play::clientbound::BlockUpdate;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::ContainerSetContent;
use mako_world_v774::AIR;
use serde_json::{Value, json};

mod game_blocks;
mod own_clicks;
use own_clicks::{OwnWorld, Result, Thrown, differences, report};

const CLICKS: &str = include_str!("../traces/1.21.11-tools-on-blocks/clicks.jsonl");
const TOOLS: [&str; 5] = ["iron_axe", "iron_hoe", "iron_shovel", "shears", "honeycomb"];
const THROWS: usize = 200;

#[test]
fn tools_change_blocks_as_on_a_real_server() -> Result {
    let (clicks, wrong) = differences(&mut OwnWorld::new()?, CLICKS)?;
    assert!(clicks > 3_000, "{clicks}");
    assert!(wrong.is_empty(), "{}", report(clicks, &wrong));
    Ok(())
}

/// The probe clicked with each of the tools on every block. What is neither in the record nor
/// answers a click by itself stays as it is, and the tool with it.
#[test]
fn other_blocks_take_no_tool() -> Result {
    let mut own = OwnWorld::new()?;
    let changed: Vec<Value> = CLICKS
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let changes = |tool: &str, block: &str| {
        changed.iter().any(|record| {
            let item = record["case"]["item"].as_str().unwrap_or_default();
            let mut pairs = record["pairs"].as_array().into_iter().flatten();
            item.split(' ').next() == Some(tool)
                && pairs.any(|pair| {
                    let name = pair.as_str().and_then(|pair| pair.split(['>', '[']).next());
                    name == Some(block)
                })
        })
    };
    let mut wrong = Vec::new();
    let mut clicks = 0;
    for state in 0..u32::try_from(own.blocks.state_count())? {
        let Some(block) = own.blocks.short_name(state).map(str::to_string) else {
            continue;
        };
        if own.blocks.default_state(&format!("minecraft:{block}")) != Some(state) || state == AIR {
            continue;
        }
        for tool in TOOLS {
            // A moving block without its piston goes at any click.
            if block == "moving_piston"
                || click(&own.blocks, state, Some(tool)).is_some()
                || changes(tool, &block)
            {
                continue;
            }
            clicks += 1;
            let found = own.click(&json!({ "blocks": { "0 0 0": block }, "item": tool }))?;
            let kept = json!([tool, 1, 0]);
            if !found.changes.is_empty() || !found.others.is_empty() || found.hands[0] != kept {
                wrong.push(format!("{tool} on {block}: {found:?}"));
            }
        }
    }
    assert!(clicks > 4_000, "{clicks}");
    assert!(wrong.is_empty(), "{}", report(clicks, &wrong));
    Ok(())
}

/// Seeds come out of the carved side (120 and 60 tries), roots pop out of the side that was clicked
/// (120 and 60 tries).
#[test]
fn seeds_and_roots_fly_as_on_a_real_server() -> Result {
    type Range = [[f64; 2]; 3];
    let cases: [(&str, &str, i32, u32, Range, Range); 4] = [
        (
            "shears",
            "pumpkin",
            2,
            0,
            [[0.5, 0.5], [0.1, 0.1], [-0.15, -0.15]],
            [[0.0, 0.02], [0.05, 0.05], [-0.05, -0.03]],
        ),
        (
            "shears",
            "pumpkin",
            5,
            0,
            [[1.15, 1.15], [0.1, 0.1], [0.5, 0.5]],
            [[0.05, 0.07], [0.05, 0.05], [0.0, 0.02]],
        ),
        (
            "iron_hoe",
            "rooted_dirt",
            1,
            10,
            [[0.25, 0.75], [1.0, 1.0], [0.25, 0.75]],
            [[-0.1, 0.1], [0.2, 0.2], [-0.1, 0.1]],
        ),
        (
            "iron_hoe",
            "rooted_dirt",
            2,
            10,
            [[0.25, 0.75], [0.125, 0.625], [-0.125, -0.125]],
            [[-0.1, 0.1], [0.0, 0.1], [-0.1, -0.1]],
        ),
    ];
    let mut own = OwnWorld::new()?;
    for (tool, block, face, delay, place, speed) in cases {
        let case = json!({ "blocks": { "0 0 0": block }, "item": tool, "face": face });
        let mut thrown = Vec::new();
        for _ in 0..THROWS {
            thrown.extend(own.click(&case)?.drops);
        }
        assert_eq!(thrown.len(), THROWS, "{case}");
        assert!(thrown.iter().all(|drop| drop.delay == delay), "{case}");
        let of = |drop: &Thrown, i: usize| {
            if i < 3 {
                drop.place[i]
            } else {
                drop.speed[i - 3]
            }
        };
        for (i, [low, high]) in place.into_iter().chain(speed).enumerate() {
            let values: Vec<f64> = thrown.iter().map(|drop| of(drop, i)).collect();
            let least = values.iter().copied().fold(f64::INFINITY, f64::min);
            let most = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            // Of 200 throws some land in the outer tenths, except once in a thousand million runs.
            let edge = (high - low) * 0.1 + 1e-3;
            assert!(
                least >= low - 1e-3
                    && most <= high + 1e-3
                    && least <= low + edge
                    && most >= high - edge,
                "{case}, number {i}: {least} to {most}, really {low} to {high}"
            );
        }
    }
    Ok(())
}

/// On the real server the golem comes to life. Our worlds have none yet, so its statue has to stay.
#[test]
fn no_axe_takes_the_statue_of_a_golem() -> Result {
    let mut own = OwnWorld::new()?;
    for sneak in [false, true] {
        let case = json!({
            "blocks": { "0 0 0": "copper_golem_statue" }, "item": "iron_axe", "sneak": sneak,
        });
        let found = own.click(&case)?;
        assert!(found.changes.is_empty(), "{found:?}");
        assert_eq!(found.hands[0], json!(["iron_axe", 1, 0]));
    }
    Ok(())
}

/// Two players who click the same log use up one axe, and both are told what is there.
#[test]
fn a_second_click_finds_the_work_done() -> Result {
    let mut own = OwnWorld::new()?;
    let log = json!({ "blocks": { "0 0 0": "oak_log" }, "item": "iron_axe" });
    assert_eq!(own.click(&log)?.hands[0], json!(["iron_axe", 1, 1]));
    let bare = json!({ "blocks": { "0 0 0": "stripped_oak_log" }, "item": "iron_axe" });
    let found = own.click(&bare)?;
    assert_eq!(found.hands[0], json!(["iron_axe", 1, 0]));
    assert!(found.others.is_empty() && found.untold.is_empty() && found.answered_last);
    Ok(())
}

/// While one half of a double chest changes, the other must not turn into a single chest.
#[test]
fn both_halves_of_a_chest_are_waxed_at_once() -> Result {
    let mut own = OwnWorld::new()?;
    let case = json!({
        "blocks": {
            "0 0 0": "copper_chest[facing=north,type=left]",
            "1 0 0": "copper_chest[facing=north,type=right]",
        },
        "item": "honeycomb 3",
        "sneak": true,
    });
    let out = own.answer(&case)?;
    let mut told = Vec::new();
    for payload in &out.broadcast {
        if packet_id(payload)? == BlockUpdate::ID {
            let state = BlockUpdate::decode(payload)?.block_state;
            told.extend(own.blocks.state_name(u32::try_from(state)?));
        }
    }
    let chest = |half: &str| {
        format!("minecraft:waxed_copper_chest[facing=north,type={half},waterlogged=false]")
    };
    assert_eq!(told, [chest("left"), chest("right")]);
    Ok(())
}

#[test]
fn a_chest_keeps_what_is_in_it() -> Result {
    let mut own = OwnWorld::new()?;
    let click = |name: &str, sneak: bool| {
        json!({
            "blocks": {
                "0 0 0": format!("{name}[facing=north,type=left]"),
                "1 0 0": format!("{name}[facing=north,type=right]"),
            },
            "item": "honeycomb 3",
            "sneak": sneak,
        })
    };
    let opened = own.answer(&click("copper_chest", false))?;
    let (id, state_id, _) = contents(&opened)?;
    // Shift and a click on the first slot of the hotbar, below 54 of the chest and 27 of the player.
    own.send(&ContainerClick {
        container_id: id,
        state_id,
        slot: 81,
        button: 0,
        mode: 1,
        changed_slots: Vec::new(),
        cursor: None,
    })?;
    own.send(&CloseContainer { container_id: id })?;
    assert_eq!(own.held_item(), "air");
    let waxed = own.click(&click("copper_chest", true))?;
    assert_eq!(waxed.changes.len(), 2, "{waxed:?}");
    assert!(waxed.drops.is_empty());
    let (_, _, items) = contents(&own.answer(&click("waxed_copper_chest", false))?)?;
    let kept: i32 = items[..54].iter().map(|stack| stack.count).sum();
    assert_eq!(kept, 3);
    Ok(())
}

/// The window that a click opened: its number, its state and what is in it.
fn contents(out: &Output) -> Result<(i32, i32, Vec<Slot>)> {
    for payload in &out.own {
        if packet_id(payload)? == ContainerSetContent::ID {
            let window = ContainerSetContent::decode(payload)?;
            return Ok((window.container_id, window.state_id, window.items));
        }
    }
    Err("no window".into())
}

/// Cave vines with berries answer the click themselves: shears do not stop them from growing.
#[test]
fn shears_do_not_cut_vines_with_berries() -> Result {
    let mut own = OwnWorld::new()?;
    let case = json!({ "blocks": { "0 0 0": "cave_vines[age=3,berries=true]" }, "item": "shears" });
    let found = own.click(&case)?;
    assert!(
        found.changes.values().all(|state| state.contains("age=3")),
        "{found:?}"
    );
    assert_eq!(found.hands[0], json!(["shears", 1, 0]));
    Ok(())
}
