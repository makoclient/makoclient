use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use glam::{DVec3, Vec3};
use mako_assets::{AssetStore, BlockAtlas, MinecraftDir, VersionJar, read_language_json};
use mako_physics_v774::{BlockHit, Input, InteractionPacket, WorldCollider};
use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::CloseContainer as ClosedContainer;
use mako_protocol::v774::entities::serverbound::{CloseContainer, HashedSlot, PlayerAction};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::PickItemFromBlock;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySender, PlaySession};
use mako_render::v774::{MesherV774, ModelSetV774, TintKind, tint_rgb};
use mako_render::{Camera, DayClock, Renderer, SkyState, TerrainSettings};
use mako_world::SectionPos;
use mako_world_v774::{
    BlockRegistry, BlockState, Dimension, ItemRegistry, MotionEvent, RegistryLookups, World,
};
use rustc_hash::FxHashSet;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::game_options::GameOptions;
use crate::keybinds::{Action, Bind};
use crate::net::{Target, parse_uuid};
use crate::v774_blocks::{self, block_screen};
use crate::v774_chat::ChatOverlay;
use crate::v774_controls::Controls;
use crate::v774_crafting::{draw_table, menu_click, table_icons, table_open, table_slot_at};
use crate::v774_creative::Creative;
use crate::v774_death::Death;
use crate::v774_debug::{self, DebugScreen};
use crate::v774_hand::{Hand, HandScene};
use crate::v774_hud::{
    Hud, HudInput, MENU_HOTBAR_END, MENU_HOTBAR_FIRST, SlotIcon, SpriteSheet, draw_inventory,
    inventory_slot_at, item_icon, menu_icons, slot_icon,
};
use crate::v774_icons::ItemIcons;
use crate::v774_join;
use crate::v774_overlay;
use crate::v774_particles::{self, BlockParticles, Texture};
use crate::v774_pause::{Pause, PauseAction};
use crate::v774_player::{LocalPlayer, Outgoing};
use crate::v774_sounds::Sounds;
use crate::v774_worlds::{WorldAction, WorldScreen};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;

mod entities;
use entities::EntitiesV774Client;

pub(crate) const VERSION_ID: &str = "1.21.11";
// Player Action statuses (minecraft-data pc/1.21.11).
const ACTION_DROP_STACK: i32 = 3;
const ACTION_DROP_ITEM: i32 = 4;
const ACTION_SWAP_HANDS: i32 = 6;
const ENTITY_POSE: u8 = 6;
const POSE_SLEEPING: i32 = 2;
const EYE_HEIGHT: f64 = 1.62;
const FLY_SPEED: f32 = 10.0;
const FAST_FLY_FACTOR: f32 = 4.0;
const MESH_BUDGET: Duration = Duration::from_millis(4);
const MAX_EVENTS_PER_FRAME: usize = 512;
const MAX_PITCH_DEGREES: f32 = 89.0;
const DEFAULT_RENDER_DISTANCE: u32 = 8;
const GAME_MODE_CREATIVE: i8 = 1;
const PARTICLE_TICK: f32 = 0.05;
const MAX_PARTICLE_TICKS: u32 = 3;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;

enum NetMessage {
    Event(Box<PlayEvent>),
    Dimension(Dimension),
    Registries(Box<RegistryLookups>),
    Closed(String),
}

struct Assets {
    registry: BlockRegistry,
    items: ItemRegistry,
    models: ModelSetV774,
    atlas: BlockAtlas,
    tiles: Vec<[f32; 4]>,
    sprites: SpriteSheet,
    icons: ItemIcons,
    language: std::collections::HashMap<String, String>,
    entity_textures: Vec<(u16, [u32; 2], Vec<u8>)>,
}

struct Net {
    rx: Receiver<NetMessage>,
    sender: PlaySender,
}

/// How the 1.21.11 window starts: joining a server, or the singleplayer world
/// screen. `Singleplayer` carries the player's name and session for joining
/// the local world.
pub enum Start {
    Connect(Target),
    Singleplayer(Target),
}

struct Gfx {
    window: Arc<Window>,
    renderer: Renderer,
}

struct Game {
    target_name: String,
    net: Option<Net>,
    player: Target,
    singleplayer: bool,
    hosted: Option<crate::v774_host::Hosted>,
    worlds: Option<WorldScreen>,
    assets: Assets,
    world: World,
    mesher: MesherV774,
    dirty: FxHashSet<SectionPos>,
    camera: Camera,
    controls: Controls,
    options: GameOptions,
    pause: Pause,
    hud_hidden: bool,
    fov_scale: f32,
    screenshot_pending: bool,
    day: DayClock,
    flat_world: bool,
    grabbed: bool,
    last_frame: Instant,
    gfx: Option<Gfx>,
    failure: Option<anyhow::Error>,
    render_distance: u32,
    freecam: bool,
    local: LocalPlayer,
    outgoing: Vec<Outgoing>,
    hud: Hud,
    chat: ChatOverlay,
    ctrl: bool,
    shift: bool,
    death: Death,
    cursor: (f32, f32),
    entities: EntitiesV774Client,
    inventory_open: bool,
    creative: Option<Creative>,
    sounds: Sounds,
    debug: DebugScreen,
    hand: Hand,
    particles: BlockParticles,
    particle_clock: f32,
}

pub fn run(start: Start, freecam: bool) -> Result<()> {
    let assets = load_assets()?;
    let options = GameOptions::load(crate::app::options_path().as_deref());
    let (net, player, target_name, worlds) = match start {
        Start::Connect(target) => {
            let net = connect(&target)?;
            let name = format!("{}:{}", target.host, target.port);
            (Some(net), target, name, None)
        }
        Start::Singleplayer(player) => (
            None,
            player,
            "Singleplayer".to_string(),
            Some(WorldScreen::new(crate::v774_host::saves())),
        ),
    };
    let singleplayer = worlds.is_some();
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut assets = assets;
    let language = std::mem::take(&mut assets.language);
    let mut game = Game {
        target_name,
        net,
        player,
        singleplayer,
        hosted: None,
        worlds,
        assets,
        world: World::new(Dimension::OVERWORLD),
        mesher: MesherV774::with_settings(TerrainSettings::default()),
        dirty: FxHashSet::default(),
        camera: Camera::new(Vec3::new(0.0, 100.0, 0.0), 0.0, 0.0),
        controls: Controls::new(&options),
        options,
        pause: Pause::new(singleplayer),
        hud_hidden: false,
        fov_scale: 1.0,
        screenshot_pending: false,
        day: DayClock::default(),
        flat_world: false,
        grabbed: false,
        last_frame: Instant::now(),
        gfx: None,
        failure: None,
        render_distance: DEFAULT_RENDER_DISTANCE,
        freecam,
        local: LocalPlayer::new(),
        outgoing: Vec::new(),
        hud: Hud::default(),
        chat: ChatOverlay::new(language),
        ctrl: false,
        shift: false,
        death: Death::default(),
        cursor: (0.0, 0.0),
        entities: EntitiesV774Client::default(),
        inventory_open: false,
        creative: None,
        sounds: Sounds::start(),
        debug: DebugScreen::default(),
        hand: Hand::default(),
        particles: BlockParticles::new(particle_seed()),
        particle_clock: 0.0,
    };
    event_loop.run_app(&mut game)?;
    match game.failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn connect(target: &Target) -> Result<Net> {
    let options = ConnectOptions::default();
    log::info!("connecting to {}:{}", target.host, target.port);
    let play = v774_join::connect(target, &options)?;
    let sender = play.sender();
    let (tx, rx) = mpsc::channel();
    spawn_network(play, options, tx)?;
    Ok(Net { rx, sender })
}

fn particle_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64)
}

