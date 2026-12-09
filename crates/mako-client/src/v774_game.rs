use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use glam::{DVec3, Vec3};
use mako_assets::{BlockAtlas, MinecraftDir};
use mako_physics_v774::{Input, WorldCollider};
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySender, PlaySession};
use mako_render::v774::{MesherV774, ModelSetV774};
use mako_render::{Camera, MoveInput, Renderer, TerrainSettings};
use mako_world::SectionPos;
use mako_world_v774::{BlockRegistry, Dimension, World};
use rustc_hash::FxHashSet;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::net::Target;
use crate::v774_join;
use crate::v774_player::{LocalPlayer, Outgoing};

const VERSION_ID: &str = "1.21.11";
const EYE_HEIGHT: f64 = 1.62;
const FLY_SPEED: f32 = 10.0;
const FAST_FLY_FACTOR: f32 = 4.0;
const MESH_BUDGET: Duration = Duration::from_millis(4);
const MAX_EVENTS_PER_FRAME: usize = 512;
const MAX_PITCH_DEGREES: f32 = 89.0;
const DEFAULT_RENDER_DISTANCE: u32 = 8;

enum NetMessage {
    Event(Box<PlayEvent>),
    Dimension(Dimension),
    Closed(String),
}

struct Assets {
    registry: BlockRegistry,
    models: ModelSetV774,
    atlas: BlockAtlas,
    tiles: Vec<[f32; 4]>,
}

#[derive(Default)]
struct Keys {
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    fast: bool,
}

impl Keys {
    fn set(&mut self, code: KeyCode, pressed: bool) {
        match code {
            KeyCode::KeyW => self.forward = pressed,
            KeyCode::KeyS => self.back = pressed,
            KeyCode::KeyA => self.left = pressed,
            KeyCode::KeyD => self.right = pressed,
            KeyCode::Space => self.up = pressed,
            KeyCode::ShiftLeft => self.down = pressed,
            KeyCode::ControlLeft => self.fast = pressed,
            _ => {}
        }
    }

    fn input(&self) -> Input {
        Input {
            forward: self.forward,
            backward: self.back,
            left: self.left,
            right: self.right,
            jump: self.up,
            shift: self.down,
            sprint: self.fast,
            using_item: false,
        }
    }

    fn movement(&self) -> MoveInput {
        let axis = |positive: bool, negative: bool| f32::from(positive) - f32::from(negative);
        MoveInput {
            forward: axis(self.forward, self.back),
            right: axis(self.right, self.left),
            up: axis(self.up, self.down),
        }
    }
}

struct Gfx {
    window: Arc<Window>,
    renderer: Renderer,
}

struct Game {
    target_name: String,
    rx: Receiver<NetMessage>,
    assets: Assets,
    world: World,
    mesher: MesherV774,
    dirty: FxHashSet<SectionPos>,
    camera: Camera,
    keys: Keys,
    grabbed: bool,
    last_frame: Instant,
    gfx: Option<Gfx>,
    failure: Option<anyhow::Error>,
    render_distance: u32,
    freecam: bool,
    local: LocalPlayer,
    sender: PlaySender,
    outgoing: Vec<Outgoing>,
}

