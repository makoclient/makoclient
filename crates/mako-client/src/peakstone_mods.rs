//! Peakstone mods in the game: the catalog mods and the player's own packages the launcher stored under
//! `<config>/peakstone`, run with `peakstone-host` exactly as the standard `peakstone:mods@1.0.0` says. Each mod
//! draws in its own HUD area, sees only the permissions it declared, and a server can turn any of them off with the
//! id `peakstone:<id>`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};

use mako_mods::{ModConfig, PEAKSTONE_PREFIX, Placement};
use mako_peakstone::http::{Http, base_urls};
use mako_peakstone::mods::{self, Catalog, Folders, Installed, import_drops, installed_packages};
use mako_peakstone::store::write_atomic;
use mako_render::{Ui, rgba};
use mako_world::inventory::{ARMOR_SLOTS, ARMOR_START, HOTBAR_SIZE, HOTBAR_START, MAIN_START};
use mako_world::item_data::max_damage;
use mako_world::{ColumnPos, Effects, Inventory, World};
use peakstone_host::{
    ArmorPiece, ArmorSlot, Bind, Button, CallError, CameraMoveInput, CameraOverride, Clicks, Color,
    ColumnSample, Durability, Effect, Event, ExperienceBar, FoodBar, HealthBar, Host, HudImage,
    ItemStack, Mod, Permission, RadarEntity, Rotation, Runtime, Size, Vec3, WaypointInfo,
    WorldInfo,
};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::font::{BitmapFont, LINE};
use crate::hud_mods;
use crate::items::ItemIcons;
use crate::widgets::Rect;

pub const GAME_VERSION: &str = "1.8.9";
const DEFAULT_AREA: Size = Size {
    width: 100,
    height: 20,
};
const MAX_AREA: Size = Size {
    width: 320,
    height: 180,
};
const MARGIN: f32 = 2.0;
const GAP: f32 = 4.0;
const NO_END: i32 = 32767;
/// Ids of mods the player turned off in the Peakstone menu.
const DISABLED_FILE: &str = "disabled.json";
/// Keys the player chose for mod binds, by mod id and bind name: `"key 44"`, `"mouse 3"` or `"none"`.
const BINDS_FILE: &str = "binds.json";

/// The player's own button for each changed bind, by mod id and bind name. `None` means unbound.
type Chosen = BTreeMap<String, BTreeMap<String, Option<Button>>>;

/// What every mod may read this frame. Filled by the game before each call.
#[derive(Debug, Default)]
pub struct Frame {
    pub fps: u32,
    pub cps: Clicks,
    pub armor: Vec<ArmorPiece>,
    pub effects: Vec<Effect>,
    pub position: Option<Vec3>,
    pub facing: Option<Rotation>,
    pub health: Option<HealthBar>,
    pub food: Option<FoodBar>,
    pub experience: Option<ExperienceBar>,
    pub held: Option<ItemStack>,
    /// How many of each item number the hotbar and main inventory hold.
    pub carried: BTreeMap<u16, u32>,
    pub down: HashSet<Button>,
    pub typing: bool,
    pub own_entity: Option<i32>,
    pub world_info: WorldInfo,
    pub waypoints: Vec<WaypointInfo>,
    /// Look and scroll the player made while a mod drives the camera, in degrees and notches, until the mod reads
    /// them.
    pub look: (f32, f32),
    pub scroll: f32,
    pub movement: CameraMoveInput,
    /// The loaded world, only while the game lends it for a call into the mods.
    world: Option<World>,
}

impl Frame {
    /// Forgets the world: what `world-left` leaves behind is what a mod reads outside a world.
    fn leave_world(&mut self) {
        *self = Frame {
            fps: self.fps,
            cps: self.cps,
            typing: self.typing,
            ..Frame::default()
        };
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Draw {
    Rect {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        color: Color,
    },
    Text {
        text: String,
        x: i32,
        y: i32,
        color: Color,
        shadow: bool,
    },
    Item {
        item: u16,
        x: i32,
        y: i32,
    },
    Image(HudImage),
}

/// The game side of one mod. The library calls it only for the permissions the mod declared.
pub struct GameHost {
    frame: Rc<RefCell<Frame>>,
    camera: Option<CameraOverride>,
    font: BitmapFont,
    area: Size,
    draws: Vec<Draw>,
    settings: BTreeMap<String, String>,
    settings_file: Option<PathBuf>,
    settings_changed: bool,
}

impl GameHost {
    fn save_settings(&mut self) {
        if !self.settings_changed {
            return;
        }
        self.settings_changed = false;
        if let Some(file) = &self.settings_file
            && let Ok(json) = serde_json::to_vec(&self.settings)
        {
            let _ = write_atomic(file, &json);
        }
    }
}

fn clamp_size(size: Size) -> Size {
    Size {
        width: size.width.clamp(1, MAX_AREA.width),
        height: size.height.clamp(1, MAX_AREA.height),
    }
}

impl Host for GameHost {
    fn area(&mut self) -> Size {
        self.area
    }

    fn request_size(&mut self, size: Size) {
        self.area = clamp_size(size);
    }

    fn fill_rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
        self.draws.push(Draw::Rect {
            x,
            y,
            width,
            height,
            color,
        });
    }

    fn draw_text(&mut self, text: &str, x: i32, y: i32, color: Color, shadow: bool) {
        self.draws.push(Draw::Text {
            text: text.to_owned(),
            x,
            y,
            color,
            shadow,
        });
    }

    fn text_width(&mut self, text: &str) -> u32 {
        self.font.width(text).ceil().max(0.0) as u32
    }

    fn line_height(&mut self) -> u32 {
        LINE as u32
    }

    fn draw_item(&mut self, item: &str, x: i32, y: i32) {
        if let Some(item) = crate::chat_item::item_id(item) {
            self.draws.push(Draw::Item { item, x, y });
        }
    }

    fn is_down(&mut self, button: Button) -> bool {
        let frame = self.frame.borrow();
        !frame.typing && frame.down.contains(&button)
    }

    fn text_field_focused(&mut self) -> bool {
        self.frame.borrow().typing
    }

    fn bind_registered(&mut self, _: &Bind) {}

    fn fps(&mut self) -> u32 {
        self.frame.borrow().fps
    }

    fn cps(&mut self) -> Clicks {
        self.frame.borrow().cps
    }

    fn armor(&mut self) -> Vec<ArmorPiece> {
        self.frame.borrow().armor.clone()
    }

    fn effects(&mut self) -> Vec<Effect> {
        self.frame.borrow().effects.clone()
    }

    fn position(&mut self) -> Option<Vec3> {
        self.frame.borrow().position
    }

    fn facing(&mut self) -> Option<Rotation> {
        self.frame.borrow().facing
    }

    fn health(&mut self) -> Option<HealthBar> {
        self.frame.borrow().health
    }

    fn food(&mut self) -> Option<FoodBar> {
        self.frame.borrow().food
    }

    fn experience(&mut self) -> Option<ExperienceBar> {
        self.frame.borrow().experience
    }

    fn held_item(&mut self) -> Option<ItemStack> {
        self.frame.borrow().held.clone()
    }

    fn item_count(&mut self, item: &str) -> u32 {
        // Names only: `item_id` also reads old item numbers, which the standard does not use.
        let Some(number) = item
            .strip_prefix("minecraft:")
            .filter(|name| !name.bytes().all(|b| b.is_ascii_digit()))
            .and_then(crate::chat_item::item_id)
        else {
            return 0;
        };
        self.frame
            .borrow()
            .carried
            .get(&number)
            .copied()
            .unwrap_or(0)
    }

    fn config_get(&mut self, key: &str) -> Option<String> {
        self.settings.get(key).cloned()
    }

    fn config_set(&mut self, key: &str, value: &str) {
        // A mod may set the same value every frame; only a change is written to disk.
        if self.settings.get(key).is_some_and(|old| old == value) {
            return;
        }
        self.settings.insert(key.to_owned(), value.to_owned());
        self.settings_changed = true;
    }

    fn config_remove(&mut self, key: &str) {
        self.settings_changed |= self.settings.remove(key).is_some();
    }

    fn config_keys(&mut self) -> Vec<String> {
        self.settings.keys().cloned().collect()
    }

    fn draw_rgba(&mut self, image: HudImage) {
        self.draws.push(Draw::Image(image));
    }

    fn chunk_revision(&mut self, cx: i32, cz: i32) -> u32 {
        self.frame
            .borrow()
            .world
            .as_ref()
            .map_or(0, |world| world.column_revision(ColumnPos { x: cx, z: cz }))
    }

    fn sample_columns(
        &mut self,
        origin_x: i32,
        origin_z: i32,
        width: u32,
        height: u32,
        cave_y: Option<i32>,
        out: &mut [ColumnSample],
    ) -> bool {
        let frame = self.frame.borrow();
        let Some(world) = frame.world.as_ref().filter(|_| frame.position.is_some()) else {
            return false;
        };
        crate::peakstone_world::sample_columns(
            world, origin_x, origin_z, width, height, cave_y, out,
        )
    }

    fn world_info(&mut self) -> WorldInfo {
        self.frame.borrow().world_info.clone()
    }

    fn waypoints(&mut self) -> Vec<WaypointInfo> {
        self.frame.borrow().waypoints.clone()
    }

    fn nearby_entities(&mut self, max_distance: f32) -> Vec<RadarEntity> {
        let frame = self.frame.borrow();
        let (Some(world), Some(position)) = (frame.world.as_ref(), frame.position) else {
            return Vec::new();
        };
        crate::peakstone_world::nearby(
            world,
            frame.own_entity,
            (position.x, position.y, position.z),
            max_distance,
        )
    }

    fn camera_mouse_delta(&mut self) -> (f32, f32) {
        std::mem::take(&mut self.frame.borrow_mut().look)
    }

    fn camera_scroll_delta(&mut self) -> f32 {
        std::mem::take(&mut self.frame.borrow_mut().scroll)
    }

    fn camera_move_input(&mut self) -> CameraMoveInput {
        self.frame.borrow().movement
    }

    fn camera_set_override(&mut self, camera: CameraOverride) {
        self.camera = Some(camera);
    }

    fn camera_clear_override(&mut self) {
        self.camera = None;
    }
}

/// One installed mod as the Peakstone menu shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub id: String,
    pub name: String,
    pub version: String,
    pub local: bool,
    pub enabled: bool,
    pub permissions: Vec<String>,
    /// Why the mod is not running: refused at load, stopped by a trap or a limit.
    pub problem: Option<String>,
    pub binds: Vec<BindStatus>,
}

