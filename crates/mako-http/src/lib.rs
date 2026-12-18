//! A small blocking HTTP client on `ureq`, shaped like `reqwest::blocking`, so the launcher and the game share one
//! helper and start no async runtime thread. TLS is the system's (native-tls) with the platform's trust store.
//!
//! Redirects are followed here, not by `ureq`, so every hop goes through the caller's [`redirect::Policy`]
//! (https-only rules, trusted hosts, hop limits). Cross-origin hops drop the `Authorization` header.

use std::fmt;
use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
pub use ureq::http::{HeaderMap, StatusCode, header};
pub use url::Url;

pub mod redirect {
    use super::Url;

    /// What the policy decided for one redirect hop.
    pub enum Action {
        Follow,
        /// Hand the 3xx response back to the caller unchanged.
        Stop,
        /// Fail the request.
        Error(String),
    }

    /// One redirect hop: where it goes and the urls visited so far (the first request included).
    pub struct Attempt<'a> {
        pub(crate) url: &'a Url,
        pub(crate) previous: &'a [Url],
    }

    impl Attempt<'_> {
        pub fn url(&self) -> &Url {
            self.url
        }
        pub fn previous(&self) -> &[Url] {
            self.previous
        }
        pub fn follow(self) -> Action {
            Action::Follow
        }
        pub fn stop(self) -> Action {
            Action::Stop
        }
        pub fn error(self, message: impl Into<String>) -> Action {
            Action::Error(message.into())
        }
    }

    type Custom = dyn Fn(Attempt<'_>) -> Action + Send + Sync;

    #[derive(Clone)]
    pub struct Policy(pub(crate) Inner);

    #[derive(Clone)]
    pub(crate) enum Inner {
        None,
        Limited(usize),
        Custom(std::sync::Arc<Custom>),
    }

    impl Policy {
        pub fn none() -> Self {
            Self(Inner::None)
        }
        pub fn limited(max: usize) -> Self {
            Self(Inner::Limited(max))
        }
        pub fn custom(f: impl Fn(Attempt<'_>) -> Action + Send + Sync + 'static) -> Self {
            Self(Inner::Custom(std::sync::Arc::new(f)))
        }
        pub(crate) fn check(&self, url: &Url, previous: &[Url]) -> Action {
            match &self.0 {
                Inner::None => Action::Stop,
                Inner::Limited(max) => {
                    if previous.len() > *max {
                        Action::Error("too many redirects".into())
                    } else {
                        Action::Follow
                    }
                }
                Inner::Custom(f) => f(Attempt { url, previous }),
            }
        }
    }

    impl Default for Policy {
        /// Ten hops, like reqwest.
        fn default() -> Self {
            Self::limited(10)
        }
    }
}

#[derive(Debug)]
pub struct Error {
    message: String,
    connect: bool,
    timeout: bool,
}

impl Error {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            connect: false,
            timeout: false,
        }
    }
    fn from_ureq(error: ureq::Error) -> Self {
        use io::ErrorKind::{
            AddrNotAvailable, ConnectionRefused, HostUnreachable, NetworkUnreachable, TimedOut,
        };
        let kind = match &error {
            ureq::Error::Io(e) => Some(e.kind()),
            _ => None,
        };
        let timeout = matches!(error, ureq::Error::Timeout(_)) || kind == Some(TimedOut);
        let connect = matches!(
            error,
            ureq::Error::ConnectionFailed | ureq::Error::HostNotFound
        ) || matches!(
            kind,
            Some(ConnectionRefused | HostUnreachable | NetworkUnreachable | AddrNotAvailable)
        );
        Self {
            message: error.to_string(),
            connect,
            timeout,
        }
    }
    pub fn is_connect(&self) -> bool {
        self.connect
    }
    pub fn is_timeout(&self) -> bool {
        self.timeout
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone)]
pub struct ClientBuilder {
    timeout: Option<Duration>,
    connect_timeout: Option<Duration>,
    user_agent: Option<String>,
    https_only: bool,
    redirect: redirect::Policy,
}

