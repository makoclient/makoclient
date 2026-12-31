use std::path::PathBuf;

use mako_mods::ModConfig;
use mako_render::{Ui, Weight, rgb};
use winit::keyboard::KeyCode;

use super::profile_popup::{Popup, Transport};
use super::{DANGER, Hit, ModMenu, SEARCH_H, TEXT, fit, wrap};
use crate::mod_profiles::{DEFAULT_NAME, MAX_NAME_CHARS, ProfileError, ProfileStore, server_key};
use crate::mods::Mods;
use crate::widgets::{Field, Rect};

pub(super) const BAR_W: f32 = 124.0;

const PANEL_W: f32 = 156.0;
const PANEL_PAD: f32 = 5.0;
const ROW_H: f32 = 15.0;
const BUTTON_H: f32 = 16.0;
const FIELD_H: f32 = 15.0;
const SMALL: f32 = 4.8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ProfileHit {
    Chip,
    Panel,
    Pick(usize),
    New,
    Rename,
    Delete,
    Name,
    Save,
    Cancel,
    Share,
    EnterCode,
    CopyDigits,
    CopyCode,
    PasteCode,
    Fetch,
    Apply,
    Dismiss,
    Server,
}

/// A clipboard step the menu cannot do itself; the app does it after the click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardRequest {
    Copy(String),
    Paste,
    PasteTheme,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Edit {
    New,
    Rename(usize),
}

#[derive(Default)]
pub(super) struct Profiles {
    pub(super) store: Option<ProfileStore>,
    path: Option<PathBuf>,
    open: bool,
    edit: Option<(Edit, Field)>,
    confirm: Option<usize>,
    pub(super) popup: Option<Popup>,
    pub(super) send: Option<Transport>,
    error: Option<ProfileError>,
    /// A short result line under the buttons, red when it is a problem.
    pub(super) notice: Option<(String, bool)>,
    pub(super) request: Option<ClipboardRequest>,
    /// The server the player is on, as a [`server_key`].
    server: Option<String>,
}

impl Profiles {
    pub(super) fn editing(&self) -> bool {
        self.edit.is_some() || self.popup.is_some()
    }

    pub(super) fn reset(&mut self) {
        self.open = false;
        self.edit = None;
        self.confirm = None;
        self.popup = None;
        self.error = None;
        self.notice = None;
    }

    pub(super) fn ensure(&mut self, mods: &Mods) {
        let path = mods.path().map(|p| p.with_extension("profiles.json"));
        if self.store.is_none() || self.path != path {
            self.store = Some(ProfileStore::load(path.as_deref(), &mods.config));
            self.path = path;
            self.reset();
        }
    }

    pub(super) fn save(&self) {
        if let Some(store) = &self.store {
            store.save_later(self.path.as_deref());
        }
    }
}

