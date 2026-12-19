use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use reqwest::header::CONTENT_TYPE;
use serde::Serialize;

use crate::menu::config_dir;

pub const ENDPOINT: &str = "https://telemetry.makoclient.com";
const SENDS: bool = !cfg!(any(debug_assertions, feature = "dev"));
/// Reports carry the release version and the commit they were built from.
const VERSION: &str = concat!(env!("MAKO_RELEASE_VERSION"), "+", env!("MAKO_GIT_COMMIT"));
const MAX_OUTBOX: usize = 50;
const MAX_BODY: usize = 64 * 1024;
const MAX_BACKTRACE: usize = 48 * 1024;
const MARKER: &str = "running";
/// Written by the launcher when the game process ends: `exit=<code>`, `exit=signal <n>` or `exit=stopped`.
const LAST_EXIT: &str = "last-exit";
const NOTE_EVERY: Duration = Duration::from_secs(30);
/// How often a running game says it is still open, for the "playing now" count.
const ONLINE_EVERY: Duration = Duration::from_secs(5 * 60);
const INSTALL_ID: &str = "install-id";
const OUTBOX: &str = "outbox";
/// The daily player count's state: the last day it was sent, and the seconds in a world on the day it counts.
const DAILY: &str = "daily";
/// A day's minutes are capped at a full day, as the telemetry service expects.
const MAX_DAY_MINUTES: u64 = 1440;
const BUCKET_MS: f64 = 0.25;
const BUCKETS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consent {
    pub analytics: bool,
    pub crash_reports: bool,
    /// The anonymous daily player count. The launcher asks for it (`--daily-count`) unless the player turned it
    /// off; a game started any other way, such as a test run, is not counted.
    pub daily_count: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub backend: String,
    pub driver: String,
}

static CONSENT: OnceLock<Consent> = OnceLock::new();
static GPU: OnceLock<Gpu> = OnceLock::new();
static RUN: std::sync::Mutex<Option<Run>> = std::sync::Mutex::new(None);
static HAS_RUN: AtomicBool = AtomicBool::new(false);
static HEARTBEAT_STATE: AtomicU8 = AtomicU8::new(2);
static HEARTBEAT_LAST_SECS: AtomicU64 = AtomicU64::new(0);
static START_INSTANT: OnceLock<Instant> = OnceLock::new();
static MARKER_WRITER: OnceLock<Sender<MarkerWrite>> = OnceLock::new();

enum MarkerWrite {
    Write(PathBuf, String),
    Remove(PathBuf),
}

fn monotonic_secs() -> u64 {
    START_INSTANT.get_or_init(Instant::now).elapsed().as_secs()
}

fn marker_writer() -> Option<&'static Sender<MarkerWrite>> {
    if MARKER_WRITER.get().is_none() {
        let (tx, rx) = mpsc::channel::<MarkerWrite>();
        if std::thread::Builder::new()
            .name("mako-telemetry-marker".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        MarkerWrite::Write(path, text) => {
                            let _ = std::fs::write(path, text);
                        }
                        MarkerWrite::Remove(path) => {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                }
            })
            .is_ok()
        {
            let _ = MARKER_WRITER.set(tx);
        }
    }
    MARKER_WRITER.get()
}

/// What the running marker says about this run, so a report after a hard crash can say how far the game got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Note {
    version: String,
    started: u64,
    alive: u64,
    in_game: bool,
    gpu: Gpu,
}

impl Note {
    fn text(&self) -> String {
        format!(
            "version={}\nstarted={}\nalive={}\nin_game={}\ngpu_name={}\ngpu_backend={}\ngpu_driver={}\n",
            one_line(&self.version),
            self.started,
            self.alive,
            u8::from(self.in_game),
            one_line(&self.gpu.name),
            one_line(&self.gpu.backend),
            one_line(&self.gpu.driver),
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let mut note = Self::default();
        let mut started = false;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "started" => {
                    note.started = value.parse().ok()?;
                    started = true;
                }
                "alive" => note.alive = value.parse().unwrap_or(0),
                "version" => note.version = cap(value, 32),
                "in_game" => note.in_game = value == "1",
                "gpu_name" => note.gpu.name = cap(value, 128),
                "gpu_backend" => note.gpu.backend = cap(value, 16),
                "gpu_driver" => note.gpu.driver = cap(value, 128),
                _ => {}
            }
        }
        started.then_some(note)
    }
}

