//! The in-game mod menu and HUD editor. The menu itself is the 1.8.9 one and lives in
//! `mako-client`, which this crate cannot depend on, so it is handed in as a host.

use std::sync::{Arc, OnceLock};

use mako_client_cosmetics::cosmetics::CapeChoice;
use mako_render::Ui;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::game_options::GameOptions;
use crate::hud_mods::{DollSpot, HudFrame};
use crate::mods::Mods;
use crate::v774_controls::Controls;
use crate::widgets::Rect;

/// The input the menu takes, the same in both games.
#[derive(Debug, Clone, Copy)]
pub enum MenuInput<'a> {
    Cursor {
        x: f32,
        y: f32,
    },
    Button {
        button: MouseButton,
        pressed: bool,
    },
    Wheel(MouseScrollDelta),
    Key {
        code: KeyCode,
        text: Option<&'a str>,
        pressed: bool,
        repeat: bool,
    },
}

impl<'a> MenuInput<'a> {
    pub fn of(event: &'a WindowEvent) -> Option<Self> {
        Some(match event {
            WindowEvent::CursorMoved { position, .. } => Self::Cursor {
                x: position.x as f32,
                y: position.y as f32,
            },
            WindowEvent::MouseInput { state, button, .. } => Self::Button {
                button: *button,
                pressed: *state == ElementState::Pressed,
            },
            WindowEvent::MouseWheel { delta, .. } => Self::Wheel(*delta),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return None;
                };
                Self::Key {
                    code,
                    text: event.text.as_deref(),
                    pressed: event.state == ElementState::Pressed,
                    repeat: event.repeat,
                }
            }
            _ => return None,
        })
    }
}

/// The window in physical pixels and the game's GUI scale.
#[derive(Debug, Clone, Copy)]
pub struct MenuScreen {
    pub width: u32,
    pub height: u32,
    pub gui_scale: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MenuReply {
    /// Play the interface click.
    pub click: bool,
    pub closed: bool,
    /// Play the chosen kill sound, as its preview asks.
    pub kill_sound: bool,
}

/// The models of the Cosmetics and Store pages. Places and sizes are in GUI pixels.
#[derive(Debug, Clone)]
pub struct LockerStand {
    pub player: bool,
    pub feet: (f32, f32),
    pub height: f32,
    pub yaw: f32,
    pub cape: CapeChoice,
    pub hat: Option<Arc<str>>,
    pub pictures: Vec<HatPicture>,
}

/// A hat alone, on its tile of the Cosmetics page.
#[derive(Debug, Clone)]
pub struct HatPicture {
    pub centre: (f32, f32),
    pub height: f32,
    pub yaw: f32,
    pub item: Arc<str>,
}

pub trait ModMenuHost {
    fn is_open(&self) -> bool;

    /// The options of the game as they are now, for the rows of the menu that show some of them.
    fn set_options(&mut self, options: &GameOptions);

    /// The options once more if the player changed one of them in the menu.
    fn take_options(&mut self) -> Option<GameOptions>;

    /// A change of the options is complete and should be written to disk.
    fn take_save(&mut self) -> bool;

    /// The server at `address` was joined: switches to the profile picked for it and gives that
    /// profile's name.
    fn server_joined(&mut self, address: &str, mods: &mut Mods) -> Option<String>;

    /// A menu page is up: the HUD behind it shows sample values. `false` in the HUD editor,
    /// which draws the widgets itself.
    fn shows_hud(&self) -> bool;

    /// Opens on the HUD editor and returns where to put the pointer.
    fn open(&mut self, screen: MenuScreen) -> Option<(f32, f32)>;

    fn close(&mut self, mods: &Mods);

    fn input(
        &mut self,
        input: MenuInput<'_>,
        screen: MenuScreen,
        shift: bool,
        ctrl: bool,
        mods: &mut Mods,
        frame: &HudFrame,
    ) -> MenuReply;

    fn draw(&mut self, ui: &mut Ui, screen: MenuScreen, mods: &Mods, frame: &HudFrame);

    /// Where the own player model stands in the editor or a settings preview.
    fn dolls(&self) -> &[DollSpot];

    /// The models of the Cosmetics page while it is the one on screen.
    fn locker(&self) -> Option<LockerStand>;

    /// The menu is drawn over this part of the HUD.
    fn covers(&self, rect: Rect) -> bool;

    /// The shot harness opens a page by name: `editor`, `mods`, `settings`,
    /// `settings_hud` or a mod's id.
    fn show(&mut self, page: &str);
}

/// A screen the server, a death or the game opens takes the menu's place: the menu saves what
/// it was editing and closes, and no movement key stays held.
pub fn yield_to_screen(menu: &mut dyn ModMenuHost, mods: &Mods, controls: &mut Controls) -> bool {
    if !menu.is_open() {
        return false;
    }
    menu.close(mods);
    controls.clear();
    true
}

static HOST: OnceLock<fn() -> Box<dyn ModMenuHost>> = OnceLock::new();

pub fn set_mod_menu_host(host: fn() -> Box<dyn ModMenuHost>) {
    let _ = HOST.set(host);
}

pub fn host() -> Option<Box<dyn ModMenuHost>> {
    HOST.get().map(|make| make())
}

/// The mods 1.8.9 has that 1.21.11 does not. Creative fly boost would move the player other
/// than the real client does, and the Old Animations are not drawn there yet.
const MISSING: [&str; 2] = [mako_mods::FLY_BOOST, mako_mods::OLD_ANIMATIONS];

/// The mods 1.21.11 has. Shaders are listed although they do not run in 1.21.11, so that their
/// page can say so instead of the mod being missing.
pub fn has(id: &str) -> bool {
    !MISSING.contains(&id)
}