fn load_assets() -> Result<Assets> {
    let dir = MinecraftDir::locate().context("cannot find the Minecraft folder")?;
    let report = dir.blocks_report_path(VERSION_ID).with_context(|| {
        format!("no blocks report for {VERSION_ID}; run the Mojang data generator once")
    })?;
    let registry = BlockRegistry::from_file(&report)
        .map_err(|error| anyhow!("cannot read the blocks report: {error}"))?;
    let items = dir
        .items_report_path(VERSION_ID)
        .map(|path| ItemRegistry::from_file(&path))
        .transpose()
        .map_err(|error| anyhow!("cannot read the items report: {error}"))?
        .unwrap_or_else(ItemRegistry::empty);
    let mut jar = dir
        .version(VERSION_ID)
        .with_context(|| format!("Minecraft {VERSION_ID} is not installed"))?;
    let atlas = jar
        .block_atlas_with_entities()
        .context("cannot build the block texture atlas")?;
    let models = ModelSetV774::build(&registry, &mut |path| jar.read(path).ok());
    log::info!(
        "1.21.11 assets: {} block states, {} models, {} textures",
        registry.state_count(),
        models.model_count(),
        models.textures().len()
    );
    let tiles = models.tile_table(&atlas, TerrainSettings::default().fancy);
    let sprites = SpriteSheet::load(&mut jar);
    let language = load_language(&mut jar, &dir);
    let mut entity_textures = Vec::new();
    for (slot, path, tex_size) in entities::texture_plan() {
        if let Some(image) = jar.entity_texture(path, tex_size[0], tex_size[1]) {
            entity_textures.push((slot, tex_size, image.rgba));
        } else {
            log::warn!("missing entity texture {path}");
        }
    }
    let icons = ItemIcons::new(move |path| jar.read(path).ok());
    Ok(Assets {
        registry,
        items,
        models,
        atlas,
        tiles,
        sprites,
        icons,
        language,
        entity_textures,
    })
}

fn load_language(
    jar: &mut VersionJar,
    dir: &MinecraftDir,
) -> std::collections::HashMap<String, String> {
    let store = match dir
        .asset_index_for_version(VERSION_ID)
        .and_then(|index| dir.asset_store(&index))
    {
        Ok(store) => store,
        Err(error) => {
            log::warn!("1.21.11 asset index unavailable for chat translations: {error:#}");
            match AssetStore::from_index(br#"{"objects":{}}"#, PathBuf::new()) {
                Ok(store) => store,
                Err(_) => return std::collections::HashMap::new(),
            }
        }
    };
    match read_language_json(jar, &store, "en_us") {
        Ok(language) => language,
        Err(error) => {
            log::warn!("1.21.11 en_us language unavailable, translations render raw: {error:#}");
            std::collections::HashMap::new()
        }
    }
}

fn spawn_network(
    mut play: PlaySession,
    options: ConnectOptions,
    tx: Sender<NetMessage>,
) -> Result<()> {
    std::thread::Builder::new()
        .name("v774-net".into())
        .spawn(move || {
            let reason = loop {
                let event = match play.next_event(&options) {
                    Ok(event) => event,
                    Err(error) => break error.to_string(),
                };
                let dimension_type = match &event {
                    PlayEvent::Joined(login) => Some(login.spawn.dimension_type),
                    PlayEvent::Respawn(respawn) => Some(respawn.spawn.dimension_type),
                    _ => None,
                };
                if let Some(kind) = dimension_type {
                    let dimension = play
                        .configured()
                        .dimension_info(kind)
                        .and_then(|(min_y, height)| Dimension::from_min_y_height(min_y, height));
                    if let Some(dimension) = dimension
                        && tx.send(NetMessage::Dimension(dimension)).is_err()
                    {
                        break "window closed".to_string();
                    }
                }
                if matches!(&event, PlayEvent::Joined(_) | PlayEvent::Reconfigured) {
                    match RegistryLookups::from_session(play.configured()) {
                        Ok(lookups) => {
                            if tx.send(NetMessage::Registries(Box::new(lookups))).is_err() {
                                break "window closed".to_string();
                            }
                        }
                        Err(error) => log::warn!("cannot read the registries: {error}"),
                    }
                }
                if tx.send(NetMessage::Event(Box::new(event))).is_err() {
                    break "window closed".to_string();
                }
            };
            play.close();
            let _ = tx.send(NetMessage::Closed(reason));
        })
        .context("cannot start the network thread")?;
    Ok(())
}

// The server does not compare component hashes: it is authoritative for the
// player inventory and resends any slot the click changed.
pub(crate) fn hashed(slot: &Slot) -> Option<HashedSlot> {
    if slot.is_empty() {
        return None;
    }
    Some(HashedSlot {
        item_id: slot.item_id,
        item_count: slot.count,
        components: Vec::new(),
        remove_components: Vec::new(),
    })
}

fn refresh_millihertz(window: &Window) -> Option<u32> {
    window
        .current_monitor()
        .or_else(|| window.available_monitors().next())
        .and_then(|monitor| monitor.refresh_rate_millihertz())
}

