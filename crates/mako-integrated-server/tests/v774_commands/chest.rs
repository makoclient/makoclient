//! A chest that holds something, for the commands that take it away.

use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    ItemPatch, LocalServer, SavedContainerV774, SavedItemV774, SavedSlotV774, SavesV774,
    ServerConfig, read_containers, write_containers,
};
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen, SpawnEntity};
use mako_protocol::v774::entities::serverbound::{ContainerClick, UseItemOn};
use mako_protocol::v774::play::BlockPos;

use super::harness::{Client, create, open};

pub const CHEST: BlockPos = BlockPos { x: 3, y: -60, z: 3 };

/// Types a command over a chest that holds five stones; what the saved world still has there.
pub fn chest_after(typed: &str) -> (usize, Vec<Vec<u8>>) {
    with_chest(|_, client| client.run(typed))
}

/// Joins a world where a chest holds five stones in its fifth place; how many chests hold
/// something in the saved world afterwards.
pub fn with_chest<T>(play: impl FnOnce(&LocalServer, &Client) -> T) -> (usize, T) {
    let temp = tempfile::tempdir().unwrap();
    let folder = create(temp.path(), GameMode::Creative, Some(true));
    let dir = SavesV774::new(Some(temp.path().join("saves")))
        .dir(&folder)
        .unwrap();
    let start = || open(temp.path(), &folder, ServerConfig::default());
    {
        let server = start();
        Client::join(&server).run("setblock 3 -60 3 chest");
        server.shutdown().unwrap();
    }
    let stones = SavedSlotV774 {
        slot: 4,
        stack: SavedItemV774 {
            item: "minecraft:stone".into(),
            count: 5,
            patch: ItemPatch::default(),
        },
    };
    let chest = SavedContainerV774 {
        position: [3, -60, 3],
        items: vec![stones],
        furnace: None,
    };
    write_containers(&dir, &[chest]).unwrap();
    let server = start();
    let client = Client::join(&server);
    let came = play(&server, &client);
    drop(client);
    server.shutdown().unwrap();
    (read_containers(&dir).unwrap().len(), came)
}

pub fn container_click(id: i32, slot: i16) -> ContainerClick {
    ContainerClick {
        container_id: id,
        state_id: 0,
        slot,
        button: 0,
        mode: 0,
        changed_slots: Vec::new(),
        cursor: None,
    }
}

impl Client {
    /// Opens the chest; the number of its window.
    pub fn open_chest(&self) -> i32 {
        self.run("tp 2 -60 2");
        self.send(&UseItemOn {
            hand: 0,
            location: CHEST,
            direction: 1,
            cursor: [0.5, 1.0, 0.5],
            inside_block: false,
            world_border_hit: false,
            sequence: 1,
        });
        let came = self.run("seed");
        let opened = came
            .iter()
            .find(|p| packet_id(p).unwrap() == OpenScreen::ID);
        OpenScreen::decode(opened.unwrap()).unwrap().container_id
    }
}

pub fn closes(came: &[Vec<u8>], id: i32) -> bool {
    came.iter().any(|p| {
        packet_id(p).unwrap() == CloseContainer::ID
            && CloseContainer::decode(p).unwrap().container_id == id
    })
}

pub fn spawns(came: &[Vec<u8>]) -> usize {
    let spawned = |p: &&Vec<u8>| packet_id(p).unwrap() == SpawnEntity::ID;
    came.iter().filter(spawned).count()
}
