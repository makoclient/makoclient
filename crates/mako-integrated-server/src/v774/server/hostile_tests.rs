//! What a guest from the network may do to the world of its owner, and guests that send anything.

use mako_protocol::packet::{Handshake, LoginDisconnect, NextState, Ping, StatusRequest};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::address::offline_uuid;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::serverbound::{
    CloseContainer, ContainerClick, PlayerAction, PlayerCommand, UseItemOn,
};
use mako_protocol::v774::hud::LastSeenUpdate;
use mako_protocol::v774::hud::clientbound::{ChangeDifficulty, PongResponse};
use mako_protocol::v774::hud::serverbound as hud_sb;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::recipe_book::serverbound::{ChangeRecipeBookSettings, SeenRecipe};
use mako_protocol::v774::screens::serverbound::{CommandBlockMode, EditBook, ProgramCommandBlock};
use mako_protocol::v774::slot::DataComponent;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::{BlockRegistry, ItemRegistry};

use super::super::guests::{Account, Guest as Known};
use super::super::items::Rng;
use super::super::recipes::RecipeBook;
use super::super::session::Distances;
use super::tests::state_with;
use super::*;
use crate::save::GameMode;

pub(super) const OWNER: u64 = 1;
const GUEST: u64 = 2;

pub(super) const BLOCKS: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
    "minecraft:water": {"states": [{"id": 86, "default": true, "properties": {"level": "0"}}]},
    "minecraft:powder_snow": {"states": [{"id": 87, "default": true}]},
    "minecraft:crafting_table": {"states": [{"id": 88, "default": true}]},
    "minecraft:barrel": {"states": [{"id": 89, "default": true, "properties": {"facing": "north", "open": "false"}}]},
    "minecraft:chest": {"states": [
        {"id": 90, "default": true, "properties": {"facing": "north", "type": "single"}},
        {"id": 91, "properties": {"facing": "north", "type": "right"}},
        {"id": 92, "properties": {"facing": "north", "type": "left"}}
    ]},
    "minecraft:oak_sign": {"states": [
        {"id": 93, "default": true, "properties": {"rotation": "0", "waterlogged": "false"}},
        {"id": 94, "properties": {"rotation": "8", "waterlogged": "false"}}
    ]},
    "minecraft:oak_wall_sign": {"states": [{"id": 95, "default": true, "properties": {"facing": "north", "waterlogged": "false"}}]},
    "minecraft:fire": {"states": [{"id": 97, "default": true, "properties": {"age": "0"}}]},
    "minecraft:stone_slab": {"states": [{"id": 96, "default": true, "properties": {"type": "top", "waterlogged": "false"}}]},
    "minecraft:red_bed": {"states": [
        {"id": 100, "default": true, "properties": {"facing": "south", "occupied": "false", "part": "foot"}},
        {"id": 101, "properties": {"facing": "south", "occupied": "false", "part": "head"}},
        {"id": 102, "properties": {"facing": "south", "occupied": "true", "part": "foot"}},
        {"id": 103, "properties": {"facing": "south", "occupied": "true", "part": "head"}}
    ]},
    "minecraft:furnace": {"states": [
        {"id": 104, "default": true, "properties": {"facing": "north", "lit": "false"}},
        {"id": 105, "properties": {"facing": "north", "lit": "true"}}
    ]}
}"#;

const ITEMS: &[u8] = br#"{
    "minecraft:air": {},
    "minecraft:stone": {"components": {"minecraft:max_stack_size": 64, "minecraft:item_name": {"translate": "block.minecraft.stone"}}},
    "minecraft:chest": {"components": {"minecraft:max_stack_size": 64, "minecraft:item_name": {"translate": "block.minecraft.chest"}}},
    "minecraft:barrel": {"components": {"minecraft:max_stack_size": 64, "minecraft:item_name": {"translate": "block.minecraft.barrel"}}},
    "minecraft:crafting_table": {"components": {"minecraft:max_stack_size": 64, "minecraft:item_name": {"translate": "block.minecraft.crafting_table"}}},
    "minecraft:oak_sign": {"components": {"minecraft:max_stack_size": 16, "minecraft:item_name": {"translate": "block.minecraft.oak_sign"}}},
    "minecraft:red_bed": {"components": {"minecraft:max_stack_size": 1, "minecraft:item_name": {"translate": "block.minecraft.red_bed"}}},
    "minecraft:oak_planks": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:stick": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:honeycomb": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:red_dye": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:glow_ink_sac": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:wheat": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:bucket": {"components": {"minecraft:max_stack_size": 16}},
    "minecraft:milk_bucket": {"components": {"minecraft:max_stack_size": 1}},
    "minecraft:shears": {"components": {"minecraft:max_stack_size": 1, "minecraft:max_damage": 238}},
    "minecraft:diamond_sword": {"components": {"minecraft:max_stack_size": 1, "minecraft:max_damage": 1561}},
    "minecraft:leather_boots": {"components": {"minecraft:max_stack_size": 1, "minecraft:max_damage": 65}},
    "minecraft:map": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:filled_map": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:raw_iron": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:iron_ingot": {"components": {"minecraft:max_stack_size": 64}},
    "minecraft:writable_book": {"components": {"minecraft:max_stack_size": 1}},
    "minecraft:written_book": {"components": {"minecraft:max_stack_size": 16}}
}"#;

const RECIPES: [&str; 4] = [
    r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:oak_planks"},"pattern":["#","#"],"result":{"id":"minecraft:stick","count":4}}"###,
    r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:oak_planks"},"pattern":["##","##"],"result":{"id":"minecraft:crafting_table"}}"###,
    r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:stick","count":2}}"#,
    r#"{"type":"minecraft:smelting","ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"}}"#,
];

pub(super) struct Guest {
    pub(super) rx: Receiver<Vec<u8>>,
    unread: Arc<AtomicUsize>,
    _entrance: Entrance,
}

impl Guest {
    /// Takes all packets, as its connection does.
    fn read(&self) {
        for payload in self.rx.try_iter() {
            line::taken(&self.unread, &payload);
        }
    }
}

pub(super) struct Server {
    pub(super) state: State,
    pub(super) owner: Receiver<Vec<u8>>,
    /// The floor beside the spawn, where the blocks to use stand.
    pub(super) y: i32,
}

