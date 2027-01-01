//! What an open window does while the world goes on: a furnace that is filled late, a player who
//! walks away, dies or leaves.

mod stations;

use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen};
use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::play::serverbound::ClientCommand;
use mako_protocol::v774::slot::clientbound::{ContainerSetContent, ContainerSetSlot};
use mako_world_v774::menu_click::{MODE_PICKUP, MODE_QUICK_MOVE};

use super::super::save::{SavesV774, WorldTypeV774};
use super::hostile_tests::{OWNER, Server, command, config, use_on};
use super::*;
use crate::save::GameMode;

const LEFT: i8 = 0;
const RIGHT: i8 = 1;
const PERFORM_RESPAWN: i32 = 0;
const CHEST: (i32, i32) = (2, 2);
const TABLE: (i32, i32) = (6, 2);
const FURNACE: (i32, i32) = (4, 0);
const FURNACE_OUT: u32 = 104;
const FURNACE_LIT: u32 = 105;

/// The owner of the world and the window it sees.
struct Player {
    server: Server,
    container: i32,
    state: i32,
    closed: Vec<i32>,
}

impl Player {
    fn new() -> Self {
        let mut server = Server::new(config());
        let (x, z) = FURNACE;
        assert!(server.state.world.set_block(x, server.y, z, FURNACE_OUT));
        let mut player = Self {
            server,
            container: 0,
            state: 0,
            closed: Vec::new(),
        };
        player.order(&format!("tp @s 4.5 {} 1.5", player.server.y));
        player
    }

    /// Follows what the server says about windows, like a client.
    fn read(&mut self) {
        for payload in self.server.owner.try_iter() {
            if let Ok(open) = OpenScreen::decode(&payload) {
                self.container = open.container_id;
            } else if let Ok(content) = ContainerSetContent::decode(&payload) {
                if content.container_id == self.container {
                    self.state = content.state_id;
                }
            } else if let Ok(slot) = ContainerSetSlot::decode(&payload) {
                if slot.container_id == self.container {
                    self.state = slot.state_id;
                }
            } else if let Ok(closed) = CloseContainer::decode(&payload) {
                self.closed.push(closed.container_id);
            }
        }
    }

    fn send(&mut self, packet: &impl Packet) {
        self.server.send(OWNER, packet);
        self.read();
    }

    fn order(&mut self, line: &str) {
        self.send(&command(line));
    }

    fn open(&mut self, (x, z): (i32, i32)) {
        let before = self.container;
        self.send(&use_on(x, self.server.y, z));
        assert_ne!(self.container, before, "no window opened");
    }

    fn click(&mut self, slot: i16, button: i8, mode: i32) {
        self.send(&ContainerClick {
            container_id: self.container,
            state_id: self.state,
            slot,
            button,
            mode,
            changed_slots: Vec::new(),
            cursor: None,
        });
    }

    fn tick(&mut self, times: usize) {
        for _ in 0..times {
            self.server.state.tick();
        }
        self.read();
    }

    fn number(&self, item: &str) -> i32 {
        i32::from(self.server.state.config.items.index(item).unwrap())
    }

    /// How many of an item the player carries.
    fn carried(&self, item: &str) -> i32 {
        let id = self.number(item);
        let slots = &self.server.session(OWNER).inventory().player_slots;
        let same = slots.iter().filter(|slot| slot.item_id == id);
        same.map(|slot| slot.count.max(0)).sum()
    }

    fn on_the_cursor(&self) -> i32 {
        self.server.session(OWNER).inventory().cursor.count.max(0)
    }

    fn in_chest(&self, slot: usize) -> i32 {
        let (x, z) = CHEST;
        let chests = self.server.state.config.chests.lock().unwrap();
        chests.slots((x, self.server.y, z))[slot].count.max(0)
    }

    fn furnace(&mut self) -> Option<u32> {
        let (x, z) = FURNACE;
        self.server.state.world.block(x, self.server.y, z)
    }
}

#[test]
fn a_furnace_starts_when_it_is_filled_long_after_it_was_opened() {
    let mut player = Player::new();
    player.order("give @s minecraft:raw_iron 2");
    player.order("give @s minecraft:oak_planks 2");
    player.open(FURNACE);
    // The second round begins with the fire out and the window still open.
    for round in 1..=2 {
        player.tick(5);
        assert_eq!(player.furnace(), Some(FURNACE_OUT));
        // One of each goes in with the right button.
        for (from, to) in [(30, 0), (31, 1)] {
            player.click(from, LEFT, MODE_PICKUP);
            player.click(to, RIGHT, MODE_PICKUP);
            player.click(from, LEFT, MODE_PICKUP);
        }
        player.tick(2);
        assert_eq!(player.furnace(), Some(FURNACE_LIT), "round {round}");
        player.tick(300);
        assert_eq!(player.furnace(), Some(FURNACE_OUT), "round {round}");
        player.click(2, LEFT, MODE_QUICK_MOVE);
        assert_eq!(player.carried("minecraft:iron_ingot"), round);
    }
}