struct Run {
    marker: PathBuf,
    note: Note,
    written: std::time::Instant,
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("telemetry"))
}

pub fn set_gpu(info: &wgpu::AdapterInfo) {
    let _ = GPU.set(Gpu {
        name: cap(&info.name, 128),
        backend: format!("{:?}", info.backend),
        driver: cap(&format!("{} {}", info.driver, info.driver_info), 128),
    });
    update_note(|note| note.gpu = gpu(), true);
}

/// Called every frame. Rewrites the running marker when the player enters or leaves a world, and every 30 seconds.
pub fn heartbeat(in_game: bool) {
    if !HAS_RUN.load(Ordering::Relaxed) {
        return;
    }
    let state = u8::from(in_game);
    let now_secs = monotonic_secs();
    let prev = HEARTBEAT_STATE.load(Ordering::Relaxed);
    let last = HEARTBEAT_LAST_SECS.load(Ordering::Relaxed);
    if prev == state && now_secs.saturating_sub(last) < NOTE_EVERY.as_secs() {
        return;
    }
    HEARTBEAT_STATE.store(state, Ordering::Relaxed);
    HEARTBEAT_LAST_SECS.store(now_secs, Ordering::Relaxed);
    update_note(|note| note.in_game = in_game, false);
}

fn update_note(change: impl FnOnce(&mut Note), force: bool) {
    let Ok(mut run) = RUN.lock() else {
        return;
    };
    let Some(run) = run.as_mut() else {
        return;
    };
    let was_in_game = run.note.in_game;
    let changed = if force {
        change(&mut run.note);
        true
    } else {
        change(&mut run.note);
        run.note.in_game != was_in_game
    };
    if !force && !changed && run.written.elapsed() < NOTE_EVERY {
        return;
    }
    run.note.alive = unix_now();
    run.written = std::time::Instant::now();
    let path = run.marker.clone();
    let text = run.note.text();
    if let Some(writer) = marker_writer() {
        let _ = writer.send(MarkerWrite::Write(path, text));
    } else {
        let _ = std::fs::write(&path, text);
    }
}

pub fn gpu() -> Gpu {
    GPU.get().cloned().unwrap_or_default()
}

pub fn start(consent: Consent) {
    let _ = CONSENT.set(consent);
    if !SENDS {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    prepare(&dir, consent);
    if consent.analytics || consent.crash_reports || consent.daily_count {
        let outbox = dir.join(OUTBOX);
        let _ = std::thread::Builder::new()
            .name("mako-telemetry".into())
            .spawn(move || send_outbox(&outbox, ENDPOINT));
    }
    if consent.daily_count {
        let _ = std::thread::Builder::new()
            .name("mako-online".into())
            .spawn(|| online_loop(ENDPOINT));
    }
}

/// The "playing now" count: while the game is open it says so every 5 minutes, under the same setting as
/// the daily count. The id is random for each start of the game and is never stored, so two starts, or this
/// and the daily count, cannot be linked. The server forgets it 10 minutes after the last message.
fn online_loop(endpoint: &str) {
    let Some(session) = random_hex() else {
        return;
    };
    let Some(client) = http_client() else {
        return;
    };
    let url = format!("{endpoint}/v1/online");
    loop {
        let _ = client
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .body(online_body(&session, in_game()))
            .send();
        std::thread::sleep(ONLINE_EVERY);
    }
}

fn online_body(session: &str, in_game: bool) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "v": 1,
        "session": session,
        "in_game": in_game,
    }))
    .unwrap_or_default()
}

fn in_game() -> bool {
    RUN.lock()
        .ok()
        .and_then(|run| run.as_ref().map(|run| run.note.in_game))
        .unwrap_or(false)
}

fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn prepare(dir: &Path, consent: Consent) {
    let outbox = dir.join(OUTBOX);
    if !consent.analytics {
        let _ = std::fs::remove_file(dir.join(INSTALL_ID));
        remove_kind(&outbox, "session");
    }
    if !consent.crash_reports {
        remove_kind(&outbox, "crash");
    }
    if consent.daily_count {
        count_day(dir, &utc_day(unix_now()));
    } else {
        let _ = std::fs::remove_file(dir.join(DAILY));
        remove_kind(&outbox, "daily");
    }
    let marker = dir.join(MARKER);
    let last_exit = std::fs::read_to_string(dir.join(LAST_EXIT)).ok();
    let _ = std::fs::remove_file(dir.join(LAST_EXIT));
    if consent.crash_reports
        && let Ok(text) = std::fs::read_to_string(&marker)
    {
        let exit = last_exit.as_deref().and_then(parse_exit);
        if exit.as_deref() != Some("stopped") {
            let note = Note::parse(&text);
            queue_at(
                &outbox,
                "crash",
                &CrashBody::unexpected_exit_after(note.as_ref(), exit.as_deref()),
            );
        }
    }
    if std::fs::create_dir_all(dir).is_ok() {
        let now = unix_now();
        let note = Note {
            version: VERSION.to_owned(),
            started: now,
            alive: now,
            ..Note::default()
        };
        if consent.crash_reports {
            let _ = std::fs::write(&marker, note.text());
            if let Ok(mut run) = RUN.lock() {
                *run = Some(Run {
                    marker,
                    note,
                    written: std::time::Instant::now(),
                });
                HEARTBEAT_STATE.store(0, Ordering::Relaxed);
                HEARTBEAT_LAST_SECS.store(monotonic_secs(), Ordering::Relaxed);
                HAS_RUN.store(true, Ordering::Release);
            }
        } else {
            // No marker for a run without crash reports, so nothing about it is sent if reports are turned on
            // later.
            let _ = std::fs::remove_file(&marker);
        }
    }
}

/// The launcher's note on how the process ended. Only short, plain values are passed on.
fn parse_exit(text: &str) -> Option<String> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("exit="))?
        .trim();
    let plain = !value.is_empty()
        && value.len() <= 24
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'-');
    plain.then(|| value.to_owned())
}

pub fn clean_exit(stats: &SessionStats, view: SessionView) {
    let Some(dir) = dir() else {
        return;
    };
    if !SENDS {
        return;
    }
    remove_marker(&dir);
    if CONSENT.get().is_some_and(|consent| consent.daily_count) {
        add_played(&dir, &utc_day(unix_now()), stats.in_game as u64);
    }
    if CONSENT.get().is_some_and(|consent| consent.analytics)
        && let Some(body) = stats.body(install_id(&dir), view)
    {
        queue_at(&dir.join(OUTBOX), "session", &body);
    }
}