pub(super) fn config() -> ServerConfig {
    let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
    let items = ItemRegistry::from_items_report(ITEMS).unwrap();
    let recipes = RECIPES.map(|recipe| recipe.as_bytes().to_vec());
    ServerConfig {
        game_mode: GameMode::Survival,
        commands: true,
        distances: Some(Arc::new(Distances::new(4, 4))),
        item_blocks: item_blocks(&items, &blocks),
        recipes: Arc::new(RecipeBook::load(&items, &recipes, &mut |_| None)),
        items: Arc::new(items),
        blocks: Arc::new(blocks),
        ..Default::default()
    }
}

impl Server {
    pub(super) fn new(config: ServerConfig) -> Self {
        Self::owned_by("Owner", 7, config)
    }

    pub(super) fn owned_by(name: &str, uuid: u128, config: ServerConfig) -> Self {
        let mut world = ServerWorld::flat(config.dimension, FlatBlocks::default());
        world.set_registry(config.blocks.clone());
        let y = world.surface_y();
        let near = [
            (2, 90),
            (3, 92),
            (4, 91),
            (5, 89),
            (6, 88),
            (7, 93),
            (8, 95),
        ];
        for (x, state) in near {
            assert!(world.set_block(x, y, 2, state));
        }
        assert!(world.set_block(1, y, 1, 100) && world.set_block(1, y, 2, 101));
        let mut state = state_with(config, world);
        let (tx, owner) = crossbeam_channel::unbounded();
        state.handle(Inbound::Open(OWNER, Outlet::new(tx, None), None));
        let mut server = Self { state, owner, y };
        server.join(OWNER, name, uuid);
        server.send(OWNER, &command("summon minecraft:cow 2.5 ~ 4.5"));
        server.send(OWNER, &command("summon minecraft:sheep 4.5 ~ 4.5"));
        server
    }

    /// `known` is who the guest is, if it has logged in.
    fn open(&mut self, id: u64, guests: Guests, known: Option<Known>) -> Guest {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (entrance, queue) = line::queue();
        let unread = Arc::<AtomicUsize>::default();
        let outlet = Outlet::new(tx, Some(unread.clone()));
        self.state
            .handle(Inbound::Open(id, outlet, Some((guests, queue, known))));
        Guest {
            rx,
            unread,
            _entrance: entrance,
        }
    }

    fn guest(&mut self, id: u64, mode: PlayerMode, commands: bool) -> Guest {
        self.guest_called("Guest", id, mode, commands)
    }

    fn guest_called(&mut self, name: &str, id: u64, mode: PlayerMode, commands: bool) -> Guest {
        self.guest_known(Known::new(name.into(), None), id, mode, commands)
    }

    pub(super) fn guest_known(
        &mut self,
        known: Known,
        id: u64,
        mode: PlayerMode,
        commands: bool,
    ) -> Guest {
        let name = known.name.clone();
        let guest = self.open(id, Guests { mode, commands }, Some(known));
        self.join(id, &name, 7);
        assert!(self.playing(id));
        guest
    }

    pub(super) fn give(&mut self, id: u64, payload: Vec<u8>) {
        self.state.handle(Inbound::Packet(id, payload));
        let waits = |state: &State| {
            let queue = state.peers.get(&id).and_then(|peer| peer.queue.as_ref());
            queue.is_some_and(|queue| !queue.is_empty())
        };
        while waits(&self.state) {
            self.state.next_turn(id);
        }
    }

    pub(super) fn send(&mut self, id: u64, packet: &impl Packet) {
        self.give(id, packet.encode().unwrap());
    }

    fn join(&mut self, id: u64, name: &str, uuid: u128) {
        for payload in joining(name, uuid) {
            self.give(id, payload);
        }
    }

    pub(super) fn playing(&self, id: u64) -> bool {
        let peer = self.state.peers.get(&id);
        peer.is_some_and(|peer| peer.session.phase() == Phase::Play)
    }

    pub(super) fn session(&self, id: u64) -> &Session {
        &self.state.peers[&id].session
    }

    /// Whether the owner's game still gets an answer.
    fn answers_the_owner(&mut self, payload: i64) -> bool {
        self.owner.try_iter().for_each(drop);
        self.send(OWNER, &hud_sb::PingRequest { payload });
        let is_pong = |p: Vec<u8>| PongResponse::decode(&p).is_ok_and(|p| p.payload == payload);
        self.owner.try_iter().any(is_pong)
    }
}

fn handshake(protocol_version: i32, next_state: NextState) -> Handshake {
    Handshake {
        protocol_version,
        server_address: "localhost".into(),
        server_port: 25565,
        next_state,
    }
}

/// What a client sends until it plays.
fn joining(name: &str, uuid: u128) -> [Vec<u8>; 6] {
    let start = LoginStart {
        name: name.into(),
        uuid,
    };
    [
        handshake(PROTOCOL, NextState::Login).encode(),
        start.encode(),
        LoginAcknowledged.encode(),
        cfg_sb::ClientInformation::default().encode(),
        cfg_sb::KnownPacks { packs: Vec::new() }.encode(),
        cfg_sb::AcknowledgeFinishConfiguration.encode(),
    ]
    .map(Result::unwrap)
}

fn far_away(jump: i32) -> play_sb::MovePlayerPos {
    play_sb::MovePlayerPos {
        x: f64::from(jump) * 1000.0,
        y: 100.0,
        z: 0.0,
        flags: 0,
    }
}

pub(super) fn command(command: &str) -> play_sb::ChatCommand {
    play_sb::ChatCommand {
        command: command.into(),
    }
}

pub(super) fn use_on(x: i32, y: i32, z: i32) -> UseItemOn {
    UseItemOn {
        hand: 0,
        location: BlockPos { x, y, z },
        direction: 1,
        cursor: [0.5, 1.0, 0.5],
        inside_block: false,
        world_border_hit: false,
        sequence: 1,
    }
}