/// One of a mod's key binds as the Peakstone menu shows it, with the button that fires it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindStatus {
    pub name: String,
    pub label: String,
    pub button: Option<Button>,
}

fn bound(chosen: Option<&BTreeMap<String, Option<Button>>>, bind: &Bind) -> Option<Button> {
    chosen
        .and_then(|c| c.get(&bind.name))
        .copied()
        .unwrap_or(bind.default_button)
}

fn button_text(button: Option<Button>) -> String {
    button.map_or_else(|| "none".to_owned(), |b| b.to_string())
}

fn parse_button(text: &str) -> Option<Option<Button>> {
    if text == "none" {
        return Some(None);
    }
    match text.split_once(' ')? {
        ("key", id) => id.parse().ok().map(|id| Some(Button::Key(id))),
        ("mouse", index) => index.parse().ok().map(|index| Some(Button::Mouse(index))),
        _ => None,
    }
}

fn load_chosen(file: &PathBuf) -> Chosen {
    let saved: BTreeMap<String, BTreeMap<String, String>> = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    saved
        .into_iter()
        .map(|(id, binds)| {
            let binds = binds
                .into_iter()
                .filter_map(|(name, text)| Some((name, parse_button(&text)?)))
                .collect();
            (id, binds)
        })
        .collect()
}

/// A short name for a button in the menu. Example: `Some(Button::Key(4))` is `"A"`.
pub fn button_label(button: Option<Button>) -> String {
    match button {
        None => "None".to_owned(),
        Some(Button::Key(id)) => {
            key_code(id).map_or_else(|| format!("Key {id}"), crate::keybinds::key_label)
        }
        Some(Button::Mouse(index)) => format!("Mouse {}", u16::from(index) + 1),
    }
}

struct Slot {
    status: Status,
    /// `peakstone:<id>`: the id servers turn the mod off with and the HUD editor places it by.
    element: &'static str,
    label: &'static str,
    module: Option<Mod<GameHost>>,
    /// Binds of a mod that was unloaded when the player turned it off, so the menu keeps listing them.
    binds: Vec<Bind>,
}

/// A Peakstone mod's HUD area as the HUD editor sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub id: &'static str,
    pub name: &'static str,
    pub size: (f32, f32),
}

/// Keeps each distinct element id and mod name once for the life of the game, so the HUD editor can hold them
/// like the built-in mod ids.
fn intern(text: &str) -> &'static str {
    static SEEN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&known) = seen.get(text) {
        return known;
    }
    let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
    seen.insert(kept);
    kept
}

