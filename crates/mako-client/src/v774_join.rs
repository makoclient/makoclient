use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use mako_auth::{Auth, Endpoints};
use mako_protocol::v774::{self, ConnectOptions, PlayEvent, PlaySession};

use crate::net::{Target, parse_uuid};

pub fn connect(target: &Target, options: &ConnectOptions) -> Result<PlaySession> {
    let configured = match &target.session {
        Some(session) => {
            let auth = Auth::new(Endpoints::default())?;
            let join = |server_hash: &str| {
                auth.join_server(session, server_hash)
                    .map_err(|error| error.to_string())
            };
            let uuid = parse_uuid(&session.uuid).context("the session has an invalid UUID")?;
            v774::connect(
                &target.host,
                target.port,
                &session.name,
                uuid,
                Some(&join),
                options,
            )
        }
        None => v774::connect(&target.host, target.port, &target.name, 0, None, options),
    }
    .with_context(|| format!("cannot configure {}:{}", target.host, target.port))?;
    configured.play().context("cannot enter the play state")
}

pub fn run(target: &Target, seconds: u64) -> Result<()> {
    let options = ConnectOptions::default();
    let mut play = connect(target, &options)?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut chunks = 0usize;
    let mut result = Ok(());
    while Instant::now() < deadline {
        match play.next_event(&options) {
            Ok(PlayEvent::Joined(login)) => log::info!(
                "joined 1.21.11: entity {}, view distance {}, game mode {}",
                login.entity_id,
                login.view_distance,
                login.spawn.game_mode
            ),
            Ok(PlayEvent::ChunkBatch(size)) => chunks += usize::try_from(size).unwrap_or(0),
            Ok(PlayEvent::Chat { text, .. }) => log::info!("chat: {text}"),
            Ok(PlayEvent::PlayerChat(chat)) => log::info!("chat: {}", chat.plain_text()),
            Ok(_) => {}
            Err(error) => {
                result = Err(error).context("the 1.21.11 connection ended");
                break;
            }
        }
    }
    log::info!("1.21.11 session finished, {chunks} chunks received");
    play.close();
    result
}