#[test]
fn only_a_guest_with_commands_sets_the_difficulty_and_the_mode() {
    use super::super::mobs::Difficulty;
    for commands in [false, true] {
        let mut server = Server::new(config());
        let _guest = server.guest(GUEST, PlayerMode::Survival, commands);
        let before = server.state.mobs.difficulty();
        assert_ne!(before, Difficulty::Peaceful);
        server.owner.try_iter().for_each(drop);
        server.send(GUEST, &hud_sb::ChangeDifficulty { difficulty: 0 });
        let creative = i32::from(PlayerMode::Creative.id());
        server.send(GUEST, &play_sb::ChangeGameMode { mode: creative });
        let told = server
            .owner
            .try_iter()
            .any(|payload| packet_id(&payload).is_ok_and(|id| id == ChangeDifficulty::ID));
        assert_eq!(told, commands);
        let (difficulty, mode) = if commands {
            (Difficulty::Peaceful, PlayerMode::Creative)
        } else {
            (before, PlayerMode::Survival)
        };
        assert_eq!(server.state.mobs.difficulty(), difficulty);
        assert_eq!(server.session(GUEST).mode(), mode);
        // The owner's button works either way.
        server.send(OWNER, &hud_sb::ChangeDifficulty { difficulty: 3 });
        assert_eq!(server.state.mobs.difficulty(), Difficulty::Hard);
    }
    let without = ServerConfig {
        commands: false,
        ..config()
    };
    let mut server = Server::new(without);
    server.send(OWNER, &hud_sb::ChangeDifficulty { difficulty: 3 });
    assert_eq!(server.state.mobs.difficulty(), Difficulty::Hard);
}

/// Nobody gets hungry in Peaceful (Minecraft Wiki, "Hunger"), whenever it was chosen.
#[test]
fn a_new_difficulty_counts_for_who_already_plays() {
    use mako_protocol::v774::play::clientbound::SetHealth;
    let mut server = Server::new(config());
    let food = |server: &mut Server| {
        // First it costs the saturation, which Peaceful fills up to 20, then the food.
        for _ in 0..1000 {
            let peer = server.state.peers.get_mut(&OWNER).unwrap();
            peer.session.attacked();
            peer.session.tick(&mut Output::default()).unwrap();
        }
        server.session(OWNER).vitals().food
    };
    let full = server.session(OWNER).vitals().food;
    server.send(OWNER, &command("difficulty peaceful"));
    assert_eq!(food(&mut server), full);
    server.send(OWNER, &hud_sb::ChangeDifficulty { difficulty: 3 });
    assert!(food(&mut server) < full);

    server.send(OWNER, &command("difficulty easy"));
    server.send(OWNER, &command("kill"));
    server.owner.try_iter().for_each(drop);
    server.send(OWNER, &play_sb::ClientCommand { action: 0 });
    let told: Vec<Vec<u8>> = server.owner.try_iter().collect();
    assert!(told.iter().any(|p| SetHealth::decode(p).is_ok()));
    let difficulty = told.iter().find_map(|p| ChangeDifficulty::decode(p).ok());
    assert_eq!(difficulty.unwrap().difficulty, 1);
}

/// The world goes on for the others when somebody dies in hardcore (Minecraft Wiki, "Hardcore").
#[test]
fn a_guest_who_dies_or_looks_on_does_not_end_a_hardcore_world() {
    let mut server = Server::new(ServerConfig {
        hardcore: true,
        ..config()
    });
    let _guest = server.guest(GUEST, PlayerMode::Survival, true);
    let _other = server.guest_called("Other", 3, PlayerMode::Spectator, false);
    server.send(GUEST, &command("kill"));
    assert!(server.session(GUEST).vitals().dead);
    assert!(!server.state.peers.values().any(Peer::lost));
    server.send(OWNER, &command("kill"));
    assert!(server.state.peers[&OWNER].lost());
}

/// Nobody places a block in Adventure (Minecraft Wiki, "Adventure"), a chest still opens.
#[test]
fn a_guest_in_adventure_places_nothing() {
    for (mode, placed) in [
        (PlayerMode::Adventure, 0),
        (PlayerMode::Spectator, 0),
        (PlayerMode::Survival, 1),
    ] {
        let mut server = Server::new(config());
        let _guest = server.guest(GUEST, mode, true);
        server.send(OWNER, &command("clear Guest"));
        server.send(OWNER, &command("give Guest minecraft:stone 3"));
        let y = server.y;
        let [x, _, z] = server.session(GUEST).position().map(|v| v.floor() as i32);
        server.send(GUEST, &use_on(x, y - 1, z + 2));
        assert_eq!(server.state.world.block(x, y, z + 2), Some(placed));
        server.send(GUEST, &use_on(2, y, 2));
        let open = server.session(GUEST).inventory().open_container.is_some();
        assert_eq!(open, mode != PlayerMode::Spectator);
    }
}

fn with_data(item_id: i32, count: i32, bytes: usize) -> Slot {
    Slot {
        count,
        item_id,
        added: vec![DataComponent::CustomData(Nbt::ByteArray(vec![0; bytes]))],
        removed: Vec::new(),
    }
}

/// What a guest makes in Creative can lie on the ground, where everybody gets all of it.
#[test]
fn a_guest_in_creative_makes_no_item_that_ends_the_game_of_others() {
    let mut server = Server::new(config());
    let _guest = server.guest(GUEST, PlayerMode::Creative, false);
    let stone = i32::from(server.state.config.items.index("minecraft:stone").unwrap());
    let sign = i32::from(
        server
            .state
            .config
            .items
            .index("minecraft:oak_sign")
            .unwrap(),
    );
    let book = with_data(stone, 1, 300_000);
    for (item, taken) in [
        (book.clone(), true),
        (with_data(stone, 1, 2_500_000), false),
        (with_data(30_000, 1, 0), false),
        (with_data(-1, 1, 0), false),
        (with_data(stone, 64, 0), true),
        (with_data(stone, 65, 0), false),
        (with_data(sign, 17, 0), false),
        (Slot::empty(), true),
    ] {
        server.send(
            GUEST,
            &SetCreativeModeSlot {
                slot: 36,
                item: book.clone(),
            },
        );
        let wanted = if taken { &item } else { &book };
        server.send(
            GUEST,
            &SetCreativeModeSlot {
                slot: 36,
                item: item.clone(),
            },
        );
        let has = &server.session(GUEST).inventory().player_slots[36];
        assert!(has == wanted, "{} of {}", item.count, item.item_id);
    }
}