/// Where each area goes: its saved placement, or else stacked down the right edge at full size, in order.
pub fn layout(
    config: &ModConfig,
    areas: &[Area],
    (screen, base): ((f32, f32), f32),
    out: &mut Vec<(&'static str, Rect, f32)>,
) {
    let mut y = MARGIN;
    for area in areas {
        let (w, h) = area.size;
        let placed = match config.placement(area.id) {
            Some(p) => {
                let scale = hud_mods::snapped_scale(p.scale, base);
                let rect = hud_mods::element_rect(Placement { scale, ..p }, area.size, screen);
                (rect, scale)
            }
            None => {
                let rect = Rect::new((screen.0 - w - MARGIN).round(), y, w, h);
                y += h + GAP;
                (rect, 1.0)
            }
        };
        out.push((area.id, placed.0, placed.1));
    }
}

impl Slot {
    fn running(&self) -> bool {
        self.status.enabled && self.module.as_ref().is_some_and(Mod::is_active)
    }

    fn has(&self, permission: Permission) -> bool {
        self.module
            .as_ref()
            .is_some_and(|m| m.permissions().contains(&permission))
    }

    fn binds(&self) -> &[Bind] {
        self.module.as_ref().map_or(&self.binds[..], Mod::binds)
    }

    fn unload(&mut self) {
        if let Some(mut module) = self.module.take() {
            module.host_mut().save_settings();
            self.binds = module.binds().to_vec();
        }
    }

    fn call(
        &mut self,
        what: impl FnOnce(&mut Mod<GameHost>) -> Result<(), CallError>,
    ) -> Option<String> {
        let module = self.module.as_mut()?;
        let result = what(module);
        module.host_mut().save_settings();
        match result {
            Ok(()) => None,
            Err(error) => {
                let message = format!("{} stopped: {error}", self.status.name);
                self.status.problem = Some(error.to_string());
                Some(message)
            }
        }
    }
}

pub struct PeakstoneMods {
    runtime: Runtime,
    folders: Option<Folders>,
    frame: Rc<RefCell<Frame>>,
    slots: Vec<Slot>,
    disabled: HashSet<String>,
    chosen: Chosen,
    in_world: bool,
    messages: Vec<String>,
    areas: Vec<Area>,
    drawn: Vec<usize>,
    rects: Vec<(&'static str, Rect, f32)>,
    /// The font of the last reload, for a mod that is turned on again.
    font: Option<BitmapFont>,
    /// Counts reloads, so a skin mesh built by an older load of the same mod is rebuilt.
    loads: u64,
}

/// `<id>.json`, or `<id>.mod.json` for an id that would give the name of one of the game's own files. An id never
/// holds a dot, so no other mod can have that name.
fn settings_file_name(id: &str) -> String {
    let name = format!("{id}.json");
    if [DISABLED_FILE, BINDS_FILE].contains(&name.as_str()) {
        format!("{id}.mod.json")
    } else {
        name
    }
}

fn load_settings(file: &PathBuf) -> BTreeMap<String, String> {
    fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl PeakstoneMods {
    pub fn new(root: Option<PathBuf>) -> Self {
        let folders = root.map(|r| Folders::at(&r));
        let disabled = folders
            .as_ref()
            .and_then(|f| fs::read(f.settings.join(DISABLED_FILE)).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let chosen = folders
            .as_ref()
            .map(|f| load_chosen(&f.settings.join(BINDS_FILE)))
            .unwrap_or_default();
        Self {
            runtime: Runtime::default(),
            folders,
            frame: Rc::new(RefCell::new(Frame::default())),
            slots: Vec::new(),
            disabled,
            chosen,
            in_world: false,
            messages: Vec::new(),
            areas: Vec::new(),
            drawn: Vec::new(),
            rects: Vec::new(),
            font: None,
            loads: 0,
        }
    }

    pub fn folders(&self) -> Option<&Folders> {
        self.folders.as_ref()
    }

    /// Adds dropped packages, then loads every installed mod again, so new and changed files take effect without
    /// restarting the game. Mods keep their saved settings.
    pub fn reload(&mut self, font: &BitmapFont) {
        for slot in &mut self.slots {
            if let Some(module) = slot.module.as_mut() {
                module.host_mut().save_settings();
            }
        }
        self.slots.clear();
        self.loads += 1;
        self.font = Some(font.clone());
        let Some(folders) = self.folders.clone() else {
            return;
        };
        for (file, result) in import_drops(&folders, GAME_VERSION) {
            match result {
                Ok(name) => self.messages.push(format!("Added {name}.")),
                Err(error) => self.messages.push(format!("{file}: {error}")),
            }
        }
        for package in installed_packages(&folders, GAME_VERSION) {
            let slot = self.load(&folders, package, font);
            self.slots.push(slot);
        }
        if self.in_world {
            self.broadcast(Event::WorldJoined);
        }
    }

    fn load(&mut self, folders: &Folders, package: Installed, font: &BitmapFont) -> Slot {
        let manifest = package.manifest;
        let enabled = !self.disabled.contains(&manifest.id);
        let status = Status {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            local: package.local,
            enabled,
            permissions: manifest.permissions.clone(),
            problem: None,
            binds: Vec::new(),
        };
        let element = intern(&format!("{PEAKSTONE_PREFIX}{}", manifest.id));
        let label = intern(&manifest.name);
        let mut slot = Slot {
            status,
            element,
            label,
            module: None,
            binds: Vec::new(),
        };
        if !enabled {
            return slot;
        }
        let settings_file = folders.settings.join(settings_file_name(&manifest.id));
        let host = GameHost {
            frame: Rc::clone(&self.frame),
            camera: None,
            font: font.clone(),
            area: DEFAULT_AREA,
            draws: Vec::new(),
            settings: load_settings(&settings_file),
            settings_file: Some(settings_file),
            settings_changed: false,
        };
        match self
            .runtime
            .load(&package.wasm, &manifest.permissions, host)
        {
            Ok(module) => slot.module = Some(module),
            Err(error) => {
                slot.status.problem = Some(error.to_string());
                self.messages
                    .push(format!("{} was not loaded: {error}", manifest.name));
                return slot;
            }
        }
        if let Some(message) = slot.call(Mod::init) {
            self.messages.push(message);
        }
        slot
    }

    /// The mod that builds 3D skin layers now (the first running, allowed mod with `player_skin_mesh`), as its id
    /// and load count. When it changes, every skin's mesh must be built again.
    pub fn skin_mesher(&self, allows: &dyn Fn(&str) -> bool) -> Option<(String, u64)> {
        self.slots
            .iter()
            .find(|s| {
                s.running()
                    && allows(s.element)
                    && s.module.as_ref().is_some_and(Mod::builds_skin_meshes)
            })
            .map(|s| (s.status.id.clone(), self.loads))
    }

    /// Asks the skin mesher for the boxes of one 64 x 64 skin, for the classic and the slim model. The mod gets
    /// the pixels only, never whose skin it is.
    pub fn build_skin_mesh(
        &mut self,
        rgba: &[u8],
        allows: &dyn Fn(&str) -> bool,
    ) -> [Vec<peakstone_host::SkinBox>; 2] {
        let Some(slot) = self.slots.iter_mut().find(|s| {
            s.running()
                && allows(s.element)
                && s.module.as_ref().is_some_and(Mod::builds_skin_meshes)
        }) else {
            return [Vec::new(), Vec::new()];
        };
        let mut out = [Vec::new(), Vec::new()];
        for (i, slim) in [false, true].into_iter().enumerate() {
            let skin = peakstone_host::Skin {
                slim,
                pixels: rgba.to_vec(),
            };
            let mut boxes = Vec::new();
            if let Some(message) = slot.call(|m| {
                boxes = m.build_skin_mesh(&skin)?;
                Ok(())
            }) {
                self.messages.push(message);
                break;
            }
            out[i] = boxes;
        }
        out
    }

    pub fn statuses(&self) -> Vec<Status> {
        self.slots
            .iter()
            .map(|slot| {
                let chosen = self.chosen.get(&slot.status.id);
                Status {
                    binds: slot
                        .binds()
                        .iter()
                        .map(|b| BindStatus {
                            name: b.name.clone(),
                            label: b.label.clone(),
                            button: bound(chosen, b),
                        })
                        .collect(),
                    ..slot.status.clone()
                }
            })
            .collect()
    }

    /// Sets the button that fires one of a mod's binds and saves it. Choosing the mod's own default forgets the
    /// change, so a new default in a later version of the mod applies.
    pub fn set_bind(&mut self, id: &str, name: &str, button: Option<Button>) {
        let default = self
            .slots
            .iter()
            .filter(|s| s.status.id == id)
            .find_map(|s| s.binds().iter().find(|b| b.name == name))
            .map(|b| b.default_button);
        let Some(default) = default else {
            return;
        };
        let chosen = self.chosen.entry(id.to_owned()).or_default();
        if button == default {
            chosen.remove(name);
        } else {
            chosen.insert(name.to_owned(), button);
        }
        if chosen.is_empty() {
            self.chosen.remove(id);
        }
        if let Some(folders) = &self.folders {
            let saved: BTreeMap<&String, BTreeMap<&String, String>> = self
                .chosen
                .iter()
                .map(|(id, binds)| {
                    let binds = binds.iter().map(|(n, &b)| (n, button_text(b))).collect();
                    (id, binds)
                })
                .collect();
            if let Ok(json) = serde_json::to_vec(&saved) {
                let _ = write_atomic(&folders.settings.join(BINDS_FILE), &json);
            }
        }
    }

    /// Whether no mod runs, so the game need not gather anything for them.
    pub fn is_empty(&self) -> bool {
        !self.slots.iter().any(Slot::running)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_owned());
        }
        let mut load = false;
        for slot in self.slots.iter_mut().filter(|s| s.status.id == id) {
            slot.status.enabled = enabled;
            if enabled {
                load |= slot.module.is_none();
            } else {
                slot.unload();
            }
        }
        if let Some(folders) = &self.folders {
            let mut ids: Vec<&String> = self.disabled.iter().collect();
            ids.sort();
            if let Ok(json) = serde_json::to_vec(&ids) {
                let _ = write_atomic(&folders.settings.join(DISABLED_FILE), &json);
            }
        }
        if load {
            self.load_again(id);
        }
    }

    /// A turned-off mod holds no instance, so turning it on loads it from its package.
    fn load_again(&mut self, id: &str) {
        let (Some(folders), Some(font)) = (self.folders.clone(), self.font.clone()) else {
            return;
        };
        let Some(package) = installed_packages(&folders, GAME_VERSION)
            .into_iter()
            .find(|p| p.manifest.id == id)
        else {
            return;
        };
        let mut loaded = self.load(&folders, package, &font);
        if self.in_world
            && loaded.running()
            && let Some(message) = loaded.call(|m| m.on_event(Event::WorldJoined))
        {
            self.messages.push(message);
        }
        self.loads += 1;
        if let Some(slot) = self.slots.iter_mut().find(|s| s.status.id == id) {
            *slot = loaded;
        }
    }

    pub fn note(&mut self, message: String) {
        self.messages.push(message);
    }

    /// Messages for the player since the last call: mods added, refused or stopped.
    pub fn take_messages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.messages)
    }

    pub fn frame_mut(&self) -> std::cell::RefMut<'_, Frame> {
        self.frame.borrow_mut()
    }

    fn each_running(
        &mut self,
        allows: &dyn Fn(&str) -> bool,
        mut call: impl FnMut(&mut Slot) -> Option<String>,
    ) {
        for slot in &mut self.slots {
            if slot.running()
                && allows(slot.element)
                && let Some(message) = call(slot)
            {
                self.messages.push(message);
            }
        }
    }

    fn broadcast(&mut self, event: Event) {
        self.each_running(&|_| true, |slot| slot.call(|m| m.on_event(event)));
    }

    pub fn world_joined(&mut self) {
        self.in_world = true;
        self.broadcast(Event::WorldJoined);
    }

    pub fn world_left(&mut self) {
        if !self.in_world {
            return;
        }
        self.in_world = false;
        self.frame.borrow_mut().leave_world();
        self.clear_cameras();
        self.broadcast(Event::WorldLeft);
    }

    /// Whether any running mod reads the world, which is the only reason to lend it.
    fn reads_world(&self) -> bool {
        self.slots.iter().any(|s| {
            s.running() && (s.has(Permission::WorldMap) || s.has(Permission::WorldEntities))
        })
    }

    /// Hands the loaded world to the mods for the length of `run`, then takes it back untouched.
    fn lend<R>(&mut self, world: &mut World, run: impl FnOnce(&mut Self) -> R) -> R {
        if !self.reads_world() {
            return run(self);
        }
        self.frame.borrow_mut().world = Some(std::mem::take(world));
        let result = run(self);
        if let Some(lent) = self.frame.borrow_mut().world.take() {
            *world = lent;
        }
        result
    }

    pub fn tick(&mut self, ticks: u32, world: &mut World, allows: &dyn Fn(&str) -> bool) {
        self.lend(world, |mods| {
            for _ in 0..ticks.min(10) {
                mods.each_running(allows, |slot| slot.call(Mod::tick));
            }
        });
    }

    /// A key or mouse button changed. Mods with `input` get the event and their key binds fire.
    pub fn button(&mut self, button: Button, pressed: bool, allows: &dyn Fn(&str) -> bool) {
        {
            let mut frame = self.frame.borrow_mut();
            if pressed {
                frame.down.insert(button);
            } else {
                frame.down.remove(&button);
            }
            if frame.typing {
                return;
            }
        }
        let event = if pressed {
            Event::ButtonPressed(button)
        } else {
            Event::ButtonReleased(button)
        };
        for slot in &mut self.slots {
            if !slot.running() || !allows(slot.element) || !slot.has(Permission::Input) {
                continue;
            }
            let chosen = self.chosen.get(&slot.status.id);
            let binds: Vec<u32> = slot
                .module
                .as_ref()
                .map(|m| {
                    m.binds()
                        .iter()
                        .filter(|b| bound(chosen, b) == Some(button))
                        .map(|b| b.id)
                        .collect()
                })
                .unwrap_or_default();
            let message = slot.call(|m| {
                m.on_event(event)?;
                for id in binds {
                    m.on_event(if pressed {
                        Event::BindPressed(id)
                    } else {
                        Event::BindReleased(id)
                    })?;
                }
                Ok(())
            });
            self.messages.extend(message);
        }
    }

    /// Runs `render` for every mod with `hud` and keeps what each asked for in its area.
    pub fn render(&mut self, world: &mut World, allows: &dyn Fn(&str) -> bool) {
        let mut messages = Vec::new();
        let mut areas = std::mem::take(&mut self.areas);
        let mut drawn = std::mem::take(&mut self.drawn);
        areas.clear();
        drawn.clear();
        self.lend(world, |mods| {
            for (index, slot) in mods.slots.iter_mut().enumerate() {
                if !slot.running() || !slot.has(Permission::Hud) || !allows(slot.element) {
                    continue;
                }
                if let Some(module) = slot.module.as_mut() {
                    module.host_mut().draws.clear();
                }
                if let Some(message) = slot.call(Mod::render) {
                    messages.push(message);
                    continue;
                }
                let Some(module) = slot.module.as_mut() else {
                    continue;
                };
                let area = module.host_mut().area;
                areas.push(Area {
                    id: slot.element,
                    name: slot.label,
                    size: (area.width as f32, area.height as f32),
                });
                drawn.push(index);
            }
        });
        self.areas = areas;
        self.drawn = drawn;
        self.messages.extend(messages);
    }

    /// Draws what `render` collected, each mod in its area: where the player placed it in the HUD editor, or else
    /// stacked down the right edge.
    pub fn paint(&mut self, ui: &mut Ui, font: &BitmapFont, items: &ItemIcons, config: &ModConfig) {
        self.rects.clear();
        layout(
            config,
            &self.areas,
            (ui.size(), ui.scale()),
            &mut self.rects,
        );
        let base = ui.scale();
        for (&index, &(_, rect, scale)) in self.drawn.iter().zip(&self.rects) {
            let Some(module) = self.slots.get_mut(index).and_then(|s| s.module.as_mut()) else {
                continue;
            };
            ui.set_scale(base * scale);
            let origin = (rect.x / scale, rect.y / scale);
            let size = (rect.w / scale, rect.h / scale);
            paint(ui, font, items, origin, size, &module.host_mut().draws);
            ui.set_scale(base);
        }
    }

    fn clear_cameras(&mut self) {
        for slot in &mut self.slots {
            if let Some(module) = slot.module.as_mut() {
                module.host_mut().camera = None;
            }
        }
    }

    /// Runs `update-camera` of every running, allowed mod with `camera`. A mod that a server or the player turned
    /// off gives the camera back to the player.
    pub fn update_cameras(&mut self, dt: f32, world: &mut World, allows: &dyn Fn(&str) -> bool) {
        let mut messages = Vec::new();
        self.lend(world, |mods| {
            for slot in &mut mods.slots {
                if !slot.module.as_ref().is_some_and(Mod::controls_camera) {
                    continue;
                }
                if !slot.running() || !allows(slot.element) {
                    if let Some(module) = slot.module.as_mut() {
                        module.host_mut().camera = None;
                    }
                    continue;
                }
                messages.extend(slot.call(|m| m.update_camera(dt)));
            }
        });
        self.messages.extend(messages);
    }

    /// The detached camera a mod asked for, if one is running and allowed.
    pub fn camera_override(&self, allows: &dyn Fn(&str) -> bool) -> Option<CameraOverride> {
        self.slots
            .iter()
            .filter(|s| s.running() && allows(s.element))
            .find_map(|s| s.module.as_ref()?.host().camera)
    }

    /// The player looked while a mod drives the camera: degrees, as the mod reads them.
    pub fn add_look(&self, dx: f32, dy: f32) {
        let mut frame = self.frame.borrow_mut();
        frame.look.0 += dx;
        frame.look.1 += dy;
    }

    pub fn add_scroll(&self, notches: f32) {
        self.frame.borrow_mut().scroll += notches;
    }

    pub fn set_movement(&self, movement: CameraMoveInput) {
        self.frame.borrow_mut().movement = movement;
    }

    /// The areas drawn in the last frame, for the HUD editor.
    pub fn areas(&self) -> &[Area] {
        &self.areas
    }

    /// Saves every mod's settings, for example when the game closes.
    pub fn save(&mut self) {
        for slot in &mut self.slots {
            if let Some(module) = slot.module.as_mut() {
                module.host_mut().save_settings();
            }
        }
    }
}

