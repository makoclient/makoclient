use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use crate::xbox::XboxToken;
use crate::{Auth, AuthError, MicrosoftTokens, Secret, valid_name, valid_token, valid_uuid};

const MINECRAFT: &str = "Minecraft services";
const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const OWNED_ITEMS: [&str; 2] = ["game_minecraft", "product_minecraft"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub uuid: String,
    pub name: String,
    pub skin_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Account {
    pub profile: Profile,
    pub minecraft_token: Secret,
    pub expires_at: Instant,
    pub refresh_token: Secret,
}

impl Account {
    pub fn expires_within(&self, margin: Duration) -> bool {
        self.expires_at.saturating_duration_since(Instant::now()) < margin
    }
}

#[derive(Deserialize)]
struct LoginReply {
    access_token: Secret,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct Entitlements {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    name: String,
}

#[derive(Deserialize)]
struct ProfileReply {
    id: String,
    name: String,
    #[serde(default)]
    skins: Vec<Skin>,
}

#[derive(Deserialize)]
struct Skin {
    state: String,
    url: String,
}

fn status_error(status: u16) -> AuthError {
    match status {
        401 => AuthError::SignInExpired,
        429 => AuthError::RateLimited,
        _ => AuthError::Status {
            service: MINECRAFT,
            status,
        },
    }
}

impl Auth {
    pub(crate) fn minecraft_login(&self, xsts: &XboxToken) -> Result<(Secret, Instant), AuthError> {
        let url = format!(
            "{}/authentication/login_with_xbox",
            self.endpoints().minecraft
        );
        let identity = format!("XBL3.0 x={};{}", xsts.user_hash, xsts.token.expose());
        let reply = self.send(
            self.http()
                .post(url)
                .json(&json!({ "identityToken": identity })),
        )?;
        match reply.status.as_u16() {
            200 => {}
            403 => return Err(AuthError::NotApproved),
            status => return Err(status_error(status)),
        }
        let login: LoginReply = reply.json(MINECRAFT)?;
        if !valid_token(login.access_token.expose()) {
            return Err(AuthError::Unexpected(MINECRAFT));
        }
        let lifetime =
            Duration::from_secs(login.expires_in.unwrap_or(86400)).min(MAX_TOKEN_LIFETIME);
        Ok((login.access_token, Instant::now() + lifetime))
    }

    pub fn check_owner(&self, minecraft_token: &Secret) -> Result<Profile, AuthError> {
        let base = &self.endpoints().minecraft;
        let bearer = format!("Bearer {}", minecraft_token.expose());
        let reply = self.send(
            self.http()
                .get(format!("{base}/entitlements/mcstore"))
                .header(mako_http::header::AUTHORIZATION, &bearer),
        )?;
        if !reply.status.is_success() {
            return Err(status_error(reply.status.as_u16()));
        }
        let entitlements: Entitlements = reply.json(MINECRAFT)?;
        if !entitlements
            .items
            .iter()
            .any(|item| OWNED_ITEMS.contains(&item.name.as_str()))
        {
            return Err(AuthError::NoLicence);
        }
        let reply = self.send(
            self.http()
                .get(format!("{base}/minecraft/profile"))
                .header(mako_http::header::AUTHORIZATION, &bearer),
        )?;
        match reply.status.as_u16() {
            200 => {}
            404 => return Err(AuthError::NoProfile),
            status => return Err(status_error(status)),
        }
        let profile: ProfileReply = reply.json(MINECRAFT)?;
        if !valid_uuid(&profile.id) || !valid_name(&profile.name) {
            return Err(AuthError::Unexpected(MINECRAFT));
        }
        let skin_url = profile
            .skins
            .into_iter()
            .find(|skin| skin.state.eq_ignore_ascii_case("active"))
            .map(|skin| skin.url);
        Ok(Profile {
            uuid: profile.id.to_ascii_lowercase(),
            name: profile.name,
            skin_url,
        })
    }

    pub fn complete_sign_in(&self, microsoft: MicrosoftTokens) -> Result<Account, AuthError> {
        let user = self.xbox_user(&microsoft.access_token)?;
        let xsts = self.xsts(&user)?;
        let (minecraft_token, expires_at) = self.minecraft_login(&xsts)?;
        let profile = self.check_owner(&minecraft_token)?;
        Ok(Account {
            profile,
            minecraft_token,
            expires_at,
            refresh_token: microsoft.refresh_token,
        })
    }

    pub fn refresh_account(
        &self,
        client_id: &str,
        refresh_token: &Secret,
    ) -> Result<Account, AuthError> {
        let microsoft = self.refresh_microsoft(client_id, refresh_token)?;
        self.complete_sign_in(microsoft)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::microsoft::tests::{CLIENT, auth};
    use crate::mock::{MockServer, Request, json};

    pub const UUID: &str = "069a79f444e94726a5befca90e38aaf5";

    pub struct Chain {
        pub login_status: u16,
        pub entitlements: serde_json::Value,
        pub profile_status: u16,
    }

    impl Default for Chain {
        fn default() -> Self {
            Self {
                login_status: 200,
                entitlements: json!({"items": [{"name": "product_minecraft", "signature": "s"}, {"name": "game_minecraft", "signature": "s"}], "signature": "s", "keyId": "1"}),
                profile_status: 200,
            }
        }
    }

    pub fn chain_server(chain: Chain) -> MockServer {
        MockServer::start(move |request: &Request| match request.path.as_str() {
            "/oauth2/v2.0/token" => json(
                200,
                json!({"access_token": "MS-ACCESS-2", "refresh_token": "MS-REFRESH-2"}),
            ),
            "/user/authenticate" => json(
                200,
                json!({"Token": "XBL", "DisplayClaims": {"xui": [{"uhs": "UHS"}]}}),
            ),
            "/xsts/authorize" => json(
                200,
                json!({"Token": "XSTS", "DisplayClaims": {"xui": [{"uhs": "UHS"}]}}),
            ),
            "/authentication/login_with_xbox" => {
                assert_eq!(request.json()["identityToken"], "XBL3.0 x=UHS;XSTS");
                if chain.login_status == 200 {
                    json(
                        200,
                        json!({"username": "x", "roles": [], "access_token": "MC-TOKEN", "token_type": "Bearer", "expires_in": 86400}),
                    )
                } else {
                    json(
                        chain.login_status,
                        json!({"path": "/authentication/login_with_xbox", "errorMessage": "Invalid app registration, see https://aka.ms/AppRegInfo for more information"}),
                    )
                }
            }
            "/entitlements/mcstore" => {
                assert_eq!(request.header("authorization"), Some("Bearer MC-TOKEN"));
                json(200, chain.entitlements.clone())
            }
            "/minecraft/profile" => {
                assert_eq!(request.header("authorization"), Some("Bearer MC-TOKEN"));
                if chain.profile_status == 200 {
                    json(
                        200,
                        json!({"id": UUID, "name": "Notch", "skins": [{"id": "1", "state": "ACTIVE", "url": "http://textures.minecraft.net/texture/abc123", "variant": "CLASSIC"}], "capes": []}),
                    )
                } else {
                    json(
                        chain.profile_status,
                        json!({"path": "/minecraft/profile", "errorType": "NOT_FOUND", "error": "NOT_FOUND"}),
                    )
                }
            }
            other => panic!("unexpected {other}"),
        })
    }

    fn tokens() -> MicrosoftTokens {
        MicrosoftTokens {
            access_token: Secret::new("MS-ACCESS".into()),
            refresh_token: Secret::new("MS-REFRESH".into()),
        }
    }

    #[test]
    fn full_chain_returns_the_profile_and_tokens() {
        let server = chain_server(Chain::default());
        let account = auth(&server).complete_sign_in(tokens()).unwrap();
        assert_eq!(
            account.profile,
            Profile {
                uuid: UUID.into(),
                name: "Notch".into(),
                skin_url: Some("http://textures.minecraft.net/texture/abc123".into()),
            }
        );
        assert_eq!(account.minecraft_token.expose(), "MC-TOKEN");
        assert_eq!(account.refresh_token.expose(), "MS-REFRESH");
        assert!(!account.expires_within(Duration::from_secs(23 * 3600)));
        assert!(account.expires_within(Duration::from_secs(25 * 3600)));
        assert_eq!(
            server.paths(),
            [
                "POST /user/authenticate",
                "POST /xsts/authorize",
                "POST /authentication/login_with_xbox",
                "GET /entitlements/mcstore",
                "GET /minecraft/profile",
            ]
        );
        let debug = format!("{account:?}");
        assert!(!debug.contains("MC-TOKEN") && !debug.contains("MS-REFRESH"));
    }

    #[test]
    fn refresh_runs_the_whole_chain_with_the_new_refresh_token() {
        let server = chain_server(Chain::default());
        let account = auth(&server)
            .refresh_account(CLIENT, &Secret::new("MS-REFRESH".into()))
            .unwrap();
        assert_eq!(account.refresh_token.expose(), "MS-REFRESH-2");
        assert_eq!(server.paths()[0], "POST /oauth2/v2.0/token");
    }

    #[test]
    fn unapproved_app_missing_licence_and_missing_profile_are_clear_errors() {
        let cases = [
            (
                Chain {
                    login_status: 403,
                    ..Chain::default()
                },
                AuthError::NotApproved,
            ),
            (
                Chain {
                    login_status: 429,
                    ..Chain::default()
                },
                AuthError::RateLimited,
            ),
            (
                Chain {
                    entitlements: json!({"items": [], "signature": "s"}),
                    ..Chain::default()
                },
                AuthError::NoLicence,
            ),
            (
                Chain {
                    entitlements: json!({"items": [{"name": "something_else"}]}),
                    ..Chain::default()
                },
                AuthError::NoLicence,
            ),
            (
                Chain {
                    profile_status: 404,
                    ..Chain::default()
                },
                AuthError::NoProfile,
            ),
        ];
        for (chain, expected) in cases {
            let server = chain_server(chain);
            assert_eq!(
                auth(&server).complete_sign_in(tokens()).err(),
                Some(expected)
            );
        }
        assert!(
            AuthError::NotApproved
                .to_string()
                .contains("Mojang refused Minecraft sign-in")
        );
    }

    #[test]
    fn invalid_profiles_are_rejected() {
        let seen = Arc::new(Mutex::new(0));
        let counter = seen.clone();
        let server = MockServer::start(move |request| match request.path.as_str() {
            "/entitlements/mcstore" => json(200, json!({"items": [{"name": "game_minecraft"}]})),
            _ => {
                let mut count = counter.lock().unwrap();
                *count += 1;
                match *count {
                    1 => json(200, json!({"id": "not-a-uuid", "name": "Notch"})),
                    2 => json(200, json!({"id": UUID, "name": "--connect"})),
                    _ => json(200, json!({"id": UUID, "name": "Notch"})),
                }
            }
        });
        let auth = auth(&server);
        let token = Secret::new("MC".into());
        assert!(matches!(
            auth.check_owner(&token),
            Err(AuthError::Unexpected(_))
        ));
        assert!(matches!(
            auth.check_owner(&token),
            Err(AuthError::Unexpected(_))
        ));
        let profile = auth.check_owner(&token).unwrap();
        assert_eq!(profile.skin_url, None);
        assert_eq!(*seen.lock().unwrap(), 3);
    }
}
