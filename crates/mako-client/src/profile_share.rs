use std::io::Read as _;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use mako_auth::MAKO_API;
use serde_json::{Value, json};

pub const CODE_DIGITS: usize = 5;
pub const LIFETIME_SECS: u64 = 15 * 60;

const MAX_ANSWER_BYTES: u64 = 64 * 1024;
const USER_AGENT: &str = concat!("MakoClient/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Upload(String),
    Fetch(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Shared { code: String, seconds_left: u64 },
    Profile(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareError {
    Offline,
    Busy,
    Unknown,
    TooLarge,
    Unavailable,
    BadAnswer,
}

impl std::fmt::Display for ShareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Offline => "Cannot reach the Mako server. Check your internet.",
            Self::Busy => "Too many tries. Wait a minute and try again.",
            Self::Unknown => "No profile has this code. It may be older than 15 minutes.",
            Self::TooLarge => "This profile is too large to share.",
            Self::Unavailable => "Sharing does not work right now. Try again later.",
            Self::BadAnswer => "The server sent something Mako cannot read.",
        })
    }
}

pub fn valid_code(code: &str) -> bool {
    code.len() == CODE_DIGITS && code.bytes().all(|b| b.is_ascii_digit())
}

pub fn start(request: Request) -> Receiver<Result<Reply, ShareError>> {
    let (send, receive) = channel();
    let spawned = std::thread::Builder::new()
        .name("mako-share".into())
        .spawn(move || {
            let _ = send.send(call(MAKO_API, &request));
        });
    if let Err(error) = spawned {
        log::warn!("cannot start the profile sharing thread: {error}");
    }
    receive
}

fn call(base: &str, request: &Request) -> Result<Reply, ShareError> {
    let client = reqwest::blocking::Client::builder()
        .https_only(base.starts_with("https://"))
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ShareError::Offline)?;
    let builder = match request {
        Request::Upload(profile) => client
            .post(format!("{base}/v1/profiles"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json!({ "profile": profile }).to_string()),
        Request::Fetch(code) => {
            if !valid_code(code) {
                return Err(ShareError::Unknown);
            }
            client.get(format!("{base}/v1/profiles/{code}"))
        }
    };
    let response = builder.send().map_err(|_| ShareError::Offline)?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    response
        .take(MAX_ANSWER_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|_| ShareError::Offline)?;
    if body.len() as u64 > MAX_ANSWER_BYTES {
        return Err(ShareError::BadAnswer);
    }
    read_answer(request, status, &body)
}

fn read_answer(request: &Request, status: u16, body: &[u8]) -> Result<Reply, ShareError> {
    let answer: Option<Value> = serde_json::from_slice(body).ok();
    let field = |name: &str| answer.as_ref().and_then(|a| a.get(name));
    match status {
        200 => {}
        404 if field("error").and_then(Value::as_str) == Some("not_found") => {
            return Err(ShareError::Unknown);
        }
        413 => return Err(ShareError::TooLarge),
        429 => return Err(ShareError::Busy),
        _ => return Err(ShareError::Unavailable),
    }
    let text = |name: &str| field(name).and_then(Value::as_str);
    match request {
        Request::Upload(_) => {
            let code = text("code")
                .filter(|code| valid_code(code))
                .ok_or(ShareError::BadAnswer)?;
            let seconds_left = field("seconds_left")
                .and_then(Value::as_u64)
                .ok_or(ShareError::BadAnswer)?;
            Ok(Reply::Shared {
                code: code.to_string(),
                seconds_left: seconds_left.min(LIFETIME_SECS),
            })
        }
        Request::Fetch(_) => text("profile")
            .map(|profile| Reply::Profile(profile.to_string()))
            .ok_or(ShareError::BadAnswer),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;

    use super::*;

    fn answer_once(
        status: &str,
        body: &str,
    ) -> (String, std::thread::JoinHandle<(String, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            let _ = stream.write_all(reply.as_bytes());
            (first.trim().to_string(), String::from_utf8(sent).unwrap())
        });
        (base, server)
    }

    #[test]
    fn an_upload_sends_only_the_profile_and_reads_the_code() {
        let (base, server) = answer_once("200 OK", r#"{"code":"04821","seconds_left":900}"#);
        let reply = call(&base, &Request::Upload("MAKO-PROFILE-1:abc".into()));
        assert_eq!(
            reply,
            Ok(Reply::Shared {
                code: "04821".into(),
                seconds_left: 900
            })
        );
        let (line, body) = server.join().unwrap();
        assert_eq!(line, "POST /v1/profiles HTTP/1.1");
        assert_eq!(body, r#"{"profile":"MAKO-PROFILE-1:abc"}"#);
    }

    #[test]
    fn a_fetch_asks_by_code() {
        let (base, server) = answer_once("200 OK", r#"{"profile":"text","seconds_left":3}"#);
        let reply = call(&base, &Request::Fetch("00042".into()));
        assert_eq!(reply, Ok(Reply::Profile("text".into())));
        assert_eq!(server.join().unwrap().0, "GET /v1/profiles/00042 HTTP/1.1");
    }

    #[test]
    fn a_code_that_is_not_five_digits_is_never_sent() {
        for code in ["", "1234", "123456", "12a45", "../.."] {
            assert_eq!(
                call("http://127.0.0.1:9", &Request::Fetch(code.into())),
                Err(ShareError::Unknown),
                "{code}"
            );
        }
    }

    #[test]
    fn refusals_and_bad_answers_are_told_apart() {
        let fetch = Request::Fetch("12345".into());
        let upload = Request::Upload(String::new());
        let cases: [(&Request, u16, &str, ShareError); 9] = [
            (&fetch, 404, r#"{"error":"not_found"}"#, ShareError::Unknown),
            (&fetch, 404, "404 page not found", ShareError::Unavailable),
            (&fetch, 429, r#"{"error":"rate_limited"}"#, ShareError::Busy),
            (&upload, 413, "", ShareError::TooLarge),
            (&upload, 500, "", ShareError::Unavailable),
            (&fetch, 200, "not json", ShareError::BadAnswer),
            (&fetch, 200, r#"{"profile":5}"#, ShareError::BadAnswer),
            (
                &upload,
                200,
                r#"{"code":"abcde","seconds_left":1}"#,
                ShareError::BadAnswer,
            ),
            (
                &upload,
                200,
                r#"{"code":"12345","seconds_left":-1}"#,
                ShareError::BadAnswer,
            ),
        ];
        for (request, status, body, error) in cases {
            assert_eq!(
                read_answer(request, status, body.as_bytes()),
                Err(error),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn an_endless_answer_is_cut_off_and_the_time_left_is_capped() {
        let (base, server) = answer_once("200 OK", &" ".repeat(MAX_ANSWER_BYTES as usize + 8));
        assert_eq!(
            call(&base, &Request::Fetch("12345".into())),
            Err(ShareError::BadAnswer)
        );
        server.join().unwrap();
        assert_eq!(
            read_answer(
                &Request::Upload(String::new()),
                200,
                br#"{"code":"12345","seconds_left":999999}"#
            ),
            Ok(Reply::Shared {
                code: "12345".into(),
                seconds_left: LIFETIME_SECS
            })
        );
    }
}