#[test]
fn what_lies_in_an_open_window_is_saved_when_the_player_leaves() {
    for (table, full, shutdown) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, true, false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(temp.path().join("saves")));
        let (folder, _) = saves
            .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
            .unwrap();
        let mut player = Player::new();
        let config = player.server.state.config.clone();
        let open = || {
            let (blocks, items) = (config.blocks.clone(), config.items.clone());
            saves.open_locked(&folder, blocks, items).unwrap()
        };
        player.server.state.save = Some(open());
        player.order("give @s minecraft:oak_planks 20");
        // The first slot of the hotbar.
        let from = if table { 37 } else { 36 };
        if table {
            player.open(TABLE);
        }
        player.click(from, LEFT, MODE_PICKUP);
        player.click(1, RIGHT, MODE_PICKUP);
        player.click(2, RIGHT, MODE_PICKUP);
        assert_eq!(player.on_the_cursor(), 18);
        assert_eq!(player.carried("minecraft:stick"), 0);
        if full {
            player.order(&format!("give @s minecraft:stone {}", 36 * 64));
            assert_eq!(player.carried("minecraft:stone"), 36 * 64);
        }
        let file = player.server.session(OWNER).file();
        player.server.state.handle(if shutdown {
            Inbound::Shutdown
        } else {
            Inbound::Close(OWNER)
        });
        assert!(player.server.state.save_error.is_none());
        drop(player);

        let saved = open();
        let planks = |stacks: &mut dyn Iterator<Item = &super::super::save::SavedItemV774>| {
            let same = stacks.filter(|stack| stack.item == "minecraft:oak_planks");
            same.map(|stack| stack.count).sum::<i64>()
        };
        let inventory = saved.load_player(file).unwrap().unwrap().inventory;
        let kept = planks(&mut inventory.iter().map(|slot| &slot.stack));
        let ground = planks(&mut saved.item_entities.iter().map(|item| &item.stack));
        let expected = if full { (0, 20) } else { (20, 0) };
        assert_eq!(
            (kept, ground),
            expected,
            "table {table}, full {full}, shutdown {shutdown}"
        );
    }
}

/// The eye is 0.62 above the block, so 8.45 and 8.5 blocks beside it are the last place that keeps
/// a window and the first that does not (`1.21.11-own-windows/20_table_reach`, `21_chest_reach`).
#[test]
fn a_window_closes_when_the_player_goes_away() {
    for block in [TABLE, CHEST, FURNACE] {
        let mut player = Player::new();
        player.order("give @s minecraft:oak_planks 20");
        player.open(block);
        let window = player.container;
        // Where the window shows the first slot of the hotbar.
        let from = match block {
            TABLE => 37,
            CHEST => 54,
            _ => 30,
        };
        player.click(from, LEFT, MODE_PICKUP);
        assert_eq!(player.on_the_cursor(), 20);
        let (x, z) = block;
        for (off, closed) in [(8.45, vec![]), (8.5, vec![window])] {
            let away = f64::from(z) + 1.0 + off;
            player.order(&format!("tp @s {x}.5 {} {away}", player.server.y));
            player.tick(1);
            assert_eq!(player.closed, closed, "{block:?} at {off}");
        }
        assert_eq!(player.on_the_cursor(), 0);
        assert_eq!(player.carried("minecraft:oak_planks"), 20);
    }
}

#[test]
fn a_chest_is_closed_for_a_player_who_died_at_it() {
    let mut player = Player::new();
    player.order("give @s minecraft:oak_planks 20");
    player.open(CHEST);
    player.click(54, LEFT, MODE_PICKUP);
    player.click(0, RIGHT, MODE_PICKUP);
    assert_eq!((player.in_chest(0), player.on_the_cursor()), (1, 19));
    player.order("kill @s");
    assert_eq!(player.on_the_cursor(), 0);
    player.send(&ClientCommand {
        action: PERFORM_RESPAWN,
    });
    player.click(0, LEFT, MODE_PICKUP);
    assert_eq!((player.in_chest(0), player.on_the_cursor()), (1, 0));
}