/// A window goes out in one packet, however much the stacks in it hold.
#[test]
fn a_chest_full_of_large_items_still_opens() {
    use mako_protocol::frame::MAX_FRAME_LEN;
    use mako_protocol::v774::slot::clientbound::ContainerSetContent;
    let mut server = Server::new(config());
    let y = server.y;
    let mut rows = vec![with_data(1, 5, 100_000); 27];
    rows[3] = with_data(1, 5, 10);
    let chests = server.state.config.chests.clone();
    chests.lock().unwrap().set((2, y, 2), &rows);
    server.owner.try_iter().for_each(drop);
    server.send(OWNER, &use_on(2, y, 2));
    let told: Vec<Vec<u8>> = server.owner.try_iter().collect();
    assert!(told.iter().all(|payload| payload.len() <= MAX_FRAME_LEN));
    let content = told
        .iter()
        .find_map(|p| ContainerSetContent::decode(p).ok());
    let items = content.unwrap().items;
    assert!(items[..27].iter().all(|stack| stack.count == 5));
    assert!(items[0].added.is_empty());
    assert!(items[3] == rows[3], "a small one keeps its data");
}

/// New chunks take long to make, so they are not made for every packet.
#[test]
fn a_guest_gets_the_chunks_of_a_new_place_over_the_next_ticks() {
    let mut server = Server::new(config());
    let guest = server.guest(GUEST, PlayerMode::Survival, false);
    let made = server.state.world.loaded_chunks();
    for jump in 1..=20 {
        server.send(GUEST, &far_away(jump));
        server.send(GUEST, &use_on(-1000 * jump, 0, 0));
        for status in [0, 2] {
            let dig = PlayerAction {
                status,
                location: BlockPos {
                    x: -1000 * jump,
                    y: 0,
                    z: 500,
                },
                face: 1,
                sequence: 1,
            };
            server.send(GUEST, &dig);
        }
    }
    let made = server.state.world.loaded_chunks() - made;
    assert!(made <= 20, "{made} chunks, one at the feet for each place");
    for _ in 0..200 {
        guest.read();
        server.state.tick();
    }
    assert_eq!(server.session(GUEST).loaded_chunks(), 9 * 9);
}

/// A guest falls where it has no ground, and ground that comes after that does not stop it.
#[test]
fn a_guest_put_far_away_has_ground_there_first() {
    use mako_protocol::v774::chunk::ChunkData;
    use mako_protocol::v774::play::clientbound::SyncPosition;
    let mut server = Server::new(config());
    let guest = server.guest(GUEST, PlayerMode::Survival, false);
    guest.rx.try_iter().for_each(drop);

    server.send(OWNER, &command("tp Guest 5000.5 200 0.5"));
    let told: Vec<Vec<u8>> = guest.rx.try_iter().collect();
    let put = told.iter().position(|p| SyncPosition::decode(p).is_ok());
    let put = put.expect("the guest hears of it");
    let ground: Vec<(i32, i32)> = told[..put]
        .iter()
        .filter_map(|p| ChunkData::decode(p).ok())
        .map(|chunk| (chunk.x, chunk.z))
        .collect();
    for x in 311..=313 {
        for z in -1..=1 {
            assert!(ground.contains(&(x, z)), "chunk {x} {z}");
        }
    }
}

/// Every chunk a fill changes stays in memory and in the file of the world.
#[test]
fn a_fill_from_one_player_to_another_far_away_makes_no_chunks() {
    use mako_protocol::v774::play::clientbound::SystemChat;
    let mut server = Server::new(config());
    let _guest = server.guest(GUEST, PlayerMode::Survival, true);
    server.send(OWNER, &command("tp Guest 1000.5 200 0.5"));
    let made = server.state.world.loaded_chunks();
    let mut fill = |to: i32| {
        server.owner.try_iter().for_each(drop);
        server.send(OWNER, &command(&format!("fill 0 200 0 {to} 200 0 stone")));
        let told: Vec<Vec<u8>> = server.owner.try_iter().collect();
        let line = told.iter().find_map(|p| SystemChat::decode(p).ok());
        format!("{:?}", line.unwrap().content)
    };
    assert!(fill(1000).contains("argument.pos.unloaded"));
    assert!(fill(20).contains("commands.fill.success"));
    assert_eq!(server.state.world.loaded_chunks(), made);
}

/// Ticks that are all late must not keep the owner's packets and the end of the world waiting.
#[test]
fn guests_who_jump_around_do_not_keep_the_owner_waiting() {
    const LONG: Duration = Duration::from_secs(20);
    let config = config();
    let blocks = TerrainBlocks::from_registry(&config.blocks);
    let server = LocalServer::spawn_generated(config, blocks, 774).unwrap();
    let owner = server.connect().unwrap();
    for payload in joining("Owner", 7) {
        owner.send(payload).unwrap();
    }
    let guests = Guests {
        mode: PlayerMode::Survival,
        commands: false,
    };
    // So many that a tick is late even when each of them has a small share of it.
    let guests: Vec<LocalConnection> = (0..20)
        .map(|number| {
            let known = Known::new(format!("Guest{number}"), None);
            let guest = server.entry().connect(Some((guests, Some(known)))).unwrap();
            let moves = (0..900).map(|jump| far_away(900 * number + jump + 1));
            let moves = moves.map(|jump| jump.encode().unwrap());
            for payload in joining("Guest", 0).into_iter().chain(moves) {
                guest.send(payload).unwrap();
            }
            guest
        })
        .collect();
    let begun = Instant::now();
    owner
        .send(hud_sb::PingRequest { payload: 5 }.encode().unwrap())
        .unwrap();
    while PongResponse::decode(&owner.recv_timeout(LONG).unwrap()).is_err() {
        assert!(begun.elapsed() < LONG, "the owner gets no answer");
    }
    let begun = Instant::now();
    server.shutdown().unwrap();
    assert!(begun.elapsed() < LONG, "{:?}", begun.elapsed());
    drop(guests);
}

