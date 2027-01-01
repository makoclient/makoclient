//! The 1.8.9 mod menu as the 1.21.11 game's menu.

use std::sync::Arc;

use mako_client_cosmetics::cosmetics::CapeChoice;
use mako_render::Ui;

use crate::app;
use crate::clipboard::SystemClipboard;
use crate::game_options::GameOptions;
use crate::hud_mods::{DollSpot, HudFrame};
use mako_inventory::text_edit::Clipboard;

use crate::mod_menu::{ClipboardRequest, Handled, Held, ModMenu, Page, StoreView, Viewport};
use crate::mods::Mods;
use crate::v774_mod_menu::{
    HatPicture, LockerStand, MenuInput, MenuReply, MenuScreen, ModMenuHost,
};
use crate::widgets::Rect;

pub(crate) struct Host {
    pub(crate) menu: ModMenu,
    clipboard: SystemClipboard,
    /// The cape and hat that are saved already.
    saved: Option<app::Outfit>,
}

impl Host {
    pub(crate) fn new() -> Self {
        let mut menu = ModMenu::new();
        menu.limit_to(crate::v774_mod_menu::has);
        // The renderer runs no shader pack in 1.21.11; the Shaders page says so.
        menu.set_shader_state(crate::mod_menu::ShaderState {
            unavailable: true,
            ..Default::default()
        });
        Self {
            menu,
            clipboard: SystemClipboard::new(),
            saved: None,
        }
    }
}

pub fn host() -> Box<dyn ModMenuHost> {
    Box::new(Host::new())
}

fn view(screen: MenuScreen) -> Viewport {
    Viewport::new(screen.width, screen.height, screen.gui_scale)
}

impl ModMenuHost for Host {
    fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    fn set_options(&mut self, options: &GameOptions) {
        self.menu.set_options(options);
    }

    fn take_options(&mut self) -> Option<GameOptions> {
        self.menu.take_options()
    }

    fn take_save(&mut self) -> bool {
        let save = self.menu.take_save();
        let worn = app::outfit();
        if save && self.saved.as_ref().is_some_and(|saved| *saved != worn) {
            app::remember_worn();
            self.saved = Some(worn);
        }
        save
    }

    fn server_joined(&mut self, address: &str, mods: &mut Mods) -> Option<String> {
        self.menu.profile_server_joined(address, mods)
    }

    fn shows_hud(&self) -> bool {
        self.menu.shows_hud()
    }

    fn open(&mut self, screen: MenuScreen) -> Option<(f32, f32)> {
        self.saved = Some(app::outfit());
        self.menu.open(Page::HudEditor);
        self.menu.take_cursor_request(view(screen))
    }

    fn close(&mut self, mods: &Mods) {
        self.menu.finish_edit(mods);
        self.menu.close();
    }

    fn input(
        &mut self,
        input: MenuInput<'_>,
        screen: MenuScreen,
        shift: bool,
        ctrl: bool,
        mods: &mut Mods,
        frame: &HudFrame,
    ) -> MenuReply {
        let held = Held { shift, ctrl };
        let handled = self
            .menu
            .handle(input, view(screen), mods, frame, held, &mut self.clipboard);
        match self.menu.take_clipboard_request() {
            Some(ClipboardRequest::Copy(text)) => self.clipboard.set(&text),
            Some(ClipboardRequest::Paste) => {
                let text = self.clipboard.get().unwrap_or_default();
                self.menu.paste_profile_code(&text, mods);
            }
            Some(ClipboardRequest::PasteTheme) | None => {}
        }
        match handled {
            Handled::Outcome(outcome) => MenuReply {
                click: outcome.click,
                closed: outcome.closed,
                kill_sound: outcome.kill_sound,
            },
            Handled::Done | Handled::Changed => MenuReply::default(),
        }
    }

    fn draw(&mut self, ui: &mut Ui, screen: MenuScreen, mods: &Mods, frame: &HudFrame) {
        // The menu's own text is in the interface font, as in 1.8.9; its widgets swap the
        // game font back in.
        ui.swap_mc_font();
        self.menu.draw(ui, view(screen), mods, frame);
        ui.swap_mc_font();
    }

    fn dolls(&self) -> &[DollSpot] {
        self.menu.dolls()
    }

    fn locker(&self) -> Option<LockerStand> {
        let pictures: Vec<_> = self
            .menu
            .floating_hats()
            .iter()
            .map(|hat| {
                let (centre, height, yaw) = hat.placement();
                HatPicture {
                    centre,
                    height,
                    yaw,
                    item: hat.item().into(),
                }
            })
            .collect();
        let preview = self.menu.locker_preview();
        if preview.is_none() && pictures.is_empty() {
            return None;
        }
        let (feet, height, yaw) = preview
            .as_ref()
            .map_or_else(Default::default, |preview| preview.placement());
        Some(LockerStand {
            player: preview.is_some(),
            feet,
            height,
            yaw,
            cape: preview.map_or(CapeChoice::NONE, |preview| preview.cape()),
            hat: self.menu.preview_hat().map(Arc::from),
            pictures,
        })
    }

    fn covers(&self, rect: Rect) -> bool {
        self.menu.covers(rect)
    }

    fn show(&mut self, page: &str) {
        self.menu.open(Page::HudEditor);
        match page {
            "editor" => {}
            "mods" => self.menu.show(Page::Mods),
            "locker" => self.menu.show(Page::Locker),
            "store" => self.menu.show(Page::Store),
            "store_explore" => {
                self.menu.show(Page::Store);
                self.menu.open_store_view(StoreView::Explore);
            }
            "settings" => self.menu.show(Page::Settings),
            "settings_hud" => {
                self.menu.show(Page::Settings);
                self.menu.show_section("HUD");
            }
            id => {
                if let Some(index) = mako_mods::BUILTIN.iter().position(|info| info.id == id) {
                    self.menu.show(Page::Mod(index));
                }
            }
        }
        self.menu.skip_animation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_page_of_1_21_11_says_they_do_not_run_there() {
        assert!(crate::v774_mod_menu::has(mako_mods::SHADERS));
        let host = Host::new();
        let mods = Mods::new(mako_mods::ModConfig::default(), None);
        let (text, error) = host.menu.shader_status_text(&mods);
        assert!(
            !error && text.contains("not available in 1.21.11"),
            "{text}"
        );
    }
}