/// A finished background job of the Peakstone page.
pub enum Done {
    Catalog(Result<Catalog, String>),
    Installed(Result<String, String>),
}

/// Loads the catalog, or installs one mod, on its own thread so the game never waits on the network.
pub fn spawn(folders: Folders, install: Option<String>) -> Receiver<Done> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let http = Http::new(concat!("MakoClient/", env!("MAKO_RELEASE_VERSION")));
        let done = match install {
            Some(id) => Done::Installed(http.and_then(|h| {
                mods::install(&folders, &h, &id, GAME_VERSION).map_err(|e| e.to_string())
            })),
            None => Done::Catalog(http.and_then(|h| {
                let bases = base_urls();
                let bases: Vec<&str> = bases.iter().map(String::as_str).collect();
                mods::load(&folders, &h, &bases, GAME_VERSION).map_err(|e| e.to_string())
            })),
        };
        let _ = tx.send(done);
    });
    rx
}

fn color(rgba_value: Color) -> mako_render::Color {
    rgba(rgba_value >> 8, (rgba_value & 0xff) as f32 / 255.0)
}

fn paint(
    ui: &mut Ui,
    font: &BitmapFont,
    items: &ItemIcons,
    (ox, oy): (f32, f32),
    (w, h): (f32, f32),
    draws: &[Draw],
) {
    ui.set_clip(Some((ox, oy, w, h)));
    for draw in draws {
        match draw {
            Draw::Rect {
                x,
                y,
                width,
                height,
                color: c,
            } => ui.rect(
                ox + *x as f32,
                oy + *y as f32,
                *width as f32,
                *height as f32,
                color(*c),
                0.0,
            ),
            Draw::Text {
                text,
                x,
                y,
                color: c,
                shadow,
            } => {
                let (x, y) = (ox + *x as f32, oy + *y as f32);
                if *shadow {
                    font.draw(ui, x, y, text, color(*c));
                } else {
                    font.draw_flat(ui, x, y, text, color(*c));
                }
            }
            Draw::Item { item, x, y } => {
                let stack = mako_world::ItemStack::new(*item, 1, 0);
                items.draw(ui, ox + *x as f32, oy + *y as f32, &stack);
            }
            Draw::Image(image) => paint_image(ui, (ox, oy), image),
        }
    }
    ui.set_clip(None);
}