impl Game {
    fn open_graphics(&mut self, event_loop: &ActiveEventLoop) -> Result<Gfx> {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(format!("Mako Client {VERSION_ID} - {}", self.target_name))
                        .with_inner_size(PhysicalSize::new(1280, 720)),
                )
                .context("cannot create window")?,
        );
        let size = window.inner_size();
        let mut failure = None;
        let mut opened = None;
        for backends in mako_render::backend_candidates() {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor {
                    backends,
                    flags: mako_render::instance_flags(),
                    ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
                }
                .with_env(),
            );
            let surface = match instance.create_surface(window.clone()) {
                Ok(surface) => surface,
                Err(error) => {
                    log::warn!("cannot create a {backends:?} surface: {error}");
                    failure = Some(anyhow::Error::new(error));
                    continue;
                }
            };
            match pollster::block_on(Renderer::connect(
                &instance,
                surface,
                (size.width, size.height),
                true,
                refresh_millihertz(&window),
            )) {
                Ok(gpu) => {
                    opened = Some(gpu);
                    break;
                }
                Err(error) => {
                    log::warn!("cannot start the {backends:?} renderer: {error}");
                    failure = Some(error.into());
                }
            }
        }
        let gpu = match (opened, failure) {
            (Some(gpu), _) => gpu,
            (None, Some(error)) => return Err(error),
            (None, None) => bail!("no graphics backend is available"),
        };
        let mut renderer = Renderer::from_opened(gpu, &self.assets.atlas)?;
        renderer
            .world_mut()
            .set_tile_table(self.assets.tiles.clone());
        renderer.set_render_distance(Some(self.render_distance));
        self.assets.sprites.upload(&renderer);
        for (slot, tex_size, rgba) in &self.assets.entity_textures {
            if !renderer.write_entity_v774_texture(*slot, *tex_size, rgba) {
                log::warn!("entity texture cell {slot} rejected");
            }
        }
        Ok(Gfx { window, renderer })
    }

    fn set_grab(&mut self, grab: bool) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        if grab {
            let result = gfx
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| gfx.window.set_cursor_grab(CursorGrabMode::Confined));
            if result.is_ok() {
                gfx.window.set_cursor_visible(false);
                self.grabbed = true;
            }
        } else {
            let _ = gfx.window.set_cursor_grab(CursorGrabMode::None);
            gfx.window.set_cursor_visible(true);
            self.grabbed = false;
            self.controls.clear();
            self.local.release_attack(&mut self.outgoing);
        }
    }

    fn inventory_click(&mut self, button: MouseButton) {
        let button = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            _ => return,
        };
        let Some(gfx) = &self.gfx else {
            return;
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::gui_scale(width, height);
        let logical = (self.cursor.0 / scale, self.cursor.1 / scale);
        let size = (width as f32 / scale, height as f32 / scale);
        let menu = if table_open(&self.world.inventory) {
            table_slot_at(logical, size.0, size.1)
        } else if let Some(screen) = block_screen(&self.world.inventory) {
            v774_blocks::slot_at(screen, logical, size.0, size.1)
        } else {
            inventory_slot_at(logical, size.0, size.1)
        };
        let Some(menu) = menu else {
            return;
        };
        let packet = menu_click(
            &mut self.world.inventory,
            &self.assets.items,
            menu,
            button,
            self.shift,
        );
        self.send(&packet, "a container click");
    }

    /// Lying down in a bed locks the controls until the server says the pose
    /// is standing again.
    fn apply_own_pose(&mut self, data: &SetEntityData) {
        for entry in &data.entries {
            if entry.index == ENTITY_POSE
                && let EntityDataValue::Pose(pose) = entry.value
            {
                self.local.set_sleeping(pose == POSE_SLEEPING);
            }
        }
    }

    /// Leaves the inventory or crafting screen; the server hands the crafting
    /// grid back to the inventory.
    fn close_inventory(&mut self) {
        if !self.inventory_open {
            return;
        }
        let container_id = self
            .world
            .inventory
            .open_container
            .as_ref()
            .map_or(0, |open| open.id);
        self.send(&CloseContainer { container_id }, "a container close");
        self.world
            .inventory
            .close_container(&ClosedContainer { container_id });
        self.inventory_open = false;
    }

    fn creative_click(&mut self, button: MouseButton, pressed: bool) {
        if !pressed {
            if let Some(creative) = &mut self.creative {
                creative.release();
            }
            return;
        }
        let button = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            _ => return,
        };
        let (size, cursor) = self.gui_geometry();
        let hotbar = self.world.inventory.player_slots[MENU_HOTBAR_FIRST..MENU_HOTBAR_END].to_vec();
        let Some(creative) = &mut self.creative else {
            return;
        };
        let writes = creative.press(
            cursor,
            size,
            button,
            self.shift,
            &hotbar,
            &self.assets.items,
        );
        for (menu, item) in writes {
            self.world.inventory.player_slots[menu as usize] = item.clone();
            self.send(&SetCreativeModeSlot { slot: menu, item }, "a creative slot");
        }
    }

    fn drain_network(&mut self, event_loop: &ActiveEventLoop) {
        for _ in 0..MAX_EVENTS_PER_FRAME {
            let Some(net) = &self.net else {
                return;
            };
            match net.rx.try_recv() {
                Ok(NetMessage::Event(event)) => self.apply(*event),
                Ok(NetMessage::Dimension(dimension)) => self.reset_world(dimension),
                Ok(NetMessage::Registries(lookups)) => self.world.registries = *lookups,
                Ok(NetMessage::Closed(reason)) => {
                    if self.singleplayer {
                        self.leave_world();
                        if let Some(worlds) = &mut self.worlds {
                            worlds.show_error(format!("The world closed: {reason}"));
                        }
                        return;
                    }
                    self.failure = Some(anyhow!("the 1.21.11 connection ended: {reason}"));
                    event_loop.exit();
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if self.singleplayer {
                        self.leave_world();
                        return;
                    }
                    event_loop.exit();
                    return;
                }
            }
        }
    }

    fn reset_world(&mut self, dimension: Dimension) {
        self.world.reset(dimension);
        self.entities.clear();
        self.dirty.clear();
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.world_mut().clear();
        }
    }

    fn set_render_distance(&mut self, chunks: i32) {
        let chunks = u32::try_from(chunks)
            .unwrap_or(DEFAULT_RENDER_DISTANCE)
            .max(2);
        self.render_distance = chunks;
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_render_distance(Some(chunks));
        }
    }

    fn apply(&mut self, event: PlayEvent) {
        if self.death.apply_event(&event, self.local.entity_id()) {
            // The death screen takes the mouse: no inventory may stay open over it.
            self.inventory_open = false;
            self.creative = None;
            self.set_grab(false);
        }
        if let PlayEvent::Position(sync) = &event
            && self.freecam
        {
            self.teleport(sync);
            return;
        }
        if let PlayEvent::EntityMotion(motion) = &event {
            self.world.entities.set_velocity(motion);
        }
        if self.local.apply_event(&event, &mut self.outgoing) {
            return;
        }
        match event {
            PlayEvent::Joined(login) => {
                log::info!(
                    "joined {}: entity {}, view distance {}",
                    self.target_name,
                    login.entity_id,
                    login.view_distance
                );
                self.set_render_distance(login.view_distance);
                self.local
                    .join(login.entity_id, login.spawn.game_mode, login.hardcore);
                self.flat_world = login.spawn.flat;
            }
            PlayEvent::ViewDistance(chunks) => self.set_render_distance(chunks),
            PlayEvent::Time(time) => {
                if time.tick_day_time {
                    self.day.set(time.time_of_day);
                } else {
                    self.day = DayClock::fixed(time.time_of_day);
                }
            }
            PlayEvent::Chunk(chunk) => match self.world.load_chunk(&chunk) {
                Ok(()) => self.mark_column(chunk.x, chunk.z),
                Err(error) => log::warn!("bad chunk {} {}: {error}", chunk.x, chunk.z),
            },
            PlayEvent::Unload(unload) => {
                if self.world.unload(unload.x, unload.z) {
                    self.drop_column(unload.x, unload.z);
                }
            }
            PlayEvent::BlockUpdate(update) => {
                if let Ok(true) = self.world.apply_block_update(&update) {
                    let at = update.location;
                    self.mark_block(at.x, at.y, at.z);
                }
            }
            PlayEvent::SectionBlocksUpdate(update) => {
                if self.world.apply_section_blocks_update(&update) > 0 {
                    let section = update.section;
                    self.mark_section_with_neighbours(SectionPos {
                        x: section.x,
                        y: section.y,
                        z: section.z,
                    });
                }
            }
            PlayEvent::LightUpdate(update) => {
                if let Ok(true) = self.world.apply_light_update(&update) {
                    self.mark_column(update.chunk_x, update.chunk_z);
                }
            }
            PlayEvent::Respawn(respawn) => {
                self.dirty.clear();
                self.particles.clear();
                let entity_id = self.local.entity_id();
                let hardcore = self.local.hardcore();
                self.local
                    .join(entity_id, respawn.spawn.game_mode, hardcore);
                self.flat_world = respawn.spawn.flat;
            }
            PlayEvent::Chat {
                text,
                content,
                action_bar,
            } => {
                log::info!("chat: {text}");
                self.chat.system(&content, action_bar, Instant::now());
            }
            PlayEvent::PlayerChat(chat) => {
                log::info!("chat: {}", chat.plain_text());
                self.chat.player_chat(chat.as_ref(), Instant::now());
            }
            PlayEvent::ContainerSetContent(content) => {
                self.world.inventory.apply_content(&content);
            }
            PlayEvent::ContainerSetSlot(slot) => {
                self.world.inventory.apply_slot(&slot);
            }
            PlayEvent::ContainerSetData(data) => {
                self.world.inventory.apply_data(&data);
            }
            PlayEvent::SetCursorItem(item) => self.world.inventory.apply_cursor(&item),
            PlayEvent::SetPlayerInventory(slot) => {
                self.world.inventory.apply_player_inventory(&slot);
            }
            PlayEvent::OpenScreen(screen) => {
                self.world.inventory.open_screen(&screen);
                if table_open(&self.world.inventory)
                    || block_screen(&self.world.inventory).is_some()
                {
                    self.inventory_open = true;
                    self.creative = None;
                    self.set_grab(false);
                }
            }
            PlayEvent::CloseContainer(container) => {
                if self.world.inventory.close_container(&container) && self.inventory_open {
                    self.inventory_open = false;
                    self.set_grab(true);
                }
            }
            PlayEvent::DisguisedChat(chat) => self.chat.disguised(chat.as_ref(), Instant::now()),
            PlayEvent::ActionBar(bar) => self.chat.set_action_bar(&bar.text, Instant::now()),
            PlayEvent::CommandCompletions(completions) => self.chat.completions(&completions),
            PlayEvent::ChatSuggestions(suggestions) => self.chat.chat_suggestions(&suggestions),
            PlayEvent::SpawnEntity(spawn) => self.world.entities.spawn(&spawn),
            PlayEvent::RemoveEntities(remove) => {
                self.world.entities.remove(&remove);
            }
            PlayEvent::MoveEntityPos(p) => {
                self.world.entities.move_rel(&p);
            }
            PlayEvent::MoveEntityPosRot(p) => {
                self.world.entities.move_rel_rot(&p);
            }
            PlayEvent::MoveEntityRot(p) => {
                self.world.entities.rotate(&p);
            }
            PlayEvent::RotateHead(p) => {
                self.world.entities.rotate_head(&p);
            }
            PlayEvent::SyncEntityPosition(p) => {
                self.world.entities.sync_position(&p);
            }
            PlayEvent::TeleportEntity(p) => {
                self.world.entities.teleport(&p);
            }
            PlayEvent::MoveMinecart(p) => {
                self.world.entities.move_minecart(&p);
            }
            PlayEvent::Passengers(p) => {
                self.world.entities.set_passengers(&p);
            }
            PlayEvent::Attributes(p) => {
                self.world.entities.update_attributes(&p);
            }
            PlayEvent::MobEffect(p) => {
                self.world.entities.update_effect(&p);
            }
            PlayEvent::RemoveMobEffect(p) => {
                self.world.entities.remove_effect(&p);
            }
            PlayEvent::SetEntityData(p) => {
                self.world.entities.apply_metadata(&p);
                if p.entity_id == self.local.entity_id() {
                    self.apply_own_pose(&p);
                }
            }
            PlayEvent::SetEquipment(p) => {
                self.world.entities.apply_equipment(&p);
            }
            PlayEvent::PlayerInfoUpdate(p) => self.world.players.apply_update(&p),
            PlayEvent::PlayerInfoRemove(p) => {
                self.world.players.apply_remove(&p);
            }
            PlayEvent::Animate(p) if p.animation == 0 || p.animation == 3 => {
                self.entities.event(p.entity_id, MotionEvent::Swing);
            }
            PlayEvent::HurtAnimation(p) => {
                self.entities.event(p.entity_id, MotionEvent::Hurt);
            }
            PlayEvent::TakeItemEntity(take) => {
                if let Some(entity) = self.world.entities.get(take.item_entity_id) {
                    self.sounds.on_item_pickup(entity.position);
                }
            }
            PlayEvent::Sound(packet) => self.sounds.on_sound(&packet),
            PlayEvent::SoundEntity(packet) => {
                let at = self.sound_position(packet.entity_id);
                self.sounds.on_entity_sound(&packet, at);
            }
            PlayEvent::StopSound(packet) => self.sounds.on_stop_sound(&packet),
            PlayEvent::Explosion(explosion) => self.sounds.on_explosion(&explosion),
            PlayEvent::LevelEvent(packet) => {
                self.sounds.on_level_event(&packet, &self.assets.registry);
                if packet.event == LEVEL_EVENT_BLOCK_BREAK {
                    let at = [packet.location.x, packet.location.y, packet.location.z];
                    if let Some(texture) = self.particle_texture(packet.data as BlockState) {
                        self.particles.destroy(at, texture);
                    }
                }
            }
            _ => {}
        }
    }

    fn sound_position(&self, entity_id: i32) -> Option<[f64; 3]> {
        if entity_id == self.local.entity_id() {
            let eye = self.local.eye();
            return Some([eye.x, eye.y - EYE_HEIGHT, eye.z]);
        }
        self.world
            .entities
            .get(entity_id)
            .map(|entity| entity.position)
    }

    fn teleport(&mut self, sync: &SyncPosition) {
        let relative = |bit: u32| sync.relative & (1 << bit) != 0;
        let eye = self.camera.eye();
        let [x, y, z] = sync.position;
        let eye = DVec3::new(
            if relative(0) { eye.x + x } else { x },
            if relative(1) {
                eye.y + y
            } else {
                y + EYE_HEIGHT
            },
            if relative(2) { eye.z + z } else { z },
        );
        let current_yaw = 180.0 - self.camera.yaw.to_degrees();
        let current_pitch = -self.camera.pitch.to_degrees();
        let yaw = if relative(3) {
            current_yaw + sync.yaw
        } else {
            sync.yaw
        };
        let pitch = if relative(4) {
            current_pitch + sync.pitch
        } else {
            sync.pitch
        };
        self.camera.set_eye(eye);
        self.camera.yaw = (180.0 - yaw).to_radians();
        self.camera.pitch = (-pitch)
            .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES)
            .to_radians();
    }

    fn mark_section(&mut self, pos: SectionPos) {
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        if pos.y >= min && pos.y < min + sections {
            self.dirty.insert(pos);
        }
    }

    fn mark_section_with_neighbours(&mut self, pos: SectionPos) {
        self.mark_section(pos);
        for (dx, dy, dz) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            self.mark_section(SectionPos {
                x: pos.x + dx,
                y: pos.y + dy,
                z: pos.z + dz,
            });
        }
    }

    fn mark_block(&mut self, x: i32, y: i32, z: i32) {
        let pos = SectionPos {
            x: x >> 4,
            y: y >> 4,
            z: z >> 4,
        };
        self.mark_section(pos);
        let edge = |local: i32| match local {
            0 => -1,
            15 => 1,
            _ => 0,
        };
        let (ex, ey, ez) = (edge(x & 15), edge(y & 15), edge(z & 15));
        if ex != 0 {
            self.mark_section(SectionPos {
                x: pos.x + ex,
                ..pos
            });
        }
        if ey != 0 {
            self.mark_section(SectionPos {
                y: pos.y + ey,
                ..pos
            });
        }
        if ez != 0 {
            self.mark_section(SectionPos {
                z: pos.z + ez,
                ..pos
            });
        }
    }

    fn mark_column(&mut self, chunk_x: i32, chunk_z: i32) {
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (x, z) = (chunk_x + dx, chunk_z + dz);
            if self.world.column(x, z).is_none() {
                continue;
            }
            for y in min..min + sections {
                self.dirty.insert(SectionPos { x, y, z });
            }
        }
    }

    fn drop_column(&mut self, chunk_x: i32, chunk_z: i32) {
        self.dirty
            .retain(|pos| pos.x != chunk_x || pos.z != chunk_z);
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        for y in min..min + sections {
            gfx.renderer.world_mut().remove_section(SectionPos {
                x: chunk_x,
                y,
                z: chunk_z,
            });
        }
    }

    fn mesh_dirty(&mut self) {
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        if self.dirty.is_empty() {
            return;
        }
        let eye = self.camera.eye();
        let (cx, cz) = ((eye.x.floor() as i32) >> 4, (eye.z.floor() as i32) >> 4);
        let mut queue: Vec<SectionPos> = self.dirty.iter().copied().collect();
        queue.sort_unstable_by_key(|pos| {
            std::cmp::Reverse((pos.x - cx).abs().max((pos.z - cz).abs()))
        });
        let begun = Instant::now();
        while let Some(pos) = queue.pop() {
            self.dirty.remove(&pos);
            let mesh = self.mesher.mesh_section(
                &self.world,
                &self.assets.registry,
                &self.assets.models,
                pos,
            );
            let world = gfx.renderer.world_mut();
            if !mesh.is_empty() || world.contains_section(pos) {
                world.upload_section(pos, &mesh);
            }
            if begun.elapsed() >= MESH_BUDGET {
                break;
            }
        }
    }

    fn step_player(&mut self, dt: f32) {
        let input = if self.playing() {
            self.controls.input()
        } else {
            Input::default()
        };
        let collider = WorldCollider::new(&self.world, &self.assets.registry);
        self.local.advance(dt, input, &collider, &mut self.outgoing);
        let sender = self.net.as_ref().map(|net| net.sender.clone());
        for packet in self.outgoing.drain(..) {
            if matches!(packet, Outgoing::Interact(InteractionPacket::Swing(_))) {
                self.hand.swing();
            }
            let Some(sender) = &sender else {
                break;
            };
            if let Err(error) = packet.send(sender) {
                log::warn!("cannot send a packet: {error}");
                break;
            }
        }
        self.outgoing.clear();
        // Vanilla widens the view while sprinting and eases toward the new
        // value; the step here is frame-rate independent.
        let target = if self.local.sprinting() {
            1.15
        } else if self.local.flying() {
            1.1
        } else {
            1.0
        };
        let ease = 1.0 - 0.5f32.powf(dt / 0.05);
        self.fov_scale += (target - self.fov_scale) * ease;
        if self.local.is_positioned() {
            self.camera.set_eye(self.local.eye());
            self.camera.yaw = (180.0 - self.local.yaw()).to_radians();
            self.camera.pitch = (-self.local.pitch())
                .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES)
                .to_radians();
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        self.drain_network(event_loop);
        if self.freecam {
            let speed = if self.controls.fast() {
                FLY_SPEED * FAST_FLY_FACTOR
            } else {
                FLY_SPEED
            };
            self.camera.translate(self.controls.movement(), dt, speed);
        } else {
            self.step_player(dt);
        }
        let eye = self.camera.eye();
        self.sounds
            .set_listener(eye, 180.0 - self.camera.yaw.to_degrees());
        self.mesh_dirty();
        self.day.advance(dt);
        self.debug.frames.advance(dt);
        self.hand.advance(dt);
        let hand_visible = self.in_world_view() && !self.hud_hidden;
        let hit = self.crosshair_hit();
        let target = hit.map(|hit| hit.pos);
        self.tick_particles(dt, hit);
        let (outline, crack) = self.block_overlay(target);
        let debug_snapshot = self.debug.shown().then(|| self.debug_snapshot(target));
        if let Some(gfx) = &mut self.gfx {
            // The sky's void darkening counts from the world floor (y 0 in
            // 1.8.9, the dimension's minimum here).
            gfx.renderer.set_sky_state(SkyState {
                time: self.day.time(),
                eye_y: (eye.y - f64::from(self.world.dimension.min_y)) as f32,
                flat: self.flat_world,
                ..SkyState::default()
            });
            let batch = gfx.renderer.particle_batch_mut();
            batch.clear();
            let partial = f64::from(self.particle_clock / PARTICLE_TICK);
            self.particles.fill(batch, partial);
            gfx.renderer.set_outline_boxes(&outline);
            let (cube, faces) = match &crack {
                Some(v774_overlay::BlockCrack::Cube(cube)) => (Some(*cube), None),
                Some(v774_overlay::BlockCrack::Faces(faces)) => (None, Some(faces.clone())),
                None => (None, None),
            };
            gfx.renderer.set_cracks(cube.as_slice());
            gfx.renderer.set_face_cracks(faces.as_slice());
            for (slot, image) in self.entities.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            if hand_visible {
                let uuid = self
                    .player
                    .session
                    .as_ref()
                    .and_then(|session| parse_uuid(&session.uuid))
                    .unwrap_or(0);
                let [x, y, z] = self.local.eye().to_array().map(|v| v.floor() as i32);
                let brightness = self.world.sky_light(x, y, z).map_or(1.0, |sky| {
                    f32::from(sky.max(self.world.block_light(x, y, z).unwrap_or(0))) / 15.0
                });
                let scene = HandScene {
                    item: self.world.held_item_name(),
                    skin: self.entities.own_skin(&self.world, uuid),
                    brightness,
                    yaw: self.local.yaw(),
                    pitch: self.local.pitch(),
                };
                let upload = self.hand.fill(
                    &scene,
                    entities::held_item_slot(),
                    |name| {
                        let dir = MinecraftDir::locate().ok()?;
                        dir.version(VERSION_ID).ok()?.held_item_v774(name)
                    },
                    gfx.renderer.hand_v774_mut(),
                );
                if let Some(upload) = upload
                    && !gfx.renderer.write_entity_v774_texture(
                        upload.slot,
                        upload.size,
                        &upload.rgba,
                    )
                {
                    log::warn!("held item texture rejected");
                }
            } else {
                gfx.renderer.hand_v774_mut().clear();
            }
            let size = gfx.window.inner_size();
            let aspect = size.width as f32 / (size.height.max(1) as f32);
            let scene = entities::EntityScene {
                world: &self.world,
                camera: &self.camera,
                aspect,
                dt,
                local_id: self.local.entity_id(),
                render_distance: self.render_distance,
            };
            let eye = self.camera.eye();
            self.entities.prepare_items(
                &self.world,
                [eye.x, eye.y, eye.z],
                f64::from(self.render_distance) * 16.0 + 16.0,
                &mut |name| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID).ok()?.held_item_v774(name)
                },
            );
            self.entities.fill(&scene, gfx.renderer.entities_v774_mut());
            for (slot, image) in self.entities.drain_item_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            let mut input = HudInput::from_player(&self.local, self.grabbed, self.freecam);
            self.assets.icons.begin_frame();
            let renderer = &gfx.renderer;
            let icon_cache = &mut self.assets.icons;
            let mut resolve = |name: &str| {
                icon_cache.slot(name, &mut |slot, image| {
                    renderer.set_server_icon(slot, image)
                })
            };
            let icons = menu_icons(
                &self.world.inventory,
                &self.world.registries,
                &self.assets.items,
                &mut resolve,
            );
            input
                .hotbar
                .copy_from_slice(&icons[MENU_HOTBAR_FIRST..MENU_HOTBAR_END]);
            let (carried, grid) = match (&self.creative, self.inventory_open) {
                (Some(creative), true) => {
                    let lookups = &self.world.registries;
                    let items = &self.assets.items;
                    let carried = slot_icon(creative.cursor(), lookups, items, &mut resolve);
                    let grid = creative
                        .grid_icons(&mut |id| item_icon(id, 1, lookups, items, &mut resolve));
                    (carried, grid)
                }
                (None, true) => {
                    let carried = slot_icon(
                        &self.world.inventory.cursor,
                        &self.world.registries,
                        &self.assets.items,
                        &mut resolve,
                    );
                    (carried, Vec::new())
                }
                _ => (SlotIcon::EMPTY, Vec::new()),
            };
            let table = (self.inventory_open && table_open(&self.world.inventory)).then(|| {
                table_icons(
                    &self.world.inventory,
                    &self.world.registries,
                    &self.assets.items,
                    &mut resolve,
                )
            });
            let block = block_screen(&self.world.inventory)
                .filter(|_| self.inventory_open)
                .map(|screen| {
                    let icons = v774_blocks::icons(
                        screen,
                        &self.world.inventory,
                        &self.world.registries,
                        &self.assets.items,
                        &mut resolve,
                    );
                    let progress = v774_blocks::furnace_progress(&self.world.inventory);
                    (screen, icons, progress)
                });
            self.hud.advance(dt, &input);
            self.death.advance(dt);
            let (width, height) = gfx.renderer.size();
            let scale = crate::hud::gui_scale(width, height);
            let ui = gfx.renderer.ui_mut();
            ui.begin(width, height, scale);
            if let Some(worlds) = &self.worlds {
                let cursor = (
                    self.cursor.0 / scale.max(1.0),
                    self.cursor.1 / scale.max(1.0),
                );
                worlds.draw(ui, cursor);
                gfx.renderer.render(&self.camera);
                return;
            }
            if !self.death.screen_open() && !self.hud_hidden {
                self.hud.draw(ui, &input);
                if let Some(snapshot) = &debug_snapshot {
                    self.debug.draw(ui, snapshot);
                }
            }
            if self.inventory_open {
                let mouse = (self.cursor.0 / scale, self.cursor.1 / scale);
                match &self.creative {
                    Some(creative) => creative.draw(
                        ui,
                        mouse,
                        &grid,
                        &icons[MENU_HOTBAR_FIRST..MENU_HOTBAR_END],
                        carried,
                    ),
                    None => match (&table, &block) {
                        (Some(table), _) => draw_table(ui, table, carried, mouse),
                        (None, Some((screen, block_icons, progress))) => {
                            v774_blocks::draw(ui, *screen, block_icons, carried, mouse, *progress);
                        }
                        (None, None) => draw_inventory(ui, &icons, carried, mouse),
                    },
                }
            }
            self.chat.draw(ui, now);
            let cursor = (
                self.cursor.0 / scale.max(1.0),
                self.cursor.1 / scale.max(1.0),
            );
            self.death.draw(ui, self.local.hardcore(), cursor);
            self.pause.draw(ui, cursor, &self.options);
            self.camera.fov_y = (self.options.fov * self.fov_scale).to_radians();
            if self.screenshot_pending {
                gfx.renderer.request_screenshot();
            }
            gfx.renderer.render(&self.camera);
        }
        if std::mem::take(&mut self.screenshot_pending) {
            self.save_screenshot(now);
        }
    }

    fn in_world_view(&self) -> bool {
        !self.freecam
            && self.worlds.is_none()
            && self.local.is_positioned()
            && !self.death.screen_open()
    }

    fn crosshair_hit(&self) -> Option<BlockHit> {
        if !self.in_world_view() {
            return None;
        }
        let collider = WorldCollider::new(&self.world, &self.assets.registry);
        self.local.crosshair_hit(&collider)
    }

    /// The particle texture and tint of a block state, `None` for air,
    /// liquids and states without a model.
    fn particle_texture(&self, state: BlockState) -> Option<Texture> {
        let assets = &self.assets;
        let model = assets
            .models
            .model(state)
            .filter(|model| !model.is_liquid)?;
        let rect = *assets.tiles.get(usize::from(model.particle))?;
        if rect[2] <= rect[0] || rect[3] <= rect[1] {
            return None;
        }
        let name = assets
            .registry
            .block(state)
            .map_or("", |entry| &entry.short_name);
        let mesher_rgb = (model.tint_kind != TintKind::None).then(|| tint_rgb(model.tint_kind));
        Some(Texture {
            rect,
            tint: v774_particles::tint_of(name, mesher_rgb),
        })
    }

    /// Runs the particles at 20 ticks a second and, while a block is being
    /// mined, adds a speck on the face under the crosshair each tick.
    fn tick_particles(&mut self, dt: f32, hit: Option<BlockHit>) {
        self.particle_clock += dt;
        let mut ticks = 0;
        while self.particle_clock >= PARTICLE_TICK {
            self.particle_clock -= PARTICLE_TICK;
            ticks = (ticks + 1).min(MAX_PARTICLE_TICKS);
        }
        let digging = self
            .local
            .dig_progress()
            .filter(|_| self.in_world_view())
            .and_then(|(pos, _)| hit.filter(|hit| hit.pos == [pos.x, pos.y, pos.z]));
        let collider = WorldCollider::new(&self.world, &self.assets.registry);
        for _ in 0..ticks {
            self.particles.tick(&collider, |x, y, z| {
                [
                    self.world.sky_light(x, y, z).unwrap_or(15),
                    self.world.block_light(x, y, z).unwrap_or(0),
                ]
            });
            let Some(hit) = digging else {
                continue;
            };
            let [x, y, z] = hit.pos;
            let state = self.world.block(x, y, z);
            let Some(texture) = state.and_then(|state| self.particle_texture(state)) else {
                continue;
            };
            let shape =
                v774_overlay::shape_boxes(&self.assets.models, &self.assets.registry, state);
            self.particles.hit(
                hit.pos,
                hit.face.id() as u8,
                v774_overlay::bounds(&shape),
                texture,
            );
        }
    }

    fn block_overlay(
        &self,
        target: Option<[i32; 3]>,
    ) -> (Vec<(Vec3, Vec3)>, Option<v774_overlay::BlockCrack>) {
        let dig = self
            .local
            .dig_progress()
            .filter(|_| self.in_world_view())
            .map(|(pos, progress)| ([pos.x, pos.y, pos.z], progress));
        let state_at = |[x, y, z]: [i32; 3]| self.world.block(x, y, z);
        let assets = &self.assets;
        let outline = target.map_or_else(Vec::new, |block| {
            let shape =
                v774_overlay::shape_boxes(&assets.models, &assets.registry, state_at(block));
            v774_overlay::outline(block, &shape)
        });
        let crack = v774_overlay::crack(
            dig,
            &assets.models,
            &assets.registry,
            dig.and_then(|(block, _)| state_at(block)),
        );
        (outline, crack)
    }

    fn debug_snapshot(&self, target: Option<[i32; 3]>) -> v774_debug::Snapshot {
        let position = self.local.position();
        let [bx, by, bz] = position.map(|v| v.floor() as i32);
        let light = self
            .world
            .sky_light(bx, by, bz)
            .map(|sky| (sky, self.world.block_light(bx, by, bz).unwrap_or(0)));
        let biome = self
            .world
            .biome(bx, by, bz)
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| self.world.registries.name(v774_debug::BIOME_REGISTRY, id))
            .map(str::to_owned);
        let target = target.and_then(|[tx, ty, tz]| {
            let state = self.world.block(tx, ty, tz)?;
            Some(v774_debug::Target {
                block: [tx, ty, tz],
                state_name: self.assets.registry.state_name(state)?,
            })
        });
        v774_debug::Snapshot {
            fps: self.debug.frames.fps(),
            position,
            yaw: self.local.yaw(),
            pitch: self.local.pitch(),
            light,
            biome,
            chunks: self.world.len(),
            target,
        }
    }

    fn save_screenshot(&mut self, now: Instant) {
        let Some(shot) = self
            .gfx
            .as_mut()
            .and_then(|gfx| gfx.renderer.take_screenshot())
        else {
            return;
        };
        let saved = MinecraftDir::locate()
            .map_err(anyhow::Error::from)
            .and_then(|dir| {
                crate::screenshot::save(
                    &dir.root().join("screenshots"),
                    &shot,
                    std::time::SystemTime::now(),
                )
            });
        let line = match saved {
            Ok(path) => {
                log::info!("saved screenshot {}", path.display());
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                format!("Saved screenshot as {name}")
            }
            Err(error) => format!("Failed to save screenshot: {error:#}"),
        };
        self.chat.local_message(&line, now);
    }

    fn send<P: Packet>(&self, packet: &P, what: &str) {
        if let Some(net) = &self.net
            && let Err(error) = net.sender.send(packet)
        {
            log::warn!("cannot send {what}: {error}");
        }
    }

    /// Starts the integrated server for a saved world and joins it.
    fn enter_world(&mut self, folder: &str) {
        let result = (|| -> Result<(crate::v774_host::Hosted, Net)> {
            let hosted = crate::v774_host::open_world(
                folder,
                mako_integrated_server::v774::HostConfig::localhost(0),
            )?;
            let address = format!("127.0.0.1:{}", hosted.address().port());
            let target = Target::parse(&address, &self.player.name)?
                .with_session(self.player.session.clone());
            let net = connect(&target)?;
            Ok((hosted, net))
        })();
        match result {
            Ok((hosted, net)) => {
                self.hosted = Some(hosted);
                self.net = Some(net);
                self.worlds = None;
                self.set_grab(true);
            }
            Err(error) => {
                log::warn!("cannot open the world {folder}: {error:#}");
                if let Some(worlds) = &mut self.worlds {
                    worlds.show_error(format!("Cannot open the world: {error:#}"));
                }
            }
        }
    }

    /// Leaves the singleplayer world: the server saves it while shutting down.
    fn leave_world(&mut self) {
        self.set_grab(false);
        let net = self.net.take();
        if let Some(hosted) = self.hosted.take() {
            drop(hosted);
        }
        drop(net);
        self.pause.close();
        self.close_inventory();
        self.death = Death::default();
        self.local = LocalPlayer::new();
        self.outgoing.clear();
        self.reset_world(Dimension::OVERWORLD);
        self.worlds = Some(WorldScreen::new(crate::v774_host::saves()));
    }

    fn world_action(&mut self, action: WorldAction, event_loop: &ActiveEventLoop) {
        match action {
            WorldAction::None => {}
            WorldAction::Play(folder) => self.enter_world(&folder),
            WorldAction::Quit => event_loop.exit(),
        }
    }

    /// The player is in the world: no screen, chat or menu owns the input.
    fn playing(&self) -> bool {
        self.grabbed
            && !self.chat.is_open()
            && !self.pause.is_open()
            && !self.inventory_open
            && !self.death.screen_open()
    }

    fn open_pause(&mut self) {
        self.close_inventory();
        self.pause.open();
        self.set_grab(false);
    }

    fn apply_options(&mut self, save: bool) {
        self.controls.apply_options(&self.options);
        self.set_fullscreen(self.options.fullscreen);
        if save && let Err(error) = self.options.save(crate::app::options_path().as_deref()) {
            log::warn!("cannot save options: {error}");
        }
    }

    fn set_fullscreen(&mut self, on: bool) {
        if let Some(gfx) = &self.gfx {
            let want = on.then_some(Fullscreen::Borderless(None));
            if gfx.window.fullscreen().is_some() != on {
                gfx.window.set_fullscreen(want);
            }
        }
    }

    fn pause_action(&mut self, action: PauseAction, event_loop: &ActiveEventLoop) {
        match action {
            PauseAction::None => {}
            PauseAction::Resume => self.set_grab(true),
            PauseAction::Quit if self.singleplayer => self.leave_world(),
            PauseAction::Quit => event_loop.exit(),
            PauseAction::Options { save } => self.apply_options(save),
        }
    }

    /// Runs a bound action the player triggered while in the world.
    fn action(&mut self, action: Action, pressed: bool) {
        if !pressed {
            if action == Action::Attack && !self.freecam {
                self.local.release_attack(&mut self.outgoing);
            }
            if action == Action::Use && !self.freecam {
                self.local.release_use(&mut self.outgoing);
            }
            return;
        }
        match action {
            Action::Attack if !self.freecam => {
                let collider = WorldCollider::new(&self.world, &self.assets.registry);
                self.local.press_attack(&collider, &mut self.outgoing);
            }
            Action::Use if !self.freecam => {
                let collider = WorldCollider::new(&self.world, &self.assets.registry);
                self.local.press_use(&collider, &mut self.outgoing);
            }
            Action::PickBlock if !self.freecam => self.pick_block(),
            Action::Drop if !self.freecam => self.drop_item(self.ctrl),
            Action::Inventory if !self.freecam => {
                self.inventory_open = true;
                self.creative = (self.local.game_mode() == GAME_MODE_CREATIVE)
                    .then(|| Creative::new(&self.assets.items, &self.assets.language));
                self.set_grab(false);
            }
            Action::Chat | Action::Command => {
                let prefix = if action == Action::Command { "/" } else { "" };
                self.chat.open(prefix, Instant::now());
                self.set_grab(false);
            }
            Action::Hotbar(slot) if !self.freecam => {
                self.local.select_slot(i16::from(slot), &mut self.outgoing);
            }
            Action::Screenshot => self.screenshot_pending = true,
            Action::Fullscreen => {
                self.options.fullscreen = !self.options.fullscreen;
                self.apply_options(true);
            }
            _ => {}
        }
    }

    fn pick_block(&mut self) {
        let collider = WorldCollider::new(&self.world, &self.assets.registry);
        let Some(hit) = self.local.crosshair_hit(&collider) else {
            return;
        };
        let packet = PickItemFromBlock {
            position: BlockPos {
                x: hit.pos[0],
                y: hit.pos[1],
                z: hit.pos[2],
            },
            include_data: self.ctrl,
        };
        self.send(&packet, "pick block");
    }

    fn drop_item(&mut self, whole_stack: bool) {
        let packet = PlayerAction {
            status: if whole_stack {
                ACTION_DROP_STACK
            } else {
                ACTION_DROP_ITEM
            },
            location: BlockPos { x: 0, y: 0, z: 0 },
            face: 0,
            sequence: 0,
        };
        self.send(&packet, "drop item");
    }

    fn swap_hands(&mut self) {
        let packet = PlayerAction {
            status: ACTION_SWAP_HANDS,
            location: BlockPos { x: 0, y: 0, z: 0 },
            face: 0,
            sequence: 0,
        };
        self.send(&packet, "swap hands");
    }

    fn scroll_hotbar(&mut self, notches: i32) {
        if notches == 0 || self.freecam {
            return;
        }
        // Wheel down moves right, like vanilla.
        let slot = (i32::from(self.local.selected_slot()) - notches).rem_euclid(9);
        self.local.select_slot(slot as i16, &mut self.outgoing);
    }

    fn gui_geometry(&self) -> ((f32, f32), (f32, f32)) {
        let Some(gfx) = &self.gfx else {
            return ((0.0, 0.0), (0.0, 0.0));
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::gui_scale(width, height).max(1.0);
        let size = (width as f32 / scale, height as f32 / scale);
        let cursor = (self.cursor.0 / scale, self.cursor.1 / scale);
        (size, cursor)
    }

    fn respawn_click(&mut self, cursor: (f32, f32), size: (f32, f32)) {
        if let Some(command) = self.death.click(cursor, size, self.local.hardcore()) {
            self.outgoing.push(Outgoing::Command(command));
        }
    }

    fn respawn_key(&mut self) {
        if let Some(command) = self.death.perform_respawn(self.local.hardcore()) {
            self.outgoing.push(Outgoing::Command(command));
        }
    }
}