/// Every player has to be in bed for the night to end (Minecraft Wiki, "Bed").
#[test]
fn one_sleeper_does_not_end_the_night_for_everybody() {
    let mut server = Server::new(config());
    let _guest = server.guest(GUEST, PlayerMode::Survival, false);
    let _other = server.guest_called("Other", 3, PlayerMode::Spectator, false);
    let y = server.y;
    server
        .state
        .set_difficulty(super::super::mobs::Difficulty::Peaceful);
    server.send(GUEST, &use_on(1, y, 1));
    assert!(server.session(GUEST).is_sleeping());
    let evening = server.state.time_of_day;
    for _ in 0..150 {
        server.state.tick();
    }
    assert_eq!(server.state.time_of_day, evening + 150);
    assert!(server.session(GUEST).is_sleeping());
    server.state.handle(Inbound::Close(OWNER));
    server.state.tick();
    assert!(!server.session(GUEST).is_sleeping());
    assert!(server.state.time_of_day > evening + 1000, "it is morning");
}

#[test]
fn nobody_hits_a_mob_from_afar() {
    let mut server = Server::new(config());
    let _guest = server.guest(GUEST, PlayerMode::Survival, true);
    let mob = server.state.mobs.iter().next().unwrap();
    let (target, at) = (mob.id, mob.position);
    let health = mob.health;
    let hit = Interact {
        target,
        kind: InteractKind::Attack,
        sneaking: false,
    };
    for (away, hurt) in [(20.0, false), (2.0, true)] {
        let here = play_sb::MovePlayerPos {
            x: at[0] + away,
            y: at[1],
            z: at[2],
            flags: 1,
        };
        server.send(GUEST, &here);
        server.send(GUEST, &hit);
        let now = server.state.mobs.get(target).map(|mob| mob.health);
        assert_eq!(now != Some(health), hurt);
    }
}

/// A guest that is thrown out is gone for the others too.
#[test]
fn a_guest_with_a_broken_packet_leaves() {
    let mut server = Server::new(config());
    let _guest = server.guest(GUEST, PlayerMode::Survival, false);
    server.owner.try_iter().for_each(drop);
    server.give(GUEST, vec![play_sb::MovePlayerPos::ID as u8, 1, 2, 3]);
    assert!(!server.state.peers.contains_key(&GUEST));
    let told: Vec<i32> = server
        .owner
        .try_iter()
        .filter_map(|payload| packet_id(&payload).ok())
        .collect();
    assert_eq!(
        told,
        [
            ent_cb::RemoveEntities::ID,
            ent_cb::PlayerInfoRemove::ID,
            play_cb::SystemChat::ID
        ]
    );
}

const ACCOUNT: u128 = 0x0f1c_5e0a_4b7d_4c0e_8a3a_5d2f_6b9e_1c01;

fn with_account(name: &str, uuid: u128) -> Known {
    let account = Account {
        uuid,
        properties: Vec::new(),
    };
    Known::new(name.into(), Some(account))
}

fn stones(server: &Server, id: u64) -> i32 {
    let slots = &server.session(id).inventory().player_slots;
    slots.iter().map(|stack| stack.count).sum()
}

/// What a guest leaves in the world is its own, however others call themselves.
#[test]
fn nobody_gets_the_items_of_another_guest() {
    use super::super::save::{SavesV774, WorldTypeV774};
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves")));
    let (folder, _) = saves
        .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
        .unwrap();
    let config = config();
    let mut target = saves
        .open_locked(&folder, config.blocks.clone(), config.items.clone())
        .unwrap();
    // The one player of the world was saved under an account that another one now plays with.
    const FIRST_OWNER: u128 = 0x0f1c_5e0a_4b7d_4c0e_8a3a_5d2f_6b9e_1c02;
    let mut mine = PlayerDataV774::new();
    mine.score = 77;
    target.write_player(FIRST_OWNER, &mine).unwrap();
    assert_eq!(target.choose_player(7), FIRST_OWNER);
    // Left behind by somebody called Friend before guests were checked.
    let unchecked = offline_uuid("Friend");
    target.write_player(unchecked, &mine).unwrap();
    let mut server = Server::new(config);
    server.state.save = Some(target);

    let survival = PlayerMode::Survival;
    let mut visit = |known: Known, id: u64, given: i32| {
        let name = known.name.clone();
        let guest = server.guest_known(known, id, survival, false);
        assert_eq!(server.session(id).score(), 0, "a file of somebody else");
        let found = stones(&server, id);
        if given > 0 {
            server.send(
                OWNER,
                &command(&format!("give {name} minecraft:stone {given}")),
            );
        }
        server.state.handle(Inbound::Close(id));
        drop(guest);
        found
    };
    assert_eq!(visit(with_account("Friend", ACCOUNT), 2, 5), 0);
    assert_eq!(visit(Known::new("Friend".into(), None), 3, 3), 0);
    // The account keeps its items under a new name, and the name keeps what was left without one.
    assert_eq!(visit(with_account("Renamed", ACCOUNT), 4, 0), 5);
    assert_eq!(visit(Known::new("Friend".into(), None), 5, 0), 3);
    assert_eq!(visit(with_account("Friend", 9), 6, 0), 0);
    assert_eq!(visit(with_account("First", FIRST_OWNER), 7, 2), 0);
    assert_eq!(visit(with_account("First", FIRST_OWNER), 8, 0), 2);

    let save = server.state.save.as_ref().unwrap();
    assert_eq!(
        save.load_player(unchecked).unwrap(),
        Some(mine.clone()),
        "kept"
    );
    assert_eq!(
        save.load_player(FIRST_OWNER).unwrap(),
        Some(mine),
        "the owner's"
    );
}

/// Whoever played on with nothing would have nothing in the file at the next save.
#[test]
fn a_guest_whose_file_cannot_be_read_does_not_play() {
    use super::super::save::{SavesV774, WorldTypeV774};
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves")));
    let (folder, _) = saves
        .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
        .unwrap();
    let players = saves.dir(&folder).unwrap().join("players");
    std::fs::create_dir(&players).unwrap();
    let file = players.join(format!("{ACCOUNT:032x}.json"));
    let newer = br#"{"format": 2, "packed": "eJwDAAAAAAE"}"#;
    std::fs::write(&file, newer).unwrap();

    let config = config();
    let target = saves.open_locked(&folder, config.blocks.clone(), config.items.clone());
    let mut server = Server::new(config);
    server.state.save = Some(target.unwrap());
    let guests = Guests {
        mode: PlayerMode::Survival,
        commands: false,
    };
    let guest = server.open(GUEST, guests, Some(with_account("Friend", ACCOUNT)));
    server.join(GUEST, "Friend", ACCOUNT);
    assert!(!server.playing(GUEST) && server.playing(OWNER));
    let last = guest.rx.try_iter().last().unwrap();
    assert!(play_cb::Disconnect::decode(&last).is_ok());
    server.state.handle(Inbound::Close(GUEST));
    server.state.handle(Inbound::Shutdown);
    assert_eq!(std::fs::read(&file).unwrap(), newer);
}

