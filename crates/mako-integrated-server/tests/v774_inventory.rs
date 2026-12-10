#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{
    FlatBlocks, HostConfig, LocalServer, SavesV774, ServerConfig, TcpHost, WorldTypeV774,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_physics_v774::{
    DigBlock, DigState, Direction, InteractionPacket, Interactor, PlayerAttributes, WorldCollider,
    destroy_progress, raycast_block, view_vector,
};
use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::ContainerSetSlot;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySender, connect};
use mako_world_v774::{AIR, BlockRegistry, Dimension, ItemRegistry, World};

const WAIT: Duration = Duration::from_secs(10);

const BLOCKS_REPORT: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 85, "default": true}]}
}"#;

const ITEMS_REPORT: &[u8] =
    br#"{"minecraft:dirt": {}, "minecraft:grass_block": {}, "minecraft:stone": {}}"#;

const MENU_HOTBAR_FIRST: usize = 36;

fn registries() -> (Arc<BlockRegistry>, Arc<ItemRegistry>) {
    (
        Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap()),
        Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap()),
    )
}

fn open_saved_server(dir: &std::path::Path) -> (SavesV774, String) {
    let saves = SavesV774::new(Some(dir.join("saves-1.21.11")));
    let (folder, _) = saves
        .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
        .unwrap();
    (saves, folder)
}

fn serve(saves: &SavesV774, folder: &str) -> TcpHost {
    let (blocks, items) = registries();
    let target = saves.open_locked(folder, blocks.clone(), items).unwrap();
    let flat = FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target).unwrap();
    TcpHost::start(server, HostConfig::localhost(0)).unwrap()
}

