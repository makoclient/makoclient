mod backend;
mod browser;
mod certificates;
pub mod channel;
mod error;
mod microsoft;
mod minecraft;
#[cfg(test)]
mod mock;
mod redact;
mod secret;
mod session;
mod skin;
mod xbox;

use std::io::Read;
use std::time::Duration;

use mako_http::StatusCode;
use mako_http::{Client, RequestBuilder};
use serde::de::DeserializeOwned;

pub use backend::{
    BackendConfig, CoinStatus, Daily, EarnRule, Equipped, MAX_CODE_CHARS, MAX_LOOKUP,
    MAX_PLAY_REPORT, Me, Played, PlayerCosmetics, Purchase, Redeem,
};
pub use browser::BrowserSignIn;
pub use certificates::PlayerCertificates;
pub use error::{AuthError, XboxProblem};
pub use mako_protocol::play::players::texture_hash;
pub use microsoft::{DeviceCode, MicrosoftTokens, Poll, SCOPE};
pub use minecraft::{Account, Profile};
pub use redact::redact;
pub use secret::{Secret, SecretBytes};
pub use session::{GameSession, HandoffError, MAX_HANDOFF_BYTES};

const TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub microsoft: String,
    pub xbox_user: String,
    pub xsts: String,
    pub minecraft: String,
    pub session_join: String,
    pub session_profile: String,
    pub textures: String,
    pub backend: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            microsoft: "https://login.microsoftonline.com/consumers/oauth2/v2.0".into(),
            xbox_user: "https://user.auth.xboxlive.com/user/authenticate".into(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
            minecraft: "https://api.minecraftservices.com".into(),
            session_join: "https://sessionserver.mojang.com/session/minecraft/join".into(),
            session_profile: "https://sessionserver.mojang.com/session/minecraft/profile/".into(),
            textures: "https://textures.minecraft.net/texture/".into(),
            backend: "https://account.makoclient.com".into(),
        }
    }
}

impl Endpoints {
    pub fn local(base: &str) -> Self {
        Self {
            microsoft: format!("{base}/oauth2/v2.0"),
            xbox_user: format!("{base}/user/authenticate"),
            xsts: format!("{base}/xsts/authorize"),
            minecraft: base.to_string(),
            session_join: format!("{base}/session/minecraft/join"),
            session_profile: format!("{base}/session/minecraft/profile/"),
            textures: format!("{base}/texture/"),
            backend: base.to_string(),
        }
    }
}

pub struct Auth {
    http: Client,
    endpoints: Endpoints,
}

pub(crate) struct Reply {
    pub status: StatusCode,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json<T: DeserializeOwned>(&self, service: &'static str) -> Result<T, AuthError> {
        serde_json::from_slice(&self.body).map_err(|_| AuthError::Unexpected(service))
    }
}

impl Auth {
    pub fn new(endpoints: Endpoints) -> Result<Self, AuthError> {
        let http = Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(mako_http::redirect::Policy::none())
            .user_agent(concat!("MakoClient/", env!("MAKO_RELEASE_VERSION")))
            .build()
            .map_err(|_| AuthError::Setup)?;
        Ok(Self { http, endpoints })
    }

    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    pub(crate) fn http(&self) -> &Client {
        &self.http
    }

    pub(crate) fn send(&self, request: RequestBuilder) -> Result<Reply, AuthError> {
        let response = request
            .header(mako_http::header::ACCEPT, "application/json")
            .send()
            .map_err(|_| AuthError::Offline)?;
        let status = response.status();
        let mut body = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|_| AuthError::Offline)?;
        if body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(AuthError::Unexpected("the server"));
        }
        Ok(Reply { status, body })
    }
}

pub(crate) use mako_protocol::play::players::valid_player_name as valid_name;

pub(crate) fn valid_uuid(uuid: &str) -> bool {
    uuid.len() == 32 && uuid.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(crate) fn valid_token(token: &str) -> bool {
    (1..=16384).contains(&token.len()) && token.bytes().all(|c| c.is_ascii_graphic())
}
