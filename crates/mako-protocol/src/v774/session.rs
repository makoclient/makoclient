use std::collections::{HashMap, VecDeque};
use std::io::{self, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::PROTOCOL;
use super::chat_sign::{ChatKeys, ChatSigner};
use super::chunk::{ChunkBiomes, ChunkData, UnloadChunk};
use super::chunk_rate::ChunkRate;
use super::command_sign::signable_arguments;
use super::configuration::clientbound::{self, ConfigPacket};
use super::configuration::serverbound::{self, ClientInformation};
use super::configuration::{
    KnownPack, MAX_REGISTRIES, RESOURCE_PACK_DECLINED, Registry, RegistryTags,
};
use super::containers::clientbound as containers_cb;
use super::debug::clientbound as debug_cb;
use super::entities::clientbound as entity_cb;
use super::hud::clientbound as hud_cb;
use super::hud::serverbound as hud_sb;
use super::hud::{MAX_ARGUMENT_SIGNATURES, MAX_CHAT_MESSAGE_CHARS};
use super::known_data::KnownDataHook;
use super::login::{
    CookieRequest, CookieResponse, EncryptionRequest, LoginAcknowledged, LoginPluginRequest,
    LoginPluginResponse, LoginStart, LoginSuccess, ProfileProperty, TransferHandshake,
};
use super::metadata::clientbound as meta_cb;
use super::nbt::Nbt;
use super::play::MAX_CHAT_COMMAND_CHARS;
use super::play::clientbound::{self as play_cb, Login, PlayPacket, SyncPosition};
use super::play::serverbound as play_sb;
use super::recipe_book::clientbound as recipe_book_cb;
use super::record::{self, send_tapped};
use super::screens::clientbound as screens_cb;
use super::screens::serverbound::CustomClickAction;
use super::seen_chat::SeenChat;
use super::slot::clientbound as slot_cb;
use crate::client::{Reader, SessionJoin, Writer, start_encryption};
use crate::codec::{read_string, write_string};
use crate::crypto::{CipherReader, CipherWriter};
use crate::error::{Error, Result};
use crate::frame::FrameCodec;
use crate::packet::{Handshake, LoginDisconnect, NextState, Packet, SetCompression, packet_id};
use crate::recording::{RecordSink, Recorder, RecordingError};
use crate::status;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a server may be silent during login and configuration: the real client gives up after
/// 30 s with "Timed out" (`silent_server` in `scenarios/1.21.11-server-play`).
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// The real client stays in configuration as long as the server keeps talking (75 s recorded, so a
/// slow server or a resource pack question is fine). This bound only ends a join nobody waits for.
const CONFIGURATION_DEADLINE: Duration = Duration::from_secs(30 * 60);
/// The real client has no limit of its own (24 plugin requests recorded, `login_queries` in
/// `scenarios/1.21.11-network`): modded servers ask once per channel.
const MAX_LOGIN_PACKETS: usize = 4096;
/// How far from zero the lowest block of a dimension may lie. Far more than the game allows, and
/// little enough that adding the height never overflows.
const MAX_WORLD_DEPTH: i32 = 1 << 20;
const MAX_CONFIGURATION_PACKETS: usize = 1 << 16;
const BRAND_CHANNEL: &str = "minecraft:brand";
const MAX_BRAND_CHARS: usize = 256;
const PLAY_READ_TIMEOUT: Duration = Duration::from_secs(35);
/// The most packets one bundle may hold (protocol wiki, Bundle Delimiter).
const MAX_BUNDLE: usize = 4096;

/// What a server asks of the player, or tells the screens, in configuration state.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigRequest {
    PushPack(clientbound::AddResourcePack),
    /// One pack, or all of them.
    PopPack(Option<u128>),
    /// The server waits until this text is accepted.
    CodeOfConduct(String),
    ShowDialog(Nbt),
    ClearDialog,
    ResetChat,
}

/// Takes the requests of the configuration state. The connection keeps reading (keep alives,
/// pings) while the player decides; the answers go out through `PlaySender`.
pub trait ConfigHandler: Send + Sync {
    fn request(&self, request: ConfigRequest);
}

/// The configuration-state handler of a connection, if the caller has one. Without one packs are
/// declined and a code of conduct ends the join.
#[derive(Clone, Default)]
pub struct ConfigHook(pub Option<Arc<dyn ConfigHandler>>);

impl std::fmt::Debug for ConfigHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "ConfigHook(set)"
        } else {
            "ConfigHook(none)"
        })
    }
}

