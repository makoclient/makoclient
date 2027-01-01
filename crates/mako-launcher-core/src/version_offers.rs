//! Which Minecraft versions our server offers right now, and the picture of each.
//!
//! A version can be in this launcher before everybody may play it: it stays closed until the server says that it is
//! open. The server also has the pictures, so neither needs a new launcher. The last answer and its pictures stay in
//! the cache folder, so a server that is down closes nothing it had opened. 1.8.9 never waits for the server.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mako_assets::MinecraftDir;
use mako_auth::MAKO_API;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::versions;

const LIST: &str = "versions.json";
const MAX_LIST: u64 = 64 * 1024;
const MAX_PICTURE: u64 = 4 * 1024 * 1024;
const FRESH: Duration = Duration::from_secs(5 * 60);
/// After a request that brought no list.
const AGAIN: Duration = Duration::from_secs(15);
const GAME_PICTURE: &str = "assets/minecraft/textures/gui/title/background/panorama_0.png";
const GAME_PICTURE_FOLDER: &str = "game";
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = concat!("MakoLauncher/", env!("MAKO_RELEASE_VERSION"));

#[derive(Default, Serialize, Deserialize)]
struct Answer {
    versions: Vec<Offer>,
}

#[derive(Serialize, Deserialize)]
struct Offer {
    line: String,
    open: bool,
    #[serde(default)]
    picture: Option<String>,
}

/// What the launcher shows: what the server said about each line, and the picture file of each line that has one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub open: HashMap<String, bool>,
    pub pictures: HashMap<String, PathBuf>,
}

impl View {
    /// Whether players may choose this version. A Dev build may always play what it can.
    pub fn is_open(&self, id: &str) -> bool {
        self.is_open_in(id, crate::account::DEV_BUILD)
    }

    fn is_open_in(&self, id: &str, dev_build: bool) -> bool {
        let line = versions::line(id);
        let unasked = line == versions::line(versions::DEFAULT);
        dev_build || self.open.get(line).copied().unwrap_or(unasked)
    }

    /// Refuses a version that is closed, in words for the player.
    pub fn check(&self, id: &str) -> Result<()> {
        if self.is_open(id) {
            return Ok(());
        }
        bail!("Minecraft {id} is not open right now. Choose another version.")
    }

    pub fn picture(&self, line: &str) -> Option<&Path> {
        self.pictures.get(line).map(PathBuf::as_path)
    }

    /// The versions this launcher could play but that are closed.
    pub fn closed_versions(&self) -> Vec<&'static str> {
        versions::VERSIONS
            .iter()
            .filter(|version| version.available && !self.is_open(version.id))
            .map(|version| version.id)
            .collect()
    }

    /// Tells the game to leave closed versions out of the list on its title screen.
    pub fn arguments(&self) -> Vec<String> {
        self.closed_versions()
            .into_iter()
            .flat_map(|id| ["--closed-version".to_owned(), id.to_owned()])
            .collect()
    }

    /// Every picture as a data URL by line, for the web page of the old launcher.
    pub fn picture_urls(&self) -> HashMap<String, String> {
        self.pictures
            .iter()
            .filter_map(|(line, file)| {
                let kind = if file.extension()? == "png" {
                    "png"
                } else {
                    "jpeg"
                };
                let encoded = STANDARD.encode(fs::read(file).ok()?);
                Some((line.clone(), format!("data:image/{kind};base64,{encoded}")))
            })
            .collect()
    }
}

/// The offers of the running launcher. `refresh` blocks, so call it from a worker thread.
pub struct Offers {
    dir: Option<PathBuf>,
    next: Mutex<Option<Instant>>,
    view: Mutex<View>,
}

impl Offers {
    /// Starts with what the server said last time.
    pub fn kept(dir: Option<PathBuf>) -> Self {
        let view = dir
            .as_deref()
            .and_then(|dir| {
                Some(view_of(
                    &serde_json::from_slice(&fs::read(dir.join(LIST)).ok()?).ok()?,
                    dir,
                ))
            })
            .unwrap_or_default();
        Self {
            dir,
            next: Mutex::default(),
            view: Mutex::new(view),
        }
    }