pub fn run(target: &Target, freecam: bool) -> Result<()> {
    let assets = load_assets()?;
    let options = ConnectOptions::default();
    log::info!("connecting to {}:{}", target.host, target.port);
    let play = v774_join::connect(target, &options)?;
    let sender = play.sender();
    let (tx, rx) = mpsc::channel();
    spawn_network(play, options, tx)?;

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut game = Game {
        target_name: format!("{}:{}", target.host, target.port),
        rx,
        assets,
        world: World::new(Dimension::OVERWORLD),
        mesher: MesherV774::with_settings(TerrainSettings::default()),
        dirty: FxHashSet::default(),
        camera: Camera::new(Vec3::new(0.0, 100.0, 0.0), 0.0, 0.0),
        keys: Keys::default(),
        grabbed: false,
        last_frame: Instant::now(),
        gfx: None,
        failure: None,
        render_distance: DEFAULT_RENDER_DISTANCE,
        freecam,
        local: LocalPlayer::new(),
        sender,
        outgoing: Vec::new(),
    };
    event_loop.run_app(&mut game)?;
    match game.failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn load_assets() -> Result<Assets> {
    let dir = MinecraftDir::locate().context("cannot find the Minecraft folder")?;
    let report = dir.blocks_report_path(VERSION_ID).with_context(|| {
        format!("no blocks report for {VERSION_ID}; run the Mojang data generator once")
    })?;
    let registry = BlockRegistry::from_file(&report)
        .map_err(|error| anyhow!("cannot read the blocks report: {error}"))?;
    let mut jar = dir
        .version(VERSION_ID)
        .with_context(|| format!("Minecraft {VERSION_ID} is not installed"))?;
    let atlas = jar
        .block_atlas()
        .context("cannot build the block texture atlas")?;
    let models = ModelSetV774::build(&registry, &mut |path| jar.read(path).ok());
    log::info!(
        "1.21.11 assets: {} block states, {} models, {} textures",
        registry.state_count(),
        models.model_count(),
        models.textures().len()
    );
    let tiles = models.tile_table(&atlas, TerrainSettings::default().fancy);
    Ok(Assets {
        registry,
        models,
        atlas,
        tiles,
    })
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
        }
    }

    fn drain_network(&mut self, event_loop: &ActiveEventLoop) {
        for _ in 0..MAX_EVENTS_PER_FRAME {
            match self.rx.try_recv() {
                Ok(NetMessage::Event(event)) => self.apply(*event),
                Ok(NetMessage::Dimension(dimension)) => self.reset_world(dimension),
                Ok(NetMessage::Closed(reason)) => {
                    self.failure = Some(anyhow!("the 1.21.11 connection ended: {reason}"));
                    event_loop.exit();
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    event_loop.exit();
                    return;
                }
            }
        }
    }

    fn reset_world(&mut self, dimension: Dimension) {
        self.world.reset(dimension);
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
        match event {
            PlayEvent::Joined(login) => {
                log::info!(
                    "joined {}: entity {}, view distance {}",
                    self.target_name,
                    login.entity_id,
                    login.view_distance
                );
                self.set_render_distance(login.view_distance);
                self.local.join(login.entity_id);
            }
            PlayEvent::ViewDistance(chunks) => self.set_render_distance(chunks),
            PlayEvent::Position(sync) if self.freecam => self.teleport(&sync),
            PlayEvent::Position(sync) => self.local.apply_position(&sync, &mut self.outgoing),
            PlayEvent::PlayerRotation(rotation) => self.local.apply_rotation(&rotation),
            PlayEvent::Abilities(abilities) => self.local.apply_abilities(
                abilities.flags,
                abilities.flying_speed,
                abilities.walking_speed,
            ),
            PlayEvent::EntityMotion(motion) => self
                .local
                .apply_velocity(motion.entity_id, motion.velocity.0),
            PlayEvent::Health(health) => self.local.set_food(health.food),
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
            PlayEvent::Respawn(_) => {
                self.dirty.clear();
                self.local.join(self.local.entity_id());
            }
            PlayEvent::Chat { text, .. } => log::info!("chat: {text}"),
            PlayEvent::PlayerChat(chat) => log::info!("chat: {}", chat.plain_text()),
            _ => {}
        }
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
        let input = if self.grabbed {
            self.keys.input()
        } else {
            Input::default()
        };
        let collider = WorldCollider::new(&self.world, &self.assets.registry);
        self.local.advance(dt, input, &collider, &mut self.outgoing);
        for packet in self.outgoing.drain(..) {
            if let Err(error) = packet.send(&self.sender) {
                log::warn!("cannot send a movement packet: {error}");
                break;
            }
        }
        self.outgoing.clear();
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
            let speed = if self.keys.fast {
                FLY_SPEED * FAST_FLY_FACTOR
            } else {
                FLY_SPEED
            };
            self.camera.translate(self.keys.movement(), dt, speed);
        } else {
            self.step_player(dt);
        }
        self.mesh_dirty();
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.render(&self.camera);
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
            WindowEvent::Focused(false) => self.set_grab(false),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !self.grabbed => self.set_grab(true),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let pressed = event.state == ElementState::Pressed;
                    if pressed && code == KeyCode::Escape {
                        self.set_grab(false);
                    }
                    self.keys.set(code, pressed);
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
        {
            if self.freecam {
                self.camera.rotate(delta.0 as f32, delta.1 as f32);
            } else {
                self.local.turn(delta.0 as f32, delta.1 as f32);
            }
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(gfx) = &self.gfx {
            gfx.window.request_redraw();
        }
    }
}
