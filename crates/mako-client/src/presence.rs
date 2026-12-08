use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{Activity, Assets, Button, Timestamps};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};

const APP_ID: &str = "1574904578070028359";
const SITE: &str = "https://makoclient.com";
const RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Menu,
    Singleplayer,
    Multiplayer,
}

impl Mode {
    pub fn of(in_game: bool, on_server: bool) -> Self {
        match (in_game, on_server) {
            (false, _) => Self::Menu,
            (true, false) => Self::Singleplayer,
            (true, true) => Self::Multiplayer,
        }
    }

    fn details(self) -> &'static str {
        match self {
            Self::Menu => "In the menu",
            Self::Singleplayer => "Playing singleplayer",
            Self::Multiplayer => "Playing multiplayer",
        }
    }
}

static SENDER: OnceLock<Mutex<Option<Sender<Mode>>>> = OnceLock::new();
static LAST: Mutex<Option<Mode>> = Mutex::new(None);

pub fn start() {
    let (sender, receiver) = channel();
    let slot = SENDER.get_or_init(|| Mutex::new(None));
    let Ok(mut slot) = slot.lock() else {
        return;
    };
    if slot.is_some() {
        return;
    }
    if std::thread::Builder::new()
        .name("discord-presence".into())
        .spawn(move || run(receiver))
        .is_ok()
    {
        *slot = Some(sender);
    }
}

pub fn update(mode: Mode) {
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    if *last == Some(mode) {
        return;
    }
    *last = Some(mode);
    if let Some(slot) = SENDER.get()
        && let Ok(slot) = slot.lock()
        && let Some(sender) = slot.as_ref()
    {
        let _ = sender.send(mode);
    }
}

fn run(receiver: Receiver<Mode>) {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let mut client = DiscordIpcClient::new(APP_ID);
    let mut connected = false;
    let mut mode = Mode::Menu;
    loop {
        if !connected {
            connected = client.connect().is_ok();
        }
        if connected && set(&mut client, mode, started).is_err() {
            connected = false;
            let _ = client.close();
        }
        match receiver.recv_timeout(RETRY) {
            Ok(next) => mode = next,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = client.close();
}

fn set(
    client: &mut DiscordIpcClient,
    mode: Mode,
    started: i64,
) -> Result<(), discord_rich_presence::error::Error> {
    let activity = Activity::new()
        .details(mode.details())
        .state("Mako Client")
        .timestamps(Timestamps::new().start(started))
        .assets(
            Assets::new()
                .large_image("mako")
                .large_text("Mako Client, a Minecraft PvP client written in Rust"),
        )
        .buttons(vec![Button::new("Get Mako Client", SITE)]);
    client.set_activity(activity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_follows_world_and_server() {
        assert_eq!(Mode::of(false, true), Mode::Menu);
        assert_eq!(Mode::of(true, false), Mode::Singleplayer);
        assert_eq!(Mode::of(true, true), Mode::Multiplayer);
    }
}