    pub fn view(&self) -> View {
        let mut view = self
            .view
            .lock()
            .map(|view| view.clone())
            .unwrap_or_default();
        if let Some(file) = self.game_picture().filter(|file| file.is_file()) {
            view.pictures
                .entry(versions::line(versions::DEFAULT).to_owned())
                .or_insert(file);
        }
        view
    }

    fn game_picture(&self) -> Option<PathBuf> {
        let name = format!("{}.png", versions::line(versions::DEFAULT));
        Some(self.dir.as_ref()?.join(GAME_PICTURE_FOLDER).join(name))
    }

    pub fn take_game_picture(&self, game: &MinecraftDir) {
        if self.game_picture().is_none_or(|file| file.is_file()) {
            return;
        }
        let Ok(bytes) = game
            .version(versions::DEFAULT)
            .and_then(|mut jar| jar.read(GAME_PICTURE))
        else {
            return;
        };
        if let Err(error) = self.keep_game_picture(&bytes) {
            eprintln!("Cannot keep the game's picture: {error:#}");
        }
    }

    fn keep_game_picture(&self, bytes: &[u8]) -> Result<()> {
        let file = self.game_picture().context("There is no cache folder.")?;
        if !bytes.starts_with(PNG_MAGIC) || bytes.len() as u64 > MAX_PICTURE {
            bail!("The picture in the game files is not usable.");
        }
        let dir = file.parent().context("There is no cache folder.")?;
        fs::create_dir_all(dir).context("Could not create the cache folder.")?;
        let part = file.with_extension("part");
        fs::write(&part, bytes)
            .and_then(|()| fs::rename(&part, &file))
            .context("Could not keep the game's picture.")
    }

    /// Asks our server, at most every five minutes, and after a request that failed at most every 15 seconds. Without
    /// an answer everything stays as it was. A second caller waits for the first, so after this the view is as new as
    /// it can be.
    pub fn refresh(&self) {
        self.refresh_when_due(MAKO_API, Instant::now());
    }

    fn refresh_when_due(&self, server: &str, now: Instant) {
        let Ok(mut next) = self.next.lock() else {
            return;
        };
        if next.is_some_and(|at| now < at) {
            return;
        }
        let answer = self.read_list(server);
        *next = Some(now + if answer.is_ok() { FRESH } else { AGAIN });
        if let Err(error) = answer.and_then(|answer| self.load_pictures(server, &answer)) {
            eprintln!("Cannot refresh the version list: {error:#}");
        }
    }

    fn cache(&self) -> Result<&Path> {
        self.dir.as_deref().context("There is no cache folder.")
    }

    fn read_list(&self, server: &str) -> Result<Answer> {
        let dir = self.cache()?;
        let http = client()?;
        let answer: Answer =
            serde_json::from_slice(&get(&http, &format!("{server}/v1/versions"), MAX_LIST)?)
                .context("The version list could not be read.")?;
        fs::create_dir_all(dir).context("Could not create the cache folder.")?;
        fs::write(dir.join(LIST), serde_json::to_vec(&answer)?)
            .context("Could not keep the version list.")?;
        self.show(view_of(&answer, dir));
        Ok(answer)
    }

    fn load_pictures(&self, server: &str, answer: &Answer) -> Result<()> {
        let dir = self.cache()?;
        let http = client()?;
        let mut failed = Ok(());
        for name in names(answer).filter(|name| !dir.join(name).is_file()) {
            let url = format!("{server}/v1/versions/pictures/{name}");
            if let Err(error) =
                get(&http, &url, MAX_PICTURE).and_then(|bytes| keep(dir, name, &bytes))
            {
                failed = Err(error);
            }
        }
        self.show(view_of(answer, dir));
        clean(answer, dir);
        failed
    }

    fn show(&self, next: View) {
        if let Ok(mut view) = self.view.lock() {
            *view = next;
        }
    }
}

fn client() -> Result<Client> {
    Client::builder()
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .build()
        .context("Could not start the download client.")
}

fn names(answer: &Answer) -> impl Iterator<Item = &str> {
    answer
        .versions
        .iter()
        .filter_map(|offer| offer.picture.as_deref())
        .filter(|name| hash_of(name).is_some())
}