/// Most rectangles one image may spend; a larger image is dropped.
const IMAGE_RECT_BUDGET: u32 = 24_000;

fn in_rounded(x: f32, y: f32, (w, h): (f32, f32), radius: f32) -> bool {
    let r = radius.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return true;
    }
    let cx = x.clamp(r, w - r);
    let cy = y.clamp(r, h - r);
    // Only corner pixels need the distance; images are redrawn every frame.
    if x == cx || y == cy {
        return true;
    }
    (x - cx).hypot(y - cy) <= r
}

/// Draws an RGBA texture as runs of flat rectangles, so it needs no texture of its own. A cell is one texture
/// pixel when the texture is smaller than the target, else one target pixel.
fn paint_image(ui: &mut Ui, (ox, oy): (f32, f32), image: &HudImage) {
    let (dw, dh) = (image.dst_width as f32, image.dst_height as f32);
    let (tw, th) = (image.tex_width, image.tex_height);
    if tw == 0 || th == 0 || image.dst_width == 0 || image.dst_height == 0 {
        return;
    }
    let cols = tw.min(image.dst_width);
    let rows = th.min(image.dst_height);
    if cols.saturating_mul(rows) > IMAGE_RECT_BUDGET {
        return;
    }
    let edge_x = |i: u32| dw * i as f32 / cols as f32;
    let edge_y = |i: u32| dh * i as f32 / rows as f32;
    let (left, top) = (ox + image.x as f32, oy + image.y as f32);
    let radius = image.radius as f32;
    for row in 0..rows {
        let src_y = (u64::from(row) * u64::from(th) / u64::from(rows)) as usize;
        let (y0, y1) = (edge_y(row), edge_y(row + 1));
        let mut run: Option<(u32, [u8; 4])> = None;
        for col in 0..=cols {
            let pixel = (col < cols).then(|| {
                let src_x = (u64::from(col) * u64::from(tw) / u64::from(cols)) as usize;
                let at = (src_y * tw as usize + src_x) * 4;
                let mid = ((edge_x(col) + edge_x(col + 1)) / 2.0, (y0 + y1) / 2.0);
                match image.rgba.get(at..at + 4) {
                    Some(&[r, g, b, a]) if in_rounded(mid.0, mid.1, (dw, dh), radius) => {
                        [r, g, b, a]
                    }
                    _ => [0, 0, 0, 0],
                }
            });
            if let Some((start, previous)) = run
                && pixel != Some(previous)
            {
                if previous[3] != 0 {
                    ui.rect(
                        left + edge_x(start),
                        top + y0,
                        edge_x(col) - edge_x(start),
                        y1 - y0,
                        color(u32::from_be_bytes(previous)),
                        0.0,
                    );
                }
                run = None;
            }
            if run.is_none() {
                run = pixel.map(|pixel| (col, pixel));
            }
        }
    }
}

const ARMOR_ORDER: [ArmorSlot; ARMOR_SLOTS] = [
    ArmorSlot::Head,
    ArmorSlot::Chest,
    ArmorSlot::Legs,
    ArmorSlot::Feet,
];

fn namespaced(item: u16) -> Option<String> {
    Some(format!(
        "minecraft:{}",
        crate::chat_item::registry_name(item)?
    ))
}

fn durability(stack: &mako_world::inventory::ItemStack) -> Option<Durability> {
    let max = max_damage(stack.item);
    (max > 0).then(|| Durability {
        left: u32::from(max).saturating_sub(stack.damage.max(0) as u32),
        max: u32::from(max),
    })
}

pub fn armor(inventory: &Inventory) -> Vec<ArmorPiece> {
    ARMOR_ORDER
        .iter()
        .enumerate()
        .filter_map(|(i, &slot)| {
            let stack = inventory.slot(ARMOR_START + i)?;
            Some(ArmorPiece {
                slot,
                item: namespaced(stack.item)?,
                durability: durability(stack),
            })
        })
        .collect()
}

/// The stack in the selected hotbar slot. Example: a bow with 300 of 384 uses left.
pub fn held(inventory: &Inventory) -> Option<ItemStack> {
    let stack = inventory.held().filter(|s| s.count > 0)?;
    Some(ItemStack {
        item: namespaced(stack.item)?,
        count: u32::from(stack.count),
        durability: durability(stack),
    })
}

/// How many of each item number the hotbar and main inventory hold; armour and the crafting grid do not count.
pub fn carried(inventory: &Inventory) -> BTreeMap<u16, u32> {
    let mut counts = BTreeMap::new();
    for stack in
        (MAIN_START..HOTBAR_START + usize::from(HOTBAR_SIZE)).filter_map(|i| inventory.slot(i))
    {
        *counts.entry(stack.item).or_insert(0) += u32::from(stack.count);
    }
    counts
}

pub fn effects(effects: &Effects) -> Vec<Effect> {
    effects
        .iter()
        .filter_map(|e| {
            Some(Effect {
                id: format!("minecraft:{}", crate::commands::effect_registry_name(e.id)?),
                level: (i16::from(e.amplifier) + 1).clamp(1, 255) as u8,
                ticks_left: (e.duration < NO_END).then(|| e.duration.max(0) as u32),
            })
        })
        .collect()
}

/// Each key the game reads and its USB HID usage id, as the standard names keys.
const HID_KEYS: &[(KeyCode, u16)] = {
    use KeyCode as K;
    &[
        (K::KeyA, 4),
        (K::KeyB, 5),
        (K::KeyC, 6),
        (K::KeyD, 7),
        (K::KeyE, 8),
        (K::KeyF, 9),
        (K::KeyG, 10),
        (K::KeyH, 11),
        (K::KeyI, 12),
        (K::KeyJ, 13),
        (K::KeyK, 14),
        (K::KeyL, 15),
        (K::KeyM, 16),
        (K::KeyN, 17),
        (K::KeyO, 18),
        (K::KeyP, 19),
        (K::KeyQ, 20),
        (K::KeyR, 21),
        (K::KeyS, 22),
        (K::KeyT, 23),
        (K::KeyU, 24),
        (K::KeyV, 25),
        (K::KeyW, 26),
        (K::KeyX, 27),
        (K::KeyY, 28),
        (K::KeyZ, 29),
        (K::Digit1, 30),
        (K::Digit2, 31),
        (K::Digit3, 32),
        (K::Digit4, 33),
        (K::Digit5, 34),
        (K::Digit6, 35),
        (K::Digit7, 36),
        (K::Digit8, 37),
        (K::Digit9, 38),
        (K::Digit0, 39),
        (K::Enter, 40),
        (K::Escape, 41),
        (K::Backspace, 42),
        (K::Tab, 43),
        (K::Space, 44),
        (K::Minus, 45),
        (K::Equal, 46),
        (K::BracketLeft, 47),
        (K::BracketRight, 48),
        (K::Backslash, 49),
        (K::Semicolon, 51),
        (K::Quote, 52),
        (K::Backquote, 53),
        (K::Comma, 54),
        (K::Period, 55),
        (K::Slash, 56),
        (K::CapsLock, 57),
        (K::F1, 58),
        (K::F2, 59),
        (K::F3, 60),
        (K::F4, 61),
        (K::F5, 62),
        (K::F6, 63),
        (K::F7, 64),
        (K::F8, 65),
        (K::F9, 66),
        (K::F10, 67),
        (K::F11, 68),
        (K::F12, 69),
        (K::PrintScreen, 70),
        (K::ScrollLock, 71),
        (K::Pause, 72),
        (K::Insert, 73),
        (K::Home, 74),
        (K::PageUp, 75),
        (K::Delete, 76),
        (K::End, 77),
        (K::PageDown, 78),
        (K::ArrowRight, 79),
        (K::ArrowLeft, 80),
        (K::ArrowDown, 81),
        (K::ArrowUp, 82),
        (K::NumLock, 83),
        (K::NumpadDivide, 84),
        (K::NumpadMultiply, 85),
        (K::NumpadSubtract, 86),
        (K::NumpadAdd, 87),
        (K::NumpadEnter, 88),
        (K::Numpad1, 89),
        (K::Numpad2, 90),
        (K::Numpad3, 91),
        (K::Numpad4, 92),
        (K::Numpad5, 93),
        (K::Numpad6, 94),
        (K::Numpad7, 95),
        (K::Numpad8, 96),
        (K::Numpad9, 97),
        (K::Numpad0, 98),
        (K::NumpadDecimal, 99),
        (K::IntlBackslash, 100),
        (K::ControlLeft, 224),
        (K::ShiftLeft, 225),
        (K::AltLeft, 226),
        (K::SuperLeft, 227),
        (K::ControlRight, 228),
        (K::ShiftRight, 229),
        (K::AltRight, 230),
        (K::SuperRight, 231),
    ]
};