impl PartialEq for ConfigHook {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for ConfigHook {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOptions {
    pub client_information: ClientInformation,
    pub brand: String,
    pub accept_code_of_conduct: bool,
    pub chat_keys: Option<ChatKeys>,
    pub known_data: KnownDataHook,
    /// The server's name in the handshake, when it is not the one to connect to
    /// (`address::Address`).
    pub announced: Option<String>,
    pub requests: ConfigHook,
    /// What servers stored; it goes along when one of them sends the client to another.
    pub cookies: Cookies,
    /// Another server sent the client here.
    pub transferred: bool,
}

/// How many cookies one connection may keep. The real client has no limit.
const MAX_COOKIES: usize = 1024;

/// The cookies of a connection and of the ones it is transferred to.
#[derive(Clone, Default)]
pub struct Cookies(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl Cookies {
    fn jar(&self) -> MutexGuard<'_, HashMap<String, Vec<u8>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn store(&self, key: String, value: Vec<u8>) {
        let mut jar = self.jar();
        if jar.len() < MAX_COOKIES || jar.contains_key(&key) {
            jar.insert(key, value);
        }
    }

    fn answer(&self, request: CookieRequest) -> CookieResponse {
        CookieResponse {
            value: self.jar().get(&request.key).cloned(),
            key: request.key,
        }
    }
}

impl std::fmt::Debug for Cookies {
    /// The values are secrets between the player and the servers.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cookies({})", self.jar().len())
    }
}

impl PartialEq for Cookies {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Cookies {}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            client_information: ClientInformation::default(),
            // The real client sends "vanilla"; servers and anti-cheats key on it.
            brand: "vanilla".into(),
            accept_code_of_conduct: false,
            chat_keys: None,
            known_data: KnownDataHook::default(),
            announced: None,
            requests: ConfigHook::default(),
            cookies: Cookies::default(),
            transferred: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameProfile {
    pub uuid: u128,
    pub name: String,
    pub properties: Vec<ProfileProperty>,
}

struct Shared {
    writer: Mutex<Writer>,
    /// The client is in configuration state: nothing of the play state may go out. Changed only
    /// while the writer is held.
    configuring: AtomicBool,
    stream: TcpStream,
}

#[derive(Clone)]
pub struct SharedWriter(Arc<Shared>);

impl SharedWriter {
    fn new(writer: Writer, stream: TcpStream) -> Self {
        Self(Arc::new(Shared {
            writer: Mutex::new(writer),
            configuring: AtomicBool::new(false),
            stream,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Writer> {
        self.0.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn configuring(&self) -> bool {
        self.0.configuring.load(Ordering::SeqCst)
    }

    /// Sends the last packet of one state and enters the other before anyone else can write.
    fn switch<P: Packet>(&self, codec: &FrameCodec, packet: &P, configuring: bool) -> Result<()> {
        let mut writer = self.lock();
        status::send(&mut *writer, codec, packet)?;
        self.0.configuring.store(configuring, Ordering::SeqCst);
        Ok(())
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.lock().write_all(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush()
    }
}

#[derive(Clone)]
pub struct PlaySender {
    writer: SharedWriter,
    codec: FrameCodec,
    chat: SharedChat,
    tap: Option<RecordSink>,
}

impl PlaySender {
    /// Sends a packet of the play state; in configuration state it is dropped, as the real client
    /// has no world then to send it for.
    pub fn send<P: Packet>(&self, packet: &P) -> Result<()> {
        let mut writer = self.writer.lock();
        if self.writer.configuring() {
            return Ok(());
        }
        send_tapped(self.tap.as_ref(), &mut *writer, &self.codec, packet)
    }

    fn send_either<P: Packet, C: Packet>(&self, play: &P, configuration: &C) -> Result<()> {
        let mut writer = self.writer.lock();
        if self.writer.configuring() {
            status::send(&mut *writer, &self.codec, configuration)
        } else {
            send_tapped(self.tap.as_ref(), &mut *writer, &self.codec, play)
        }
    }

    /// Answers Start Configuration: the last packet of the play state.
    pub fn acknowledge_configuration(&self) -> Result<()> {
        self.writer
            .switch(&self.codec, &play_sb::AcknowledgeConfiguration, true)
    }

    /// A Resource Pack Response, in play or configuration state.
    pub fn reply_pack(&self, uuid: u128, result: i32) -> Result<()> {
        self.send_either(
            &play_sb::ResourcePackResponse { uuid, result },
            &serverbound::ResourcePackResponse { uuid, result },
        )
    }

    /// A click of a dialog, in play or configuration state.
    pub fn send_click(&self, click: &CustomClickAction) -> Result<()> {
        self.send_either(click, &serverbound::ConfigurationClick(click.clone()))
    }

    pub fn accept_code_of_conduct(&self) -> Result<()> {
        let mut writer = self.writer.lock();
        if !self.writer.configuring() {
            return Ok(());
        }
        status::send(&mut *writer, &self.codec, &serverbound::AcceptCodeOfConduct)
    }

    /// Ends the connection now, also while its reader waits for the server.
    pub fn close(&self) {
        let _ = self.writer.0.stream.shutdown(Shutdown::Both);
    }

    pub fn has_chat_signing(&self) -> bool {
        self.chat.lock().signer.is_some()
    }

    pub fn send_chat(&self, message: &str) -> Result<()> {
        if self.writer.configuring() {
            return Ok(());
        }
        let mut chat = self.chat.lock();
        write_chat(&mut self.writer.clone(), &self.codec, &mut chat, message)
    }

    pub fn send_command(&self, command: &str) -> Result<()> {
        if self.writer.configuring() {
            return Ok(());
        }
        let mut chat = self.chat.lock();
        write_command(&mut self.writer.clone(), &self.codec, &mut chat, command)
    }
}

fn write_chat(
    writer: &mut SharedWriter,
    codec: &FrameCodec,
    chat: &mut ChatState,
    message: &str,
) -> Result<()> {
    let len = message.chars().count();
    if len > MAX_CHAT_MESSAGE_CHARS {
        return Err(Error::StringTooLong {
            len,
            max: MAX_CHAT_MESSAGE_CHARS,
        });
    }
    let timestamp = now_ms()?;
    let salt = ChatSigner::random_salt()?;
    let packet = match chat.signer.as_mut() {
        Some(signer) if !signer.is_expired_at(timestamp) => {
            signer.sign_message(message, timestamp, salt, &mut chat.seen.tracker)?
        }
        _ => {
            let (last_seen, _) = chat.seen.tracker.build_update();
            hud_sb::ChatMessage {
                message: message.into(),
                timestamp,
                salt,
                signature: None,
                last_seen,
            }
        }
    };
    status::send(writer, codec, &packet)
}

fn write_command(
    writer: &mut SharedWriter,
    codec: &FrameCodec,
    chat: &mut ChatState,
    command: &str,
) -> Result<()> {
    let signed: Vec<(String, String)> = chat
        .commands
        .as_deref()
        .map(|tree| signable_arguments(tree, command))
        .unwrap_or_default();
    let borrowed: Vec<(&str, &str)> = signed
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    write_command_signed(writer, codec, chat, command, &borrowed)
}

fn write_command_signed(
    writer: &mut SharedWriter,
    codec: &FrameCodec,
    chat: &mut ChatState,
    command: &str,
    signed_args: &[(&str, &str)],
) -> Result<()> {
    let len = command.chars().count();
    if len > MAX_CHAT_COMMAND_CHARS {
        return Err(Error::StringTooLong {
            len,
            max: MAX_CHAT_COMMAND_CHARS,
        });
    }
    if signed_args.len() > MAX_ARGUMENT_SIGNATURES {
        return Err(Error::TooManyEntries {
            len: signed_args.len(),
            max: MAX_ARGUMENT_SIGNATURES,
        });
    }
    if signed_args.is_empty() {
        return status::send(
            writer,
            codec,
            &play_sb::ChatCommand {
                command: command.into(),
            },
        );
    }
    let timestamp = now_ms()?;
    let salt = ChatSigner::random_salt()?;
    let packet = match chat.signer.as_mut() {
        Some(signer) if !signer.is_expired_at(timestamp) => signer.sign_command(
            command,
            signed_args,
            timestamp,
            salt,
            &mut chat.seen.tracker,
        )?,
        _ => {
            let (last_seen, _) = chat.seen.tracker.build_update();
            hud_sb::ChatCommandSigned {
                command: command.into(),
                timestamp,
                salt,
                argument_signatures: Vec::new(),
                last_seen,
            }
        }
    };
    status::send(writer, codec, &packet)
}

pub struct SessionIo {
    pub reader: Reader,
    pub writer: SharedWriter,
    pub codec: FrameCodec,
    pub stream: TcpStream,
}

pub struct ConfiguredSession {
    pub profile: GameProfile,
    pub registries: Vec<Registry>,
    pub tags: Vec<RegistryTags>,
    pub feature_flags: Vec<String>,
    pub server_brand: Option<String>,
    pub server_known_packs: Vec<KnownPack>,
    /// Server Links the server sent in configuration state; play state starts with them.
    pub server_links: Option<screens_cb::ServerLinks>,
    chat_keys: Option<ChatKeys>,
    io: SessionIo,
}

/// The lowest block and the height of a dimension type.
fn height_range(data: &Nbt) -> Option<(i32, u32)> {
    let min_y = match data.get("min_y")? {
        Nbt::Int(y) => *y,
        _ => return None,
    };
    let height = match data.get("height")? {
        Nbt::Int(h) => *h,
        _ => return None,
    };
    if min_y.rem_euclid(16) != 0
        || !(-MAX_WORLD_DEPTH..=MAX_WORLD_DEPTH).contains(&min_y)
        || height <= 0
        || height % 16 != 0
    {
        return None;
    }
    let sections = usize::try_from(height / 16).ok()?;
    if sections > super::chunk::MAX_SECTIONS {
        return None;
    }
    Some((min_y, height as u32))
}

impl ConfiguredSession {
    /// The certificates the chat is signed with now.
    pub fn chat_keys(&self) -> Option<&ChatKeys> {
        self.chat_keys.as_ref()
    }

    pub fn registry(&self, id: &str) -> Option<&Registry> {
        self.registries.iter().find(|r| r.id == id)
    }

    pub fn into_io(self) -> SessionIo {
        self.io
    }

    pub fn close(&self) {
        let _ = self.io.stream.shutdown(Shutdown::Both);
    }

    pub fn dimension_info(&self, dimension_type: i32) -> Option<(i32, u32)> {
        let entry = self
            .registry("minecraft:dimension_type")?
            .entries
            .get(usize::try_from(dimension_type).ok()?)?;
        height_range(entry.data.as_ref()?)
    }

    /// Whether the dimension type is ultra warm (lava flows faster and farther, as in the Nether):
    /// its `ultrawarm` flag in the registry data, or by name when the server left the data out
    /// because the client knows the vanilla pack.
    pub fn dimension_ultrawarm(&self, dimension_type: i32) -> bool {
        let Some(entry) = self
            .registry("minecraft:dimension_type")
            .zip(usize::try_from(dimension_type).ok())
            .and_then(|(registry, index)| registry.entries.get(index))
        else {
            return false;
        };
        match entry.data.as_ref().and_then(|data| data.get("ultrawarm")) {
            Some(super::nbt::Nbt::Byte(flag)) => *flag != 0,
            _ => entry.id == "minecraft:the_nether",
        }
    }

    /// Whether the dimension type has sky light: its `has_skylight` flag in the registry data,
    /// or by name when the server left the data out.
    pub fn dimension_has_sky_light(&self, dimension_type: i32) -> bool {
        let Some(entry) = self
            .registry("minecraft:dimension_type")
            .zip(usize::try_from(dimension_type).ok())
            .and_then(|(registry, index)| registry.entries.get(index))
        else {
            return true;
        };
        match entry
            .data
            .as_ref()
            .and_then(|data| data.get("has_skylight"))
        {
            Some(super::nbt::Nbt::Byte(flag)) => *flag != 0,
            _ => entry.id != "minecraft:the_nether",
        }
    }

    /// What the registry data of the dimension type says about its light. Whatever the server
    /// left out is `None`; the name tells which vanilla dimension type to fall back to.
    pub fn dimension_light(&self, dimension_type: i32) -> DimensionLightData {
        let Some(entry) = self
            .registry("minecraft:dimension_type")
            .zip(usize::try_from(dimension_type).ok())
            .and_then(|(registry, index)| registry.entries.get(index))
        else {
            return DimensionLightData::default();
        };
        let data = entry.data.as_ref();
        let get = |key: &str| data.and_then(|data| data.get(key));
        let attribute = |key: &str| get("attributes").and_then(|all| all.get(key));
        let number = |tag: &super::nbt::Nbt| {
            tag.as_f64()
                .map(|v| v as f32)
                .filter(|value| value.is_finite())
        };
        DimensionLightData {
            name: entry.id.clone(),
            ambient: get("ambient_light").and_then(number),
            sky_factor: attribute("minecraft:visual/sky_light_factor").and_then(number),
            sky_color: attribute("minecraft:visual/sky_light_color").and_then(nbt_color),
            day_cycle: get("timelines").map(runs_the_day),
            end_sky: get("skybox")
                .and_then(super::nbt::Nbt::as_str)
                .map(|skybox| skybox == "end"),
        }
    }

    pub fn dimension_sections(&self, dimension_type: i32) -> Option<usize> {
        self.dimension_info(dimension_type)
            .map(|(_, height)| (height / 16) as usize)
    }

    /// A session whose configuration has not run yet: the first `next_event` runs it, so the
    /// caller can already answer the requests of the configuration state.
    pub fn play_from_login(self) -> Result<PlaySession> {
        self.io.writer.0.configuring.store(true, Ordering::SeqCst);
        let mut play = self.play()?;
        play.ahead = Some(Configuration::First);
        Ok(play)
    }

    pub fn play(self) -> Result<PlaySession> {
        self.io.stream.set_read_timeout(Some(PLAY_READ_TIMEOUT))?;
        let signer = match self.chat_keys.as_ref() {
            Some(keys) if !keys.is_expired_at(now_ms()?) => Some(keys.signer(self.profile.uuid)?),
            _ => None,
        };
        Ok(PlaySession {
            recorder: None,
            ahead: None,
            session: self,
            positioned: false,
            caller_replies: false,
            loaded: false,
            chunk_rate: ChunkRate::new(Instant::now()),
            bundle_open: false,
            bundled: VecDeque::new(),
            links_due: None,
            chat: SharedChat::new(ChatState {
                signer,
                seen: SeenChat::default(),
                commands: None,
            }),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayEvent {
    Joined(Box<Login>),
    Position(SyncPosition),
    Chat {
        text: String,
        content: Nbt,
        action_bar: bool,
    },
    ChunkBatch(i32),
    Chunk(Box<ChunkData>),
    Unload(UnloadChunk),
    BlockUpdate(play_cb::BlockUpdate),
    SectionBlocksUpdate(play_cb::SectionBlocksUpdate),
    LightUpdate(Box<play_cb::UpdateLight>),
    BlockEntity(Box<play_cb::BlockEntityData>),
    Respawn(Box<play_cb::Respawn>),
    ChunkCenter {
        x: i32,
        z: i32,
    },
    ViewDistance(i32),
    SimulationDistance(i32),
    SpawnPosition(Box<play_cb::SetDefaultSpawnPosition>),
    Time(play_cb::UpdateTime),
    GameEvent(play_cb::GameEvent),
    Abilities(play_cb::PlayerAbilities),
    Health(play_cb::SetHealth),
    Experience(play_cb::SetExperience),
    HeldSlot(i32),
    SpawnEntity(Box<entity_cb::SpawnEntity>),
    RemoveEntities(entity_cb::RemoveEntities),
    MoveEntityPos(entity_cb::MoveEntityPos),
    MoveEntityPosRot(entity_cb::MoveEntityPosRot),
    MoveEntityRot(entity_cb::MoveEntityRot),
    RotateHead(entity_cb::RotateHead),
    SyncEntityPosition(entity_cb::SyncEntityPosition),
    TeleportEntity(entity_cb::TeleportEntity),
    EntityMotion(entity_cb::SetEntityMotion),
    ProjectilePower(debug_cb::ProjectilePower),
    EntityEvent(entity_cb::EntityEvent),
    HurtAnimation(entity_cb::HurtAnimation),
    Passengers(entity_cb::SetPassengers),
    Attributes(entity_cb::UpdateAttributes),
    MobEffect(entity_cb::UpdateMobEffect),
    RemoveMobEffect(entity_cb::RemoveMobEffect),
    PlayerInfoUpdate(entity_cb::PlayerInfoUpdate),
    PlayerInfoRemove(entity_cb::PlayerInfoRemove),
    OpenScreen(entity_cb::OpenScreen),
    OpenHorseScreen(entity_cb::OpenHorseScreen),
    CloseContainer(entity_cb::CloseContainer),
    AcknowledgeBlockChange(i32),
    AttachEntity(entity_cb::AttachEntity),
    VehicleMove(entity_cb::VehicleMove),
    MoveMinecart(entity_cb::MoveMinecart),
    Animate(hud_cb::Animate),
    BlockDestruction(hud_cb::BlockDestruction),
    BlockEvent(hud_cb::BlockEvent),
    BossEvent(Box<hud_cb::BossEvent>),
    ChangeDifficulty(hud_cb::ChangeDifficulty),
    ClearTitles(hud_cb::ClearTitles),
    DamageEvent(Box<hud_cb::DamageEvent>),
    DeclareRecipes(Box<containers_cb::DeclareRecipes>),
    MerchantOffers(Box<slot_cb::MerchantOffers>),
    RecipeBookAdd(Box<recipe_book_cb::RecipeBookAdd>),
    OpenSignEditor(screens_cb::OpenSignEditor),
    OpenBook(screens_cb::OpenBook),
    ShowDialog(Box<screens_cb::ShowDialog>),
    ClearDialog,
    ServerLinks(Box<screens_cb::ServerLinks>),
    SelectAdvancementsTab(screens_cb::SelectAdvancementsTab),
    UpdateAdvancements(Box<screens_cb::UpdateAdvancements>),
    RecipeBookRemove(recipe_book_cb::RecipeBookRemove),
    RecipeBookSettings(recipe_book_cb::RecipeBookSettings),
    PlaceGhostRecipe(Box<recipe_book_cb::PlaceGhostRecipe>),
    DeleteChat(hud_cb::DeleteChat),
    DisguisedChat(Box<hud_cb::DisguisedChat>),
    InitializeBorder(Box<hud_cb::InitializeBorder>),
    LevelEvent(hud_cb::LevelEvent),
    PongResponse(i64),
    PlayerChat(Box<hud_cb::PlayerChat>),
    PlayerCombatKill(hud_cb::PlayerCombatKill),
    PlayerRotation(hud_cb::PlayerRotation),
    ResetScore(Box<hud_cb::ResetScore>),
    ServerData(Box<hud_cb::ServerData>),
    ActionBar(hud_cb::SetActionBarText),
    BorderCenter(hud_cb::SetBorderCenter),
    BorderLerpSize(hud_cb::SetBorderLerpSize),
    BorderSize(hud_cb::SetBorderSize),
    BorderWarningDelay(hud_cb::SetBorderWarningDelay),
    BorderWarningDistance(hud_cb::SetBorderWarningDistance),
    Camera(i32),
    DisplayObjective(hud_cb::SetDisplayObjective),
    Objective(Box<hud_cb::SetObjective>),
    Team(Box<hud_cb::SetPlayerTeam>),
    Score(Box<hud_cb::SetScore>),
    Subtitle(hud_cb::SetSubtitleText),
    Title(hud_cb::SetTitleText),
    TitleTimes(hud_cb::SetTitlesAnimation),
    Sound(Box<hud_cb::Sound>),
    SoundEntity(Box<hud_cb::SoundEntity>),
    StopSound(hud_cb::StopSound),
    Statistics(hud_cb::Statistics),
    CommandCompletions(hud_cb::CommandCompletions),
    ChatSuggestions(hud_cb::ChatSuggestions),
    TabList(Box<hud_cb::TabList>),
    TakeItemEntity(hud_cb::TakeItemEntity),
    TickingState(hud_cb::TickingState),
    TickingStep(hud_cb::TickingStep),
    ContainerSetContent(Box<slot_cb::ContainerSetContent>),
    ContainerSetData(slot_cb::ContainerSetData),
    ContainerSetSlot(Box<slot_cb::ContainerSetSlot>),
    Cooldown(slot_cb::Cooldown),
    SetCursorItem(Box<slot_cb::SetCursorItem>),
    SetEntityData(meta_cb::SetEntityData),
    SetEquipment(slot_cb::SetEquipment),
    SetPlayerInventory(Box<slot_cb::SetPlayerInventory>),
    Commands(Box<play_cb::Commands>),
    ChunkBiomes(Box<ChunkBiomes>),
    UpdateTags(Vec<RegistryTags>),
    PluginMessage(play_cb::PluginMessage),
    CookieRequest(String),
    StoreCookie(play_cb::StoreCookie),
    ResourcePackPush(Box<play_cb::ResourcePackPush>),
    ResourcePackPop(play_cb::ResourcePackPop),
    Transfer(play_cb::Transfer),
    LevelParticles(Box<play_cb::LevelParticles>),
    Explosion(Box<play_cb::Explosion>),
    PlayerCombatEnter,
    PlayerCombatEnd(play_cb::PlayerCombatEnd),
    PlayerLookAt(play_cb::PlayerLookAt),
    TrackedWaypoint(Box<play_cb::TrackedWaypoint>),
    MapItemData(Box<play_cb::MapItemData>),
    /// The server wants a new configuration (only after `reply_from_caller`): the caller sends what
    /// it still has to, then `PlaySender::acknowledge_configuration`. The next event is
    /// `Reconfigured`.
    StartConfiguration,
    /// A configuration is over, also the first one of a `play_from_login` session.
    Reconfigured,
    /// A Ping the caller must answer with a Pong, in order with its other packets (only
    /// after `reply_from_caller`).
    Ping(i32),
    Other(i32),
}

struct ChatState {
    signer: Option<ChatSigner>,
    seen: SeenChat,
    commands: Option<Arc<play_cb::Commands>>,
}

#[derive(Clone)]
struct SharedChat(Arc<Mutex<ChatState>>);

impl SharedChat {
    fn new(state: ChatState) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    fn lock(&self) -> MutexGuard<'_, ChatState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Configuration {
    /// Right after the login: the client introduces itself first.
    First,
    Again,
}

pub struct PlaySession {
    session: ConfiguredSession,
    /// The configuration that runs before the next event.
    ahead: Option<Configuration>,
    positioned: bool,
    loaded: bool,
    chunk_rate: ChunkRate,
    /// Between two Bundle Delimiters: the events wait until the bundle is closed. A new
    /// configuration ends it as well.
    bundle_open: bool,
    bundled: VecDeque<PlayEvent>,
    /// Configuration-state links, handed to the game right after the Joined event.
    links_due: Option<screens_cb::ServerLinks>,
    /// The caller answers Ping and Confirm Teleportation itself, in step with the packets it
    /// sends from its game loop, like the vanilla client does on its main thread.
    caller_replies: bool,
    chat: SharedChat,
    recorder: Option<Recorder>,
}

fn now_ms() -> Result<i64> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::ChatSigning)?
        .as_millis();
    i64::try_from(ms).map_err(|_| Error::ChatSigning)
}

impl PlaySession {
    /// Makes the caller send Confirm Teleportation (after a Position event) and Pong (after a
    /// Ping event) itself. Servers that track the player with transactions (GrimAC) expect the
    /// teleport confirmation and the position echo between the Pongs that surround the
    /// teleport, which only holds when everything is answered in packet order.
    pub fn reply_from_caller(&mut self) {
        self.caller_replies = true;
    }

    pub fn configured(&self) -> &ConfiguredSession {
        &self.session
    }

    pub fn close(&self) {
        self.session.close();
    }

    pub fn sender(&self) -> PlaySender {
        PlaySender {
            writer: self.session.io.writer.clone(),
            codec: self.session.io.codec,
            chat: self.chat.clone(),
            tap: self.recorder.as_ref().map(Recorder::sink),
        }
    }

    pub fn record_to(&mut self, path: &std::path::Path) -> std::result::Result<(), RecordingError> {
        self.recorder = Some(Recorder::create_for(path, PROTOCOL, record::MAX_BYTES)?);
        Ok(())
    }

    pub fn send<P: Packet>(&mut self, packet: &P) -> Result<()> {
        self.sender().send(packet)
    }

    pub fn has_chat_signing(&self) -> bool {
        self.chat.lock().signer.is_some()
    }

    pub fn needs_certificate_refresh(&self, now_ms: i64) -> bool {
        self.session
            .chat_keys
            .as_ref()
            .is_some_and(|keys| keys.is_expired_at(now_ms))
    }

    /// Swaps the chat signing keys during play and announces the new chat
    /// session. Refreshed certificates come from
    /// `mako_auth::Auth::fetch_certificates`; convert them with
    /// `PlayerCertificates::to_chat_keys`.
    pub fn update_chat_keys(&mut self, keys: &ChatKeys) -> Result<()> {
        let mut chat = self.chat.lock();
        let signer = if keys.is_expired_at(now_ms()?) {
            None
        } else {
            let signer = keys.signer(self.session.profile.uuid)?;
            // While the server configures the client this is dropped; the Login after it repeats it.
            self.sender().send(&signer.session_update_packet())?;
            Some(signer)
        };
        chat.signer = signer;
        drop(chat);
        self.session.chat_keys = Some(keys.clone());
        Ok(())
    }

    pub fn send_chat(&mut self, message: &str) -> Result<()> {
        let mut chat = self.chat.lock();
        let io = &mut self.session.io;
        write_chat(&mut io.writer, &io.codec, &mut chat, message)
    }

    pub fn send_command(&mut self, command: &str) -> Result<()> {
        let mut chat = self.chat.lock();
        let io = &mut self.session.io;
        write_command(&mut io.writer, &io.codec, &mut chat, command)
    }

    pub fn send_command_signed(
        &mut self,
        command: &str,
        signed_args: &[(&str, &str)],
    ) -> Result<()> {
        let mut chat = self.chat.lock();
        let io = &mut self.session.io;
        write_command_signed(&mut io.writer, &io.codec, &mut chat, command, signed_args)
    }

    /// The next thing the server says. The packets of a bundle come once all of them are there:
    /// the real client answers a ping in an open bundle only when it is closed (`bundles` in
    /// `scenarios/1.21.11-network`).
    pub fn next_event(&mut self, options: &ConnectOptions) -> Result<PlayEvent> {
        loop {
            if !self.bundle_open
                && let Some(event) = self.bundled.pop_front()
            {
                return Ok(event);
            }
            let event = self.read_event(options)?;
            if matches!(event, PlayEvent::Other(play_cb::BundleDelimiter::ID)) {
                self.bundle_open = !self.bundle_open;
            } else if !self.bundle_open && self.bundled.is_empty() {
                return Ok(event);
            } else if self.bundled.len() >= MAX_BUNDLE {
                return Err(Error::TooManyEntries {
                    len: self.bundled.len() + 1,
                    max: MAX_BUNDLE,
                });
            } else {
                self.bundled.push_back(event);
            }
        }
    }

    fn read_event(&mut self, options: &ConnectOptions) -> Result<PlayEvent> {
        if let Some(links) = self.links_due.take() {
            return Ok(PlayEvent::ServerLinks(Box::new(links)));
        }
        if let Some(configuration) = self.ahead.take() {
            let stream = &self.session.io.stream;
            stream.set_read_timeout(Some(READ_TIMEOUT))?;
            match configuration {
                Configuration::First => configure(&mut self.session, options)?,
                Configuration::Again => configuration_loop(&mut self.session, options)?,
            }
            let stream = &self.session.io.stream;
            stream.set_read_timeout(Some(PLAY_READ_TIMEOUT))?;
            return Ok(PlayEvent::Reconfigured);
        }
        let io = &mut self.session.io;
        let payload = io.codec.read_frame(&mut io.reader)?;
        let tap = self.recorder.as_ref().map(Recorder::sink);
        let tap = tap.as_ref();
        if let Some(sink) = tap {
            record::incoming(sink, &payload);
        }
        let packet = play_cb::decode(&payload)?;
        Ok(match packet {
            PlayPacket::Login(login) => {
                self.links_due = self.session.server_links.take();
                let mut chat = self.chat.lock();
                chat.seen.join(login.enforces_secure_chat);
                if let Some(signer) = &chat.signer
                    && !signer.is_expired_at(now_ms()?)
                {
                    send_tapped(
                        tap,
                        &mut io.writer,
                        &io.codec,
                        &signer.session_update_packet(),
                    )?;
                }
                PlayEvent::Joined(login)
            }
            PlayPacket::SyncPosition(sync) => {
                if !self.caller_replies {
                    send_tapped(
                        tap,
                        &mut io.writer,
                        &io.codec,
                        &play_sb::ConfirmTeleport {
                            teleport_id: sync.teleport_id,
                        },
                    )?;
                }
                self.positioned = true;
                PlayEvent::Position(sync)
            }
            PlayPacket::KeepAlive(k) => {
                send_tapped(
                    tap,
                    &mut io.writer,
                    &io.codec,
                    &play_sb::KeepAlive { id: k.id },
                )?;
                PlayEvent::Other(play_cb::KeepAlive::ID)
            }
            PlayPacket::Ping(p) if self.caller_replies => PlayEvent::Ping(p.id),
            PlayPacket::Ping(p) => {
                send_tapped(tap, &mut io.writer, &io.codec, &play_sb::Pong { id: p.id })?;
                PlayEvent::Other(play_cb::Ping::ID)
            }
            PlayPacket::Disconnect(d) => return Err(Error::Kicked(d.reason.plain_text())),
            PlayPacket::SystemChat(chat) => PlayEvent::Chat {
                text: chat.content.plain_text(),
                content: chat.content,
                action_bar: chat.action_bar,
            },
            PlayPacket::ChunkBatchFinished(batch) => {
                let chunks_per_tick = self.chunk_rate.finish_batch(batch.size, Instant::now());
                send_tapped(
                    tap,
                    &mut io.writer,
                    &io.codec,
                    &play_sb::ChunkBatchReceived { chunks_per_tick },
                )?;
                // A caller that answers for itself sends Player Loaded when its loading screen
                // closes (the real client does that after every Join Game and Respawn).
                if self.positioned && !self.loaded && !self.caller_replies {
                    send_tapped(tap, &mut io.writer, &io.codec, &play_sb::PlayerLoaded)?;
                    self.loaded = true;
                }
                PlayEvent::ChunkBatch(batch.size)
            }
            PlayPacket::StartConfiguration => {
                self.ahead = Some(Configuration::Again);
                self.positioned = false;
                self.loaded = false;
                // A second Login alone keeps the rate (`rejoin_chunks`).
                self.chunk_rate = ChunkRate::new(Instant::now());
                self.bundle_open = false;
                // What was seen and not said yet goes out first (`seen_reconfigure`).
                let ack = {
                    let mut chat = self.chat.lock();
                    chat.seen.leave();
                    chat.seen.tracker.flush_ack()
                };
                if let Some(ack) = ack {
                    send_tapped(tap, &mut io.writer, &io.codec, &ack)?;
                }
                if !self.caller_replies {
                    self.sender().acknowledge_configuration()?;
                    return self.next_event(options);
                }
                PlayEvent::StartConfiguration
            }
            PlayPacket::ChunkData(chunk) => PlayEvent::Chunk(chunk),
            PlayPacket::UnloadChunk(unload) => PlayEvent::Unload(unload),
            PlayPacket::BlockEntityData(be) => PlayEvent::BlockEntity(be),
            PlayPacket::BlockUpdate(u) => PlayEvent::BlockUpdate(u),
            PlayPacket::GameEvent(e) => PlayEvent::GameEvent(e),
            PlayPacket::PlayerAbilities(a) => PlayEvent::Abilities(a),
            PlayPacket::Respawn(r) => PlayEvent::Respawn(r),
            PlayPacket::SectionBlocksUpdate(u) => PlayEvent::SectionBlocksUpdate(u),
            PlayPacket::SetChunkCacheCenter(c) => PlayEvent::ChunkCenter {
                x: c.chunk_x,
                z: c.chunk_z,
            },
            PlayPacket::SetChunkCacheRadius(r) => PlayEvent::ViewDistance(r.view_distance),
            PlayPacket::SetDefaultSpawnPosition(p) => PlayEvent::SpawnPosition(p),
            PlayPacket::SetExperience(e) => PlayEvent::Experience(e),
            PlayPacket::SetHealth(h) => PlayEvent::Health(h),
            PlayPacket::SetHeldSlot(s) => PlayEvent::HeldSlot(s.slot),
            PlayPacket::SetSimulationDistance(d) => PlayEvent::SimulationDistance(d.distance),
            PlayPacket::UpdateLight(l) => PlayEvent::LightUpdate(l),
            PlayPacket::UpdateTime(t) => PlayEvent::Time(t),
            PlayPacket::SpawnEntity(s) => PlayEvent::SpawnEntity(s),
            PlayPacket::RemoveEntities(r) => PlayEvent::RemoveEntities(r),
            PlayPacket::MoveEntityPos(m) => PlayEvent::MoveEntityPos(m),
            PlayPacket::MoveEntityPosRot(m) => PlayEvent::MoveEntityPosRot(m),
            PlayPacket::MoveEntityRot(m) => PlayEvent::MoveEntityRot(m),
            PlayPacket::RotateHead(h) => PlayEvent::RotateHead(h),
            PlayPacket::SyncEntityPosition(p) => PlayEvent::SyncEntityPosition(p),
            PlayPacket::TeleportEntity(t) => PlayEvent::TeleportEntity(t),
            PlayPacket::SetEntityMotion(m) => PlayEvent::EntityMotion(m),
            PlayPacket::ProjectilePower(p) => PlayEvent::ProjectilePower(p),
            PlayPacket::EntityEvent(e) => PlayEvent::EntityEvent(e),
            PlayPacket::HurtAnimation(h) => PlayEvent::HurtAnimation(h),
            PlayPacket::SetPassengers(p) => PlayEvent::Passengers(p),
            PlayPacket::UpdateAttributes(a) => PlayEvent::Attributes(a),
            PlayPacket::UpdateMobEffect(e) => PlayEvent::MobEffect(e),
            PlayPacket::RemoveMobEffect(e) => PlayEvent::RemoveMobEffect(e),
            PlayPacket::PlayerInfoUpdate(p) => {
                self.chat.lock().seen.players(&p);
                PlayEvent::PlayerInfoUpdate(p)
            }
            PlayPacket::PlayerInfoRemove(p) => {
                self.chat.lock().seen.players_gone(&p);
                PlayEvent::PlayerInfoRemove(p)
            }
            PlayPacket::OpenScreen(s) => PlayEvent::OpenScreen(s),
            PlayPacket::OpenHorseScreen(s) => PlayEvent::OpenHorseScreen(s),
            PlayPacket::CloseContainer(c) => PlayEvent::CloseContainer(c),
            PlayPacket::AcknowledgeBlockChange(a) => PlayEvent::AcknowledgeBlockChange(a.sequence),
            PlayPacket::AttachEntity(a) => PlayEvent::AttachEntity(a),
            PlayPacket::VehicleMove(m) => PlayEvent::VehicleMove(m),
            PlayPacket::MoveMinecart(m) => PlayEvent::MoveMinecart(m),
            PlayPacket::Animate(a) => PlayEvent::Animate(a),
            PlayPacket::BlockDestruction(b) => PlayEvent::BlockDestruction(b),
            PlayPacket::BlockEvent(b) => PlayEvent::BlockEvent(b),
            PlayPacket::BossEvent(b) => PlayEvent::BossEvent(b),
            PlayPacket::ChangeDifficulty(d) => PlayEvent::ChangeDifficulty(d),
            PlayPacket::ClearTitles(c) => PlayEvent::ClearTitles(c),
            PlayPacket::DamageEvent(d) => PlayEvent::DamageEvent(d),
            PlayPacket::DeclareRecipes(r) => PlayEvent::DeclareRecipes(r),
            PlayPacket::MerchantOffers(o) => PlayEvent::MerchantOffers(o),
            PlayPacket::RecipeBookAdd(r) => PlayEvent::RecipeBookAdd(r),
            PlayPacket::OpenSignEditor(p) => PlayEvent::OpenSignEditor(p),
            PlayPacket::OpenBook(p) => PlayEvent::OpenBook(p),
            PlayPacket::ShowDialog(p) => PlayEvent::ShowDialog(p),
            PlayPacket::ClearDialog => PlayEvent::ClearDialog,
            PlayPacket::ServerLinks(p) => PlayEvent::ServerLinks(p),
            PlayPacket::SelectAdvancementsTab(p) => PlayEvent::SelectAdvancementsTab(p),
            PlayPacket::UpdateAdvancements(p) => PlayEvent::UpdateAdvancements(p),
            PlayPacket::RecipeBookRemove(r) => PlayEvent::RecipeBookRemove(r),
            PlayPacket::RecipeBookSettings(r) => PlayEvent::RecipeBookSettings(r),
            PlayPacket::PlaceGhostRecipe(r) => PlayEvent::PlaceGhostRecipe(r),
            PlayPacket::DeleteChat(mut d) => {
                self.chat.lock().seen.delete(&mut d)?;
                PlayEvent::DeleteChat(d)
            }
            PlayPacket::DisguisedChat(d) => PlayEvent::DisguisedChat(d),
            PlayPacket::InitializeBorder(b) => PlayEvent::InitializeBorder(b),
            PlayPacket::LevelEvent(e) => PlayEvent::LevelEvent(e),
            PlayPacket::PongResponse(p) => PlayEvent::PongResponse(p.payload),
            PlayPacket::PlayerChat(c) => {
                let mut chat = self.chat.lock();
                chat.seen.message(&c)?;
                if let Some(ack) = chat.seen.tracker.take_ack() {
                    send_tapped(tap, &mut io.writer, &io.codec, &ack)?;
                }
                PlayEvent::PlayerChat(c)
            }
            PlayPacket::PlayerCombatKill(k) => PlayEvent::PlayerCombatKill(k),
            PlayPacket::PlayerRotation(r) => PlayEvent::PlayerRotation(r),
            PlayPacket::ResetScore(r) => PlayEvent::ResetScore(r),
            PlayPacket::ServerData(d) => PlayEvent::ServerData(d),
            PlayPacket::SetActionBarText(t) => PlayEvent::ActionBar(t),
            PlayPacket::SetBorderCenter(c) => PlayEvent::BorderCenter(c),
            PlayPacket::SetBorderLerpSize(s) => PlayEvent::BorderLerpSize(s),
            PlayPacket::SetBorderSize(s) => PlayEvent::BorderSize(s),
            PlayPacket::SetBorderWarningDelay(w) => PlayEvent::BorderWarningDelay(w),
            PlayPacket::SetBorderWarningDistance(w) => PlayEvent::BorderWarningDistance(w),
            PlayPacket::SetCamera(c) => PlayEvent::Camera(c.camera_id),
            PlayPacket::SetDisplayObjective(d) => PlayEvent::DisplayObjective(d),
            PlayPacket::SetObjective(o) => PlayEvent::Objective(o),
            PlayPacket::SetPlayerTeam(t) => PlayEvent::Team(t),
            PlayPacket::SetScore(s) => PlayEvent::Score(s),
            PlayPacket::SetSubtitleText(t) => PlayEvent::Subtitle(t),
            PlayPacket::SetTitleText(t) => PlayEvent::Title(t),
            PlayPacket::SetTitlesAnimation(t) => PlayEvent::TitleTimes(t),
            PlayPacket::Sound(s) => PlayEvent::Sound(s),
            PlayPacket::SoundEntity(s) => PlayEvent::SoundEntity(s),
            PlayPacket::StopSound(s) => PlayEvent::StopSound(s),
            PlayPacket::Statistics(s) => PlayEvent::Statistics(s),
            PlayPacket::CommandCompletions(c) => PlayEvent::CommandCompletions(c),
            PlayPacket::ChatSuggestions(c) => PlayEvent::ChatSuggestions(c),
            PlayPacket::TabList(t) => PlayEvent::TabList(t),
            PlayPacket::TakeItemEntity(t) => PlayEvent::TakeItemEntity(t),
            PlayPacket::TickingState(t) => PlayEvent::TickingState(t),
            PlayPacket::TickingStep(t) => PlayEvent::TickingStep(t),
            PlayPacket::ContainerSetContent(c) => PlayEvent::ContainerSetContent(c),
            PlayPacket::ContainerSetData(d) => PlayEvent::ContainerSetData(d),
            PlayPacket::ContainerSetSlot(s) => PlayEvent::ContainerSetSlot(s),
            PlayPacket::Cooldown(c) => PlayEvent::Cooldown(c),
            PlayPacket::SetCursorItem(c) => PlayEvent::SetCursorItem(c),
            PlayPacket::SetEntityData(d) => PlayEvent::SetEntityData(d),
            PlayPacket::SetEquipment(e) => PlayEvent::SetEquipment(e),
            PlayPacket::SetPlayerInventory(i) => PlayEvent::SetPlayerInventory(i),
            PlayPacket::Commands(c) => {
                self.chat.lock().commands = Some(Arc::new((*c).clone()));
                PlayEvent::Commands(c)
            }
            PlayPacket::ChunkBiomes(b) => PlayEvent::ChunkBiomes(b),
            PlayPacket::UpdateTags(t) => PlayEvent::UpdateTags(t.0.registries),
            PlayPacket::CookieRequest(request) => {
                send_tapped(
                    tap,
                    &mut io.writer,
                    &io.codec,
                    &play_sb::CookieResponse(options.cookies.answer(request.0.clone())),
                )?;
                PlayEvent::CookieRequest(request.0.key)
            }
            PlayPacket::StoreCookie(c) => {
                options.cookies.store(c.0.key.clone(), c.0.value.clone());
                PlayEvent::StoreCookie(c)
            }
            PlayPacket::ResourcePackPush(p) => PlayEvent::ResourcePackPush(p),
            PlayPacket::ResourcePackPop(p) => PlayEvent::ResourcePackPop(p),
            PlayPacket::Transfer(t) => PlayEvent::Transfer(t),
            PlayPacket::PluginMessage(m) => PlayEvent::PluginMessage(m),
            PlayPacket::LevelParticles(p) => PlayEvent::LevelParticles(p),
            PlayPacket::Explosion(e) => PlayEvent::Explosion(e),
            PlayPacket::PlayerCombatEnter => PlayEvent::PlayerCombatEnter,
            PlayPacket::PlayerCombatEnd(e) => PlayEvent::PlayerCombatEnd(e),
            PlayPacket::PlayerLookAt(l) => PlayEvent::PlayerLookAt(l),
            PlayPacket::TrackedWaypoint(w) => PlayEvent::TrackedWaypoint(w),
            PlayPacket::MapItemData(m) => PlayEvent::MapItemData(m),
            PlayPacket::ChunkBatchStart => {
                self.chunk_rate.start_batch(Instant::now());
                PlayEvent::Other(play_cb::ChunkBatchStart::ID)
            }
            PlayPacket::BundleDelimiter => PlayEvent::Other(play_cb::BundleDelimiter::ID),
            // Decoded and validated, but nothing in the client acts on them yet.
            PlayPacket::DebugBlockValue(_) => PlayEvent::Other(0x1a),
            PlayPacket::DebugChunkValue(_) => PlayEvent::Other(0x1b),
            PlayPacket::DebugEntityValue(_) => PlayEvent::Other(0x1c),
            PlayPacket::DebugEvent(_) => PlayEvent::Other(0x1d),
            PlayPacket::DebugSample(_) => PlayEvent::Other(0x1e),
            PlayPacket::GameTestHighlightPos(_) => PlayEvent::Other(0x27),
            PlayPacket::TagQuery(_) => PlayEvent::Other(0x79),
            PlayPacket::TestInstanceBlockStatus(_) => PlayEvent::Other(0x7c),
            PlayPacket::CustomReportDetails(_) => PlayEvent::Other(0x86),
            PlayPacket::Other(id) => PlayEvent::Other(id),
        })
    }
}

impl std::fmt::Debug for ConfiguredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfiguredSession")
            .field("profile", &self.profile)
            .field("registries", &self.registries.len())
            .field("tags", &self.tags.len())
            .finish_non_exhaustive()
    }
}

pub fn connect(
    host: &str,
    port: u16,
    username: &str,
    uuid: u128,
    join: Option<SessionJoin<'_>>,
    options: &ConnectOptions,
) -> Result<ConfiguredSession> {
    let mut session = log_in(host, port, username, uuid, join, options)?;
    configure(&mut session, options)?;
    Ok(session)
}

/// Connects and logs in; the server waits in configuration state afterwards.
pub fn log_in(
    host: &str,
    port: u16,
    username: &str,
    uuid: u128,
    join: Option<SessionJoin<'_>>,
    options: &ConnectOptions,
) -> Result<ConfiguredSession> {
    let stream = status::connect(host, port, CONNECT_TIMEOUT)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;

    let mut reader = CipherReader::new(BufReader::new(stream.try_clone()?));
    let mut writer = CipherWriter::new(stream.try_clone()?);
    let mut codec = FrameCodec::new();

    let handshake = Handshake {
        protocol_version: PROTOCOL,
        server_address: options.announced.as_deref().unwrap_or(host).to_owned(),
        server_port: port,
        next_state: NextState::Login,
    };
    if options.transferred {
        status::send(&mut writer, &codec, &TransferHandshake(handshake))?;
    } else {
        status::send(&mut writer, &codec, &handshake)?;
    }
    status::send(
        &mut writer,
        &codec,
        &LoginStart {
            name: username.to_owned(),
            uuid,
        },
    )?;

    let success = login(&mut reader, &mut writer, &mut codec, join, options)?;
    status::send(&mut writer, &codec, &LoginAcknowledged)?;

    let profile = GameProfile {
        uuid: success.uuid,
        name: success.name,
        properties: success.properties,
    };
    let shutdown = stream.try_clone()?;
    Ok(ConfiguredSession {
        profile,
        registries: Vec::new(),
        tags: Vec::new(),
        feature_flags: Vec::new(),
        server_brand: None,
        server_known_packs: Vec::new(),
        server_links: None,
        chat_keys: options.chat_keys.clone(),
        io: SessionIo {
            reader,
            writer: SharedWriter::new(writer, shutdown),
            codec,
            stream,
        },
    })
}

fn login(
    reader: &mut Reader,
    writer: &mut Writer,
    codec: &mut FrameCodec,
    join: Option<SessionJoin<'_>>,
    options: &ConnectOptions,
) -> Result<LoginSuccess> {
    for _ in 0..MAX_LOGIN_PACKETS {
        let payload = codec.read_frame(reader)?;
        match packet_id(&payload)? {
            LoginDisconnect::ID => {
                return Err(Error::LoginDisconnected(
                    LoginDisconnect::decode(&payload)?.reason,
                ));
            }
            EncryptionRequest::ID => {
                let request = EncryptionRequest::decode(&payload)?;
                if reader.is_encrypted() {
                    return Err(Error::EncryptionRepeated);
                }
                let join = if request.should_authenticate {
                    Some(join.ok_or(Error::EncryptionRequired)?)
                } else {
                    None
                };
                start_encryption(
                    &request.server_id,
                    &request.public_key,
                    &request.verify_token,
                    join,
                    reader,
                    writer,
                    codec,
                )?;
            }
            SetCompression::ID => {
                codec.set_compression(SetCompression::decode(&payload)?.threshold);
            }
            LoginPluginRequest::ID => {
                let request = LoginPluginRequest::decode(&payload)?;
                status::send(
                    writer,
                    codec,
                    &LoginPluginResponse {
                        message_id: request.message_id,
                        data: None,
                    },
                )?;
            }
            <CookieRequest as Packet>::ID => {
                let request = CookieRequest::decode(&payload)?;
                status::send(writer, codec, &options.cookies.answer(request))?;
            }
            LoginSuccess::ID => return LoginSuccess::decode(&payload),
            other => {
                return Err(Error::UnexpectedPacket {
                    expected: LoginSuccess::ID,
                    got: other,
                });
            }
        }
    }
    Err(Error::LoginTooLong)
}

fn brand_message(brand: &str) -> Result<serverbound::PluginMessage> {
    let mut data = Vec::new();
    write_string(&mut data, brand, MAX_BRAND_CHARS)?;
    Ok(serverbound::PluginMessage {
        channel: BRAND_CHANNEL.into(),
        data,
    })
}

fn configure(session: &mut ConfiguredSession, options: &ConnectOptions) -> Result<()> {
    let io = &mut session.io;
    status::send(&mut io.writer, &io.codec, &brand_message(&options.brand)?)?;
    status::send(&mut io.writer, &io.codec, &options.client_information)?;
    configuration_loop(session, options)
}

fn tell(handler: Option<&dyn ConfigHandler>, request: ConfigRequest) {
    if let Some(handler) = handler {
        handler.request(request);
    }
}

fn configuration_loop(session: &mut ConfiguredSession, options: &ConnectOptions) -> Result<()> {
    let started = Instant::now();
    let io = &mut session.io;
    let handler = options.requests.0.as_deref();
    let mut registries: Vec<Registry> = Vec::new();
    for _ in 0..MAX_CONFIGURATION_PACKETS {
        if started.elapsed() > CONFIGURATION_DEADLINE {
            return Err(Error::ConfigurationTooLong);
        }
        let payload = io.codec.read_frame(&mut io.reader)?;
        match clientbound::decode(&payload)? {
            ConfigPacket::FinishConfiguration => {
                // A registry the server does not send again stays as it was
                // (`reconfigure_new_packs`).
                for registry in registries {
                    match session.registries.iter_mut().find(|r| r.id == registry.id) {
                        Some(old) => *old = registry,
                        None => session.registries.push(registry),
                    }
                }
                io.writer.switch(
                    &io.codec,
                    &serverbound::AcknowledgeFinishConfiguration,
                    false,
                )?;
                options.known_data.fill(&mut session.registries);
                return Ok(());
            }
            ConfigPacket::Disconnect(d) => {
                return Err(Error::LoginDisconnected(d.reason.plain_text()));
            }
            ConfigPacket::Transfer(t) => {
                return Err(Error::Transferred {
                    host: t.host,
                    port: t.port,
                });
            }
            ConfigPacket::CodeOfConduct(c) => {
                if options.accept_code_of_conduct {
                    status::send(&mut io.writer, &io.codec, &serverbound::AcceptCodeOfConduct)?;
                } else if let Some(handler) = handler {
                    handler.request(ConfigRequest::CodeOfConduct(c.text));
                } else {
                    return Err(Error::CodeOfConductRequired(c.text));
                }
            }
            ConfigPacket::KeepAlive(k) => {
                status::send(
                    &mut io.writer,
                    &io.codec,
                    &serverbound::KeepAlive { id: k.id },
                )?;
            }
            ConfigPacket::Ping(p) => {
                status::send(&mut io.writer, &io.codec, &serverbound::Pong { id: p.id })?;
            }
            ConfigPacket::CookieRequest(c) => {
                status::send(
                    &mut io.writer,
                    &io.codec,
                    &serverbound::CookieResponse(options.cookies.answer(c.0)),
                )?;
            }
            ConfigPacket::PluginMessage(m) => {
                if m.channel == BRAND_CHANNEL {
                    let mut data = m.data.as_slice();
                    session.server_brand = read_string(&mut data, MAX_BRAND_CHARS).ok();
                }
            }
            ConfigPacket::ServerLinks(links) => session.server_links = Some(*links),
            ConfigPacket::KnownPacks(k) => {
                status::send(
                    &mut io.writer,
                    &io.codec,
                    &serverbound::KnownPacks {
                        packs: options.known_data.answer(&k.packs),
                    },
                )?;
                session.server_known_packs = k.packs;
            }
            ConfigPacket::RegistryData(r) => {
                if registries.len() >= MAX_REGISTRIES {
                    return Err(Error::TooManyEntries {
                        len: registries.len() + 1,
                        max: MAX_REGISTRIES,
                    });
                }
                registries.push(r.registry);
            }
            ConfigPacket::UpdateTags(t) => session.tags = t.registries,
            ConfigPacket::FeatureFlags(f) => session.feature_flags = f.features,
            ConfigPacket::AddResourcePack(p) => match handler {
                Some(handler) => handler.request(ConfigRequest::PushPack(p)),
                None => {
                    status::send(
                        &mut io.writer,
                        &io.codec,
                        &serverbound::ResourcePackResponse {
                            uuid: p.uuid,
                            result: RESOURCE_PACK_DECLINED,
                        },
                    )?;
                }
            },
            ConfigPacket::RemoveResourcePack(p) => tell(handler, ConfigRequest::PopPack(p.uuid)),
            ConfigPacket::ShowDialog(dialog) => tell(handler, ConfigRequest::ShowDialog(dialog)),
            ConfigPacket::ClearDialog => tell(handler, ConfigRequest::ClearDialog),
            ConfigPacket::ResetChat => tell(handler, ConfigRequest::ResetChat),
            ConfigPacket::StoreCookie(c) => options.cookies.store(c.key, c.value),
            ConfigPacket::Ignored(_) => {}
        }
    }
    Err(Error::ConfigurationTooLong)
}

/// The light of a dimension type as the server sent it (`dimension_light`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DimensionLightData {
    pub name: String,
    pub ambient: Option<f32>,
    pub sky_factor: Option<f32>,
    pub sky_color: Option<[f32; 3]>,
    /// Whether the timeline of the day runs there.
    pub day_cycle: Option<bool>,
    pub end_sky: Option<bool>,
}

/// A colour written as `#rrggbb` or as a number.
fn nbt_color(tag: &super::nbt::Nbt) -> Option<[f32; 3]> {
    let rgb = match tag.as_str() {
        Some(text) => {
            let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
            u32::from_str_radix(digits, 16).ok()?
        }
        None => tag.as_f64()? as i64 as u32,
    };
    Some([16, 8, 0].map(|shift| ((rgb >> shift) & 0xFF) as f32 / 255.0))
}

/// Whether a dimension type's `timelines` (a tag, a timeline or a list of them) has the day.
fn runs_the_day(tag: &super::nbt::Nbt) -> bool {
    match tag {
        super::nbt::Nbt::String(name) => {
            matches!(name.as_str(), "#minecraft:in_overworld" | "minecraft:day")
        }
        super::nbt::Nbt::List(names) => names
            .iter()
            .any(|name| name.as_str() == Some("minecraft:day")),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use super::super::chat_sign::{
        DEFAULT_ACK_THRESHOLD, LastSeenTracker, compute_last_seen_checksum,
    };
    use super::super::configuration::clientbound as cb;
    use super::super::configuration::{RegistryEntry, TagSet};
    use super::super::entities::clientbound::{ACTION_ADD_PLAYER, ACTION_INITIALIZE_CHAT};
    use super::super::hud::{FilterMask, SIGNATURE_LEN};
    use super::super::nbt::Nbt;
    use super::*;
    use crate::crypto;

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_dimension_whose_top_would_overflow_is_refused() {
        let range = |min_y, height| {
            height_range(&Nbt::Compound(vec![
                ("min_y".into(), Nbt::Int(min_y)),
                ("height".into(), Nbt::Int(height)),
            ]))
        };
        assert_eq!(range(-64, 384), Some((-64, 384)));
        assert_eq!(range(-2032, 4064), Some((-2032, 4064)));
        assert_eq!(range(i32::MAX - 15, 256), None);
        assert_eq!(range(i32::MIN, 256), None);
        assert_eq!(range(0, 0), None);
    }

    #[test]
    fn colours_and_timelines_of_a_dimension_type_are_read() {
        let text = |value: &str| Nbt::String(value.into());
        assert_eq!(nbt_color(&text("#ff8000")), Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(nbt_color(&Nbt::Int(-1)), Some([1.0; 3]));
        assert_eq!(nbt_color(&text("#ff80")), None);
        assert_eq!(nbt_color(&text("#\u{e9}\u{e9}\u{e9}")), None);
        assert!(runs_the_day(&text("#minecraft:in_overworld")));
        assert!(runs_the_day(&Nbt::List(vec![text("minecraft:day")])));
        assert!(!runs_the_day(&text("#minecraft:in_nether")));
        assert!(!runs_the_day(&Nbt::Int(3)));
    }

    const UUID: u128 = 0x1111_1111_2222_3333_4444_5555_5555_5555;

    struct ServerSide {
        stream: CipherWriter<TcpStream>,
        reader: CipherReader<BufReader<TcpStream>>,
        codec: FrameCodec,
    }

    impl ServerSide {
        fn accept(listener: &TcpListener) -> Self {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            let reader = CipherReader::new(BufReader::new(stream.try_clone().unwrap()));
            Self {
                stream: CipherWriter::new(stream),
                reader,
                codec: FrameCodec::new(),
            }
        }

        fn read(&mut self) -> Vec<u8> {
            self.codec.read_frame(&mut self.reader).unwrap()
        }

        fn send<P: Packet>(&mut self, packet: &P) {
            self.codec
                .write_frame(&mut self.stream, &packet.encode().unwrap())
                .unwrap();
        }

        fn handshake_and_start(&mut self) {
            let handshake = Handshake::decode(&self.read()).unwrap();
            assert_eq!(handshake.protocol_version, 774);
            assert_eq!(handshake.next_state, NextState::Login);
            assert_eq!(handshake.server_address, "127.0.0.1");
            let start = LoginStart::decode(&self.read()).unwrap();
            assert_eq!(start.name, "Tester");
            assert_eq!(start.uuid, UUID);
        }

        fn success(&mut self) {
            self.send(&LoginSuccess {
                uuid: UUID,
                name: "Tester".into(),
                properties: vec![ProfileProperty {
                    name: "textures".into(),
                    value: "v".into(),
                    signature: Some("s".into()),
                }],
            });
        }

        fn expect_login_acknowledged(&mut self) {
            LoginAcknowledged::decode(&self.read()).unwrap();
        }

        fn expect_brand_and_information(&mut self) {
            let brand = serverbound::PluginMessage::decode(&self.read()).unwrap();
            assert_eq!(brand.channel, "minecraft:brand");
            // The real 1.21.11 client sends the string "vanilla" (Grim's profile on a real Paper server
            // shows `Client Brand: vanilla`).
            assert_eq!(brand.data, [7, b'v', b'a', b'n', b'i', b'l', b'l', b'a']);
            let info = ClientInformation::decode(&self.read()).unwrap();
            assert_eq!(info, ClientInformation::default());
        }

        fn finish(&mut self) {
            self.send(&cb::FinishConfiguration);
            serverbound::AcknowledgeFinishConfiguration::decode(&self.read()).unwrap();
        }
    }

    fn listener() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    fn connect_local(port: u16) -> Result<ConfiguredSession> {
        connect(
            "127.0.0.1",
            port,
            "Tester",
            UUID,
            None,
            &ConnectOptions::default(),
        )
    }

    fn dimension_registry() -> Registry {
        Registry {
            id: "minecraft:dimension_type".into(),
            entries: vec![RegistryEntry {
                id: "minecraft:overworld".into(),
                data: Some(Nbt::Compound(vec![
                    ("min_y".into(), Nbt::Int(-64)),
                    ("height".into(), Nbt::Int(384)),
                ])),
            }],
        }
    }

    #[test]
    fn a_new_configuration_ends_an_open_bundle() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        let line = |text: &str| pcb::SystemChat {
            content: Nbt::String(text.into()),
            action_bar: false,
        };
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&pcb::BundleDelimiter);
            s.send(&line("in the bundle"));
            s.send(&pcb::StartConfiguration);
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
            s.finish();
            s.send(&line("after it"));
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        let mut seen = Vec::new();
        while let Ok(event) = play.next_event(&options) {
            seen.push(match event {
                PlayEvent::Chat { text, .. } => text,
                PlayEvent::Reconfigured => "configured".into(),
                other => panic!("{other:?}"),
            });
        }
        assert_eq!(seen, ["in the bundle", "configured", "after it"]);
        server.join().unwrap();
    }

    /// `bundles` in `scenarios/1.21.11-network`.
    #[test]
    fn the_packets_of_a_bundle_come_when_it_is_closed() {
        use super::super::play::clientbound as pcb;
        let (more, wait) = std::sync::mpsc::channel::<()>();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&pcb::BundleDelimiter);
            s.send(&pcb::Ping { id: 1 });
            s.send(&pcb::Ping { id: 2 });
            wait.recv().unwrap();
            s.send(&pcb::BundleDelimiter);
            s.send(&pcb::BundleDelimiter);
            s.send(&pcb::BundleDelimiter);
            s.send(&pcb::Ping { id: 3 });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        play.reply_from_caller();
        let (events, arrived) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            while let Ok(event) = play.next_event(&options) {
                events.send(event).unwrap();
            }
        });
        assert!(arrived.recv_timeout(Duration::from_millis(200)).is_err());
        more.send(()).unwrap();
        for id in 1..=3 {
            assert_eq!(arrived.recv_timeout(WAIT).unwrap(), PlayEvent::Ping(id));
        }
        reader.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn offline_login_and_configuration_in_order() {
        let (listener, port) = listener();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.send(&SetCompression { threshold: 64 });
            s.codec.set_compression(64);
            s.send(&LoginPluginRequest {
                message_id: 5,
                channel: "x:y".into(),
                data: vec![1],
            });
            let reply = LoginPluginResponse::decode(&s.read()).unwrap();
            assert_eq!(reply.message_id, 5);
            assert_eq!(reply.data, None);
            s.send(&CookieRequest { key: "a:b".into() });
            let cookie = CookieResponse::decode(&s.read()).unwrap();
            assert_eq!(cookie.key, "a:b");
            assert_eq!(cookie.value, None);
            s.success();
            s.expect_login_acknowledged();
            s.expect_brand_and_information();

            s.send(&cb::PluginMessage {
                channel: "minecraft:brand".into(),
                data: vec![7, b'v', b'a', b'n', b'i', b'l', b'l', b'a'],
            });
            s.send(&cb::FeatureFlags {
                features: vec!["minecraft:vanilla".into()],
            });
            s.send(&cb::KnownPacks {
                packs: vec![KnownPack {
                    namespace: "minecraft".into(),
                    id: "core".into(),
                    version: "1.21.11".into(),
                }],
            });
            assert_eq!(
                serverbound::KnownPacks::decode(&s.read()).unwrap().packs,
                Vec::new()
            );
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.send(&cb::UpdateTags {
                registries: vec![RegistryTags {
                    registry: "minecraft:block".into(),
                    tags: vec![TagSet {
                        name: "minecraft:logs".into(),
                        entries: vec![1, 2, 3],
                    }],
                }],
            });
            s.send(&cb::Ping { id: 42 });
            assert_eq!(serverbound::Pong::decode(&s.read()).unwrap().id, 42);
            s.send(&cb::KeepAlive { id: 99 });
            assert_eq!(serverbound::KeepAlive::decode(&s.read()).unwrap().id, 99);
            s.send(&cb::CookieRequest(CookieRequest { key: "c:d".into() }));
            let cookie = serverbound::CookieResponse::decode(&s.read()).unwrap();
            assert_eq!(cookie.0.key, "c:d");
            s.send(&cb::AddResourcePack {
                uuid: 8,
                url: "https://example.org/p.zip".into(),
                hash: "0".repeat(40),
                forced: false,
                prompt: None,
            });
            let pack = serverbound::ResourcePackResponse::decode(&s.read()).unwrap();
            assert_eq!((pack.uuid, pack.result), (8, 1));
            s.send(&cb::ResetChat);
            s.send(&cb::ClearDialog);
            s.finish();
        });

        let session = connect_local(port).unwrap();
        server.join().unwrap();
        assert_eq!(session.profile.uuid, UUID);
        assert_eq!(session.profile.name, "Tester");
        assert_eq!(session.profile.properties.len(), 1);
        assert_eq!(session.server_brand.as_deref(), Some("vanilla"));
        assert_eq!(session.feature_flags, ["minecraft:vanilla"]);
        assert_eq!(session.server_known_packs.len(), 1);
        assert_eq!(session.tags[0].tags[0].entries, [1, 2, 3]);
        assert_eq!(
            session.registry("minecraft:dimension_type"),
            Some(&dimension_registry())
        );
        assert_eq!(session.registry("minecraft:biome"), None);
        assert_eq!(session.into_io().codec.compression_threshold(), Some(64));
    }

    fn server_key() -> (rsa::PrivateKey, Vec<u8>) {
        use rsa::pkcs8::EncodePublicKey;
        let private = rsa::PrivateKey::new(&mut getrandom::SysRng, 1024).unwrap();
        let public = private.to_public_key().to_public_key_der().unwrap();
        (private, public.as_bytes().to_vec())
    }

    fn chat_keys() -> (ChatKeys, Vec<u8>) {
        use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
        let private = rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
        let private_der = private.to_pkcs8_der().unwrap().as_bytes().to_vec();
        let public_der = private
            .to_public_key()
            .to_public_key_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        (
            ChatKeys {
                private_key_der: private_der,
                public_key_der: public_der.clone(),
                key_signature: vec![0x42; 256],
                expires_at_ms: 9_999_999_999_999,
            },
            public_der,
        )
    }

    fn player_chat(index: i32, signature: [u8; SIGNATURE_LEN]) -> hud_cb::PlayerChat {
        hud_cb::PlayerChat {
            global_index: index,
            sender: 0x2222_2222_3333_4444_u128,
            index,
            signature: Some(Box::new(signature)),
            plain_message: "hi".into(),
            timestamp: 1_700_000_000_000,
            salt: 5,
            previous_messages: Vec::new(),
            unsigned_content: None,
            filter_mask: FilterMask::PassThrough,
            chat_type: super::super::hud::ChatTypeBound {
                chat_type: super::super::hud::ChatTypeHolder::Registry(0),
                name: Nbt::String("Steve".into()),
                target_name: None,
            },
        }
    }

    /// A player with a chat session and its first message.
    fn peer() -> (entity_cb::PlayerInfoUpdate, hud_cb::PlayerChat) {
        let mut chat = player_chat(0, [0; SIGNATURE_LEN]);
        let mut signer = chat_keys().0.signer(chat.sender).unwrap();
        let session = signer.session_update_packet();
        let signed = signer
            .sign_message(
                &chat.plain_message,
                chat.timestamp,
                chat.salt,
                &mut LastSeenTracker::new(),
            )
            .unwrap();
        chat.signature = signed.signature;
        let entry = entity_cb::PlayerInfoEntry {
            uuid: chat.sender,
            name: Some("Steve".into()),
            chat_session: Some(Some(entity_cb::ChatSessionData {
                uuid: session.session_id,
                expire_time: session.expires_at,
                key_bytes: session.public_key,
                key_signature: session.key_signature,
            })),
            ..Default::default()
        };
        let players = entity_cb::PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER | ACTION_INITIALIZE_CHAT,
            entries: vec![entry],
        };
        (players, chat)
    }