/// The hash a picture is named after. Nothing else may become a file name.
fn hash_of(name: &str) -> Option<&str> {
    let hash = name
        .strip_suffix(".jpg")
        .or_else(|| name.strip_suffix(".png"))?;
    (hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then_some(hash)
}

fn view_of(answer: &Answer, dir: &Path) -> View {
    let mut view = View::default();
    for offer in &answer.versions {
        view.open.insert(offer.line.clone(), offer.open);
        let file = offer
            .picture
            .as_deref()
            .filter(|name| hash_of(name).is_some())
            .map(|name| dir.join(name));
        if let Some(file) = file.filter(|file| file.is_file()) {
            view.pictures.insert(offer.line.clone(), file);
        }
    }
    view
}

fn get(http: &Client, url: &str, limit: u64) -> Result<Vec<u8>> {
    let response = http
        .get(url)
        .send()
        .context("The Mako server did not answer.")?;
    if !response.status().is_success() {
        bail!("The Mako server answered {}.", response.status());
    }
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the answer.")?;
    if bytes.len() as u64 > limit {
        bail!("The answer is too large.");
    }
    Ok(bytes)
}

fn keep(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hash_of(name) != Some(hash.as_str()) {
        bail!("A version picture is damaged.");
    }
    let part = dir.join(format!("{name}.part"));
    fs::write(&part, bytes)
        .and_then(|()| fs::rename(&part, dir.join(name)))
        .context("Could not keep a version picture.")
}

/// Removes pictures the server no longer shows, and the folder an older launcher kept them in.
fn clean(answer: &Answer, dir: &Path) {
    let wanted: Vec<&str> = names(answer).chain([LIST]).collect();
    for file in fs::read_dir(dir).into_iter().flatten().flatten() {
        if !file
            .file_name()
            .to_str()
            .is_some_and(|name| wanted.contains(&name))
        {
            let _ = fs::remove_file(file.path());
        }
    }
    let _ = fs::remove_dir_all(dir.with_file_name("version-art"));
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    use super::*;

    type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

    impl Offers {
        fn refresh_from(&self, server: &str) -> Result<()> {
            let answer = self.read_list(server)?;
            self.load_pictures(server, &answer)
        }
    }

    /// A server that answers with these files and 404 for everything else.
    fn serve(files: &Files) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let files = files.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let line = lines.next().unwrap().unwrap();
                while !lines.next().unwrap().unwrap().is_empty() {}
                let path = line.split(' ').nth(1).unwrap();
                let body = files.lock().unwrap().get(path).cloned();
                let status = if body.is_some() { 200 } else { 404 };
                let body = body.unwrap_or_default();
                let length = body.len();
                write!(stream, "HTTP/1.1 {status} Mock\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        base
    }

    fn name(bytes: &[u8]) -> String {
        let hash: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        hash + ".jpg"
    }

    fn list(versions: &[(&str, bool, Option<&str>)]) -> Vec<u8> {
        let versions: Vec<_> = versions
            .iter()
            .map(|(line, open, picture)| serde_json::json!({"line": line, "open": open, "picture": picture, "later": 1}))
            .collect();
        serde_json::to_vec(&serde_json::json!({ "versions": versions })).unwrap()
    }

    fn put(files: &Files, path: &str, body: &[u8]) {
        files.lock().unwrap().insert(path.to_owned(), body.to_vec());
    }

    #[test]
    fn only_1_8_9_is_open_until_the_server_opens_more() {
        for offers in [
            Offers::kept(None),
            Offers::kept(Some("no such folder".into())),
        ] {
            let view = offers.view();
            assert!(view.is_open_in("1.8.9", false) && !view.is_open_in("1.21.11", false));
            assert!(view.check("1.8.9").is_ok());
            assert_eq!(view.picture("1.21"), None);
            if !crate::account::DEV_BUILD {
                assert_eq!(view.arguments(), ["--closed-version", "1.21.11"]);
            }
        }
    }

    #[test]
    fn a_version_stays_closed_while_the_server_is_away_or_talks_nonsense() {
        let files = Files::default();
        let server = serve(&files);
        let ask = |server: &str| {
            let dir = tempfile::tempdir().unwrap();
            let offers = Offers::kept(Some(dir.path().join("versions")));
            let _ = offers.refresh_from(server);
            let view = offers.view();
            assert!(view.is_open_in("1.8.9", false));
            view.is_open_in("1.21.11", false)
        };
        assert!(!ask("http://127.0.0.1:1"), "nobody answers");
        assert!(!ask(&server), "404");
        let line = |open: &str| format!(r#"{{"versions":[{{"line":"1.21"{open}}}]}}"#).into_bytes();
        for answer in [
            b"".to_vec(),
            b"<html>".to_vec(),
            b"null".to_vec(),
            b"{}".to_vec(),
            br#"{"versions":[]}"#.to_vec(),
            line(""),
            line(r#","open":null"#),
            line(r#","open":"true""#),
            line(r#","open":1"#),
            line(r#","open":false"#),
            list(&[("1.21.11", true, None), ("1.2", true, None)]),
        ] {
            put(&files, "/v1/versions", &answer);
            assert!(!ask(&server), "{}", String::from_utf8_lossy(&answer));
        }
        put(&files, "/v1/versions", &line(r#","open":true"#));
        assert!(ask(&server));
    }

    #[test]
    fn a_failed_request_is_tried_again_soon_and_an_answered_one_after_five_minutes() {
        let files = Files::default();
        let server = serve(&files);
        let dir = tempfile::tempdir().unwrap();
        let offers = Offers::kept(Some(dir.path().join("versions")));
        let open = || offers.view().is_open_in("1.21.11", false);
        let start = Instant::now();
        offers.refresh_when_due("http://127.0.0.1:1", start);
        put(
            &files,
            "/v1/versions",
            &list(&[("1.21", true, Some(&name(b"a lost picture")))]),
        );
        offers.refresh_when_due(&server, start);
        assert!(!open(), "not again at once");
        offers.refresh_when_due(&server, start + AGAIN);
        assert!(open());
        // The list was read, so a picture that is missing on the server does not bring the next request forward.
        put(&files, "/v1/versions", &list(&[("1.21", false, None)]));
        offers.refresh_when_due(&server, start + 2 * AGAIN);
        assert!(open());
        offers.refresh_when_due(&server, start + AGAIN + FRESH);
        assert!(!open());
    }

    #[test]
    fn an_open_version_stays_open_while_the_server_is_away() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::default();
        let server = serve(&files);
        let offers = Offers::kept(Some(dir.path().join("versions")));
        put(&files, "/v1/versions", &list(&[("1.21", true, None)]));
        offers.refresh_from(&server).unwrap();
        assert!(offers.refresh_from("http://127.0.0.1:1").is_err());
        assert!(offers.view().is_open_in("1.21.11", false));
        assert!(
            Offers::kept(offers.dir.clone())
                .view()
                .is_open_in("1.21.11", false),
            "after a restart"
        );
    }

    #[test]
    fn the_server_closes_and_opens_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::default();
        let server = serve(&files);
        let offers = Offers::kept(Some(dir.path().join("versions")));
        put(
            &files,
            "/v1/versions",
            &list(&[("1.8", true, None), ("1.21", false, None)]),
        );
        offers.refresh_from(&server).unwrap();
        let view = offers.view();
        assert!(view.is_open_in("1.8.9", false));
        assert!(!view.is_open_in("1.21.11", false));
        assert!(view.is_open_in("1.21.11", true), "a Dev build plays it");
        assert!(
            !view.is_open_in("26.1", false),
            "the server says nothing about it"
        );
        if !crate::account::DEV_BUILD {
            assert_eq!(view.arguments(), ["--closed-version", "1.21.11"]);
            assert!(
                view.check("1.21.11")
                    .unwrap_err()
                    .to_string()
                    .contains("not open right now")
            );
        }
        assert_eq!(
            Offers::kept(offers.dir.clone()).view(),
            view,
            "after a restart"
        );

        put(&files, "/v1/versions", &list(&[("1.21", true, None)]));
        offers.refresh_from(&server).unwrap();
        let view = offers.view();
        assert!(view.is_open_in("1.21.11", false) && view.check("1.21.11").is_ok());
        assert!(view.arguments().is_empty());

        put(&files, "/v1/versions", &list(&[("1.8", false, None)]));
        offers.refresh_from(&server).unwrap();
        assert!(!offers.view().is_open_in("1.8.9", false));
    }

    #[test]
    fn pictures_are_kept_and_the_old_ones_go() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("versions");
        let old = dir.path().join("version-art");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("a.img"), b"old").unwrap();
        let files = Files::default();
        let server = serve(&files);
        let offers = Offers::kept(Some(cache.clone()));
        let (first, second) = (name(b"first"), name(b"second"));
        let pictures = |picture: &str| format!("/v1/versions/pictures/{picture}");
        put(
            &files,
            "/v1/versions",
            &list(&[("1.21", true, Some(&first))]),
        );
        put(&files, &pictures(&first), b"first");
        offers.refresh_from(&server).unwrap();
        assert_eq!(
            fs::read(offers.view().picture("1.21").unwrap()).unwrap(),
            b"first"
        );
        assert_eq!(
            offers.view().picture_urls()["1.21"],
            "data:image/jpeg;base64,Zmlyc3Q="
        );
        assert!(!old.exists());

        files.lock().unwrap().remove(&pictures(&first));
        offers
            .refresh_from(&server)
            .expect("a kept picture is not asked for again");

        put(
            &files,
            "/v1/versions",
            &list(&[("1.21", true, Some(&second))]),
        );
        put(&files, &pictures(&second), b"second");
        offers.refresh_from(&server).unwrap();
        assert_eq!(
            offers.view().picture("1.21"),
            Some(cache.join(&second).as_path())
        );
        assert!(!cache.join(&first).exists());
    }

    #[test]
    fn a_bad_answer_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::default();
        let server = serve(&files);
        let offers = Offers::kept(Some(dir.path().join("versions")));
        let good = name(b"good");
        put(
            &files,
            "/v1/versions",
            &list(&[("1.21", false, Some(&good))]),
        );
        put(&files, &format!("/v1/versions/pictures/{good}"), b"good");
        offers.refresh_from(&server).unwrap();
        let before = offers.view();
        let too_long = vec![b' '; MAX_LIST as usize + 1];
        for answer in [b"<html>".as_slice(), b"[]", &too_long] {
            put(&files, "/v1/versions", answer);
            assert!(offers.refresh_from(&server).is_err());
            assert_eq!(offers.view(), before);
        }
        files.lock().unwrap().clear();
        assert!(offers.refresh_from(&server).is_err());
        assert_eq!(offers.view(), before);
    }

    #[test]
    fn a_picture_with_a_wrong_name_or_content_is_not_shown() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::default();
        let server = serve(&files);
        let offers = Offers::kept(Some(dir.path().join("a/versions")));
        let damaged = name(b"what the server has");
        put(
            &files,
            "/v1/versions",
            &list(&[
                ("1.8", true, Some("../../x.jpg")),
                ("1.21", false, Some(&damaged)),
            ]),
        );
        put(&files, "/v1/versions/pictures/../../x.jpg", b"x");
        put(
            &files,
            &format!("/v1/versions/pictures/{damaged}"),
            b"what came",
        );
        assert!(offers.refresh_from(&server).is_err());
        let view = offers.view();
        assert_eq!((view.picture("1.8"), view.picture("1.21")), (None, None));
        assert!(
            !view.is_open_in("1.21.11", false),
            "the rest of the answer counts"
        );
        assert!(!dir.path().join("x.jpg").exists());
        assert_eq!(hash_of(&damaged.replace(".jpg", ".svg")), None);
    }

    #[test]
    fn the_games_picture_fills_in_until_the_server_has_one() {
        let temp = tempfile::tempdir().unwrap();
        let offers = Offers::kept(Some(temp.path().join("versions")));
        assert!(offers.view().picture("1.8").is_none());
        assert!(offers.keep_game_picture(b"not a picture").is_err());
        offers.keep_game_picture(PNG_MAGIC).unwrap();
        assert!(offers.view().picture("1.8").is_some());
        let server = PathBuf::from("server.jpg");
        let mut view = View::default();
        view.pictures.insert("1.8".into(), server.clone());
        offers.show(view);
        assert_eq!(offers.view().picture("1.8"), Some(server.as_path()));
    }
}