/// As in the real game (`traces/1.21.11-lan-guests`), but no guest takes the place of the owner.
#[test]
fn an_account_plays_once_and_never_as_the_owner() {
    let mut server = Server::new(config());
    let survival = PlayerMode::Survival;
    let first = server.guest_known(with_account("Friend", ACCOUNT), 2, survival, false);
    let namesake = server.guest_known(Known::new("Friend".into(), None), 3, survival, false);
    let _second = server.guest_known(with_account("Friend", ACCOUNT), 4, survival, false);
    let ending = |guest: &Guest| {
        let last = guest.rx.try_iter().last()?;
        let reason = play_cb::Disconnect::decode(&last).ok()?.reason;
        Some(reason.get("translate")?.as_str()?.to_owned())
    };
    let elsewhere = Some("multiplayer.disconnect.duplicate_login".to_owned());
    assert_eq!(ending(&first), elsewhere);
    assert_eq!(ending(&namesake), None);
    assert!(!server.state.peers.contains_key(&2));
    assert!(server.playing(3) && server.playing(4));

    let owner = server.session(OWNER);
    let (name, uuid) = (owner.name().to_uppercase(), owner.uuid());
    let guests = Guests {
        mode: survival,
        commands: false,
    };
    for (known, reason) in [
        (with_account(&name, ACCOUNT), "name_taken"),
        (with_account("Other", uuid), "duplicate_login"),
    ] {
        let guest = server.open(5, guests, Some(known));
        let refusal = LoginDisconnect::decode(&guest.rx.try_recv().unwrap()).unwrap();
        assert!(refusal.reason.contains(reason), "{}", refusal.reason);
        assert!(!server.state.peers.contains_key(&5));
        assert!(guest.rx.try_recv().is_err());
    }
    assert!(server.playing(OWNER) && server.playing(4));
}

/// A connection that only asks for the server list cannot go on to log in.
#[test]
fn nobody_logs_in_past_the_check() {
    let mut server = Server::new(config());
    let guests = Guests {
        mode: PlayerMode::Survival,
        commands: false,
    };
    let guest = server.open(GUEST, guests, None);
    server.join(GUEST, "Guest", 7);
    assert!(!server.state.peers.contains_key(&GUEST));
    assert!(guest.rx.try_recv().is_err());
}

struct Hostile {
    rng: Rng,
    y: i32,
    items: Arc<ItemRegistry>,
}

impl Hostile {
    fn item(&mut self) -> u16 {
        self.below(self.items.item_count()) as u16
    }

    fn item_name(&mut self) -> String {
        let item = self.item();
        self.items.name(item).unwrap_or_default().to_owned()
    }