pub fn record_panic(message: &str, location: &str, thread: &str, backtrace: &str) {
    if !SENDS || !CONSENT.get().is_some_and(|consent| consent.crash_reports) {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    queue_at(
        &dir.join(OUTBOX),
        "crash",
        &CrashBody::panic(message, location, thread, backtrace),
    );
    remove_marker(&dir);
}

/// The game ended on purpose before it could run, with an error or a missing file. The run is not a crash:
/// its marker is removed, and when crash reports are on, one report carries the error text.
pub fn startup_failed(error: &str) {
    if !SENDS {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    if CONSENT.get().is_some_and(|consent| consent.crash_reports) {
        queue_startup_error(&dir.join(OUTBOX), error);
    }
    remove_marker(&dir);
}

/// The game ended on purpose, such as a cancelled quick setup, with nothing to report.
pub fn deliberate_exit() {
    if !SENDS {
        return;
    }
    if let Some(dir) = dir() {
        remove_marker(&dir);
    }
}

fn remove_marker(dir: &Path) {
    end_run();
    let marker = dir.join(MARKER);
    if let Some(writer) = MARKER_WRITER.get() {
        let _ = writer.send(MarkerWrite::Remove(marker.clone()));
    }
    let _ = std::fs::remove_file(marker);
}

fn queue_startup_error(outbox: &Path, error: &str) {
    queue_at(outbox, "crash", &CrashBody::startup_error(error));
}

/// Stops heartbeats from writing the marker again after it was removed.
fn end_run() {
    HAS_RUN.store(false, Ordering::Release);
    if let Ok(mut run) = RUN.lock() {
        *run = None;
    }
}

#[derive(Debug, Serialize)]
struct CrashBody {
    v: u8,
    kind: &'static str,
    version: String,
    os: &'static str,
    arch: &'static str,
    gpu: Gpu,
    message: String,
    location: String,
    thread: String,
    backtrace: String,
}

impl CrashBody {
    fn base(kind: &'static str) -> Self {
        Self {
            v: 1,
            kind,
            version: VERSION.to_owned(),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            gpu: gpu(),
            message: String::new(),
            location: String::new(),
            thread: String::new(),
            backtrace: String::new(),
        }
    }

    #[cfg(test)]
    fn unexpected_exit() -> Self {
        Self::base("unexpected_exit")
    }

    /// A report for a run that left its marker behind. The message says how long the run lasted, whether the
    /// player was in a world and how the process ended, when the marker and the launcher know it.
    fn unexpected_exit_after(note: Option<&Note>, exit: Option<&str>) -> Self {
        let mut parts = Vec::new();
        if let Some(note) = note {
            if note.alive >= note.started {
                parts.push(format!("ran about {} s", note.alive - note.started));
            }
            parts.push(
                if note.in_game {
                    "in a world"
                } else {
                    "in the menus"
                }
                .to_owned(),
            );
        }
        if let Some(exit) = exit {
            parts.push(format!("exit {exit}"));
        }
        // The crashed run may have been an older build than the one sending the report.
        let version = note
            .map(|note| note.version.clone())
            .filter(|version| !version.is_empty())
            .unwrap_or_else(|| VERSION.to_owned());
        Self {
            version,
            gpu: note.map_or_else(gpu, |note| note.gpu.clone()),
            message: parts.join(", "),
            ..Self::base("unexpected_exit")
        }
    }

    /// Sent as a `panic` report with the location `startup`, because the telemetry service takes only
    /// `panic` and `unexpected_exit`.
    fn startup_error(error: &str) -> Self {
        Self {
            message: cap(
                &anonymize(&format!("startup error: {}", one_line(error))),
                2048,
            ),
            location: "startup".to_owned(),
            thread: "main".to_owned(),
            ..Self::base("panic")
        }
    }

    fn panic(message: &str, location: &str, thread: &str, backtrace: &str) -> Self {
        Self {
            message: cap(&anonymize(message), 2048),
            location: cap(&anonymize(location), 512),
            thread: cap(thread, 64),
            backtrace: cap(&anonymize(backtrace), MAX_BACKTRACE),
            ..Self::base("panic")
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionView {
    pub render_distance: u8,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize, PartialEq)]
struct SessionBody {
    v: u8,
    install: String,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    gpu: Gpu,
    seconds_total: u64,
    seconds_in_game: u64,
    frames: u64,
    avg_fps: f64,
    low1_fps: f64,
    render_distance: u8,
    width: u32,
    height: u32,
}

pub struct SessionStats {
    started: std::time::Instant,
    in_game: f64,
    frames: u64,
    histogram: Box<[u32; BUCKETS]>,
}

impl Default for SessionStats {
    fn default() -> Self {
        Self {
            started: std::time::Instant::now(),
            in_game: 0.0,
            frames: 0,
            histogram: Box::new([0; BUCKETS]),
        }
    }
}

impl SessionStats {
    pub fn frame(&mut self, seconds: f32, in_game: bool) {
        if !in_game || !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let seconds = f64::from(seconds);
        self.in_game += seconds;
        self.frames += 1;
        let bucket = ((seconds * 1000.0 / BUCKET_MS) as usize).min(BUCKETS - 1);
        self.histogram[bucket] += 1;
    }

    fn slow_frame_ms(&self) -> f64 {
        let mut left = self.frames.div_ceil(100);
        for (bucket, count) in self.histogram.iter().enumerate().rev() {
            let count = u64::from(*count);
            if count >= left {
                return (bucket as f64 + 1.0) * BUCKET_MS;
            }
            left -= count;
        }
        BUCKET_MS
    }

    fn body(&self, install: Option<String>, view: SessionView) -> Option<SessionBody> {
        if self.frames == 0 {
            return None;
        }
        Some(SessionBody {
            v: 1,
            install: install?,
            version: VERSION,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            gpu: gpu(),
            seconds_total: self.started.elapsed().as_secs(),
            seconds_in_game: self.in_game as u64,
            frames: self.frames,
            avg_fps: round(self.frames as f64 / self.in_game),
            low1_fps: round(1000.0 / self.slow_frame_ms()),
            render_distance: view.render_distance,
            width: view.width,
            height: view.height,
        })
    }
}

/// The UTC date of a Unix time, as `2026-12-01`.
fn utc_day(unix: u64) -> String {
    // Days to a civil date (Howard Hinnant's algorithm), for dates after 1970.
    let z = unix / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// What the `daily` file says: the last day the count was sent, and the day the stored seconds belong to.
#[derive(Debug, Default, PartialEq, Eq)]
struct DailyState {
    sent: String,
    day: String,
    seconds: u64,
}

impl DailyState {
    fn read(dir: &Path) -> Self {
        let mut state = Self::default();
        let text = std::fs::read_to_string(dir.join(DAILY)).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("sent", v)) => state.sent = cap(v, 10),
                Some(("day", v)) => state.day = cap(v, 10),
                Some(("seconds", v)) => state.seconds = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        state
    }

    fn write(&self, dir: &Path) {
        if std::fs::create_dir_all(dir).is_ok() {
            let text = format!(
                "sent={}\nday={}\nseconds={}\n",
                self.sent, self.day, self.seconds
            );
            let _ = std::fs::write(dir.join(DAILY), text);
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
struct Played {
    day: String,
    minutes: u64,
}

/// The daily player count: no install id, only the day and, for an earlier day, the minutes in a world.
#[derive(Debug, Serialize, PartialEq)]
struct DailyBody {
    v: u8,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    day: String,
    played: Option<Played>,
}

/// On the first start of a UTC day, queues that day's count with the minutes played on the last day stored.
fn count_day(dir: &Path, today: &str) {
    let mut state = DailyState::read(dir);
    if state.sent == today {
        return;
    }
    let minutes = (state.seconds / 60).min(MAX_DAY_MINUTES);
    let played =
        (!state.day.is_empty() && state.day.as_str() < today && minutes > 0).then(|| Played {
            day: state.day.clone(),
            minutes,
        });
    queue_at(
        &dir.join(OUTBOX),
        "daily",
        &DailyBody {
            v: 1,
            version: VERSION,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            day: today.to_owned(),
            played,
        },
    );
    state = DailyState {
        sent: today.to_owned(),
        day: today.to_owned(),
        seconds: 0,
    };
    state.write(dir);
}

/// Adds a session's seconds in a world to today's total, sent with the first count of a later day.
fn add_played(dir: &Path, today: &str, seconds: u64) {
    let mut state = DailyState::read(dir);
    if state.day != today {
        // The game ran past midnight: the seconds count for the new day.
        state.day = today.to_owned();
        state.seconds = 0;
    }
    state.seconds = state
        .seconds
        .saturating_add(seconds)
        .min(MAX_DAY_MINUTES * 60);
    state.write(dir);
}

fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn install_id(dir: &Path) -> Option<String> {
    let path = dir.join(INSTALL_ID);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let text = text.trim();
        if text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(text.to_owned());
        }
    }
    let id = random_hex()?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, &id).ok()?;
    Some(id)
}

fn queue_at(outbox: &Path, kind: &str, body: &impl Serialize) {
    let Ok(bytes) = serde_json::to_vec(body) else {
        return;
    };
    if bytes.len() > MAX_BODY || std::fs::create_dir_all(outbox).is_err() {
        return;
    }
    let mut files = entries(outbox);
    while files.len() >= MAX_OUTBOX {
        let _ = std::fs::remove_file(files.remove(0));
    }
    let mut suffix = [0u8; 4];
    let _ = getrandom::fill(&mut suffix);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let name = format!(
        "{kind}-{millis:013}-{:08x}.json",
        u32::from_le_bytes(suffix)
    );
    let _ = std::fs::write(outbox.join(name), bytes);
}

fn entries(outbox: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(outbox)
        .map(|read| {
            read.filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('-').nth(1))
            .map(str::to_owned)
    });
    files
}

fn kind_of(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    ["crash", "session", "daily"]
        .into_iter()
        .find(|kind| name.starts_with(&format!("{kind}-")))
}

fn remove_kind(outbox: &Path, kind: &str) {
    for path in entries(outbox) {
        if kind_of(&path) == Some(kind) {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn analytics_allowed() -> bool {
    SENDS && CONSENT.get().is_some_and(|consent| consent.analytics)
}

pub fn post_json(url: &str, body: Vec<u8>) -> bool {
    let Some(client) = http_client() else {
        return false;
    };
    client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .is_ok_and(|response| response.status().is_success())
}

fn http_client() -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

fn send_outbox(outbox: &Path, endpoint: &str) -> usize {
    let files = entries(outbox);
    if files.is_empty() {
        return 0;
    }
    let Some(client) = http_client() else {
        return 0;
    };
    let mut sent = 0;
    for path in files {
        let Some(kind) = kind_of(&path) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        let Ok(body) = std::fs::read(&path) else {
            continue;
        };
        if body.len() > MAX_BODY {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let response = client
            .post(format!("{endpoint}/v1/{kind}"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send();
        match response {
            Ok(response) if response.status().is_success() => {
                let _ = std::fs::remove_file(&path);
                sent += 1;
            }
            Ok(response) if response.status().is_client_error() => {
                log::warn!("telemetry refused: HTTP {}", response.status());
                let _ = std::fs::remove_file(&path);
            }
            Ok(_) | Err(_) => break,
        }
    }
    sent
}

pub fn cap(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn anonymize(text: &str) -> String {
    let mut text = mako_auth::redact(text);
    for var in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(var).and_then(|home| home.into_string().ok())
            && home.len() > 3
        {
            text = text.replace(&home, "~");
        }
    }
    for var in ["USER", "USERNAME"] {
        if let Some(user) = std::env::var_os(var).and_then(|user| user.into_string().ok())
            && user.len() >= 3
        {
            text = text.replace(&user, "[user]");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn slow_frames_give_the_one_percent_low() {
        let mut stats = SessionStats::default();
        for _ in 0..990 {
            stats.frame(0.004, true);
        }
        for _ in 0..10 {
            stats.frame(0.020, true);
        }
        stats.frame(0.5, false);
        let body = stats
            .body(Some("a".repeat(32)), SessionView::default())
            .unwrap();
        assert_eq!(body.frames, 1000);
        assert!((body.low1_fps - 49.4).abs() < 1.0, "{}", body.low1_fps);
        assert!((body.avg_fps - 240.4).abs() < 0.2, "{}", body.avg_fps);
        assert_eq!(body.install.len(), 32);
    }

    #[test]
    fn a_session_without_frames_or_install_id_sends_nothing() {
        let mut stats = SessionStats::default();
        assert!(
            stats
                .body(Some("a".repeat(32)), SessionView::default())
                .is_none()
        );
        stats.frame(0.01, true);
        assert!(stats.body(None, SessionView::default()).is_none());
    }

    #[test]
    fn the_install_id_is_random_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let first = install_id(dir.path()).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(install_id(dir.path()).unwrap(), first);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(install_id(other.path()).unwrap(), first);
    }

    #[test]
    fn the_outbox_keeps_the_newest_files_only() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..MAX_OUTBOX + 5 {
            queue_at(dir.path(), "crash", &CrashBody::unexpected_exit());
        }
        assert_eq!(entries(dir.path()).len(), MAX_OUTBOX);
    }

    #[test]
    fn withdrawing_consent_deletes_the_install_id_and_queued_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join(OUTBOX);
        install_id(dir.path()).unwrap();
        queue_at(&outbox, "session", &serde_json::json!({"v": 1}));
        queue_at(&outbox, "crash", &serde_json::json!({"v": 1}));
        prepare(
            dir.path(),
            Consent {
                analytics: false,
                crash_reports: true,
                daily_count: false,
            },
        );
        assert!(!dir.path().join(INSTALL_ID).exists());
        let left: Vec<_> = entries(&outbox).iter().filter_map(|p| kind_of(p)).collect();
        assert_eq!(left, ["crash"]);
    }

    #[test]
    fn a_marker_left_by_the_last_run_queues_an_unexpected_exit() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), consent);
        assert!(entries(&dir.path().join(OUTBOX)).is_empty());
        prepare(dir.path(), consent);
        let queued = entries(&dir.path().join(OUTBOX));
        assert_eq!(queued.len(), 1);
        let body: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&queued[0]).unwrap()).unwrap();
        assert_eq!(body["kind"], "unexpected_exit");
        assert!(body.get("install").is_none());
    }

    #[test]
    fn a_startup_error_removes_the_marker_and_is_not_a_zero_second_crash() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), consent);
        assert!(dir.path().join(MARKER).exists());
        queue_startup_error(&dir.path().join(OUTBOX), "cannot read the session");
        remove_marker(dir.path());
        assert!(!dir.path().join(MARKER).exists());
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["kind"], "panic");
        assert_eq!(bodies[0]["location"], "startup");
        assert_eq!(
            bodies[0]["message"],
            "startup error: cannot read the session"
        );
        prepare(dir.path(), consent);
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert!(bodies.iter().all(|body| body["kind"] != "unexpected_exit"));
    }

    #[test]
    fn a_startup_error_hides_the_home_folder_and_is_capped() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let error = format!(
            "cannot open {home}/mako/file\nsecond line {}",
            "x".repeat(5000)
        );
        let body = serde_json::to_value(CrashBody::startup_error(&error)).unwrap();
        let message = body["message"].as_str().unwrap();
        assert!(message.len() <= 2048);
        assert!(!message.contains('\n'));
        if home.len() > 3 {
            assert!(!message.contains(&home));
            assert!(message.contains("cannot open ~"));
        }
    }

    fn queued_bodies(dir: &Path) -> Vec<serde_json::Value> {
        entries(&dir.join(OUTBOX))
            .iter()
            .map(|path| serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn the_running_marker_round_trips_its_note() {
        let note = Note {
            version: "0.1.0+abc".into(),
            started: 100,
            alive: 160,
            in_game: true,
            gpu: Gpu {
                name: "Card\nwith newline".into(),
                backend: "Vulkan".into(),
                driver: "radv 26.0".into(),
            },
        };
        let parsed = Note::parse(&note.text()).unwrap();
        assert_eq!(parsed.gpu.name, "Card with newline");
        assert_eq!(parsed.alive, 160);
        assert!(parsed.in_game);
        assert_eq!(Note::parse(""), None);
    }

    #[test]
    fn an_unexpected_exit_says_how_long_where_and_how_the_run_ended() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        let note = Note {
            version: "0.1.0+0123456789ab".into(),
            started: 1000,
            alive: 1754,
            in_game: true,
            gpu: Gpu {
                name: "Radeon".into(),
                backend: "Dx12".into(),
                driver: "26.1".into(),
            },
        };
        std::fs::write(dir.path().join(MARKER), note.text()).unwrap();
        std::fs::write(dir.path().join(LAST_EXIT), "exit=0xC0000005\n").unwrap();
        prepare(dir.path(), consent);
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert_eq!(
            bodies[0]["message"],
            "ran about 754 s, in a world, exit 0xC0000005"
        );
        assert_eq!(bodies[0]["gpu"]["name"], "Radeon");
        assert_eq!(bodies[0]["version"], "0.1.0+0123456789ab");
        assert!(!dir.path().join(LAST_EXIT).exists());
        let fresh = Note::parse(&std::fs::read_to_string(dir.path().join(MARKER)).unwrap());
        assert!(fresh.is_some_and(|note| !note.in_game));
    }

    #[test]
    fn a_run_stopped_from_the_launcher_is_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        std::fs::write(dir.path().join(MARKER), "started=5\n").unwrap();
        std::fs::write(dir.path().join(LAST_EXIT), "exit=stopped\n").unwrap();
        prepare(dir.path(), consent);
        assert!(queued_bodies(dir.path()).is_empty());
    }

    #[test]
    fn a_run_without_crash_reports_leaves_nothing_to_report_later() {
        let dir = tempfile::tempdir().unwrap();
        let off = Consent {
            analytics: false,
            crash_reports: false,
            daily_count: false,
        };
        let on = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), off);
        assert!(!dir.path().join(MARKER).exists());
        std::fs::write(dir.path().join(LAST_EXIT), "exit=signal 9\n").unwrap();
        prepare(dir.path(), on);
        assert!(queued_bodies(dir.path()).is_empty());
    }

    #[test]
    fn only_plain_exit_notes_are_passed_on() {
        assert_eq!(parse_exit("exit=signal 9\n").as_deref(), Some("signal 9"));
        assert_eq!(
            parse_exit("exit=-1073741819").as_deref(),
            Some("-1073741819")
        );
        assert_eq!(parse_exit("exit=/home/someone/x"), None);
        assert_eq!(parse_exit(&format!("exit={}", "9".repeat(40))), None);
        assert_eq!(parse_exit("nothing"), None);
    }

    #[test]
    fn crash_text_loses_the_home_folder_and_user_name() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.len() <= 3 {
            return;
        }
        let text = anonymize(&format!(
            "cannot open {home}/.minecraft access_token=abcdef0123456789"
        ));
        assert!(!text.contains(&home), "{text}");
        assert!(text.contains("~/.minecraft"), "{text}");
        assert!(!text.contains("abcdef0123456789"), "{text}");
    }

    #[test]
    fn sent_files_leave_the_outbox_and_refused_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        queue_at(dir.path(), "crash", &serde_json::json!({"v": 1}));
        queue_at(dir.path(), "session", &serde_json::json!({"v": 1}));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for status in ["201 Created", "400 Bad Request"] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                paths.push(line.split_whitespace().nth(1).unwrap().to_owned());
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
            paths
        });
        let sent = send_outbox(dir.path(), &format!("http://127.0.0.1:{port}"));
        assert_eq!(sent, 1);
        let mut paths = server.join().unwrap();
        paths.sort();
        assert_eq!(paths, ["/v1/crash", "/v1/session"]);
        assert!(entries(dir.path()).is_empty());
    }

    #[test]
    fn utc_days_are_civil_dates() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(951_782_400), "2000-02-29");
        assert_eq!(utc_day(1_796_083_199), "2026-11-30");
        assert_eq!(utc_day(1_796_083_200), "2026-12-01");
    }

    #[test]
    fn the_daily_count_goes_once_a_day_with_the_last_days_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join(OUTBOX);
        let read = |path: &PathBuf| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };

        count_day(dir.path(), "2026-11-30");
        count_day(dir.path(), "2026-11-30");
        let queued = entries(&outbox);
        assert_eq!(queued.len(), 1);
        let first = read(&queued[0]);
        assert_eq!(first["day"], "2026-11-30");
        assert!(first["played"].is_null());
        assert!(first.get("install").is_none());

        add_played(dir.path(), "2026-11-30", 1500);
        add_played(dir.path(), "2026-11-30", 1320);
        std::fs::remove_file(&queued[0]).unwrap();
        count_day(dir.path(), "2026-12-01");
        let queued = entries(&outbox);
        assert_eq!(queued.len(), 1);
        let second = read(&queued[0]);
        assert_eq!(second["day"], "2026-12-01");
        assert_eq!(
            second["played"],
            serde_json::json!({"day": "2026-11-30", "minutes": 47})
        );

        // Under a minute in a world is not reported.
        std::fs::remove_file(&queued[0]).unwrap();
        add_played(dir.path(), "2026-12-01", 59);
        count_day(dir.path(), "2026-12-02");
        assert!(read(&entries(&outbox)[0])["played"].is_null());
    }

    #[test]
    fn the_online_message_holds_only_a_random_id_and_the_world_flag() {
        let a = random_hex().unwrap();
        let b = random_hex().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        let body: serde_json::Value = serde_json::from_slice(&online_body(&a, true)).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"v": 1, "session": a, "in_game": true})
        );
    }

    #[test]
    fn turning_the_daily_count_off_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let on = Consent {
            analytics: false,
            crash_reports: false,
            daily_count: true,
        };
        prepare(dir.path(), on);
        assert!(dir.path().join(DAILY).exists());
        assert_eq!(entries(&dir.path().join(OUTBOX)).len(), 1);
        prepare(
            dir.path(),
            Consent {
                daily_count: false,
                ..on
            },
        );
        assert!(!dir.path().join(DAILY).exists());
        assert!(entries(&dir.path().join(OUTBOX)).is_empty());
    }
}