impl ClientBuilder {
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = Some(timeout);
        self
    }
    pub fn user_agent(mut self, agent: impl Into<String>) -> Self {
        self.user_agent = Some(agent.into());
        self
    }
    pub fn https_only(mut self, yes: bool) -> Self {
        self.https_only = yes;
        self
    }
    pub fn redirect(mut self, policy: redirect::Policy) -> Self {
        self.redirect = policy;
        self
    }
    pub fn build(self) -> Result<Client> {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let mut config = ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(self.timeout)
            .timeout_connect(self.connect_timeout);
        // No agent set means no `User-Agent` header at all (the screenshot upload sends none), not ureq's own.
        config = config.user_agent(match &self.user_agent {
            Some(agent) => ureq::config::AutoHeaderValue::Provided(Arc::new(agent.clone())),
            None => ureq::config::AutoHeaderValue::None,
        });
        Ok(Client {
            agent: config.build().into(),
            https_only: self.https_only,
            redirect: Arc::new(self.redirect),
            timeout: self.timeout,
        })
    }
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    https_only: bool,
    redirect: Arc<redirect::Policy>,
    timeout: Option<Duration>,
}

impl Client {
    pub fn builder() -> ClientBuilder {
        ClientBuilder {
            timeout: None,
            connect_timeout: None,
            user_agent: None,
            https_only: false,
            redirect: redirect::Policy::default(),
        }
    }

    pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::Get, url)
    }

    pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::Post, url)
    }

    pub fn put(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::Put, url)
    }

    fn request(&self, method: Method, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder {
            client: self.clone(),
            method,
            url: Url::parse(url.as_ref()).map_err(|error| Error::new(format!("bad url: {error}"))),
            headers: Vec::new(),
            body: None,
            timeout: self.timeout,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Get,
    Post,
    Put,
}

pub struct RequestBuilder {
    client: Client,
    method: Method,
    url: Result<Url>,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    timeout: Option<Duration>,
}

impl RequestBuilder {
    pub fn header(mut self, name: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.headers
            .push((name.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    /// Overrides the client's timeout for this request.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn bearer_auth(self, token: impl fmt::Display) -> Self {
        self.header("Authorization", format!("Bearer {token}"))
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn json(mut self, value: &impl Serialize) -> Self {
        match serde_json::to_vec(value) {
            Ok(bytes) => {
                self.body = Some(bytes);
                self.header("Content-Type", "application/json")
            }
            Err(error) => {
                self.url = Err(Error::new(error.to_string()));
                self
            }
        }
    }

    pub fn form<K: AsRef<str>, V: AsRef<str>>(mut self, pairs: &[(K, V)]) -> Self {
        let mut encoder = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in pairs {
            encoder.append_pair(key.as_ref(), value.as_ref());
        }
        self.body = Some(encoder.finish().into_bytes());
        self.header("Content-Type", "application/x-www-form-urlencoded")
    }

    pub fn send(self) -> Result<Response> {
        let RequestBuilder {
            client,
            mut method,
            url,
            mut headers,
            mut body,
            timeout,
        } = self;
        let mut url = url?;
        let mut visited: Vec<Url> = Vec::new();
        loop {
            if client.https_only && url.scheme() != "https" {
                return Err(Error::new("the url is not https"));
            }
            visited.push(url.clone());
            let raw = send_once(
                &client.agent,
                method,
                &url,
                &headers,
                body.as_deref(),
                timeout,
            )?;
            let status = raw.status();
            let target = if matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::SEE_OTHER
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                raw.headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|location| url.join(location).ok())
            } else {
                None
            };
            let Some(target) = target else {
                return Ok(Response::new(raw, url));
            };
            match client.redirect.check(&target, &visited) {
                redirect::Action::Stop => return Ok(Response::new(raw, url)),
                redirect::Action::Error(message) => return Err(Error::new(message)),
                redirect::Action::Follow => {}
            }
            if matches!(
                status,
                StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
            ) {
                method = Method::Get;
                body = None;
                headers.retain(|(name, _)| {
                    !name.eq_ignore_ascii_case("content-type")
                        && !name.eq_ignore_ascii_case("content-length")
                });
            }
            let same_origin = target.scheme() == url.scheme()
                && target.host_str() == url.host_str()
                && target.port_or_known_default() == url.port_or_known_default();
            if !same_origin {
                headers.retain(|(name, _)| {
                    !name.eq_ignore_ascii_case("authorization")
                        && !name.eq_ignore_ascii_case("cookie")
                });
            }
            url = target;
        }
    }
}

fn send_once(
    agent: &ureq::Agent,
    method: Method,
    url: &Url,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    timeout: Option<Duration>,
) -> Result<ureq::http::Response<ureq::Body>> {
    let result = match method {
        Method::Get => {
            let mut request = agent.get(url.as_str());
            for (name, value) in headers {
                request = request.header(name.as_str(), value.as_str());
            }
            request.config().timeout_global(timeout).build().call()
        }
        Method::Post | Method::Put => {
            let mut request = if method == Method::Put {
                agent.put(url.as_str())
            } else {
                agent.post(url.as_str())
            };
            for (name, value) in headers {
                request = request.header(name.as_str(), value.as_str());
            }
            let request = request.config().timeout_global(timeout).build();
            match body {
                Some(bytes) => request.send(bytes),
                None => request.send_empty(),
            }
        }
    };
    result.map_err(Error::from_ureq)
}

pub struct Response {
    status: StatusCode,
    headers: HeaderMap,
    url: Url,
    reader: ureq::BodyReader<'static>,
}

impl Response {
    fn new(raw: ureq::http::Response<ureq::Body>, url: Url) -> Self {
        let (parts, body) = raw.into_parts();
        Self {
            status: parts.status,
            headers: parts.headers,
            url,
            // Not limited here: callers cap what they read, as they did with reqwest.
            reader: body.into_with_config().limit(u64::MAX).reader(),
        }
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// The url the body came from, after redirects.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The `Content-Length` header, when it is there and a number.
    pub fn content_length(&self) -> Option<u64> {
        self.headers
            .get(header::CONTENT_LENGTH)?
            .to_str()
            .ok()?
            .parse()
            .ok()
    }

    /// Turns a 4xx or 5xx answer into an error.
    pub fn error_for_status(self) -> Result<Self> {
        if self.status.is_client_error() || self.status.is_server_error() {
            Err(Error::new(format!("HTTP status {}", self.status)))
        } else {
            Ok(self)
        }
    }

    pub fn bytes(mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.read_to_end(&mut out)
            .map_err(|error| Error::new(error.to_string()))?;
        Ok(out)
    }

    pub fn text(self) -> Result<String> {
        let bytes = self.bytes()?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn json<T: DeserializeOwned>(self) -> Result<T> {
        let bytes = self.bytes()?;
        serde_json::from_slice(&bytes).map_err(|error| Error::new(error.to_string()))
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Serves each canned reply to one connection, in order, and records the requests.
    fn serve(replies: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = vec![0u8; 8192];
                let mut got = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    if n == 0 || text.contains("\r\n\r\n") && body_complete(&text) {
                        break;
                    }
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&got).into_owned());
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (base, seen)
    }

    fn body_complete(text: &str) -> bool {
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let length = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn redirect(code: u16, to: &str) -> String {
        format!(
            "HTTP/1.1 {code} Moved\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    #[test]
    fn no_user_agent_means_no_header() {
        let (base, seen) = serve(vec![ok("")]);
        Client::builder().build().unwrap().get(base).send().unwrap();
        assert!(
            !seen.lock().unwrap()[0]
                .to_ascii_lowercase()
                .contains("user-agent")
        );
    }

    #[test]
    fn get_reads_body_and_status() {
        let (base, seen) = serve(vec![ok("hello")]);
        let client = Client::builder().user_agent("Test/1").build().unwrap();
        let response = client
            .get(format!("{base}/x"))
            .header("Accept", "text/plain")
            .send()
            .unwrap();
        assert!(response.status().is_success());
        assert_eq!(response.content_length(), Some(5));
        assert_eq!(response.text().unwrap(), "hello");
        let request = seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(request.contains("user-agent: test/1"));
        assert!(request.contains("accept: text/plain"));
    }

    #[test]
    fn error_status_is_a_response_not_an_error() {
        let (base, _) = serve(vec![
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        ]);
        let client = Client::builder().build().unwrap();
        let response = client.get(base).send().unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(response.error_for_status().is_err());
    }

    #[test]
    fn follows_redirects_within_the_policy_and_drops_auth_across_origins() {
        let (other, other_seen) = serve(vec![ok("done")]);
        let (base, seen) = serve(vec![redirect(302, &format!("{other}/final"))]);
        let client = Client::builder().build().unwrap();
        let body = client
            .get(format!("{base}/start"))
            .bearer_auth("secret")
            .send()
            .unwrap()
            .text()
            .unwrap();
        assert_eq!(body, "done");
        assert!(
            seen.lock().unwrap()[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
        let second = other_seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(second.starts_with("get /final"));
        assert!(!second.contains("authorization"));
    }

    #[test]
    fn none_policy_returns_the_redirect() {
        let (base, _) = serve(vec![redirect(302, "http://127.0.0.1:9/")]);
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .build()
            .unwrap();
        let response = client.get(base).send().unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
    }

    #[test]
    fn custom_policy_can_stop_or_fail() {
        let (base, _) = serve(vec![redirect(301, "http://example.invalid/")]);
        let stop = Client::builder()
            .redirect(redirect::Policy::custom(|a| a.stop()))
            .build()
            .unwrap();
        assert_eq!(
            stop.get(base).send().unwrap().status(),
            StatusCode::MOVED_PERMANENTLY
        );
        let (base, _) = serve(vec![redirect(301, "http://example.invalid/")]);
        let fail = Client::builder()
            .redirect(redirect::Policy::custom(|a| a.error("no")))
            .build()
            .unwrap();
        assert_eq!(fail.get(base).send().err().unwrap().to_string(), "no");
    }

    #[test]
    fn limited_policy_gives_up_after_the_limit() {
        let replies = (0..4).map(|_| redirect(302, "/again")).collect();
        let (base, _) = serve(replies);
        let client = Client::builder()
            .redirect(redirect::Policy::limited(2))
            .build()
            .unwrap();
        assert!(client.get(base).send().is_err());
    }

    #[test]
    fn https_only_refuses_http() {
        let client = Client::builder().https_only(true).build().unwrap();
        assert!(client.get("http://127.0.0.1:9/").send().is_err());
    }

    #[test]
    fn post_sends_form_json_and_303_becomes_get() {
        let (base, seen) = serve(vec![redirect(303, "/next"), ok("{\"a\":1}")]);
        let client = Client::builder().build().unwrap();
        let value: serde_json::Value = client
            .post(format!("{base}/form"))
            .form(&[("grant type", "a&b")])
            .send()
            .unwrap()
            .json()
            .unwrap();
        assert_eq!(value["a"], 1);
        let seen = seen.lock().unwrap();
        assert!(seen[0].starts_with("POST /form"));
        assert!(seen[0].ends_with("grant+type=a%26b"));
        assert!(seen[1].starts_with("GET /next"));
    }

    #[test]
    fn post_json_and_connect_error_flags() {
        let (base, seen) = serve(vec![ok("")]);
        let client = Client::builder().build().unwrap();
        client
            .post(base)
            .json(&serde_json::json!({"k": "v"}))
            .send()
            .unwrap();
        let request = seen.lock().unwrap()[0].clone();
        assert!(
            request
                .to_ascii_lowercase()
                .contains("content-type: application/json")
        );
        assert!(request.ends_with("{\"k\":\"v\"}"));
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let error = client.get(url).send().err().unwrap();
        assert!(error.is_connect(), "{error}");
    }

    #[test]
    fn timeout_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = Client::builder()
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap();
        let error = client.get(url).send().err().unwrap();
        assert!(error.is_timeout(), "{error}");
        drop(listener);
    }
}