impl ModMenu {
    pub(super) fn draw_profile_chip(&mut self, ui: &mut Ui, rect: Rect, mods: &Mods) {
        self.profiles.ensure(mods);
        let name = self
            .profiles
            .store
            .as_ref()
            .map_or(DEFAULT_NAME, ProfileStore::active_name)
            .to_string();
        let hit = Hit::Profile(ProfileHit::Chip);
        let lit = self.profiles.open || self.is_hovered(hit);
        ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.well, 5.0);
        let edge = if lit {
            self.palette.accent
        } else {
            self.palette.divider
        };
        ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, 5.0, 0.6);
        let size = 5.6;
        let ty = rect.y + (rect.h - ui.line_height(size)) / 2.0;
        let x = rect.x + 8.0;
        let used = ui.text(x, ty, "Profile", size, Weight::Regular, self.palette.muted);
        let room = rect.w - 8.0 - used - 5.0 - 16.0;
        let label = fit(ui, &name, size, Weight::SemiBold, room);
        ui.text(
            x + used + 5.0,
            ty,
            &label,
            size,
            Weight::SemiBold,
            rgb(TEXT),
        );
        let (cx, cy) = (rect.x + rect.w - 10.0, rect.y + rect.h / 2.0);
        let color = if lit { rgb(TEXT) } else { self.palette.muted };
        ui.line((cx - 2.2, cy - 1.0), (cx, cy + 1.2), 1.3, color);
        ui.line((cx, cy + 1.2), (cx + 2.2, cy - 1.0), 1.3, color);
        self.push(rect, hit);
    }

    pub(super) fn draw_profile_menu(&mut self, ui: &mut Ui, body: Rect, mods: &Mods) {
        if !self.profiles.open {
            return;
        }
        self.profiles.ensure(mods);
        let Some(store) = self.profiles.store.as_ref() else {
            return;
        };
        let names: Vec<String> = store.names().map(str::to_string).collect();
        let active = store.active();
        let server = self
            .profiles
            .server
            .clone()
            .map(|key| (store.for_server(&key) == Some(active), key));
        let editing = self.profiles.edit.as_ref().map(|(edit, field)| {
            let hint = match edit {
                Edit::New => "Name for a copy of your current settings.",
                Edit::Rename(_) => "New name for this profile.",
            };
            (*edit, format!("{}|", field.text()), hint)
        });
        let confirm = self.profiles.confirm == Some(active);
        let inner = PANEL_W - 2.0 * PANEL_PAD;
        let (message, danger) = match (&self.profiles.error, &self.profiles.notice) {
            (Some(error), _) => (Some(error.to_string()), true),
            (None, Some((text, danger))) => (Some(text.clone()), *danger),
            (None, None) => (None, false),
        };
        let error_lines = message.map_or_else(Vec::new, |text| wrap(ui, &text, SMALL, inner));
        let line = ui.line_height(SMALL);
        let footer = if editing.is_some() {
            FIELD_H + 2.0 + line + 4.0 + BUTTON_H
        } else if server.is_some() {
            3.0 * BUTTON_H + 8.0
        } else {
            2.0 * BUTTON_H + 4.0
        };
        let errors = if error_lines.is_empty() {
            0.0
        } else {
            error_lines.len() as f32 * line + 4.0
        };
        let height = PANEL_PAD + names.len() as f32 * ROW_H + 5.0 + footer + errors + PANEL_PAD;
        let panel = Rect::new(
            body.x + body.w - PANEL_W,
            body.y + SEARCH_H + 3.0,
            PANEL_W,
            height,
        );
        ui.rect(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            self.palette.selected,
            6.0,
        );
        ui.stroke(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            self.palette.border,
            6.0,
            0.7,
        );
        self.push(panel, Hit::Profile(ProfileHit::Panel));
        let left = panel.x + PANEL_PAD;
        let mut y = panel.y + PANEL_PAD;
        for (i, name) in names.iter().enumerate() {
            let row = Rect::new(left, y, inner, ROW_H);
            let hit = Hit::Profile(ProfileHit::Pick(i));
            if i == active {
                ui.rect(row.x, row.y, row.w, row.h, self.palette.accent_soft, 4.0);
            } else if self.is_hovered(hit) {
                ui.rect(row.x, row.y, row.w, row.h, self.palette.control, 4.0);
            }
            let size = 5.6;
            let ty = row.y + (row.h - ui.line_height(size)) / 2.0;
            if i == active {
                ui.rect(
                    row.x + 5.0,
                    row.y + row.h / 2.0 - 1.5,
                    3.0,
                    3.0,
                    self.palette.accent,
                    1.5,
                );
            }
            let color = if i == active {
                self.palette.accent_text
            } else {
                rgb(TEXT)
            };
            let text = fit(ui, name, size, Weight::Regular, inner - 18.0);
            ui.text(row.x + 13.0, ty, &text, size, Weight::Regular, color);
            self.push(row, hit);
            y += ROW_H;
        }
        y += 2.0;
        ui.rect(left, y, inner, 0.6, self.palette.divider, 0.0);
        y += 3.0;
        if let Some((_, text, hint)) = editing {
            let field = Rect::new(left, y, inner, FIELD_H);
            ui.typing_at(field.x, field.y, field.w, field.h);
            ui.rect(
                field.x,
                field.y,
                field.w,
                field.h,
                self.palette.accent_soft,
                3.0,
            );
            ui.stroke(
                field.x,
                field.y,
                field.w,
                field.h,
                self.palette.accent,
                3.0,
                0.7,
            );
            let shown = fit(ui, &text, 5.4, Weight::SemiBold, field.w - 8.0);
            let ty = field.y + (field.h - ui.line_height(5.4)) / 2.0;
            ui.text(field.x + 4.0, ty, &shown, 5.4, Weight::SemiBold, rgb(TEXT));
            self.push(field, Hit::Profile(ProfileHit::Name));
            y += FIELD_H + 2.0;
            ui.text(left, y, hint, SMALL, Weight::Regular, self.palette.muted);
            y += line + 4.0;
            let half = ((inner - 4.0) / 2.0).floor();
            self.button(
                ui,
                Rect::new(left, y, half, BUTTON_H),
                Hit::Profile(ProfileHit::Save),
                "Save",
                true,
            );
            self.button(
                ui,
                Rect::new(left + half + 4.0, y, half, BUTTON_H),
                Hit::Profile(ProfileHit::Cancel),
                "Cancel",
                false,
            );
            y += BUTTON_H;
        } else {
            let third = ((inner - 8.0) / 3.0).floor();
            let buttons = [
                (ProfileHit::New, "New", false),
                (ProfileHit::Rename, "Rename", false),
                (
                    ProfileHit::Delete,
                    if confirm { "Sure?" } else { "Delete" },
                    confirm,
                ),
            ];
            for (n, (action, label, primary)) in buttons.into_iter().enumerate() {
                let rect = Rect::new(left + n as f32 * (third + 4.0), y, third, BUTTON_H);
                self.button(ui, rect, Hit::Profile(action), label, primary);
            }
            y += BUTTON_H + 4.0;
            let half = ((inner - 4.0) / 2.0).floor();
            self.button(
                ui,
                Rect::new(left, y, half, BUTTON_H),
                Hit::Profile(ProfileHit::Share),
                "Share",
                false,
            );
            self.button(
                ui,
                Rect::new(left + half + 4.0, y, half, BUTTON_H),
                Hit::Profile(ProfileHit::EnterCode),
                "Enter code",
                false,
            );
            y += BUTTON_H;
            if let Some((used, key)) = &server {
                y += 4.0;
                let label = if *used {
                    format!("Used on {key}")
                } else {
                    format!("Use on {key}")
                };
                let label = fit(ui, &label, 5.4, Weight::SemiBold, inner - 10.0);
                self.button(
                    ui,
                    Rect::new(left, y, inner, BUTTON_H),
                    Hit::Profile(ProfileHit::Server),
                    &label,
                    *used,
                );
                y += BUTTON_H;
            }
        }
        y += 4.0;
        let color = if danger {
            rgb(DANGER)
        } else {
            self.palette.muted
        };
        for text in &error_lines {
            ui.text(left, y, text, SMALL, Weight::Regular, color);
            y += line;
        }
    }

    pub(super) fn profile_action(&mut self, action: ProfileHit, mods: &mut Mods) {
        self.profiles.ensure(mods);
        if action != ProfileHit::Delete {
            self.profiles.confirm = None;
        }
        if !matches!(action, ProfileHit::Panel | ProfileHit::Name) {
            self.profiles.notice = None;
        }
        match action {
            ProfileHit::Panel | ProfileHit::Name => {}
            ProfileHit::Chip => {
                self.profiles.open = !self.profiles.open;
                self.profiles.edit = None;
                self.profiles.error = None;
            }
            ProfileHit::Pick(index) => {
                let config = self
                    .profiles
                    .store
                    .as_mut()
                    .and_then(|store| store.switch(index, &mods.config));
                if let Some(config) = config {
                    self.profiles.save();
                    self.profiles.reset();
                    self.apply_profile(config, mods);
                }
            }
            ProfileHit::New => {
                self.profiles.error = None;
                self.profiles.edit = Some((Edit::New, Field::new("", MAX_NAME_CHARS)));
            }
            ProfileHit::Rename => {
                self.profiles.error = None;
                let current = self
                    .profiles
                    .store
                    .as_ref()
                    .map(|store| (store.active(), store.active_name().to_string()));
                if let Some((index, name)) = current {
                    self.profiles.edit =
                        Some((Edit::Rename(index), Field::new(&name, MAX_NAME_CHARS)));
                }
            }
            ProfileHit::Delete => self.delete_profile(mods),
            ProfileHit::Save => self.commit_profile_edit(mods),
            ProfileHit::Cancel => {
                self.profiles.edit = None;
                self.profiles.error = None;
            }
            ProfileHit::Share
            | ProfileHit::EnterCode
            | ProfileHit::CopyDigits
            | ProfileHit::CopyCode
            | ProfileHit::PasteCode
            | ProfileHit::Fetch
            | ProfileHit::Apply
            | ProfileHit::Dismiss => self.popup_action(action, mods),
            ProfileHit::Server => {
                self.profiles.error = None;
                let (Some(key), Some(store)) =
                    (self.profiles.server.clone(), self.profiles.store.as_mut())
                else {
                    return;
                };
                let name = store.active_name().to_string();
                let text = if store.toggle_server(&key) {
                    format!("{name} is used whenever you join {key}.")
                } else {
                    format!("Joining {key} no longer changes the profile.")
                };
                self.profiles.save();
                self.profiles.notice = Some((text, false));
            }
        }
    }

    /// Opens the profile list on a server with a shared code, as the `mods-profiles` snapshot scene shows it.
    pub fn show_profile_shared(&mut self, mods: &mut Mods) {
        self.profile_server_joined("mc.example.net", mods);
        self.profile_action(ProfileHit::Chip, mods);
        self.show_shared_popup("48213");
    }

    /// The player joined a server. Switches to the profile tied to it and returns its name, or `None` when nothing
    /// changed.
    pub fn profile_server_joined(&mut self, address: &str, mods: &mut Mods) -> Option<String> {
        self.profiles.ensure(mods);
        let key = server_key(address);
        self.profiles.server.clone_from(&key);
        let store = self.profiles.store.as_mut()?;
        let index = store.for_server(&key?)?;
        if index == store.active() {
            return None;
        }
        let config = store.switch(index, &mods.config)?;
        let name = store.active_name().to_string();
        self.profiles.save();
        self.apply_profile(config, mods);
        Some(name)
    }

    /// Takes the settings and profiles from their files again, after a game that has its own copy
    /// of both.
    pub fn reload(&mut self, mods: &mut Mods) {
        let Some(path) = mods.path().map(PathBuf::from) else {
            return;
        };
        *mods = Mods::load(Some(path));
        self.profiles.store = None;
        self.profiles.reset();
        self.reset_hud_history();
    }

    pub fn profile_server_left(&mut self) {
        self.profiles.server = None;
    }

    pub fn take_clipboard_request(&mut self) -> Option<ClipboardRequest> {
        self.profiles
            .request
            .take()
            .or_else(|| self.theme_share.take_request())
    }

    fn delete_profile(&mut self, mods: &mut Mods) {
        let Some(active) = self.profiles.store.as_ref().map(ProfileStore::active) else {
            return;
        };
        if self.profiles.confirm != Some(active) {
            self.profiles.confirm = Some(active);
            self.profiles.error = None;
            return;
        }
        self.profiles.confirm = None;
        let result = self
            .profiles
            .store
            .as_mut()
            .map(|store| store.delete(active));
        match result {
            Some(Ok(config)) => {
                self.profiles.error = None;
                self.profiles.save();
                if let Some(config) = config {
                    self.apply_profile(config, mods);
                }
            }
            Some(Err(error)) => self.profiles.error = Some(error),
            None => {}
        }
    }

    fn commit_profile_edit(&mut self, mods: &mut Mods) {
        let Some((edit, field)) = self.profiles.edit.take() else {
            return;
        };
        let text = field.text();
        let result = self.profiles.store.as_mut().map(|store| match edit {
            Edit::New => store.create(&text, &mods.config),
            Edit::Rename(index) => store.rename(index, &text),
        });
        match result {
            Some(Ok(())) => {
                self.profiles.error = None;
                self.profiles.save();
            }
            Some(Err(error)) => {
                self.profiles.error = Some(error);
                self.profiles.edit = Some((edit, field));
            }
            None => {}
        }
    }

    pub(super) fn apply_profile(&mut self, config: ModConfig, mods: &mut Mods) {
        mods.config = config;
        mods.changed();
        self.reset_hud_history();
    }

    pub(super) fn profile_outside(&mut self, hit: Option<Hit>) -> bool {
        if !self.profiles.open || matches!(hit, Some(Hit::Profile(_))) {
            return false;
        }
        self.profiles.reset();
        true
    }

    pub(super) fn profile_key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        mods: &mut Mods,
    ) -> bool {
        if self.profiles.popup_open() {
            self.popup_key(code, text, mods);
            return true;
        }
        if let Some((_, field)) = self.profiles.edit.as_mut() {
            match (code, text) {
                (KeyCode::Backspace, _) => field.backspace(),
                (KeyCode::Enter | KeyCode::NumpadEnter, _) => self.commit_profile_edit(mods),
                (KeyCode::Escape, _) => {
                    self.profiles.edit = None;
                    self.profiles.error = None;
                }
                (_, Some(typed)) => field.type_text(typed),
                _ => {}
            }
            return true;
        }
        if self.profiles.open && code == KeyCode::Escape {
            self.profiles.reset();
            return true;
        }
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn type_name(menu: &mut ModMenu, mods: &mut Mods, name: &str) {
        menu.profile_key(KeyCode::KeyA, Some(name), mods);
        menu.profile_key(KeyCode::Enter, None, mods);
    }

    fn names(menu: &ModMenu) -> Vec<String> {
        menu.profiles
            .store
            .as_ref()
            .unwrap()
            .names()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn picking_a_profile_applies_it_at_once() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        mods.config.set_enabled(mako_mods::KEYSTROKES, true);
        menu.profile_action(ProfileHit::Chip, &mut mods);
        assert!(menu.profiles.open);
        menu.profile_action(ProfileHit::Pick(1), &mut mods);
        assert!(!menu.profiles.open);
        assert!(!mods.config.enabled(mako_mods::KEYSTROKES));
        assert!(mods.config.enabled(mako_mods::FPS));
        menu.profile_action(ProfileHit::Pick(0), &mut mods);
        assert!(mods.config.enabled(mako_mods::KEYSTROKES));
    }

    #[test]
    fn a_new_profile_copies_the_current_settings() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        mods.config.set_enabled(mako_mods::COMPASS, true);
        menu.profile_action(ProfileHit::New, &mut mods);
        assert!(menu.profiles.editing());
        type_name(&mut menu, &mut mods, "Mine");
        assert!(!menu.profiles.editing());
        assert_eq!(names(&menu), vec!["Default", "Low-end", "Mine"]);
        assert!(mods.config.enabled(mako_mods::COMPASS));
        assert_eq!(menu.profiles.store.as_ref().unwrap().active_name(), "Mine");
    }

    #[test]
    fn a_bad_name_keeps_the_field_open_with_an_error() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        menu.profile_action(ProfileHit::New, &mut mods);
        type_name(&mut menu, &mut mods, "a/b");
        assert!(menu.profiles.editing());
        assert_eq!(menu.profiles.error, Some(ProfileError::BadCharacter));
        menu.profile_key(KeyCode::Escape, None, &mut mods);
        assert!(!menu.profiles.editing());
        assert_eq!(names(&menu).len(), 2);
    }

    #[test]
    fn rename_changes_the_active_profile() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        menu.profile_action(ProfileHit::Rename, &mut mods);
        for _ in 0..DEFAULT_NAME.len() {
            menu.profile_key(KeyCode::Backspace, None, &mut mods);
        }
        type_name(&mut menu, &mut mods, "Main");
        assert_eq!(names(&menu), vec!["Main", "Low-end"]);
    }

    #[test]
    fn delete_needs_a_second_click_and_never_removes_the_last_profile() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        menu.profile_action(ProfileHit::Delete, &mut mods);
        assert_eq!(names(&menu).len(), 2);
        menu.profile_action(ProfileHit::Delete, &mut mods);
        assert_eq!(names(&menu), vec!["Low-end"]);
        assert!(mods.config.enabled(mako_mods::FPS));
        menu.profile_action(ProfileHit::Delete, &mut mods);
        menu.profile_action(ProfileHit::Delete, &mut mods);
        assert_eq!(names(&menu).len(), 1);
        assert_eq!(menu.profiles.error, Some(ProfileError::LastProfile));
    }

    #[test]
    fn profiles_are_saved_next_to_the_mod_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods").join("player.json");
        let mut menu = ModMenu::new();
        let mut mods = Mods::new(ModConfig::default(), Some(path.clone()));
        menu.profile_action(ProfileHit::New, &mut mods);
        type_name(&mut menu, &mut mods, "Saved");
        let file = dir.path().join("mods").join("player.profiles.json");
        mako_mods::settle(&file);
        assert!(file.exists());
        let mut later = ModMenu::new();
        let mut again = Mods::new(ModConfig::default(), Some(path));
        later.profile_action(ProfileHit::Chip, &mut again);
        assert_eq!(names(&later), vec!["Default", "Low-end", "Saved"]);
        assert_eq!(
            later.profiles.store.as_ref().unwrap().active_name(),
            "Saved"
        );
    }

    #[test]
    fn a_click_outside_closes_the_list_and_escape_closes_it_too() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        menu.profile_action(ProfileHit::Chip, &mut mods);
        assert!(!menu.profile_outside(Some(Hit::Profile(ProfileHit::Panel))));
        assert!(menu.profile_outside(None));
        assert!(!menu.profiles.open);
        menu.profile_action(ProfileHit::Chip, &mut mods);
        assert!(menu.profile_key(KeyCode::Escape, None, &mut mods));
        assert!(!menu.profiles.open);
        assert!(!menu.profile_key(KeyCode::Escape, None, &mut mods));
    }

    /// The title screen and a 1.21.11 game share the two files, each with its own copy in memory.
    #[test]
    fn a_game_and_the_title_screen_keep_each_others_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods").join("player.json");
        let load = || (ModMenu::new(), Mods::load(Some(path.clone())));
        let (mut title, mut title_mods) = load();
        title_mods.config.set_enabled(mako_mods::KEYSTROKES, true);
        title_mods.changed();
        title.profile_action(ProfileHit::New, &mut title_mods);
        type_name(&mut title, &mut title_mods, "PvP");
        title_mods.config.set_enabled(mako_mods::COMPASS, true);
        title_mods.changed();
        title
            .profiles
            .store
            .as_mut()
            .unwrap()
            .toggle_server("mc.example.net");
        title.profiles.save();
        title.profile_action(ProfileHit::Chip, &mut title_mods);
        title.profile_action(ProfileHit::Pick(0), &mut title_mods);
        assert!(!title_mods.config.enabled(mako_mods::COMPASS));

        // What the title screen changed is there in the game, which picks the server's profile.
        let (mut game, mut game_mods) = load();
        assert!(game_mods.config.enabled(mako_mods::KEYSTROKES));
        let joined = game.profile_server_joined("mc.example.net", &mut game_mods);
        assert_eq!(joined.as_deref(), Some("PvP"));
        assert!(game_mods.config.enabled(mako_mods::COMPASS));
        game_mods.config.set_enabled(mako_mods::FPS, true);
        game_mods.changed();
        game.profile_action(ProfileHit::New, &mut game_mods);
        type_name(&mut game, &mut game_mods, "Fresh");
        game.profile_action(ProfileHit::Chip, &mut game_mods);
        game.profile_action(ProfileHit::Pick(2), &mut game_mods);

        // Back at the title screen: the game's settings and profiles count.
        title.reload(&mut title_mods);
        assert!(title_mods.config == game_mods.config);
        title.profile_action(ProfileHit::Chip, &mut title_mods);
        assert_eq!(names(&title), ["Default", "Low-end", "PvP", "Fresh"]);
        title.profile_action(ProfileHit::Pick(0), &mut title_mods);
        assert!(!title_mods.config.enabled(mako_mods::COMPASS));
        title.profile_action(ProfileHit::Chip, &mut title_mods);
        title.profile_action(ProfileHit::Pick(2), &mut title_mods);
        for id in [mako_mods::KEYSTROKES, mako_mods::COMPASS, mako_mods::FPS] {
            assert!(title_mods.config.enabled(id), "{id}");
        }
    }

    #[test]
    fn joining_a_tied_server_switches_the_profile() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        mods.config.set_enabled(mako_mods::KEYSTROKES, true);
        assert_eq!(
            menu.profile_server_joined("Mc.Hypixel.net:25565", &mut mods),
            None
        );
        menu.profile_action(ProfileHit::Chip, &mut mods);
        menu.profile_action(ProfileHit::Pick(1), &mut mods);
        menu.profile_action(ProfileHit::Chip, &mut mods);
        menu.profile_action(ProfileHit::Server, &mut mods);
        assert!(
            menu.profiles
                .notice
                .as_ref()
                .is_some_and(|(text, _)| text.contains("mc.hypixel.net"))
        );
        menu.profile_action(ProfileHit::Pick(0), &mut mods);
        assert!(mods.config.enabled(mako_mods::KEYSTROKES));
        menu.profile_server_left();
        assert_eq!(
            menu.profile_server_joined("mc.hypixel.net", &mut mods)
                .as_deref(),
            Some("Low-end")
        );
        assert!(!mods.config.enabled(mako_mods::KEYSTROKES));
        assert_eq!(
            menu.profile_server_joined("mc.hypixel.net", &mut mods),
            None
        );
        assert_eq!(menu.profile_server_joined("other.net", &mut mods), None);
    }

    #[test]
    fn without_a_server_the_server_button_does_nothing() {
        let mut menu = ModMenu::new();
        let mut mods = Mods::paused();
        menu.profile_action(ProfileHit::Chip, &mut mods);
        menu.profile_action(ProfileHit::Server, &mut mods);
        assert_eq!(menu.profiles.notice, None);
    }
}