impl ApplicationHandler for Game {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        match self.open_graphics(event_loop) {
            Ok(gfx) => self.gfx = Some(gfx),
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(false) if self.worlds.is_some() => {}
            WindowEvent::Focused(false) => {
                self.controls.clear();
                self.debug.release_keys();
                // Vanilla pauses when the window loses focus while in the world.
                if self.playing() {
                    self.open_pause();
                } else {
                    self.set_grab(false);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                if self.pause.is_open() {
                    let (size, cursor) = self.gui_geometry();
                    let action = self.pause.drag(cursor, size, &mut self.options);
                    self.pause_action(action, event_loop);
                }
                if self.inventory_open {
                    let (size, cursor) = self.gui_geometry();
                    if let Some(creative) = &mut self.creative {
                        creative.drag(cursor, size);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = crate::app::wheel_notches(delta);
                if self.worlds.is_some() {
                    let (size, _) = self.gui_geometry();
                    if let Some(worlds) = &mut self.worlds {
                        worlds.scroll(notches, size.1);
                    }
                } else if self.inventory_open {
                    if let Some(creative) = &mut self.creative {
                        creative.scroll(notches);
                    }
                } else if self.playing() {
                    self.scroll_hotbar(notches);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if self.worlds.is_some() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        let action = self
                            .worlds
                            .as_mut()
                            .map_or(WorldAction::None, |worlds| worlds.press(cursor, size));
                        self.world_action(action, event_loop);
                    }
                    return;
                }
                if self.pause.is_open() {
                    if button == MouseButton::Left {
                        if pressed {
                            let (size, cursor) = self.gui_geometry();
                            let action = self.pause.press(cursor, size, &mut self.options);
                            self.pause_action(action, event_loop);
                        } else {
                            self.pause.release();
                        }
                    }
                    return;
                }
                if self.inventory_open {
                    if self.creative.is_some() {
                        self.creative_click(button, pressed);
                    } else if pressed {
                        self.inventory_click(button);
                    }
                    return;
                }
                if self.death.screen_open() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        self.respawn_click(cursor, size);
                    }
                    return;
                }
                if self.chat.is_open() {
                    return;
                }
                if !self.grabbed {
                    if pressed && button == MouseButton::Left {
                        self.set_grab(true);
                    }
                    return;
                }
                let Some(bind) = Bind::mouse(button) else {
                    return;
                };
                for action in self
                    .controls
                    .bind_changed(bind, pressed, false, Instant::now())
                {
                    self.action(action, pressed);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                let pressed = event.state == ElementState::Pressed;
                if let Some(worlds) = &mut self.worlds {
                    if pressed {
                        let action = worlds.key(code, event.text.as_deref());
                        self.world_action(action, event_loop);
                    }
                    return;
                }
                if self.chat.is_open() {
                    if pressed {
                        let outcome = self.chat.key(
                            code,
                            event.text.as_deref(),
                            self.ctrl,
                            self.shift,
                            event.repeat,
                        );
                        if let Some(send) = outcome.send
                            && let Some(net) = &self.net
                            && let Err(error) = send.deliver(&net.sender)
                        {
                            log::warn!("cannot send a chat packet: {error}");
                        }
                        if outcome.closed {
                            self.set_grab(true);
                        }
                    }
                    return;
                }
                if pressed && code == KeyCode::Escape {
                    if self.pause.is_open() {
                        let action = self.pause.escape();
                        self.pause_action(action, event_loop);
                    } else if self.inventory_open {
                        if !self.creative.as_mut().is_some_and(Creative::stop_typing) {
                            self.close_inventory();
                            self.set_grab(true);
                        }
                    } else if !self.death.screen_open() || self.local.hardcore() {
                        // A hardcore death has no respawn; the pause menu is the way out.
                        self.open_pause();
                    }
                    return;
                }
                if self.pause.is_open() {
                    return;
                }
                if self.death.screen_open() {
                    if pressed && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
                        self.respawn_key();
                    }
                    return;
                }
                if self.inventory_open {
                    if let Some(creative) = self.creative.as_mut().filter(|c| c.typing()) {
                        if pressed {
                            creative.key(code, event.text.as_deref());
                        }
                        return;
                    }
                    if pressed
                        && !event.repeat
                        && self.options.keys.get(Action::Inventory) == Bind::Key(code)
                    {
                        self.close_inventory();
                        self.set_grab(true);
                    }
                    return;
                }
                if self.debug.key(code, pressed, event.repeat) {
                    return;
                }
                if pressed && !event.repeat {
                    match code {
                        KeyCode::F1 => self.hud_hidden = !self.hud_hidden,
                        // Swap with offhand has no 1.8.9 bind; vanilla's default is F.
                        KeyCode::KeyF if !self.freecam => self.swap_hands(),
                        _ => {}
                    }
                }
                let now = Instant::now();
                for action in
                    self.controls
                        .bind_changed(Bind::Key(code), pressed, event.repeat, now)
                {
                    if !event.repeat {
                        self.action(action, pressed);
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.ctrl = state.control_key();
                self.shift = state.shift_key();
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
            && !self.pause.is_open()
        {
            if self.freecam {
                self.camera.rotate(delta.0 as f32, delta.1 as f32);
            } else {
                let (yaw, pitch) = self.controls.look(delta.0, delta.1);
                self.local.turn(yaw, pitch);
            }
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(gfx) = &self.gfx {
            gfx.window.request_redraw();
        }
    }
}