fn interact(sender: &PlaySender, packet: InteractionPacket) {
    match packet {
        InteractionPacket::Swing(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::Action(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::UseItemOn(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::UseItem(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::HeldSlot(packet) => sender.send(&packet).unwrap(),
        InteractionPacket::Attack(packet) => sender.send(&packet).unwrap(),
    }
}

struct Client {
    world: World,
    spawn: play_cb::SyncPosition,
}

impl Client {
    fn join(
        host: &TcpHost,
        name: &str,
        uuid: u128,
        options: &ConnectOptions,
    ) -> (Self, mako_protocol::v774::PlaySession) {
        let addr = host.local_addr();
        let configured = connect(
            &addr.ip().to_string(),
            addr.port(),
            name,
            uuid,
            None,
            options,
        )
        .unwrap();
        let mut play = configured.play().unwrap();
        let mut world = None;
        let mut spawn = None;
        let mut content = None;
        let deadline = Instant::now() + WAIT;
        while spawn.is_none()
            || content.is_none()
            || world
                .as_ref()
                .is_none_or(|w: &World| w.column(0, 0).is_none())
        {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for spawn, inventory and chunks"
            );
            match play.next_event(options).unwrap() {
                PlayEvent::Joined(login) => {
                    let dimension = play
                        .configured()
                        .dimension_info(login.spawn.dimension_type)
                        .and_then(|(min_y, height)| Dimension::from_min_y_height(min_y, height))
                        .unwrap();
                    world = Some(World::new(dimension));
                }
                PlayEvent::Position(sync) => spawn = Some(sync),
                PlayEvent::Chunk(chunk) => {
                    if let Some(world) = &mut world {
                        world.load_chunk(&chunk).unwrap();
                    }
                }
                PlayEvent::ContainerSetContent(packet) => {
                    if let Some(world) = &mut world {
                        world.inventory.apply_content(&packet);
                    }
                    content = Some(packet);
                }
                _ => {}
            }
        }
        (
            Self {
                world: world.unwrap(),
                spawn: spawn.unwrap(),
            },
            play,
        )
    }

    fn pump_until_ack(
        &mut self,
        play: &mut mako_protocol::v774::PlaySession,
        options: &ConnectOptions,
        sequence: i32,
    ) -> Vec<ContainerSetSlot> {
        let mut slots = Vec::new();
        let deadline = Instant::now() + WAIT;
        loop {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for acknowledge block change {sequence}"
            );
            match play.next_event(options).unwrap() {
                PlayEvent::BlockUpdate(update) => {
                    let _ = self.world.apply_block_update(&update);
                }
                PlayEvent::ContainerSetSlot(packet) => {
                    self.world.inventory.apply_slot(&packet);
                    slots.push(*packet);
                }
                PlayEvent::AcknowledgeBlockChange(ack) if ack == sequence => return slots,
                _ => {}
            }
        }
    }
}

impl Client {
    fn pump_until_slot(
        &mut self,
        play: &mut mako_protocol::v774::PlaySession,
        options: &ConnectOptions,
    ) -> ContainerSetSlot {
        let deadline = Instant::now() + WAIT;
        loop {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the picked up item"
            );
            if let PlayEvent::ContainerSetSlot(packet) = play.next_event(options).unwrap() {
                self.world.inventory.apply_slot(&packet);
                return *packet;
            }
        }
    }
}

fn straight_down_hit(client: &Client) -> mako_physics_v774::BlockHit {
    let registry = BlockRegistry::empty();
    let eye = [
        client.spawn.position[0],
        client.spawn.position[1] + 1.62,
        client.spawn.position[2],
    ];
    let reach = PlayerAttributes::default().block_interaction_range;
    raycast_block(
        &WorldCollider::new(&client.world, &registry),
        eye,
        view_vector(client.spawn.yaw, 90.0),
        reach,
    )
    .unwrap()
}

#[test]
fn the_survival_inventory_loop_works_over_a_real_tcp_session() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = open_saved_server(temp.path());
    let host = serve(&saves, &folder);
    let options = ConnectOptions::default();
    let (mut client, mut play) = Client::join(&host, "Packer", 23, &options);
    let sender = play.sender();

    let hotbar = &client.world.inventory.player_slots[MENU_HOTBAR_FIRST..MENU_HOTBAR_FIRST + 3];
    assert_eq!(
        hotbar
            .iter()
            .map(|s| (s.item_id, s.count))
            .collect::<Vec<_>>(),
        vec![(0, 64), (1, 64), (2, 64)],
        "the client sees the starting loadout: dirt, grass blocks and stone"
    );

    let hit = straight_down_hit(&client);
    assert_eq!(hit.pos, [0, -61, 0]);
    assert_eq!(hit.face, Direction::Up);
    let mut interactor = Interactor::new();
    // Two blocks over: a block at the player's own feet would be refused.
    let beside = mako_physics_v774::BlockHit {
        pos: [2, -61, 0],
        ..hit
    };
    for packet in interactor.press_use(Some(&beside), client.spawn.yaw, 90.0) {
        interact(&sender, packet);
    }
    let slots = client.pump_until_ack(&mut play, &options, 1);
    assert_eq!(
        host.server().unwrap().block(2, -60, 0).unwrap(),
        Some(10),
        "the held dirt is placed"
    );
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].slot as usize, MENU_HOTBAR_FIRST);
    assert_eq!(slots[0].item.item_id, 0);
    assert_eq!(slots[0].item.count, 63, "placing consumed one dirt");
    assert_eq!(
        client.world.inventory.player_slots[MENU_HOTBAR_FIRST].count,
        63
    );

    let [x, y, z] = client.spawn.position;
    sender
        .send(&play_sb::MovePlayerPos { x, y, z, flags: 1 })
        .unwrap();
    let grass = DigBlock::new("minecraft:grass_block", None);
    let per_tick = destroy_progress(None, &grass, None, &DigState::default());
    for packet in interactor.press_attack(Some(&hit), false, per_tick) {
        interact(&sender, packet);
    }
    while interactor.digging().is_some() {
        std::thread::sleep(Duration::from_millis(50));
        for packet in interactor.continue_attack(Some(&hit), false, per_tick) {
            interact(&sender, packet);
        }
    }
    let slots = client.pump_until_ack(&mut play, &options, 3);
    assert_eq!(
        client.world.block(0, -61, 0),
        Some(AIR),
        "the grass is dug out"
    );
    assert!(slots.is_empty(), "the drop is an item entity, not a slot");
    // The player steps into the hole and picks the dirt up from the ground.
    sender
        .send(&play_sb::MovePlayerPos {
            x,
            y: y - 1.0,
            z,
            flags: 1,
        })
        .unwrap();
    let slot = client.pump_until_slot(&mut play, &options);
    assert_eq!(
        slot.slot as usize, MENU_HOTBAR_FIRST,
        "the dirt goes back onto the dirt stack"
    );
    assert_eq!(slot.item.item_id, 0, "grass blocks drop dirt");
    assert_eq!(slot.item.count, 64);
    assert_eq!(
        client.world.inventory.player_slots[MENU_HOTBAR_FIRST].count,
        64
    );

    let click = |state_id: i32, button: i8| ContainerClick {
        container_id: 0,
        state_id,
        slot: MENU_HOTBAR_FIRST as i16,
        button,
        mode: 0,
        changed_slots: Vec::new(),
        cursor: None,
    };
    sender
        .send(&click(client.world.inventory.player_state_id, 1))
        .unwrap();
    let (mut slot_count, mut cursor_count) = (None, None);
    let deadline = Instant::now() + WAIT;
    while slot_count.is_none() || cursor_count.is_none() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the right-click echo"
        );
        match play.next_event(&options).unwrap() {
            PlayEvent::ContainerSetSlot(packet) => {
                client.world.inventory.apply_slot(&packet);
                if packet.slot as usize == MENU_HOTBAR_FIRST {
                    slot_count = Some(packet.item.count);
                }
            }
            PlayEvent::SetCursorItem(packet) => {
                client.world.inventory.apply_cursor(&packet);
                cursor_count = Some(packet.item.count);
            }
            _ => {}
        }
    }
    assert_eq!(slot_count, Some(32), "right-clicking leaves half the stack");
    assert_eq!(
        cursor_count,
        Some(32),
        "right-clicking carries half the stack"
    );
    assert_eq!(client.world.inventory.cursor.count, 32);
    assert_eq!(
        client.world.inventory.player_slots[MENU_HOTBAR_FIRST].count,
        32
    );

    sender
        .send(&click(client.world.inventory.player_state_id, 0))
        .unwrap();
    let (mut merged, mut cursor_count) = (false, None);
    let deadline = Instant::now() + WAIT;
    while !merged || cursor_count.is_none() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the merge echo"
        );
        match play.next_event(&options).unwrap() {
            PlayEvent::ContainerSetSlot(packet) => {
                client.world.inventory.apply_slot(&packet);
                if packet.slot as usize == MENU_HOTBAR_FIRST {
                    assert_eq!(
                        packet.item.count, 64,
                        "left-clicking merges the carried half back"
                    );
                    merged = true;
                }
            }
            PlayEvent::SetCursorItem(packet) => {
                client.world.inventory.apply_cursor(&packet);
                cursor_count = Some(packet.item.count);
            }
            _ => {}
        }
    }
    assert_eq!(cursor_count, Some(0), "the cursor is empty again");
    assert_eq!(client.world.inventory.cursor.count, 0);

    drop(client);
    host.stop().unwrap();

    let host = serve(&saves, &folder);
    let (client, _) = Client::join(&host, "Packer", 23, &options);
    assert_eq!(
        client.world.inventory.player_slots[MENU_HOTBAR_FIRST].count, 64,
        "the spent dirt count survives a restart"
    );
    assert_eq!(
        client.world.inventory.player_slots[MENU_HOTBAR_FIRST + 3].count,
        0,
        "the dug dirt went onto the dirt stack, not a new slot"
    );
    drop(client);
    host.stop().unwrap();
}

#[test]
fn creative_give_flows_to_the_client_over_a_real_tcp_session() {
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves-1.21.11")));
    let (folder, _) = saves
        .create("Test", 0, GameMode::Creative, WorldTypeV774::Flat, now_ms())
        .unwrap();
    let host = serve(&saves, &folder);
    let options = ConnectOptions::default();
    let (mut client, mut play) = Client::join(&host, "Artist", 24, &options);
    let sender = play.sender();
    sender
        .send(&SetCreativeModeSlot {
            slot: 36,
            item: Slot {
                count: 17,
                item_id: 2,
                ..Default::default()
            },
        })
        .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the creative slot update"
        );
        if let PlayEvent::ContainerSetSlot(packet) = play.next_event(&options).unwrap() {
            client.world.inventory.apply_slot(&packet);
            assert_eq!(packet.slot, 36);
            assert_eq!(packet.item.item_id, 2);
            assert_eq!(packet.item.count, 17);
            assert_eq!(client.world.inventory.player_slots[36].count, 17);
            break;
        }
    }
    drop(client);
    host.stop().unwrap();
}