    fn encrypted_server(should_authenticate: bool) -> (u16, std::thread::JoinHandle<String>) {
        let (listener, port) = listener();
        let (private, public_key) = server_key();
        let handle = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.send(&EncryptionRequest {
                server_id: String::new(),
                public_key: public_key.clone(),
                verify_token: vec![4, 5, 6, 7],
                should_authenticate,
            });
            let response = crate::packet::EncryptionResponse::decode(&s.read()).unwrap();
            let secret: [u8; 16] = private
                .pkcs1v15_decrypt(&response.shared_secret)
                .unwrap()
                .try_into()
                .unwrap();
            assert_eq!(
                private.pkcs1v15_decrypt(&response.verify_token).unwrap(),
                [4, 5, 6, 7]
            );
            s.stream.enable(&secret);
            s.reader.enable(&secret);
            s.success();
            s.expect_login_acknowledged();
            s.expect_brand_and_information();
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            crypto::server_hash("", &secret, &public_key)
        });
        (port, handle)
    }

    #[test]
    fn online_login_joins_the_session_and_encrypts_both_directions() {
        let (port, server) = encrypted_server(true);
        let joined = Mutex::new(Vec::new());
        let join = |hash: &str| {
            joined.lock().unwrap().push(hash.to_string());
            Ok(())
        };
        let session = connect(
            "127.0.0.1",
            port,
            "Tester",
            UUID,
            Some(&join),
            &ConnectOptions::default(),
        )
        .unwrap();
        assert_eq!(session.registries.len(), 1);
        assert_eq!(*joined.lock().unwrap(), [server.join().unwrap()]);
    }