    fn below(&mut self, n: usize) -> usize {
        (self.rng.seed() as u64 % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn int(&mut self) -> i32 {
        match self.below(4) {
            0 => self.rng.seed() as i32,
            1 => self.pick(&[
                i32::MIN,
                i32::MAX,
                i32::MIN + 1,
                i32::MAX - 1,
                -999,
                1 << 16,
            ]),
            _ => self.below(12) as i32 - 2,
        }
    }

    fn short(&mut self) -> i16 {
        match self.below(4) {
            0 => self.rng.seed() as i16,
            1 => self.pick(&[i16::MIN, i16::MAX, -999, -1, 53, 54, 89, 90, 91]),
            _ => self.below(48) as i16,
        }
    }

    fn double(&mut self) -> f64 {
        match self.below(5) {
            0 => f64::from_bits(self.rng.seed() as u64),
            1 => self.pick(&[
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::MAX,
                f64::MIN,
            ]),
            2 => self.pick(&[2.999_999_9e7, -2.999_999_9e7, 3.0e7, 1.0e-300, -0.0]),
            _ => self.rng.unit() * 8.0,
        }
    }

    fn single(&mut self) -> f32 {
        match self.below(3) {
            0 => f32::from_bits(self.rng.seed() as u32),
            1 => self.pick(&[
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
            ]),
            _ => self.rng.unit() as f32 * 360.0,
        }
    }

    /// A place, mostly one within reach of the blocks beside the spawn.
    fn place(&mut self) -> BlockPos {
        let x = self.pick(&[i32::MIN, i32::MAX, 33_554_431, -33_554_432, 29_999_999]);
        let y = self.pick(&[i32::MIN, i32::MAX, 2047, -2048, 319, 320, -64, -65]);
        match self.below(6) {
            0 => BlockPos { x, y, z: x },
            1 => BlockPos {
                x: self.int(),
                y: self.int(),
                z: self.int(),
            },
            _ => BlockPos {
                x: self.below(10) as i32,
                y: self.y + self.below(3) as i32 - 1,
                z: self.below(4) as i32,
            },
        }
    }

    fn string(&mut self, limit: usize) -> String {
        match self.below(5) {
            0 => String::new(),
            1 => "\u{a7}".repeat(limit),
            2 => "\u{1f600}".repeat(limit / 2),
            3 => {
                let any = |rng: &mut Rng| char::from_u32(rng.seed() as u32 % 0x11_0000);
                (0..limit / 2)
                    .map(|_| any(&mut self.rng).unwrap_or('\0'))
                    .collect()
            }
            _ => "x\n\0\u{202e}y".chars().cycle().take(limit).collect(),
        }
    }

    fn command(&mut self) -> String {
        let number = match self.below(3) {
            0 => self.int().to_string(),
            1 => self
                .pick(&[
                    "1e309",
                    "nan",
                    "-0",
                    "~",
                    "^",
                    "~-1",
                    "99999999999999999999",
                    "",
                ])
                .into(),
            _ => self.below(200).to_string(),
        };
        let who = self.pick(&["@s", "@a", "@e", "@p", "Guest", "Owner", "@e[", "\u{1f600}"]);
        let at = format!("{number} ~ {number}");
        match self.below(17) {
            0 => format!("give {who} {} {number}", self.item_name()),
            1 => format!("tp {who} {at}"),
            2 => format!("tp {at} {number} {number}"),
            3 => format!("setblock {at} {}", self.item_name()),
            4 => format!("summon minecraft:pig {at}"),
            5 => format!("time set {number}"),
            6 => format!("time add {number}"),
            7 => format!("weather thunder {number}"),
            8 => format!("xp add {who} {number} levels"),
            9 => format!("xp set {who} {number} points"),
            10 => format!("clear {who} minecraft:stone {number}"),
            11 => format!(
                "gamemode {} {who}",
                self.pick(&["survival", "creative", "adventure"])
            ),
            12 => format!("me {}", self.string(200)),
            13 => format!("kill {who}"),
            14 => self.string(200),
            15 => format!("fill {at} ~ ~9 ~ {}", self.item_name()),
            _ => format!(
                "{} {}",
                self.pick(&["give", "tp", "time", "xp", "\u{e4}\u{e4}"]),
                self.string(40)
            ),
        }
    }

    fn slot(&mut self, depth: usize) -> Slot {
        let count = match self.below(4) {
            0 => self.int(),
            _ => self.below(65) as i32,
        };
        let item_id = match self.below(4) {
            0 => self.int(),
            _ => i32::from(self.item()),
        };
        let mut added = Vec::new();
        for _ in 0..self.below(3) {
            added.push(match self.below(9) {
                0 => DataComponent::MaxStackSize(self.int()),
                1 => DataComponent::MaxDamage(self.int()),
                2 => DataComponent::Damage(self.int()),
                3 => DataComponent::CustomName(Nbt::String(self.string(100))),
                4 => {
                    let mut nested = Nbt::Int(1);
                    for _ in 0..self.pick(&[1, 100, 500]) {
                        nested = Nbt::Compound(vec![(String::new(), nested)]);
                    }
                    DataComponent::CustomData(nested)
                }
                5 => DataComponent::MapId(self.int()),
                6 if depth > 0 => {
                    let slots = (0..self.below(4)).map(|_| self.slot(depth - 1)).collect();
                    DataComponent::BundleContents(slots)
                }
                7 => DataComponent::Enchantments(vec![(self.int(), self.int()); self.below(4)]),
                _ => DataComponent::RepairCost(self.int()),
            });
        }
        Slot {
            count,
            item_id,
            added,
            removed: (0..self.below(3)).map(|_| self.int()).collect(),
        }
    }

    /// One of the packets that are read before the game begins.
    fn early(&mut self) -> Option<Vec<u8>> {
        let bytes = self.pick(&[0, 1, 300]);
        match self.below(10) {
            0 => {
                let next = self.pick(&[NextState::Login, NextState::Status]);
                handshake(self.pick(&[PROTOCOL, 47, i32::MIN]), next).encode()
            }
            1 => StatusRequest.encode(),
            2 => (Ping {
                payload: self.rng.seed(),
            })
            .encode(),
            3 => (LoginStart {
                name: self.string(16),
                uuid: u128::MAX,
            })
            .encode(),
            4 => LoginAcknowledged.encode(),
            5 => (cfg_sb::ClientInformation {
                view_distance: self.pick(&[i8::MIN, i8::MAX, 0, -1]),
                chat_mode: self.int(),
                locale: self.string(16),
                ..Default::default()
            })
            .encode(),
            6 => (cfg_sb::PluginMessage {
                channel: self.pick(&["minecraft:brand", "a:b"]).into(),
                data: vec![0xff; bytes],
            })
            .encode(),
            7 => (cfg_sb::KnownPacks { packs: Vec::new() }).encode(),
            8 => cfg_sb::AcknowledgeFinishConfiguration.encode(),
            _ => (cfg_sb::KeepAlive {
                id: self.rng.seed(),
            })
            .encode(),
        }
        .ok()
    }

    /// The packet number `kind` of those that are read in the game.
    fn late(&mut self, kind: usize, mobs: &[i32]) -> Option<Vec<u8>> {
        let sequence = self.int();
        match kind {
            0 => (play_sb::MovePlayerPos {
                x: self.double(),
                y: f64::from(self.y),
                z: self.double(),
                flags: self.int() as u8,
            })
            .encode(),
            1 => (play_sb::MovePlayerPosRot {
                x: self.double(),
                y: self.double() + f64::from(self.y),
                z: self.double(),
                yaw: self.single(),
                pitch: self.single(),
                flags: self.int() as u8,
            })
            .encode(),
            2 => (play_sb::MovePlayerRot {
                yaw: self.single(),
                pitch: self.single(),
                flags: self.int() as u8,
            })
            .encode(),
            3 => (play_sb::MovePlayerStatusOnly {
                flags: self.int() as u8,
            })
            .encode(),
            4 => (hud_sb::ChangeDifficulty {
                difficulty: self.int(),
            })
            .encode(),
            5 => (play_sb::ChangeGameMode { mode: self.int() }).encode(),
            6 => (play_sb::ChatCommand {
                command: self.command(),
            })
            .encode(),
            7 => (hud_sb::ChatCommandSigned {
                command: self.command(),
                timestamp: i64::MIN,
                salt: i64::MAX,
                argument_signatures: Vec::new(),
                last_seen: LastSeenUpdate {
                    offset: self.int(),
                    acknowledged: [0xff; 3],
                    checksum: 1,
                },
            })
            .encode(),
            8 => (play_sb::ClientCommand { action: self.int() }).encode(),
            9 => (PlayerAction {
                status: self.int(),
                location: self.place(),
                face: self.int() as i8,
                sequence,
            })
            .encode(),
            10 => (SetCreativeModeSlot {
                slot: self.short(),
                item: self.slot(2),
            })
            .encode(),
            11 => (play_sb::PlayerInput {
                inputs: self.int() as u8,
            })
            .encode(),
            12 => (play_sb::SetHeldSlot { slot: self.short() }).encode(),
            13 => (ContainerClick {
                container_id: self.int(),
                state_id: self.int(),
                slot: self.short(),
                button: self.int() as i8,
                mode: self.int(),
                changed_slots: Vec::new(),
                cursor: None,
            })
            .encode(),
            14 => (play_sb::PlaceRecipe {
                container_id: self.int(),
                recipe: self.int(),
                make_all: self.coin(),
            })
            .encode(),
            15 => (ChangeRecipeBookSettings {
                book: self.int(),
                open: true,
                filtering: self.coin(),
            })
            .encode(),
            16 => (SeenRecipe {
                display_id: self.int(),
            })
            .encode(),
            17 => (CloseContainer {
                container_id: self.int(),
            })
            .encode(),
            18 => (UseItemOn {
                hand: self.int(),
                location: self.place(),
                direction: self.int(),
                cursor: [self.single(), self.single(), self.single()],
                inside_block: self.coin(),
                world_border_hit: self.coin(),
                sequence,
            })
            .encode(),
            19 => (play_sb::SignUpdate {
                position: self.place(),
                front: self.coin(),
                lines: std::array::from_fn(|_| self.string(300)),
            })
            .encode(),
            20 => (PlayerCommand {
                entity_id: self.int(),
                action: self.int(),
                jump_boost: self.int(),
            })
            .encode(),
            21 => (play_sb::ConfirmTeleport {
                teleport_id: self.int(),
            })
            .encode(),
            22 => (play_sb::ChunkBatchReceived {
                chunks_per_tick: self.single(),
            })
            .encode(),
            23 => (hud_sb::PingRequest {
                payload: self.rng.seed(),
            })
            .encode(),
            24 => (play_sb::KeepAlive {
                id: self.rng.seed(),
            })
            .encode(),
            25 => (EditBook {
                slot: self.int(),
                pages: (0..self.below(4)).map(|_| self.string(300)).collect(),
                title: self.coin().then(|| self.string(30)),
            })
            .encode(),
            26 => (ProgramCommandBlock {
                pos: self.place(),
                command: self.string(300),
                mode: CommandBlockMode::Chain,
                track_output: self.coin(),
                conditional: self.coin(),
                always_active: self.coin(),
            })
            .encode(),
            _ => {
                let kind = match self.below(3) {
                    0 => InteractKind::Attack,
                    1 => InteractKind::Interact { hand: self.int() },
                    _ => InteractKind::InteractAt {
                        x: self.single(),
                        y: self.single(),
                        z: self.single(),
                        hand: self.int(),
                    },
                };
                let target = match self.below(4) {
                    0 => self.int(),
                    _ => mobs
                        .get(self.below(mobs.len().max(1)))
                        .copied()
                        .unwrap_or(1),
                };
                (Interact {
                    target,
                    kind,
                    sneaking: self.coin(),
                })
                .encode()
            }
        }
        .ok()
    }

    /// Breaks a packet: cut off, with changed bytes, too long, or nothing but noise.
    fn broken(&mut self, mut payload: Vec<u8>) -> Vec<u8> {
        match self.below(4) {
            0 => payload.truncate(self.below(payload.len().max(1))),
            1 => {
                for _ in 0..=self.below(3) {
                    let at = self.below(payload.len().max(1));
                    if let Some(byte) = payload.get_mut(at) {
                        *byte = self.pick(&[0, 0x7f, 0x80, 0xff, 1]);
                    }
                }
            }
            2 => payload.extend(std::iter::repeat_n(0xff, self.below(40))),
            _ => {
                payload = vec![self.below(0x46) as u8];
                let noise = self.below(60);
                payload.extend((0..noise).map(|_| self.rng.seed() as u8));
            }
        }
        payload
    }
}

const LATE_KINDS: usize = 28;

/// `packets` hostile packets from guests that come and go, with fixed `seed`s.
fn storm(server: &mut Server, seed: u64, packets: usize) {
    let mut hostile = Hostile {
        rng: Rng::new(seed),
        y: server.y,
        items: server.state.config.items.clone(),
    };
    let mut read = [0_u32; LATE_KINDS];
    let mut id = GUEST;
    let mut guest = None;
    for packet in 0..packets {
        if !server.playing(id) {
            id += 1;
            let mode = hostile.pick(&PlayerMode::ALL);
            let commands = hostile.below(3) == 0;
            let known = hostile.coin().then(|| Known::new("Early".into(), None));
            let early = server.open(id, Guests { mode, commands }, known);
            for _ in 0..hostile.below(12) {
                if let Some(payload) = hostile.early() {
                    let broken = hostile.below(4) == 0;
                    let payload = if broken {
                        hostile.broken(payload)
                    } else {
                        payload
                    };
                    server.give(id, payload);
                }
            }
            drop(early);
            server.state.handle(Inbound::Close(id));
            id += 1;
            guest = Some(server.guest(id, mode, commands));
        }
        let mobs: Vec<i32> = server.state.mobs.iter().map(|mob| mob.id).take(8).collect();
        let kind = hostile.below(LATE_KINDS);
        let Some(payload) = hostile.late(kind, &mobs) else {
            continue;
        };
        if hostile.below(12) == 0 {
            let payload = hostile.broken(payload);
            server.give(id, payload);
        } else {
            server.give(id, payload);
            read[kind] += u32::from(server.playing(id));
        }
        if let Some(guest) = &guest {
            guest.rx.try_iter().for_each(drop);
        }
        if packet % 8 == 0 {
            server.state.tick();
        }
        if packet % 200 == 0 {
            assert!(server.answers_the_owner(packet as i64), "packet {packet}");
        }
        assert!(server.playing(OWNER));
    }
    assert!(server.answers_the_owner(-1));
    assert!(read.iter().all(|&read| read > 10), "{read:?}");
}

#[test]
fn a_hostile_guest_does_not_stop_the_server() {
    for seed in 0..8 {
        storm(&mut Server::new(config()), seed, 2000);
    }
}

/// What hostile guests leave behind is written and read again.
#[test]
fn a_world_with_hostile_guests_is_saved_and_opens_again() {
    use super::super::save::{SavesV774, WorldTypeV774};
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves")));
    let (folder, _) = saves
        .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
        .unwrap();
    let config = config();
    let open = || {
        let (blocks, items) = (config.blocks.clone(), config.items.clone());
        saves.open_locked(&folder, blocks, items)
    };
    let mut server = Server::new(config.clone());
    server.state.save = Some(open().unwrap());
    storm(&mut server, 99, 1500);
    server.state.handle(Inbound::Shutdown);
    assert!(
        server.state.save_error.is_none(),
        "{:?}",
        server.state.save_error
    );
    assert!(server.state.lost_player.is_none());
    drop(server);
    assert!(open().is_ok());
}