/// The button a key or mouse event is about, as the standard names it, and whether it went down.
pub fn input(event: &WindowEvent) -> Option<(Button, bool)> {
    match event {
        WindowEvent::KeyboardInput { event, .. } if !event.repeat => {
            let PhysicalKey::Code(code) = event.physical_key else {
                return None;
            };
            Some((
                Button::Key(hid(code)?),
                event.state == ElementState::Pressed,
            ))
        }
        WindowEvent::MouseInput { state, button, .. } => Some((
            Button::Mouse(mouse(*button)?),
            *state == ElementState::Pressed,
        )),
        _ => None,
    }
}

fn mouse(button: MouseButton) -> Option<u8> {
    Some(match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        MouseButton::Other(_) => return None,
    })
}

/// The USB HID usage id of a key, as the standard names keys.
pub fn hid(code: KeyCode) -> Option<u16> {
    HID_KEYS.iter().find(|(k, _)| *k == code).map(|&(_, id)| id)
}

fn key_code(id: u16) -> Option<KeyCode> {
    HID_KEYS.iter().find(|(_, i)| *i == id).map(|&(k, _)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_use_hid_usage_ids() {
        assert_eq!(hid(KeyCode::KeyA), Some(4));
        assert_eq!(hid(KeyCode::KeyZ), Some(29));
        assert_eq!(hid(KeyCode::Digit1), Some(30));
        assert_eq!(hid(KeyCode::Digit0), Some(39));
        assert_eq!(hid(KeyCode::Space), Some(44));
        assert_eq!(hid(KeyCode::F12), Some(69));
        assert_eq!(hid(KeyCode::Numpad0), Some(98));
        assert_eq!(hid(KeyCode::ShiftRight), Some(229));
        assert_eq!(hid(KeyCode::Fn), None);
    }

    #[test]
    fn colors_are_rrggbbaa() {
        let c = color(0xff000080);
        assert!((c[0] - 1.0).abs() < 1e-6 && c[1] == 0.0 && c[2] == 0.0);
        assert!((c[3] - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn areas_stay_within_the_limits() {
        assert_eq!(
            clamp_size(Size {
                width: 0,
                height: 9999
            }),
            Size {
                width: 1,
                height: 180
            }
        );
    }

    #[test]
    fn unplaced_areas_stack_down_the_right_edge_and_placed_ones_keep_their_spot() {
        let areas = [
            Area {
                id: "peakstone:a",
                name: "A",
                size: (100.0, 20.0),
            },
            Area {
                id: "peakstone:b",
                name: "B",
                size: (50.0, 10.0),
            },
            Area {
                id: "peakstone:c",
                name: "C",
                size: (60.0, 30.0),
            },
        ];
        let screen = (640.0, 360.0);
        let mut config = ModConfig::default();
        let mut out = Vec::new();
        layout(&config, &areas, (screen, 2.0), &mut out);
        assert_eq!(
            out,
            vec![
                ("peakstone:a", Rect::new(538.0, 2.0, 100.0, 20.0), 1.0),
                ("peakstone:b", Rect::new(588.0, 26.0, 50.0, 10.0), 1.0),
                ("peakstone:c", Rect::new(578.0, 40.0, 60.0, 30.0), 1.0),
            ]
        );

        let placed = Placement {
            x: 0.0,
            y: 1.0,
            scale: 2.0,
        };
        config.set_placement("peakstone:a", Some(placed));
        out.clear();
        layout(&config, &areas, (screen, 2.0), &mut out);
        assert_eq!(
            out[0],
            (
                "peakstone:a",
                hud_mods::element_rect(placed, (100.0, 20.0), screen),
                2.0
            )
        );
        assert_eq!(out[0].1.y + out[0].1.h, screen.1 - MARGIN);
        assert_eq!(out[1].1, Rect::new(588.0, 2.0, 50.0, 10.0));
        assert_eq!(out[2].1, Rect::new(578.0, 16.0, 60.0, 30.0));
    }

    #[test]
    fn interned_ids_are_kept_once() {
        let a = intern(&format!("{PEAKSTONE_PREFIX}same"));
        let b = intern("peakstone:same");
        assert!(std::ptr::eq(a, b));
    }

    #[test]
    fn a_folder_without_mods_loads_nothing_and_says_nothing() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert!(mods.is_empty());
        assert!(mods.take_messages().is_empty());
        mods.world_joined();
        mods.tick(3, &mut World::new(), &|_| true);
        mods.world_left();
    }

    const DRAWING_MOD: &str = r#"(module
      (import "peakstone:mods/hud@1.0.0" "fill-rect" (func $fill_rect (param i32 i32 i32 i32 i32)))
      (import "peakstone:mods/config@1.0.0" "set" (func $config_set (param i32 i32 i32 i32 i32)))
      (memory (export "memory") 2)
      (global $heap (mut i32) (i32.const 65536))
      (data (i32.const 64) "scale")
      (data (i32.const 72) "2")
      (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
        (local $p i32)
        (local.set $p (i32.and (i32.add (global.get $heap) (i32.sub (local.get 2) (i32.const 1)))
                               (i32.sub (i32.const 0) (local.get 2))))
        (global.set $heap (i32.add (local.get $p) (local.get 3)))
        (local.get $p))
      (func (export "init") (result i32)
        (call $config_set (i32.const 64) (i32.const 5) (i32.const 72) (i32.const 1) (i32.const 32))
        (i32.const 16))
      (func (export "tick"))
      (func (export "render")
        (call $fill_rect (i32.const 1) (i32.const 2) (i32.const 3) (i32.const 4) (i32.const 0x11223344)))
      (func (export "on-event") (param i32 i32 i32))
    )"#;

    const MESH_MOD: &str = r#"(module
      (import "peakstone:mods/skin-mesh@1.0.0" "add-box"
        (func $add_box (param i32 i32 i32 i32 i32 i32 i32 i32 i32)))
      (memory (export "memory") 2)
      (global $heap (mut i32) (i32.const 65536))
      (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
        (local $p i32)
        (local.set $p (i32.and (i32.add (global.get $heap) (i32.sub (local.get 2) (i32.const 1)))
                               (i32.sub (i32.const 0) (local.get 2))))
        (global.set $heap (i32.add (local.get $p) (local.get 3)))
        (local.get $p))
      (func (export "init") (result i32) (i32.const 16))
      (func (export "tick"))
      (func (export "render"))
      (func (export "on-event") (param i32 i32 i32))
      (func (export "build-skin-mesh") (param $slim i32) (param $ptr i32) (param $len i32)
        ;; One box whose texel column is the first pixel's red value, one box the host must ignore (part 9),
        ;; and for the slim model a second box.
        (call $add_box (i32.const 0) (i32.const 0) (i32.const -128) (i32.const -72)
          (i32.const 16) (i32.const 16) (i32.const 8) (i32.load8_u (local.get $ptr)) (i32.const 8))
        (call $add_box (i32.const 9) (i32.const 0) (i32.const 0) (i32.const 0)
          (i32.const 16) (i32.const 16) (i32.const 16) (i32.const 0) (i32.const 0))
        (if (local.get $slim)
          (then (call $add_box (i32.const 1) (i32.const 0) (i32.const 0) (i32.const -40)
            (i32.const 16) (i32.const 16) (i32.const 8) (i32.const 20) (i32.const 20)))))
    )"#;

    const BIND_MOD: &str = r#"(module
      (import "peakstone:mods/input@1.0.0" "register-bind"
        (func $register_bind (param i32 i32 i32 i32 i32 i32 i32 i32)))
      (import "peakstone:mods/config@1.0.0" "set" (func $config_set (param i32 i32 i32 i32 i32)))
      (memory (export "memory") 2)
      (global $heap (mut i32) (i32.const 65536))
      (data (i32.const 64) "toggle")
      (data (i32.const 80) "Show or hide")
      (data (i32.const 100) "zoom")
      (data (i32.const 112) "Zoom")
      (data (i32.const 128) "pressed")
      (data (i32.const 140) "01")
      (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
        (local $p i32)
        (local.set $p (i32.and (i32.add (global.get $heap) (i32.sub (local.get 2) (i32.const 1)))
                               (i32.sub (i32.const 0) (local.get 2))))
        (global.set $heap (i32.add (local.get $p) (local.get 3)))
        (local.get $p))
      (func (export "init") (result i32)
        (call $register_bind (i32.const 64) (i32.const 6) (i32.const 80) (i32.const 12)
          (i32.const 1) (i32.const 0) (i32.const 11) (i32.const 200))
        (call $register_bind (i32.const 100) (i32.const 4) (i32.const 112) (i32.const 4)
          (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 208))
        (i32.const 16))
      (func (export "tick"))
      (func (export "render"))
      (func (export "on-event") (param i32 i32 i32)
        (if (i32.eqz (local.get 0))
          (then (call $config_set (i32.const 128) (i32.const 7)
            (i32.add (i32.const 140) (local.get 1)) (i32.const 1) (i32.const 32)))))
    )"#;

    fn package(id: &str, wasm: &[u8]) -> Vec<u8> {
        package_with(id, wasm, &["hud", "config"])
    }

    fn package_with(id: &str, wasm: &[u8], permissions: &[&str]) -> Vec<u8> {
        use std::io::Write;
        let manifest = serde_json::json!({
            "id": id, "name": "Drawing mod", "version": "1.0.0", "content_type": "mako_mod",
            "mako_api": 1, "game_versions": [GAME_VERSION], "entry": "mod.wasm",
            "permissions": permissions
        });
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in [
            ("manifest.json", manifest.to_string().into_bytes()),
            ("mod.wasm", wasm.to_vec()),
            ("icon.png", b"\x89PNG\r\n\x1a\n".to_vec()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .expect("zip entry");
            zip.write_all(&data).expect("zip data");
        }
        zip.finish().expect("zip").into_inner()
    }

    #[test]
    fn a_skin_mesh_mod_gets_only_the_pixels_and_returns_its_boxes() {
        let tmp = tempfile::tempdir().expect("tmp");
        let wasm = wat::parse_str(MESH_MOD).expect("wat");
        let folders = Folders::at(tmp.path());
        fs::create_dir_all(&folders.drop).expect("drop folder");
        fs::write(
            folders.drop.join("mesh.mpk"),
            package_with("mesh-mod", &wasm, &["player_skin_mesh"]),
        )
        .expect("write");
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert_eq!(mods.statuses()[0].problem, None);
        assert_eq!(
            mods.skin_mesher(&|_| true),
            Some(("mesh-mod".to_owned(), 1))
        );
        // The server turned the mod off: no mesher.
        assert_eq!(mods.skin_mesher(&|_| false), None);
        let mut skin = vec![0; peakstone_host::Skin::BYTES];
        skin[0] = 42;
        let [classic, slim] = mods.build_skin_mesh(&skin, &|_| true);
        assert_eq!(classic.len(), 1);
        assert_eq!(
            (classic[0].part, classic[0].u, classic[0].v),
            (peakstone_host::BodyPart::Head, 42, 8)
        );
        assert_eq!(slim.len(), 2);
        // A wrong size is not handed to the mod.
        assert_eq!(
            mods.build_skin_mesh(&[0; 16], &|_| true),
            [Vec::new(), Vec::new()]
        );
        mods.set_enabled("mesh-mod", false);
        assert_eq!(mods.skin_mesher(&|_| true), None);
    }

    #[test]
    fn the_offline_accounts_mod_is_accepted_and_runs() {
        use std::io::Write;
        let wasm =
            wat::parse_str(include_str!("../../../mods/offline-accounts/mod.wat")).expect("wat");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in [
            (
                "manifest.json",
                include_bytes!("../../../mods/offline-accounts/manifest.json").to_vec(),
            ),
            ("mod.wasm", wasm),
            (
                "icon.png",
                include_bytes!("../../../mods/offline-accounts/icon.png").to_vec(),
            ),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .expect("zip entry");
            zip.write_all(&data).expect("zip data");
        }
        let mpk = zip.finish().expect("zip").into_inner();
        let verified = mako_peakstone::package::verify_local(mpk.clone()).expect("package");
        assert_eq!(verified.manifest.id, "offline-accounts");

        let tmp = tempfile::tempdir().expect("tmp");
        let folders = Folders::at(tmp.path());
        fs::create_dir_all(&folders.drop).expect("drop folder");
        fs::write(folders.drop.join("offline-accounts.mpk"), mpk).expect("write");
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert_eq!(
            mods.take_messages(),
            vec!["Added Offline Accounts.".to_owned()]
        );
        mods.tick(1, &mut World::new(), &|_| true);
        assert!(mods.take_messages().is_empty());
        let status = &mods.statuses()[0];
        assert_eq!(status.id, "offline-accounts");
        assert_eq!(status.problem, None);
        assert!(mods.slots[0].running());
    }

    #[test]
    fn a_dropped_mod_loads_draws_saves_settings_and_can_be_turned_off() {
        let tmp = tempfile::tempdir().expect("tmp");
        let wasm = wat::parse_str(DRAWING_MOD).expect("wat");
        let folders = Folders::at(tmp.path());
        fs::create_dir_all(&folders.drop).expect("drop folder");
        fs::write(
            folders.drop.join("drawing.mpk"),
            package("drawing-mod", &wasm),
        )
        .expect("write");

        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert_eq!(mods.take_messages(), vec!["Added Drawing mod.".to_owned()]);
        let status = &mods.statuses()[0];
        assert_eq!(status.id, "drawing-mod");
        assert!(status.local && status.enabled && status.problem.is_none());
        let saved =
            fs::read_to_string(folders.settings.join("drawing-mod.json")).expect("settings");
        assert_eq!(saved, r#"{"scale":"2"}"#);

        let slot = &mut mods.slots[0];
        assert_eq!(slot.call(Mod::render), None);
        let host = slot.module.as_mut().expect("module").host_mut();
        assert_eq!(
            host.draws,
            vec![Draw::Rect {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
                color: 0x11223344
            }]
        );

        let mut ui = Ui::new();
        ui.begin(1280, 720, 2.0);
        let (font, items) = (BitmapFont::from_atlas(&[]), ItemIcons::default());
        let config = ModConfig::default();
        mods.render(&mut World::new(), &|_| false);
        mods.paint(&mut ui, &font, &items, &config);
        assert!(mods.areas().is_empty());
        let before = ui.vertex_count();
        mods.render(&mut World::new(), &|_| true);
        mods.paint(&mut ui, &font, &items, &config);
        assert_eq!(
            mods.areas(),
            [Area {
                id: "peakstone:drawing-mod",
                name: "Drawing mod",
                size: (100.0, 20.0),
            }]
        );
        assert!(ui.vertex_count() > before);
        assert_eq!(ui.scale(), 2.0);

        mods.set_enabled("drawing-mod", false);
        assert!(!mods.slots[0].running());
        assert!(mods.slots[0].module.is_none());
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert!(!mods.statuses()[0].enabled);
        assert!(mods.slots[0].module.is_none());
        assert!(mods.is_empty());
        mods.set_enabled("drawing-mod", true);
        assert!(mods.slots[0].running());
    }

    #[test]
    fn mod_binds_are_listed_fire_on_their_button_and_can_be_changed() {
        let tmp = tempfile::tempdir().expect("tmp");
        let folders = Folders::at(tmp.path());
        let wasm = wat::parse_str(BIND_MOD).expect("wat");
        let mpk = package_with("bind-mod", &wasm, &["input", "config"]);
        mako_peakstone::mods::add_local(&folders, mpk, GAME_VERSION).expect("add");
        let font = BitmapFont::from_atlas(&[]);
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&font);
        assert!(mods.take_messages().is_empty());
        let binds = |mods: &PeakstoneMods| mods.statuses()[0].binds.clone();
        assert_eq!(
            binds(&mods),
            vec![
                BindStatus {
                    name: "toggle".to_owned(),
                    label: "Show or hide".to_owned(),
                    button: Some(Button::Key(11)),
                },
                BindStatus {
                    name: "zoom".to_owned(),
                    label: "Zoom".to_owned(),
                    button: None,
                },
            ]
        );

        let pressed =
            || fs::read_to_string(folders.settings.join("bind-mod.json")).unwrap_or_default();
        mods.button(Button::Key(11), true, &|_| false);
        assert_eq!(pressed(), "");
        mods.button(Button::Key(11), true, &|_| true);
        assert_eq!(pressed(), r#"{"pressed":"0"}"#);

        mods.set_bind("bind-mod", "zoom", Some(Button::Key(10)));
        mods.set_bind("bind-mod", "toggle", None);
        mods.set_bind("bind-mod", "missing", Some(Button::Key(12)));
        mods.set_bind("other-mod", "zoom", Some(Button::Key(12)));
        mods.button(Button::Key(10), true, &|_| true);
        assert_eq!(pressed(), r#"{"pressed":"1"}"#);
        mods.set_bind("bind-mod", "zoom", Some(Button::Mouse(3)));
        mods.button(Button::Key(11), true, &|_| true);
        mods.button(Button::Key(10), true, &|_| true);
        assert_eq!(pressed(), r#"{"pressed":"1"}"#);
        let saved = fs::read_to_string(folders.settings.join(BINDS_FILE)).expect("binds");
        assert_eq!(saved, r#"{"bind-mod":{"toggle":"none","zoom":"mouse 3"}}"#);

        let mut again = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        again.reload(&font);
        let after: Vec<_> = binds(&again).into_iter().map(|b| b.button).collect();
        assert_eq!(after, vec![None, Some(Button::Mouse(3))]);
        again.set_bind("bind-mod", "toggle", Some(Button::Key(11)));
        again.set_bind("bind-mod", "zoom", None);
        let saved = fs::read_to_string(folders.settings.join(BINDS_FILE)).expect("binds");
        assert_eq!(saved, "{}");
        assert!(again.chosen.is_empty());
    }

    #[test]
    fn saved_buttons_read_back_and_bad_ones_are_dropped() {
        for button in [None, Some(Button::Key(44)), Some(Button::Mouse(4))] {
            assert_eq!(parse_button(&button_text(button)), Some(button));
        }
        for bad in ["", "key", "key x", "key 70000", "mouse 300", "pad 1"] {
            assert_eq!(parse_button(bad), None, "{bad}");
        }
        let tmp = tempfile::tempdir().expect("tmp");
        let file = tmp.path().join(BINDS_FILE);
        fs::write(&file, r#"{"a":{"x":"key 4","y":"bad"},"b":{}}"#).expect("write");
        let chosen = load_chosen(&file);
        assert_eq!(chosen["a"].get("x"), Some(&Some(Button::Key(4))));
        assert!(!chosen["a"].contains_key("y"));
        fs::write(&file, "not json").expect("write");
        assert!(load_chosen(&file).is_empty());
    }

    #[test]
    fn buttons_have_short_names() {
        assert_eq!(button_label(None), "None");
        assert_eq!(button_label(Some(Button::Key(4))), "A");
        assert_eq!(button_label(Some(Button::Key(30))), "1");
        assert_eq!(button_label(Some(Button::Key(229))), "Right Shift");
        assert_eq!(button_label(Some(Button::Key(999))), "Key 999");
        assert_eq!(button_label(Some(Button::Mouse(0))), "Mouse 1");
    }

    #[test]
    fn every_hid_key_maps_back_to_one_key() {
        for &(key, id) in HID_KEYS {
            assert_eq!(key_code(id), Some(key));
            assert_eq!(hid(key), Some(id));
        }
        assert_eq!(mouse(MouseButton::Forward), Some(4));
        assert_eq!(mouse(MouseButton::Other(9)), None);
    }

    #[test]
    fn a_mod_that_breaks_the_rules_is_listed_with_its_problem() {
        let tmp = tempfile::tempdir().expect("tmp");
        let folders = Folders::at(tmp.path());
        let wasm = wat::parse_str("(module)").expect("wat");
        mako_peakstone::mods::add_local(&folders, package("empty-mod", &wasm), GAME_VERSION)
            .expect("add");
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.reload(&BitmapFont::from_atlas(&[]));
        let status = &mods.statuses()[0];
        assert!(status.problem.is_some());
        assert!(mods.take_messages()[0].starts_with("Drawing mod was not loaded"));
    }

    #[test]
    fn turned_off_mods_stay_off_after_a_restart() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.set_enabled("travel-stats", false);
        mods.set_enabled("my-hud", false);
        mods.set_enabled("my-hud", true);
        let again = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        assert!(again.disabled.contains("travel-stats"));
        assert!(!again.disabled.contains("my-hud"));
    }

    #[test]
    fn a_mods_settings_never_replace_the_games_own_files() {
        let tmp = tempfile::tempdir().expect("tmp");
        let wasm = wat::parse_str(DRAWING_MOD).expect("wat");
        let folders = Folders::at(tmp.path());
        fs::create_dir_all(&folders.drop).expect("drop folder");
        for id in ["disabled", "binds"] {
            fs::write(folders.drop.join(format!("{id}.mpk")), package(id, &wasm)).expect("write");
        }
        let mut mods = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        mods.set_enabled("travel-stats", false);
        mods.reload(&BitmapFont::from_atlas(&[]));
        assert_eq!(mods.statuses().len(), 2);
        assert!(!folders.settings.join(BINDS_FILE).exists());
        for id in ["disabled", "binds"] {
            let saved = fs::read_to_string(folders.settings.join(format!("{id}.mod.json")));
            assert_eq!(saved.expect("settings"), r#"{"scale":"2"}"#);
        }
        let again = PeakstoneMods::new(Some(tmp.path().to_path_buf()));
        assert!(again.disabled.contains("travel-stats"));
        assert_eq!(settings_file_name("travel-stats"), "travel-stats.json");
    }

    #[test]
    fn effects_and_armor_use_registry_names() {
        let mut list = Effects::default();
        list.apply(mako_world::inventory::Effect {
            id: 1,
            amplifier: 1,
            duration: 600,
        });
        list.apply(mako_world::inventory::Effect {
            id: 16,
            amplifier: 0,
            duration: NO_END,
        });
        let out = effects(&list);
        assert_eq!(out[0].id, "minecraft:speed");
        assert_eq!(out[0].level, 2);
        assert_eq!(out[0].ticks_left, Some(600));
        assert_eq!(out[1].id, "minecraft:night_vision");
        assert_eq!(out[1].ticks_left, None);
    }

    #[test]
    fn held_item_and_item_counts_come_from_the_inventory() {
        let id = |name| crate::chat_item::item_id(name).expect(name);
        let stack = |name, count, damage| Some(mako_world::ItemStack::new(id(name), count, damage));
        let mut inventory = Inventory::default();
        inventory.set_slot(HOTBAR_START, stack("bow", 1, 84));
        inventory.set_slot(HOTBAR_START + 1, stack("arrow", 64, 0));
        inventory.set_slot(MAIN_START, stack("arrow", 10, 0));
        inventory.set_slot(ARMOR_START, stack("diamond_helmet", 1, 0));

        assert_eq!(
            held(&inventory),
            Some(ItemStack {
                item: "minecraft:bow".to_owned(),
                count: 1,
                durability: Some(Durability {
                    left: 300,
                    max: 384
                }),
            })
        );
        inventory.select(1);
        assert_eq!(held(&inventory).map(|s| s.count), Some(64));
        inventory.select(2);
        assert_eq!(held(&inventory), None);

        let frame = Rc::new(RefCell::new(Frame {
            carried: carried(&inventory),
            health: Some(HealthBar {
                current: 17.5,
                max: 20.0,
                absorption: 4.0,
            }),
            ..Frame::default()
        }));
        let mut host = GameHost {
            frame: Rc::clone(&frame),
            camera: None,
            font: BitmapFont::from_atlas(&[]),
            area: DEFAULT_AREA,
            draws: Vec::new(),
            settings: BTreeMap::new(),
            settings_file: None,
            settings_changed: false,
        };
        assert_eq!(host.item_count("minecraft:arrow"), 74);
        assert_eq!(host.item_count("minecraft:bow"), 1);
        assert_eq!(host.item_count("minecraft:diamond_helmet"), 0);
        assert_eq!(host.item_count("arrow"), 0);
        assert_eq!(host.item_count("minecraft:262"), 0);
        assert_eq!(host.item_count("minecraft:no_such_item"), 0);
        assert_eq!(host.health().map(|h| h.current), Some(17.5));

        frame.borrow_mut().fps = 144;
        frame.borrow_mut().leave_world();
        assert_eq!(host.health(), None);
        assert_eq!(host.item_count("minecraft:arrow"), 0);
        assert_eq!(host.fps(), 144);
    }
}