    #[test]
    fn encryption_without_authentication_skips_the_session_join() {
        let (port, server) = encrypted_server(false);
        let join = |_: &str| Err("must not be called".to_string());
        let session = connect(
            "127.0.0.1",
            port,
            "Tester",
            UUID,
            Some(&join),
            &ConnectOptions::default(),
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(session.registries.len(), 1);

        let (port, server) = encrypted_server(false);
        connect_local(port).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn authentication_without_a_session_is_refused() {
        let (listener, port) = listener();
        let (_, public_key) = server_key();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.send(&EncryptionRequest {
                server_id: "abc".into(),
                public_key,
                verify_token: vec![1],
                should_authenticate: true,
            });
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut s.reader, &mut rest);
            rest
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::EncryptionRequired));
        assert!(server.join().unwrap().is_empty());
    }

    #[test]
    fn failed_session_join_and_repeated_requests_stop_the_login() {
        let (listener, port) = listener();
        let (_, public_key) = server_key();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.send(&EncryptionRequest {
                server_id: "abc".into(),
                public_key,
                verify_token: vec![1],
                should_authenticate: true,
            });
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut s.reader, &mut rest);
            rest
        });
        let join = |_: &str| Err("Invalid token".to_string());
        let err = connect(
            "127.0.0.1",
            port,
            "Tester",
            UUID,
            Some(&join),
            &ConnectOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::SessionJoin(ref m) if m == "Invalid token"));
        assert!(server.join().unwrap().is_empty());
    }

    fn after_login(
        script: impl FnOnce(&mut ServerSide) + Send + 'static,
    ) -> (u16, std::thread::JoinHandle<()>) {
        let (listener, port) = listener();
        let handle = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.success();
            s.expect_login_acknowledged();
            s.expect_brand_and_information();
            script(&mut s);
            let _ = s.stream.get_ref().shutdown(Shutdown::Write);
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut s.reader, &mut sink);
        });
        (port, handle)
    }

    /// A server that loads its world before answering, longer than the 10 s this client once
    /// waited. The real one waits 30 s (`silent_server` recording).
    #[test]
    fn a_server_that_answers_late_is_waited_for() {
        const LATE: Duration = Duration::from_secs(12);
        let (listener, port) = listener();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            std::thread::sleep(LATE);
            s.success();
            s.expect_login_acknowledged();
            s.expect_brand_and_information();
            std::thread::sleep(LATE);
            s.send(&cb::FinishConfiguration);
            let _ = s.read();
        });
        connect_local(port).unwrap();
        server.join().unwrap();
    }

    /// The payloads and links of the "channels" and "links_config" scenarios in
    /// `scenarios/1.21.11-server-play`: the real client sent nothing for any of them (trace
    /// `traces/1.21.11-server-play`), and here the session sends nothing either (the next frame
    /// it writes is the answer to the keep alive that follows). Links sent in configuration
    /// state reach the game as a Server Links event right after the join.
    #[test]
    fn payloads_are_not_answered_and_configuration_links_arrive_after_the_join() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        use super::super::screens::clientbound::{ServerLink, ServerLinkLabel, ServerLinks};

        let payloads: [(&str, Vec<u8>); 4] = [
            ("minecraft:register", b"mako:test\0fixture:other".to_vec()),
            ("minecraft:unregister", b"mako:test".to_vec()),
            ("minecraft:brand", [&[7u8][..], b"fixture"].concat()),
            ("fixture:unknown", vec![1, 2, 3]),
        ];
        let links = ServerLinks {
            links: vec![
                ServerLink {
                    label: ServerLinkLabel::Known(0),
                    url: "https://example.com/bug-report".into(),
                },
                ServerLink {
                    label: ServerLinkLabel::Custom(Nbt::String("Our Discord".into())),
                    url: "https://example.com/discord".into(),
                },
            ],
        };
        let (port, server) = after_login({
            let payloads = payloads.clone();
            let links = links.clone();
            move |s| {
                for (channel, data) in &payloads {
                    s.send(&cb::PluginMessage {
                        channel: (*channel).into(),
                        data: data.clone(),
                    });
                }
                let mut wire =
                    vec![super::super::screens::clientbound::CONFIG_SERVER_LINKS_ID as u8];
                links.write(&mut wire).unwrap();
                s.codec.write_frame(&mut s.stream, &wire).unwrap();
                // A body that does not parse is ignored, it never ends the connection.
                s.codec
                    .write_frame(
                        &mut s.stream,
                        &[
                            super::super::screens::clientbound::CONFIG_SERVER_LINKS_ID as u8,
                            9,
                        ],
                    )
                    .unwrap();
                s.send(&cb::RegistryData {
                    registry: dimension_registry(),
                });
                // Finish reads the client's acknowledgement: nothing else was written before it.
                s.finish();
                s.send(&super::super::play::tests::login());
                for (channel, data) in &payloads {
                    s.send(&pcb::PluginMessage {
                        channel: (*channel).into(),
                        data: data.clone(),
                    });
                }
                s.send(&pcb::KeepAlive { id: 5 });
                assert_eq!(psb::KeepAlive::decode(&s.read()).unwrap().id, 5);
                s.send(&pcb::Disconnect {
                    reason: Nbt::String("done".into()),
                });
            }
        });
        let options = ConnectOptions::default();
        let configured = connect_local(port).unwrap();
        assert_eq!(configured.server_brand.as_deref(), Some("fixture"));
        assert_eq!(configured.server_links.as_ref(), Some(&links));
        let mut play = configured.play().unwrap();
        let mut events = Vec::new();
        let err = loop {
            match play.next_event(&options) {
                Ok(event) => events.push(event),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, Error::Kicked(ref m) if m == "done"));
        assert!(matches!(events[0], PlayEvent::Joined(_)));
        assert_eq!(events[1], PlayEvent::ServerLinks(Box::new(links)));
        let channels: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                PlayEvent::PluginMessage(m) => Some(m.channel.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            channels,
            [
                "minecraft:register",
                "minecraft:unregister",
                "minecraft:brand",
                "fixture:unknown"
            ]
        );
        server.join().unwrap();
    }

    #[test]
    fn play_entry_answers_the_server_and_reconfigures() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        let (port, server) = after_login(|s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            s.send(&pcb::SyncPosition {
                teleport_id: 9,
                position: [0.5, -60.0, 0.5],
                motion: [0.0; 3],
                yaw: 0.0,
                pitch: 0.0,
                relative: 0,
            });
            assert_eq!(
                psb::ConfirmTeleport::decode(&s.read()).unwrap().teleport_id,
                9
            );
            s.send(&pcb::ChunkBatchStart);
            s.send(&pcb::ChunkBatchFinished { size: 9 });
            let received = psb::ChunkBatchReceived::decode(&s.read()).unwrap();
            assert!(received.chunks_per_tick > 0.0);
            psb::PlayerLoaded::decode(&s.read()).unwrap();
            s.send(&pcb::KeepAlive { id: 77 });
            assert_eq!(psb::KeepAlive::decode(&s.read()).unwrap().id, 77);
            s.send(&pcb::Ping { id: 5 });
            assert_eq!(psb::Pong::decode(&s.read()).unwrap().id, 5);
            s.send(&pcb::StartConfiguration);
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            s.send(&pcb::ChunkBatchFinished { size: 1 });
            psb::ChunkBatchReceived::decode(&s.read()).unwrap();
            s.send(&pcb::SystemChat {
                content: Nbt::String("Welcome".into()),
                action_bar: false,
            });
            s.send(&pcb::Disconnect {
                reason: Nbt::String("Bye".into()),
            });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        let mut events = Vec::new();
        let err = loop {
            match play.next_event(&options) {
                Ok(event) => events.push(event),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, Error::Kicked(ref m) if m == "Bye"));
        assert!(matches!(&events[0], PlayEvent::Joined(l) if l.entity_id == 7));
        assert!(matches!(&events[1], PlayEvent::Position(p) if p.teleport_id == 9));
        assert!(events.contains(&PlayEvent::ChunkBatch(9)));
        assert!(events.contains(&PlayEvent::Reconfigured));
        assert!(events.contains(&PlayEvent::Chat {
            text: "Welcome".into(),
            content: Nbt::String("Welcome".into()),
            action_bar: false
        }));
        assert_eq!(play.configured().registries.len(), 1);
        assert_eq!(play.configured().dimension_info(0), Some((-64, 384)));
        assert_eq!(play.configured().dimension_sections(0), Some(24));
        server.join().unwrap();
    }

    /// `reconfigure` in `scenarios/1.21.11-network`: after the acknowledgement the real client sends
    /// nothing of the play state until the configuration is over.
    #[test]
    fn nothing_of_the_play_state_goes_out_while_the_server_configures() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        let (acknowledged, may_go_on) = std::sync::mpsc::channel::<()>();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            s.send(&pcb::Ping { id: 3 });
            s.send(&pcb::StartConfiguration);
            assert_eq!(psb::Pong::decode(&s.read()).unwrap().id, 3);
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
            may_go_on.recv().unwrap();
            s.send(&cb::Ping { id: 4 });
            assert_eq!(serverbound::Pong::decode(&s.read()).unwrap().id, 4);
            s.finish();
            psb::ClientTickEnd::decode(&s.read()).unwrap();
            s.send(&pcb::Disconnect {
                reason: Nbt::String("Bye".into()),
            });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        play.reply_from_caller();
        let sender = play.sender();
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        assert_eq!(play.next_event(&options).unwrap(), PlayEvent::Ping(3));
        assert_eq!(
            play.next_event(&options).unwrap(),
            PlayEvent::StartConfiguration
        );
        sender.send(&psb::Pong { id: 3 }).unwrap();
        sender.acknowledge_configuration().unwrap();
        sender.send(&psb::ClientTickEnd).unwrap();
        sender.send_chat("lost").unwrap();
        acknowledged.send(()).unwrap();
        assert_eq!(play.next_event(&options).unwrap(), PlayEvent::Reconfigured);
        sender.send(&psb::ClientTickEnd).unwrap();
        assert!(matches!(play.next_event(&options), Err(Error::Kicked(_))));
        server.join().unwrap();
    }

    /// `seen_reconfigure`: forty messages, then Start Configuration. The real client says "seen 40"
    /// (0x28) and then acknowledges.
    #[test]
    fn seen_messages_are_acknowledged_before_a_new_configuration() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        let (port, server) = after_login(|s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            for index in 0..40 {
                s.send(&player_chat(index, [index as u8 + 1; SIGNATURE_LEN]));
            }
            s.send(&pcb::StartConfiguration);
            assert_eq!(hud_sb::ChatAck::decode(&s.read()).unwrap().offset, 40);
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
            s.finish();
            s.send(&pcb::StartConfiguration);
            // Nothing new was seen.
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        while play.next_event(&options).is_ok() {}
        server.join().unwrap();
    }

    /// `reconfigure_new_packs`: a server may leave out what has not changed.
    #[test]
    fn registries_a_new_configuration_does_not_repeat_stay() {
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        let (port, server) = after_login(|s| {
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            s.send(&super::super::play::tests::login());
            s.send(&pcb::StartConfiguration);
            psb::AcknowledgeConfiguration::decode(&s.read()).unwrap();
            s.finish();
            s.send(&pcb::Disconnect {
                reason: Nbt::String("Bye".into()),
            });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        while play.next_event(&options).is_ok() {}
        assert_eq!(play.configured().dimension_info(0), Some((-64, 384)));
        server.join().unwrap();
    }

    #[test]
    fn play_session_sends_packets_and_receives_world_updates() {
        use super::super::chunk::{LIGHT_ARRAY_BYTES, LightData};
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        use super::super::play::{BlockPos, SectionBlockChange, SectionPos};

        let (port, server) = after_login(|s| {
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            let pos = psb::MovePlayerPos {
                x: 1.0,
                y: 64.0,
                z: -2.0,
                flags: psb::MOVEMENT_ON_GROUND,
            };
            assert_eq!(psb::MovePlayerPos::decode(&s.read()).unwrap(), pos);

            s.send(&pcb::BlockUpdate {
                location: BlockPos { x: 4, y: -60, z: 7 },
                block_state: 9,
            });
            s.send(&pcb::SectionBlocksUpdate {
                section: SectionPos { x: 0, y: -4, z: 0 },
                records: vec![SectionBlockChange {
                    x: 1,
                    y: 2,
                    z: 3,
                    state: 42,
                }],
            });
            s.send(&pcb::UpdateLight {
                chunk_x: 0,
                chunk_z: 0,
                light: LightData {
                    sky_mask: vec![1],
                    sky: vec![vec![0xff; LIGHT_ARRAY_BYTES]],
                    ..LightData::default()
                },
            });
            s.send(&pcb::Respawn {
                spawn: super::super::play::tests::login().spawn,
                copy_metadata: 0,
            });
            s.send(&pcb::UpdateTime {
                world_age: 100,
                time_of_day: 6000,
                tick_day_time: true,
            });
            s.send(&pcb::SetHealth {
                health: 20.0,
                food: 20,
                saturation: 5.0,
            });
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });

        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        assert_eq!(play.configured().dimension_info(0), Some((-64, 384)));
        play.send(&play_sb::MovePlayerPos {
            x: 1.0,
            y: 64.0,
            z: -2.0,
            flags: play_sb::MOVEMENT_ON_GROUND,
        })
        .unwrap();

        let mut events = Vec::new();
        let err = loop {
            match play.next_event(&options) {
                Ok(event) => events.push(event),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, Error::Kicked(ref m) if m == "done"));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::BlockUpdate(u) if u.block_state == 9))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::SectionBlocksUpdate(s) if s.records.len() == 1))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::LightUpdate(l) if l.chunk_x == 0))
        );
        assert!(events.iter().any(|e| matches!(e, PlayEvent::Respawn(_))));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::Time(t) if t.time_of_day == 6000))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::Health(h) if h.food == 20))
        );
        server.join().unwrap();
    }

    #[test]
    fn play_sender_writes_from_another_thread() {
        use super::super::play::serverbound as psb;

        let (port, server) = after_login(|s| {
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            for expected in 0..3 {
                let packet = psb::MovePlayerStatusOnly::decode(&s.read()).unwrap();
                assert_eq!(packet.flags, expected);
            }
        });

        let play = connect_local(port).unwrap().play().unwrap();
        let sender = play.sender();
        std::thread::spawn(move || {
            for flags in 0..3 {
                sender.send(&psb::MovePlayerStatusOnly { flags }).unwrap();
            }
        })
        .join()
        .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn play_entry_with_keys_sends_session_update_and_signs_chat() {
        use super::super::chat_sign::verify_chat_signature;
        use super::super::hud::serverbound as hsb;
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;

        let (keys, public_der) = chat_keys();
        let expires_at = keys.expires_at_ms;
        let key_signature = keys.key_signature.clone();
        let (peer, peer_chat) = peer();
        let peer_sig = *peer_chat.signature.clone().unwrap();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            let update = hsb::ChatSessionUpdate::decode(&s.read()).unwrap();
            assert_ne!(update.session_id, 0);
            assert_eq!(update.public_key, public_der);
            assert_eq!(update.key_signature, key_signature);
            assert_eq!(update.expires_at, expires_at);

            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "hello secure world");
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    0,
                    msg.salt,
                    msg.timestamp,
                    "hello secure world",
                    &[],
                    msg.signature.as_deref().unwrap(),
                )
                .unwrap()
            );

            s.send(&peer);
            s.send(&peer_chat);

            let second = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(second.message, "ack");
            assert_eq!(second.last_seen.offset, 1);
            assert_eq!(second.last_seen.acknowledged, [0, 0, 0x08]);
            assert_eq!(
                second.last_seen.checksum,
                compute_last_seen_checksum(&[peer_sig])
            );
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    1,
                    second.salt,
                    second.timestamp,
                    "ack",
                    &[peer_sig],
                    second.signature.as_deref().unwrap(),
                )
                .unwrap()
            );

            let cmd = hsb::ChatCommandSigned::decode(&s.read()).unwrap();
            assert_eq!(cmd.command, "say hi");
            assert_eq!(cmd.argument_signatures.len(), 1);
            assert_eq!(cmd.argument_signatures[0].name, "message");
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    2,
                    cmd.salt,
                    cmd.timestamp,
                    "hi",
                    &[peer_sig],
                    &cmd.argument_signatures[0].signature,
                )
                .unwrap()
            );

            let plain = psb::ChatCommand::decode(&s.read()).unwrap();
            assert_eq!(plain.command, "help");

            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });
        let options = ConnectOptions {
            chat_keys: Some(keys),
            ..ConnectOptions::default()
        };
        let mut play = connect("127.0.0.1", port, "Tester", UUID, None, &options)
            .unwrap()
            .play()
            .unwrap();
        assert!(play.has_chat_signing());
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        play.send_chat("hello secure world").unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::PlayerInfoUpdate(_)
        ));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::PlayerChat(_)
        ));
        play.send_chat("ack").unwrap();
        play.send_command_signed("say hi", &[("message", "hi")])
            .unwrap();
        play.send_command_signed("help", &[]).unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap_err(),
            Error::Kicked(ref m) if m == "done"
        ));
        server.join().unwrap();
    }

    #[test]
    fn session_without_keys_sends_unsigned_chat_and_commands() {
        use super::super::hud::serverbound as hsb;
        use super::super::play::serverbound as psb;

        let (port, server) = after_login(|s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "hi there");
            assert!(msg.signature.is_none());
            assert_eq!(msg.last_seen.offset, 0);
            let cmd = psb::ChatCommand::decode(&s.read()).unwrap();
            assert_eq!(cmd.command, "help");
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        assert!(!play.has_chat_signing());
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        play.send_chat("hi there").unwrap();
        play.send_command_signed("help", &[]).unwrap();
        server.join().unwrap();
    }

    fn say_tree() -> play_cb::Commands {
        use super::super::play::{
            COMMAND_NODE_ARGUMENT, COMMAND_NODE_LITERAL, COMMAND_NODE_ROOT, CommandNode,
            CommandProperties,
        };
        let node = |kind, name: Option<&str>, children: Vec<i32>, parser| CommandNode {
            kind,
            executable: kind != COMMAND_NODE_ROOT,
            restricted: false,
            children,
            redirect: None,
            name: name.map(str::to_owned),
            parser,
            properties: CommandProperties::None,
            suggestion: None,
        };
        play_cb::Commands {
            nodes: vec![
                node(COMMAND_NODE_ROOT, None, vec![1, 3], None),
                node(COMMAND_NODE_LITERAL, Some("say"), vec![2], None),
                node(COMMAND_NODE_ARGUMENT, Some("message"), Vec::new(), Some(20)),
                node(COMMAND_NODE_LITERAL, Some("help"), Vec::new(), None),
            ],
            root: 0,
        }
    }

    #[test]
    fn the_sender_signs_chat_and_commands_with_shared_last_seen_state() {
        use super::super::chat_sign::verify_chat_signature;
        use super::super::hud::serverbound as hsb;
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;

        let (keys, _) = chat_keys();
        let (peer, peer_chat) = peer();
        let peer_sig = *peer_chat.signature.clone().unwrap();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            let update = hsb::ChatSessionUpdate::decode(&s.read()).unwrap();
            s.send(&say_tree());
            s.send(&peer);
            s.send(&peer_chat);

            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "from the sender");
            assert_eq!(msg.last_seen.offset, 1);
            assert_eq!(msg.last_seen.acknowledged, [0, 0, 0x08]);
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    0,
                    msg.salt,
                    msg.timestamp,
                    "from the sender",
                    &[peer_sig],
                    msg.signature.as_deref().unwrap(),
                )
                .unwrap()
            );

            let cmd = hsb::ChatCommandSigned::decode(&s.read()).unwrap();
            assert_eq!(cmd.command, "say hi all");
            assert_eq!(cmd.argument_signatures.len(), 1);
            assert_eq!(cmd.argument_signatures[0].name, "message");
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    1,
                    cmd.salt,
                    cmd.timestamp,
                    "hi all",
                    &[peer_sig],
                    &cmd.argument_signatures[0].signature,
                )
                .unwrap()
            );

            let plain = psb::ChatCommand::decode(&s.read()).unwrap();
            assert_eq!(plain.command, "help");
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });
        let options = ConnectOptions {
            chat_keys: Some(keys),
            ..ConnectOptions::default()
        };
        let mut play = connect("127.0.0.1", port, "Tester", UUID, None, &options)
            .unwrap()
            .play()
            .unwrap();
        let sender = play.sender();
        assert!(sender.has_chat_signing());
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Commands(_)
        ));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::PlayerInfoUpdate(_)
        ));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::PlayerChat(_)
        ));
        sender.send_chat("from the sender").unwrap();
        sender.send_command("say hi all").unwrap();
        sender.send_command("help").unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap_err(),
            Error::Kicked(ref m) if m == "done"
        ));
        server.join().unwrap();
    }

    #[test]
    fn the_sender_without_keys_sends_unsigned_chat_and_an_empty_signed_command() {
        use super::super::chat_sign::verify_chat_signature;
        use super::super::hud::serverbound as hsb;
        use super::super::play::clientbound as pcb;

        let (keys, public_der) = chat_keys();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            s.send(&say_tree());

            let cmd = hsb::ChatCommandSigned::decode(&s.read()).unwrap();
            assert_eq!(cmd.command, "say hi");
            assert!(cmd.argument_signatures.is_empty());
            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "plain");
            assert!(msg.signature.is_none());

            let update = hsb::ChatSessionUpdate::decode(&s.read()).unwrap();
            assert_eq!(update.public_key, public_der);
            let signed = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(signed.message, "signed later");
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    0,
                    signed.salt,
                    signed.timestamp,
                    "signed later",
                    &[],
                    signed.signature.as_deref().unwrap(),
                )
                .unwrap()
            );
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        let sender = play.sender();
        assert!(!sender.has_chat_signing());
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Commands(_)
        ));
        sender.send_command("say hi").unwrap();
        sender.send_chat("plain").unwrap();
        play.update_chat_keys(&keys).unwrap();
        assert!(sender.has_chat_signing());
        sender.send_chat("signed later").unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap_err(),
            Error::Kicked(ref m) if m == "done"
        ));
        server.join().unwrap();
    }

    #[test]
    fn expired_chat_keys_are_never_announced_and_chat_goes_unsigned() {
        use super::super::hud::serverbound as hsb;

        let (mut keys, _) = chat_keys();
        keys.expires_at_ms = 1;
        let (port, server) = after_login(|s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            // The first client frame after Login must be the chat packet
            // itself: an expired key is never announced.
            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "still hello");
            assert!(msg.signature.is_none());
        });
        let options = ConnectOptions {
            chat_keys: Some(keys),
            ..ConnectOptions::default()
        };
        let mut play = connect("127.0.0.1", port, "Tester", UUID, None, &options)
            .unwrap()
            .play()
            .unwrap();
        assert!(!play.has_chat_signing());
        assert!(play.needs_certificate_refresh(10));
        assert!(!play.needs_certificate_refresh(0));
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        play.send_chat("still hello").unwrap();
        server.join().unwrap();
    }

    #[test]
    fn update_chat_keys_announces_a_session_and_signs_later_chat() {
        use super::super::chat_sign::verify_chat_signature;
        use super::super::hud::serverbound as hsb;
        use super::super::play::clientbound as pcb;

        let (keys, public_der) = chat_keys();
        let expires_at = keys.expires_at_ms;
        let key_signature = keys.key_signature.clone();
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            let update = hsb::ChatSessionUpdate::decode(&s.read()).unwrap();
            assert_ne!(update.session_id, 0);
            assert_eq!(update.public_key, public_der);
            assert_eq!(update.key_signature, key_signature);
            assert_eq!(update.expires_at, expires_at);

            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "signed after refresh");
            assert!(
                verify_chat_signature(
                    &update.public_key,
                    UUID,
                    update.session_id,
                    0,
                    msg.salt,
                    msg.timestamp,
                    "signed after refresh",
                    &[],
                    msg.signature.as_deref().unwrap(),
                )
                .unwrap()
            );
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        assert!(!play.has_chat_signing());
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        play.update_chat_keys(&keys).unwrap();
        assert!(play.has_chat_signing());
        assert!(!play.needs_certificate_refresh(keys.expires_at_ms - 1));
        play.send_chat("signed after refresh").unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap_err(),
            Error::Kicked(ref m) if m == "done"
        ));
        server.join().unwrap();
    }

    #[test]
    fn keys_expiring_mid_session_fall_back_to_unsigned_and_can_be_rotated() {
        use super::super::chat_sign::verify_chat_signature;
        use super::super::hud::serverbound as hsb;
        use super::super::play::clientbound as pcb;

        let (keys, _) = chat_keys();
        let (fresh, fresh_public) = chat_keys();
        let fresh_sig = fresh.key_signature.clone();
        let fresh_expiry = fresh.expires_at_ms;
        let (port, server) = after_login(move |s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            hsb::ChatSessionUpdate::decode(&s.read()).unwrap();

            let msg = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(msg.message, "no longer signed");
            assert!(msg.signature.is_none());
            let cmd = hsb::ChatCommandSigned::decode(&s.read()).unwrap();
            assert_eq!(cmd.command, "say hi");
            assert!(cmd.argument_signatures.is_empty());

            let rotated = hsb::ChatSessionUpdate::decode(&s.read()).unwrap();
            assert_eq!(rotated.public_key, fresh_public);
            assert_eq!(rotated.key_signature, fresh_sig);
            assert_eq!(rotated.expires_at, fresh_expiry);
            let signed = hsb::ChatMessage::decode(&s.read()).unwrap();
            assert_eq!(signed.message, "signed again");
            assert!(
                verify_chat_signature(
                    &rotated.public_key,
                    UUID,
                    rotated.session_id,
                    0,
                    signed.salt,
                    signed.timestamp,
                    "signed again",
                    &[],
                    signed.signature.as_deref().unwrap(),
                )
                .unwrap()
            );
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });
        let options = ConnectOptions {
            chat_keys: Some(keys),
            ..ConnectOptions::default()
        };
        let mut play = connect("127.0.0.1", port, "Tester", UUID, None, &options)
            .unwrap()
            .play()
            .unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));

        // The certificate expiry arrives while the session is up.
        let mut expired = play.session.chat_keys.clone().unwrap();
        expired.expires_at_ms = 1;
        play.chat.lock().signer = Some(expired.signer(play.session.profile.uuid).unwrap());
        play.session.chat_keys = Some(expired);
        assert!(play.needs_certificate_refresh(10));
        assert!(!play.needs_certificate_refresh(0));

        play.send_chat("no longer signed").unwrap();
        play.send_command_signed("say hi", &[("message", "hi")])
            .unwrap();
        play.update_chat_keys(&fresh).unwrap();
        assert!(!play.needs_certificate_refresh(fresh.expires_at_ms - 1));
        play.send_chat("signed again").unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap_err(),
            Error::Kicked(ref m) if m == "done"
        ));
        server.join().unwrap();
    }

    #[test]
    fn incoming_signed_chat_fills_last_seen_and_emits_chat_ack() {
        use super::super::hud::serverbound as hsb;

        let (port, server) = after_login(|s| {
            s.finish();
            s.send(&super::super::play::tests::login());
            for i in 0..DEFAULT_ACK_THRESHOLD {
                let mut sig = [0u8; SIGNATURE_LEN];
                sig[0] = i as u8;
                s.send(&player_chat(i as i32, sig));
            }
            let ack = hsb::ChatAck::decode(&s.read()).unwrap();
            assert_eq!(ack.offset, DEFAULT_ACK_THRESHOLD as i32);
        });
        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        assert!(matches!(
            play.next_event(&options).unwrap(),
            PlayEvent::Joined(_)
        ));
        for i in 0..DEFAULT_ACK_THRESHOLD as i32 {
            match play.next_event(&options).unwrap() {
                PlayEvent::PlayerChat(c) => assert_eq!(c.index, i),
                other => panic!("expected PlayerChat, got {other:?}"),
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn login_disconnect_is_an_error() {
        let (listener, port) = listener();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.send(&LoginDisconnect {
                reason: "{\"text\":\"full\"}".into(),
            });
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::LoginDisconnected(ref m) if m.contains("full")));
        server.join().unwrap();
    }

    #[test]
    fn configuration_disconnect_reads_the_nbt_text() {
        let (port, server) = after_login(|s| {
            s.send(&cb::Disconnect {
                reason: Nbt::Compound(vec![("text".into(), Nbt::String("whitelisted".into()))]),
            });
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::LoginDisconnected(ref m) if m == "whitelisted"));
        server.join().unwrap();
    }

    #[test]
    fn a_transfer_in_configuration_names_the_next_server() {
        let (port, server) = after_login(|s| {
            s.send(&cb::Transfer {
                host: "other.example".into(),
                port: 25570,
            });
        });
        let err = connect_local(port).unwrap_err();
        assert!(
            matches!(err, Error::Transferred { ref host, port: 25570 } if host == "other.example")
        );
        server.join().unwrap();
    }

    #[test]
    fn code_of_conduct_needs_explicit_acceptance() {
        let (port, server) = after_login(|s| {
            s.send(&cb::CodeOfConduct {
                text: "be kind".into(),
            });
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::CodeOfConductRequired(ref m) if m == "be kind"));
        server.join().unwrap();

        let (port, server) = after_login(|s| {
            s.send(&cb::CodeOfConduct {
                text: "be kind".into(),
            });
            serverbound::AcceptCodeOfConduct::decode(&s.read()).unwrap();
            s.finish();
        });
        let options = ConnectOptions {
            accept_code_of_conduct: true,
            ..ConnectOptions::default()
        };
        connect("127.0.0.1", port, "Tester", UUID, None, &options).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn unknown_and_malformed_configuration_packets_end_the_connection() {
        let (port, server) = after_login(|s| {
            s.codec.write_frame(&mut s.stream, &[0x7f]).unwrap();
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::UnknownPacket { id: 0x7f, .. }));
        server.join().unwrap();

        let (port, server) = after_login(|s| {
            s.codec
                .write_frame(
                    &mut s.stream,
                    &[0x07, 1, b'a', 0xff, 0xff, 0xff, 0xff, 0x0f],
                )
                .unwrap();
        });
        assert!(connect_local(port).is_err());
        server.join().unwrap();
    }

    #[test]
    fn unexpected_login_packet_and_closed_connection_are_errors() {
        let (listener, port) = listener();
        let server = std::thread::spawn(move || {
            let mut s = ServerSide::accept(&listener);
            s.handshake_and_start();
            s.codec.write_frame(&mut s.stream, &[0x09]).unwrap();
        });
        let err = connect_local(port).unwrap_err();
        assert!(matches!(err, Error::UnexpectedPacket { got: 0x09, .. }));
        server.join().unwrap();

        let (port, server) = after_login(|_| {});
        assert!(matches!(connect_local(port), Err(Error::UnexpectedEof)));
        server.join().unwrap();
    }

    #[test]
    fn close_shuts_the_socket() {
        let (port, server) = after_login(|s| s.finish());
        let session = connect_local(port).unwrap();
        session.close();
        server.join().unwrap();
    }

    #[test]
    fn play_cookie_request_is_answered_and_new_packets_become_events() {
        use super::super::chunk::ChunkBiomeData;
        use super::super::play::clientbound as pcb;
        use super::super::play::serverbound as psb;
        use super::super::play::{CommandNode, CommandProperties};

        let (port, server) = after_login(|s| {
            s.send(&cb::RegistryData {
                registry: dimension_registry(),
            });
            s.finish();
            s.send(&super::super::play::tests::login());
            s.send(&pcb::CookieRequest(CookieRequest {
                key: "mako:x".into(),
            }));
            let reply = psb::CookieResponse::decode(&s.read()).unwrap();
            assert_eq!(reply.0.key, "mako:x");
            assert_eq!(reply.0.value, None);

            s.send(&pcb::StoreCookie(clientbound::StoreCookie {
                key: "mako:token".into(),
                value: vec![1, 2, 3],
            }));
            s.send(&pcb::ResourcePackPush(clientbound::AddResourcePack {
                uuid: 42,
                url: "https://example.org/rp.zip".into(),
                hash: "a".repeat(40),
                forced: true,
                prompt: Some(Nbt::String("must accept".into())),
            }));
            s.send(&pcb::ResourcePackPop(clientbound::RemoveResourcePack {
                uuid: Some(42),
            }));
            s.send(&pcb::Transfer(clientbound::Transfer {
                host: "other.example".into(),
                port: 25570,
            }));
            s.send(&pcb::PluginMessage {
                channel: "minecraft:brand".into(),
                data: vec![4, b't', b'e', b's', b't'],
            });
            s.send(&pcb::Commands {
                nodes: vec![
                    CommandNode {
                        kind: super::super::play::COMMAND_NODE_ROOT,
                        executable: false,
                        restricted: false,
                        children: vec![1],
                        redirect: None,
                        name: None,
                        parser: None,
                        properties: CommandProperties::None,
                        suggestion: None,
                    },
                    CommandNode {
                        kind: super::super::play::COMMAND_NODE_LITERAL,
                        executable: true,
                        restricted: false,
                        children: Vec::new(),
                        redirect: None,
                        name: Some("ping".into()),
                        parser: None,
                        properties: CommandProperties::None,
                        suggestion: None,
                    },
                ],
                root: 0,
            });
            s.send(&pcb::PlayerCombatEnter);
            s.send(&pcb::PlayerCombatEnd { duration: 3 });
            s.send(&pcb::PlayerLookAt {
                anchor: pcb::LookAtAnchor::Eyes,
                position: [1.0, 64.0, 2.0],
                entity: None,
            });
            s.send(&pcb::TrackedWaypoint {
                operation: pcb::WaypointOperation::Track,
                waypoint: pcb::Waypoint {
                    identifier: pcb::WaypointId::Named("base".into()),
                    icon: pcb::WaypointIcon {
                        style: "minecraft:default".into(),
                        color: None,
                    },
                    data: pcb::WaypointData::Chunk { x: 4, z: -2 },
                },
            });
            s.send(&pcb::MapItemData {
                map_id: 7,
                scale: 1,
                locked: false,
                icons: None,
                patch: None,
            });
            s.send(&super::super::chunk::ChunkBiomes {
                chunks: vec![ChunkBiomeData {
                    x: 2,
                    z: -8,
                    biomes: Vec::new(),
                }],
            });
            s.send(&pcb::Disconnect {
                reason: Nbt::String("done".into()),
            });
        });

        let options = ConnectOptions::default();
        let mut play = connect_local(port).unwrap().play().unwrap();
        let mut events = Vec::new();
        let err = loop {
            match play.next_event(&options) {
                Ok(event) => events.push(event),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, Error::Kicked(ref m) if m == "done"));
        assert!(events.contains(&PlayEvent::CookieRequest("mako:x".into())));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::StoreCookie(c) if c.0.key == "mako:token"))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::ResourcePackPush(p) if p.0.forced))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::ResourcePackPop(p) if p.0.uuid == Some(42)))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::Transfer(t) if t.0.host == "other.example"))
        );
        assert!(
            events.iter().any(
                |e| matches!(e, PlayEvent::PluginMessage(m) if m.channel == "minecraft:brand")
            )
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::Commands(c) if c.nodes.len() == 2))
        );
        assert!(events.contains(&PlayEvent::PlayerCombatEnter));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::PlayerCombatEnd(e) if e.duration == 3))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::PlayerLookAt(l) if l.position[1] == 64.0))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::TrackedWaypoint(_)))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::MapItemData(m) if m.map_id == 7))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PlayEvent::ChunkBiomes(b) if b.chunks[0].x == 2))
        );
        server.join().unwrap();
    }
}
