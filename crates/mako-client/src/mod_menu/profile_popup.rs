use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use mako_mods::ModConfig;
use mako_render::{Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use super::profiles::ProfileHit;
use super::{ClipboardRequest, DANGER, Hit, ModMenu, TEXT, fit, wrap};
use crate::mod_profiles::{
    CODE_PREFIX, DEFAULT_NAME, ProfileStore, changes, keep_local, read_share_code, share_code,
};
use crate::mods::Mods;
use crate::profile_share::{
    self, CODE_DIGITS, LIFETIME_SECS, Reply, Request, ShareError, valid_code,
};
use crate::widgets::{Field, Rect};

const WIDTH: f32 = 196.0;
const PAD: f32 = 10.0;
const BUTTON_H: f32 = 17.0;
const FIELD_H: f32 = 20.0;
const TITLE: f32 = 7.0;
const BODY: f32 = 5.4;
const DIGITS: f32 = 20.0;
const MAX_CHANGE_LINES: usize = 10;

pub(super) type Transport = fn(Request) -> Receiver<Result<Reply, ShareError>>;

type Pending = Receiver<Result<Reply, ShareError>>;

pub(super) enum Popup {
    Sharing {
        long: String,
        reply: Pending,
    },
    Shared {
        code: String,
        until: Instant,
        copied: bool,
    },
    Failed {
        long: String,
        error: ShareError,
        copied: bool,
    },
    Enter {
        field: Field,
        error: Option<String>,
    },
    Loading {
        code: String,
        reply: Pending,
    },
    Preview {
        name: String,
        config: Box<ModConfig>,
        changes: Vec<String>,
        error: Option<String>,
    },
}

fn entry(text: &str, error: Option<String>) -> Popup {
    Popup::Enter {
        field: Field::new(text, CODE_DIGITS),
        error,
    }
}

fn preview(long: &str, mods: &Mods) -> Popup {
    match read_share_code(long) {
        Ok((name, mut config)) => {
            keep_local(&mut config, &mods.config);
            Popup::Preview {
                name,
                changes: changes(&mods.config, &config),
                config: Box::new(config),
                error: None,
            }
        }
        Err(error) => entry("", Some(error.to_string())),
    }
}

fn time_left(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl super::profiles::Profiles {
    pub(super) fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    pub(super) fn awaiting_code(&self) -> bool {
        matches!(self.popup, Some(Popup::Enter { .. }))
    }

    fn start(&self, request: Request) -> Pending {
        self.send.unwrap_or(profile_share::start)(request)
    }

    pub(super) fn poll(&mut self, mods: &Mods) {
        let reply = match &self.popup {
            Some(Popup::Sharing { reply, .. } | Popup::Loading { reply, .. }) => {
                match reply.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Err(ShareError::Unavailable),
                }
            }
            _ => return,
        };
        self.popup = match (self.popup.take(), reply) {
            (Some(Popup::Sharing { .. }), Ok(Reply::Shared { code, seconds_left })) => {
                Some(Popup::Shared {
                    code,
                    until: Instant::now() + Duration::from_secs(seconds_left),
                    copied: false,
                })
            }
            (Some(Popup::Sharing { long, .. }), reply) => Some(Popup::Failed {
                long,
                error: reply.err().unwrap_or(ShareError::BadAnswer),
                copied: false,
            }),
            (Some(Popup::Loading { .. }), Ok(Reply::Profile(long))) => Some(preview(&long, mods)),
            (Some(Popup::Loading { code, .. }), reply) => {
                let error = reply.err().unwrap_or(ShareError::BadAnswer);
                Some(entry(&code, Some(error.to_string())))
            }
            (popup, _) => popup,
        };
    }
}

impl ModMenu {
    pub(super) fn show_shared_popup(&mut self, code: &str) {
        self.profiles.popup = Some(Popup::Shared {
            code: code.to_string(),
            until: Instant::now() + Duration::from_secs(LIFETIME_SECS),
            copied: false,
        });
    }

    fn share(&mut self, mods: &Mods) {
        let name = self
            .profiles
            .store
            .as_ref()
            .map_or(DEFAULT_NAME, ProfileStore::active_name)
            .to_string();
        let long = share_code(&name, &mods.config);
        let reply = self.profiles.start(Request::Upload(long.clone()));
        self.profiles.popup = Some(Popup::Sharing { long, reply });
    }

    fn fetch(&mut self) {
        let Some(Popup::Enter { field, error }) = &mut self.profiles.popup else {
            return;
        };
        let code = field.text();
        if !valid_code(&code) {
            *error = Some(format!("Type all {CODE_DIGITS} digits."));
            return;
        }
        let reply = self.profiles.start(Request::Fetch(code.clone()));
        self.profiles.popup = Some(Popup::Loading { code, reply });
    }

    fn apply_shared(&mut self, mods: &mut Mods) {
        let Some(Popup::Preview {
            name,
            config,
            error,
            ..
        }) = &mut self.profiles.popup
        else {
            return;
        };
        let Some(store) = self.profiles.store.as_mut() else {
            return;
        };
        match store.import(name, (**config).clone(), &mods.config) {
            Ok(added) => {
                let config = (**config).clone();
                self.profiles.popup = None;
                self.profiles.save();
                self.profiles.notice = Some((format!("Added {added}."), false));
                self.apply_profile(config, mods);
            }
            Err(failure) => *error = Some(failure.to_string()),
        }
    }

    pub(super) fn popup_action(&mut self, action: ProfileHit, mods: &mut Mods) {
        self.profiles.ensure(mods);
        match action {
            ProfileHit::Share => self.share(mods),
            ProfileHit::EnterCode => self.profiles.popup = Some(entry("", None)),
            ProfileHit::CopyDigits => {
                if let Some(Popup::Shared { code, copied, .. }) = &mut self.profiles.popup {
                    self.profiles.request = Some(ClipboardRequest::Copy(code.clone()));
                    *copied = true;
                }
            }
            ProfileHit::CopyCode => {
                if let Some(Popup::Failed { long, copied, .. }) = &mut self.profiles.popup {
                    self.profiles.request = Some(ClipboardRequest::Copy(long.clone()));
                    *copied = true;
                }
            }
            ProfileHit::PasteCode => self.profiles.request = Some(ClipboardRequest::Paste),
            ProfileHit::Fetch => self.fetch(),
            ProfileHit::Apply => self.apply_shared(mods),
            ProfileHit::Dismiss => self.profiles.popup = None,
            _ => {}
        }
    }

    pub fn paste_profile_code(&mut self, text: &str, mods: &mut Mods) {
        if !self.profiles.awaiting_code() {
            return;
        }
        let text = text.trim();
        self.profiles.popup = Some(if text.starts_with(CODE_PREFIX) {
            preview(text, mods)
        } else if valid_code(text) {
            entry(text, None)
        } else {
            entry(
                "",
                Some("The clipboard holds no Mako profile code.".to_string()),
            )
        });
    }

    pub(super) fn popup_key(&mut self, code: KeyCode, text: Option<&str>, mods: &mut Mods) {
        match (code, &mut self.profiles.popup) {
            (KeyCode::Escape, _) => self.profiles.popup = None,
            (KeyCode::Enter | KeyCode::NumpadEnter, Some(Popup::Enter { .. })) => self.fetch(),
            (KeyCode::Enter | KeyCode::NumpadEnter, Some(Popup::Preview { .. })) => {
                self.apply_shared(mods);
            }
            (KeyCode::Backspace, Some(Popup::Enter { field, error })) => {
                field.backspace();
                *error = None;
            }
            (_, Some(Popup::Enter { field, error })) => {
                if let Some(typed) = text {
                    let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
                    if !digits.is_empty() {
                        field.type_text(&digits);
                        *error = None;
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_profile_popup(&mut self, ui: &mut Ui, (w, h): (f32, f32), mods: &Mods) {
        self.profiles.poll(mods);
        let Some(popup) = &self.profiles.popup else {
            return;
        };
        let inner = WIDTH - 2.0 * PAD;
        let mut title = "Share profile".to_string();
        let mut lines: Vec<(String, bool)> = Vec::new();
        let mut digits = None;
        let mut field = None;
        let mut buttons: Vec<(ProfileHit, &str, bool)> = Vec::new();
        let close = (ProfileHit::Dismiss, "Close", false);
        let cancel = (ProfileHit::Dismiss, "Cancel", false);
        match popup {
            Popup::Sharing { .. } => {
                lines.push(("Getting your code...".to_string(), false));
                buttons.push(cancel);
            }
            Popup::Shared {
                code,
                until,
                copied,
            } => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    lines.push(("This code is too old now.".to_string(), false));
                    buttons.push((ProfileHit::Share, "New code", true));
                } else {
                    digits = Some(code.chars().flat_map(|c| [c, ' ']).collect::<String>());
                    lines.push((
                        format!(
                            "Your friend types it in Enter code. {} left.",
                            time_left(left)
                        ),
                        false,
                    ));
                    let label = if *copied { "Copied" } else { "Copy code" };
                    buttons.push((ProfileHit::CopyDigits, label, true));
                }
                buttons.push(close);
            }
            Popup::Failed { error, copied, .. } => {
                lines.push((error.to_string(), true));
                lines.push((
                    "You can still send the profile as a long text.".to_string(),
                    false,
                ));
                let label = if *copied { "Copied" } else { "Copy text" };
                buttons.push((ProfileHit::Share, "Try again", true));
                buttons.push((ProfileHit::CopyCode, label, false));
                buttons.push(close);
            }
            Popup::Enter {
                field: typed,
                error,
            } => {
                title = "Enter code".to_string();
                field = Some(typed.text());
                lines.push(match error {
                    Some(error) => (error.clone(), true),
                    None => ("The 5 digits your friend sent you.".to_string(), false),
                });
                buttons.push((ProfileHit::Fetch, "Get profile", true));
                buttons.push((ProfileHit::PasteCode, "Paste", false));
                buttons.push(cancel);
            }
            Popup::Loading { .. } => {
                title = "Enter code".to_string();
                lines.push(("Looking for the profile...".to_string(), false));
                buttons.push(cancel);
            }
            Popup::Preview {
                name,
                changes,
                error,
                ..
            } => {
                title = format!("Add {name}?");
                lines.push((
                    "It is a new profile. The ones you have stay as they are.".to_string(),
                    false,
                ));
                lines.extend(changes.iter().map(|change| (change.clone(), false)));
                if let Some(error) = error {
                    lines.push((error.clone(), true));
                }
                buttons.push((ProfileHit::Apply, "Add profile", true));
                buttons.push(cancel);
            }
        }
        let mut wrapped: Vec<(String, bool)> = lines
            .iter()
            .flat_map(|(text, danger)| {
                wrap(ui, text, BODY, inner)
                    .into_iter()
                    .map(move |line| (line, *danger))
            })
            .collect();
        if wrapped.len() > MAX_CHANGE_LINES {
            let failure = wrapped.pop().filter(|(_, danger)| *danger);
            wrapped.truncate(MAX_CHANGE_LINES - 1);
            wrapped.push(("and more".to_string(), false));
            wrapped.extend(failure);
        }
        let line = ui.line_height(BODY);
        let big = if digits.is_some() {
            ui.line_height(DIGITS) + 6.0
        } else if field.is_some() {
            FIELD_H + 6.0
        } else {
            0.0
        };
        let height = PAD
            + ui.line_height(TITLE)
            + 7.0
            + big
            + wrapped.len() as f32 * line
            + 8.0
            + BUTTON_H
            + PAD;

        self.hits.clear();
        ui.rect(0.0, 0.0, w, h, rgba(0, 0.55), 0.0);
        self.push(Rect::new(0.0, 0.0, w, h), Hit::Profile(ProfileHit::Panel));
        let panel = Rect::new((w - WIDTH) / 2.0, (h - height) / 2.0, WIDTH, height);
        ui.rect(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            self.palette.selected,
            8.0,
        );
        ui.stroke(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            self.palette.border,
            8.0,
            0.7,
        );
        let left = panel.x + PAD;
        let mut y = panel.y + PAD;
        let title = fit(ui, &title, TITLE, Weight::SemiBold, inner);
        ui.text(left, y, &title, TITLE, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(TITLE) + 7.0;
        if let Some(digits) = digits {
            let digits = digits.trim_end();
            let x = panel.x + (panel.w - ui.text_width(digits, DIGITS, Weight::SemiBold)) / 2.0;
            ui.text(
                x,
                y,
                digits,
                DIGITS,
                Weight::SemiBold,
                self.palette.accent_text,
            );
            y += big;
        }
        if let Some(typed) = field {
            let rect = Rect::new(left, y, inner, FIELD_H);
            ui.typing_at(rect.x, rect.y, rect.w, rect.h);
            ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.well, 4.0);
            ui.stroke(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                self.palette.accent,
                4.0,
                0.7,
            );
            let shown = format!("{typed}|");
            let ty = rect.y + (rect.h - ui.line_height(9.0)) / 2.0;
            ui.text(rect.x + 7.0, ty, &shown, 9.0, Weight::SemiBold, rgb(TEXT));
            y += big;
        }
        for (text, danger) in &wrapped {
            let color = if *danger {
                rgb(DANGER)
            } else {
                self.palette.muted
            };
            ui.text(left, y, text, BODY, Weight::Regular, color);
            y += line;
        }
        y += 8.0;
        let count = buttons.len() as f32;
        let width = ((inner - 4.0 * (count - 1.0)) / count).floor();
        for (n, (action, label, primary)) in buttons.into_iter().enumerate() {
            let rect = Rect::new(left + n as f32 * (width + 4.0), y, width, BUTTON_H);
            self.button(ui, rect, Hit::Profile(action), label, primary);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    fn friends_profile() -> String {
        let mut config = ModConfig::default();
        config.set_enabled(mako_mods::COMPASS, true);
        share_code("PvP", &config)
    }

    fn server(request: Request) -> Pending {
        let (send, receive) = channel();
        let answer = match request {
            Request::Upload(_) => Ok(Reply::Shared {
                code: "04821".into(),
                seconds_left: LIFETIME_SECS,
            }),
            Request::Fetch(code) if code == "04821" => Ok(Reply::Profile(friends_profile())),
            Request::Fetch(_) => Err(ShareError::Unknown),
        };
        send.send(answer).unwrap();
        receive
    }

    fn down(_: Request) -> Pending {
        channel().1
    }

    fn menu(send: Transport) -> (ModMenu, Mods) {
        let mut menu = ModMenu::new();
        let mods = Mods::paused();
        menu.profiles.send = Some(send);
        (menu, mods)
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

    fn type_digits(menu: &mut ModMenu, mods: &mut Mods, digits: &str) {
        for digit in digits.chars() {
            menu.profile_key(KeyCode::Digit1, Some(&digit.to_string()), mods);
        }
        menu.profile_key(KeyCode::Enter, None, mods);
        menu.profiles.poll(mods);
    }

    #[test]
    fn sharing_shows_the_code_and_copies_it() {
        let (mut menu, mut mods) = menu(server);
        menu.profile_action(ProfileHit::Share, &mut mods);
        menu.profiles.poll(&mods);
        assert!(matches!(
            &menu.profiles.popup,
            Some(Popup::Shared { code, copied: false, .. }) if code == "04821"
        ));
        menu.profile_action(ProfileHit::CopyDigits, &mut mods);
        assert_eq!(
            menu.take_clipboard_request(),
            Some(ClipboardRequest::Copy("04821".into()))
        );
        menu.profile_key(KeyCode::Escape, None, &mut mods);
        assert!(!menu.profiles.popup_open());
    }

    #[test]
    fn a_code_shows_the_changes_first_and_adds_a_new_profile_only_after_yes() {
        let (mut menu, mut mods) = menu(server);
        menu.profile_action(ProfileHit::EnterCode, &mut mods);
        type_digits(&mut menu, &mut mods, "04821");
        let Some(Popup::Preview { name, changes, .. }) = &menu.profiles.popup else {
            panic!("no preview");
        };
        assert_eq!(name, "PvP");
        assert!(changes.iter().any(|line| line.starts_with("Turns on: ")));
        assert!(!mods.config.enabled(mako_mods::COMPASS));
        assert_eq!(names(&menu), ["Default", "Low-end"]);
        menu.profile_action(ProfileHit::Apply, &mut mods);
        assert_eq!(names(&menu), ["Default", "Low-end", "PvP"]);
        assert!(mods.config.enabled(mako_mods::COMPASS));
        menu.profile_action(ProfileHit::Pick(0), &mut mods);
        assert!(!mods.config.enabled(mako_mods::COMPASS));
    }

    #[test]
    fn a_wrong_or_short_code_says_why_and_changes_nothing() {
        let (mut menu, mut mods) = menu(server);
        menu.profile_action(ProfileHit::EnterCode, &mut mods);
        for (digits, part) in [("12", "all 5 digits"), ("999", "15 minutes")] {
            type_digits(&mut menu, &mut mods, digits);
            let Some(Popup::Enter { error, .. }) = &menu.profiles.popup else {
                panic!("the field is gone");
            };
            assert!(error.as_ref().unwrap().contains(part), "{error:?}");
        }
        assert_eq!(names(&menu), ["Default", "Low-end"]);
    }

    #[test]
    fn without_the_server_the_profile_can_still_go_as_text() {
        let (mut menu, mut mods) = menu(down);
        mods.config.set_enabled(mako_mods::COMPASS, true);
        menu.profile_action(ProfileHit::Share, &mut mods);
        menu.profiles.poll(&mods);
        assert!(matches!(menu.profiles.popup, Some(Popup::Failed { .. })));
        menu.profile_action(ProfileHit::CopyCode, &mut mods);
        let Some(ClipboardRequest::Copy(long)) = menu.take_clipboard_request() else {
            panic!("no copy request");
        };
        menu.profile_action(ProfileHit::Dismiss, &mut mods);
        menu.profile_action(ProfileHit::Pick(1), &mut mods);
        menu.profile_action(ProfileHit::EnterCode, &mut mods);
        menu.profile_action(ProfileHit::PasteCode, &mut mods);
        assert_eq!(menu.take_clipboard_request(), Some(ClipboardRequest::Paste));
        menu.paste_profile_code(&long, &mut mods);
        menu.profile_action(ProfileHit::Apply, &mut mods);
        assert_eq!(names(&menu), ["Default", "Low-end", "Default 2"]);
        assert!(mods.config.enabled(mako_mods::COMPASS));
    }

    #[test]
    fn pasting_something_else_says_so() {
        let (mut menu, mut mods) = menu(server);
        menu.profile_action(ProfileHit::EnterCode, &mut mods);
        menu.paste_profile_code("just some text", &mut mods);
        assert!(matches!(
            menu.profiles.popup,
            Some(Popup::Enter { error: Some(_), .. })
        ));
        assert_eq!(names(&menu), ["Default", "Low-end"]);
    }

    #[test]
    fn the_time_left_reads_as_minutes_and_seconds() {
        assert_eq!(time_left(Duration::from_secs(900)), "15:00");
        assert_eq!(time_left(Duration::from_millis(61_200)), "1:02");
        assert_eq!(time_left(Duration::ZERO), "0:00");
    }
}
