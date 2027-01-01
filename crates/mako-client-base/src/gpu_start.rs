//! Opening the graphics without letting a driver that never answers leave the player stuck. The work runs on a
//! thread of its own while the window keeps answering; an attempt that takes too long is given up and the next
//! graphics API is tried. A file remembers what did not answer, also across a game the player had to close.

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use mako_render::{OpenedGpu, PendingGpu, RenderError, SurfaceSettings};
use wgpu::{Backends, PowerPreference};
use winit::event::WindowEvent;
use winit::window::Window;

/// How long one graphics API may take to start. A first start after a driver update compiles for seconds.
const LIMIT: Duration = Duration::from_secs(15);
/// A player who closes the game sooner than this did not give up on it.
const PATIENCE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(1);
const FILE: &str = "graphics-start";
const ALERT_TITLE: &str = "Mako Client";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Windows,
    Linux,
    Mac,
}

impl System {
    pub const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Mac
    } else {
        Self::Linux
    };
}

/// One way to open the graphics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub backends: Backends,
    /// Asks for the integrated graphics of a computer that has two.
    pub low_power: bool,
}

impl Attempt {
    pub const fn new(backends: Backends) -> Self {
        Self {
            backends,
            low_power: false,
        }
    }

    const fn integrated(backends: Backends) -> Self {
        Self {
            backends,
            low_power: true,
        }
    }

    fn single(self) -> bool {
        self.key() != "any"
    }

    fn key(self) -> &'static str {
        match self.backends {
            b if b == Backends::DX12 => "dx12",
            b if b == Backends::VULKAN => "vulkan",
            b if b == Backends::GL => "gl",
            b if b == Backends::METAL => "metal",
            _ => "any",
        }
    }

    fn id(self) -> String {
        let power = if self.low_power { "-low" } else { "" };
        format!("{}{power}", self.key())
    }

    fn name(self) -> String {
        let api = match self.key() {
            "dx12" => "DirectX 12",
            "vulkan" => "Vulkan",
            "gl" => "OpenGL",
            "metal" => "Metal",
            _ => "the automatic choice",
        };
        if self.low_power {
            format!("{api} on the integrated graphics")
        } else {
            api.to_owned()
        }
    }

    const fn power(self) -> PowerPreference {
        if self.low_power {
            PowerPreference::LowPower
        } else {
            PowerPreference::HighPerformance
        }
    }
}

/// What is left to try once something did not answer. The integrated graphics comes last: it is what helps when
/// the driver of the other card is the broken one.
fn fallbacks(system: System) -> Vec<Attempt> {
    match system {
        System::Windows => vec![
            Attempt::new(Backends::DX12),
            Attempt::new(Backends::VULKAN),
            Attempt::new(Backends::GL),
            Attempt::integrated(Backends::DX12),
            Attempt::integrated(Backends::VULKAN),
        ],
        System::Linux => vec![
            Attempt::new(Backends::VULKAN),
            Attempt::new(Backends::GL),
            Attempt::integrated(Backends::VULKAN),
        ],
        System::Mac => Vec::new(),
    }
}

fn unique(attempts: impl IntoIterator<Item = Attempt>) -> Vec<Attempt> {
    let mut kept = Vec::new();
    for attempt in attempts {
        if !kept.contains(&attempt) {
            kept.push(attempt);
        }
    }
    kept
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stuck {
    id: String,
    /// The player had chosen it at the time, so choosing it does not try it again.
    chosen: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Memory {
    trying: Option<Stuck>,
    stuck: Vec<Stuck>,
    worked: Option<String>,
}

impl Memory {
    fn parse(text: &str, version: &str) -> Self {
        let mut memory = Self::default();
        let mut lines = text.lines().filter_map(|line| line.split_once('='));
        if lines.next() != Some(("version", version)) {
            return memory;
        }
        let stuck = |value: &str| {
            let (id, chosen) = value.split_once(':')?;
            Some(Stuck {
                id: id.to_owned(),
                chosen: chosen == "1",
            })
        };
        for (key, value) in lines.take(32) {
            match key {
                "trying" => memory.trying = stuck(value),
                "stuck" => memory.stuck.extend(stuck(value)),
                "worked" => memory.worked = Some(value.to_owned()),
                _ => {}
            }
        }
        memory
    }

    fn text(&self, version: &str) -> String {
        let mut text = format!("version={version}\n");
        let line =
            |key: &str, stuck: &Stuck| format!("{key}={}:{}\n", stuck.id, u8::from(stuck.chosen));
        if let Some(trying) = &self.trying {
            text.push_str(&line("trying", trying));
        }
        for stuck in &self.stuck {
            text.push_str(&line("stuck", stuck));
        }
        if let Some(worked) = &self.worked {
            text.push_str(&format!("worked={worked}\n"));
        }
        text
    }

    fn stick(&mut self, stuck: Stuck) {
        self.stuck.retain(|old| old.id != stuck.id);
        if self.worked.as_ref() == Some(&stuck.id) {
            self.worked = None;
        }
        self.stuck.push(stuck);
    }

    /// The order to try in: the player's choice, then what worked, and last what did not answer.
    fn order(
        &self,
        attempts: Vec<Attempt>,
        chosen: Option<Attempt>,
        system: System,
    ) -> Vec<Attempt> {
        let singles = fallbacks(system);
        if self.stuck.is_empty() || singles.is_empty() {
            return attempts;
        }
        let mut order = unique(
            attempts
                .into_iter()
                .filter(|attempt| attempt.single())
                .chain(singles),
        );
        order.sort_by_key(|&attempt| {
            let id = attempt.id();
            let chosen = chosen == Some(attempt);
            let demoted = self
                .stuck
                .iter()
                .any(|stuck| stuck.id == id && (!chosen || stuck.chosen));
            if demoted {
                3
            } else if chosen {
                0
            } else if self.worked.as_ref() == Some(&id) {
                1
            } else {
                2
            }
        });
        order
    }
}

struct Journal {
    file: Option<PathBuf>,
    version: &'static str,
    memory: Memory,
}

impl Journal {
    fn open(dir: Option<&Path>, version: &'static str) -> Self {
        let file = dir.map(|dir| dir.join(FILE));
        let mut memory = file
            .as_ref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| Memory::parse(&text, version))
            .unwrap_or_default();
        // Still there: the game ended, or was ended, while it was starting this one.
        if let Some(trying) = memory.trying.take() {
            log::warn!("the last start did not get past {}", trying.id);
            memory.stick(trying);
        }
        Self {
            file,
            version,
            memory,
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        let written = if self.memory == Memory::default() {
            match std::fs::remove_file(file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            file.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(file, self.memory.text(self.version)))
        };
        if let Err(error) = written {
            log::warn!("cannot remember how the graphics started: {error}");
        }
    }

    fn begin(&mut self, attempt: Attempt, chosen: bool) {
        self.memory.trying = Some(Stuck {
            id: attempt.id(),
            chosen,
        });
        self.save();
    }

    fn stuck(&mut self) {
        if let Some(trying) = self.memory.trying.take() {
            self.memory.stick(trying);
            self.save();
        }
    }

    /// The attempt ended in a way that says nothing about it hanging.
    fn forget(&mut self) {
        if self.memory.trying.take().is_some() {
            self.save();
        }
    }

    fn worked(&mut self) {
        let Some(trying) = self.memory.trying.take() else {
            return;
        };
        if !self.memory.stuck.is_empty() {
            self.memory.stuck.retain(|stuck| stuck.id != trying.id);
            self.memory.worked = Some(trying.id);
        }
        self.save();
    }
}

/// An attempt in progress.
trait Open {
    type Context;
    type Gpu;
    fn poll(&mut self, context: &Self::Context) -> Option<Result<Self::Gpu, RenderError>>;
}

struct Running<O> {
    attempt: Attempt,
    opening: O,
    since: Option<Instant>,
    without_window: bool,
}

/// Why no graphics API started.
#[derive(Debug)]
pub struct Failure {
    /// Each attempt, and whether it never answered.
    tried: Vec<(Attempt, bool)>,
    last_error: Option<RenderError>,
}

impl Failure {
    fn message(&self) -> String {
        let mut tried: Vec<String> = Vec::new();
        for &(attempt, hung) in &self.tried {
            let how = if hung { "did not answer" } else { "failed" };
            let line = format!("- {}: {how}", attempt.name());
            if !tried.contains(&line) {
                tried.push(line);
            }
        }
        format!(
            "Mako could not start the graphics on this computer.\n\n{}\n\nWhat to try:\n1. Restart the computer.\n2. Update the graphics driver.\n3. Close screen recorders and overlays.\n4. In Mako Launcher, choose another Graphics API.",
            tried.join("\n")
        )
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tried: Vec<_> = self.tried.iter().map(|(a, _)| a.name()).collect();
        write!(f, "no graphics API started (tried {})", tried.join(", "))?;
        match &self.last_error {
            Some(error) => write!(f, ": {error}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Failure {}

enum Step<G> {
    Pending,
    Opened(Box<G>),
    Failed(Failure),
}

struct Fallback<O> {
    queue: VecDeque<Attempt>,
    tried: Vec<(Attempt, bool)>,
    running: Option<Running<O>>,
    chosen: Option<Attempt>,
    /// The player named the only graphics API to use.
    forced: bool,
    system: System,
    journal: Journal,
    last_error: Option<RenderError>,
}

impl<O: Open> Fallback<O> {
    fn new(
        candidates: &[Backends],
        chosen: Option<Backends>,
        forced: bool,
        system: System,
        journal: Journal,
    ) -> Self {
        let chosen = chosen.map(Attempt::new);
        let attempts: Vec<_> = candidates.iter().copied().map(Attempt::new).collect();
        let order = if forced {
            attempts
        } else {
            journal.memory.order(attempts, chosen, system)
        };
        Self {
            queue: order.into(),
            tried: Vec::new(),
            running: None,
            chosen,
            forced,
            system,
            journal,
            last_error: None,
        }
    }

    /// Starts the first attempt before there is a window, where `open` can.
    fn head_start(&mut self, open: impl FnOnce(Attempt) -> Option<O>) {
        let Some(&attempt) = self.queue.front() else {
            return;
        };
        self.journal.begin(attempt, self.chosen == Some(attempt));
        if let Some(opening) = open(attempt) {
            self.queue.pop_front();
            self.running = Some(Running {
                attempt,
                opening,
                since: None,
                without_window: true,
            });
        }
    }

    /// `open` is told whether something already did not answer, to log more about the computer.
    fn poll(
        &mut self,
        now: Instant,
        limit: Duration,
        context: &O::Context,
        open: &mut impl FnMut(Attempt, bool) -> Option<O>,
    ) -> Step<O::Gpu> {
        loop {
            let running = match &mut self.running {
                Some(running) => running,
                None => {
                    let Some(attempt) = self.queue.pop_front() else {
                        return Step::Failed(Failure {
                            tried: std::mem::take(&mut self.tried),
                            last_error: self.last_error.take(),
                        });
                    };
                    self.journal.begin(attempt, self.chosen == Some(attempt));
                    let hung = self.tried.iter().any(|&(_, hung)| hung);
                    let Some(opening) = open(attempt, hung) else {
                        self.tried.push((attempt, false));
                        self.journal.forget();
                        continue;
                    };
                    self.running.insert(Running {
                        attempt,
                        opening,
                        since: None,
                        without_window: false,
                    })
                }
            };
            let since = *running.since.get_or_insert(now);
            let (attempt, without_window) = (running.attempt, running.without_window);
            match running.opening.poll(context) {
                Some(Ok(gpu)) => {
                    self.running = None;
                    return Step::Opened(Box::new(gpu));
                }
                Some(Err(error)) => {
                    log::warn!("cannot start {}: {error}", attempt.name());
                    // Without a window it may just not have known which card the window needs.
                    if without_window && !matches!(error, RenderError::Adapter(_)) {
                        self.queue.push_front(attempt);
                    }
                    self.tried.push((attempt, false));
                    self.last_error = Some(error);
                    self.running = None;
                    self.journal.forget();
                }
                None if now.duration_since(since) >= limit => {
                    log::error!(
                        "{} did not answer within {} s, giving it up",
                        attempt.name(),
                        limit.as_secs()
                    );
                    self.tried.push((attempt, true));
                    self.running = None;
                    self.journal.stuck();
                    if !self.forced {
                        self.drop_what_hangs();
                    }
                }
                None => return Step::Pending,
            }
        }
    }

    /// "Every API" would ask the one that hangs again, so from here on each is asked by itself.
    fn drop_what_hangs(&mut self) {
        let singles = self
            .queue
            .iter()
            .copied()
            .filter(|attempt| attempt.single())
            .chain(fallbacks(self.system));
        self.queue = unique(singles)
            .into_iter()
            .filter(|attempt| !self.tried.iter().any(|(tried, _)| tried == attempt))
            .collect();
    }

    fn current(&self) -> Option<Attempt> {
        self.running.as_ref().map(|running| running.attempt)
    }

    /// The player closes the game while it is still starting.
    fn quit(&mut self, now: Instant) {
        let since = self.running.as_ref().and_then(|running| running.since);
        if since.is_none_or(|since| now.duration_since(since) < PATIENCE) {
            self.journal.forget();
        }
    }
}

/// How this run of the game opens its graphics.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    /// In the order to try them.
    pub candidates: Vec<Backends>,
    /// The graphics API the player chose, which still falls back.
    pub chosen: Option<Backends>,
    /// The player allowed no other one.
    pub forced: bool,
    /// Where to remember what did not answer. `None` for measured and test runs.
    pub dir: Option<PathBuf>,
    pub version: &'static str,
    /// A player is there to read a message box.
    pub interactive: bool,
}

static CHOICE: OnceLock<Choice> = OnceLock::new();

pub fn configure(choice: Choice) {
    let _ = CHOICE.set(choice);
}

fn choice() -> Choice {
    CHOICE.get().cloned().unwrap_or_default()
}

/// The backends of the command line, or the automatic ones where none were configured.
pub fn candidates() -> Vec<Backends> {
    CHOICE
        .get()
        .map_or_else(mako_render::backend_candidates, |choice| {
            choice.candidates.clone()
        })
}

struct Surfacing {
    window: Arc<Window>,
    settings: SurfaceSettings,
}

impl Open for PendingGpu {
    type Context = Surfacing;
    type Gpu = OpenedGpu;

    fn poll(&mut self, context: &Surfacing) -> Option<Result<OpenedGpu, RenderError>> {
        let had_surface = self.has_surface();
        let result = PendingGpu::poll(self, context.window.clone(), context.settings);
        if !had_surface && self.has_surface() {
            crate::startup::mark("graphics instance and surface created");
        }
        result
    }
}

fn start(descriptor: wgpu::InstanceDescriptor, attempt: Attempt, list: bool) -> Option<PendingGpu> {
    let descriptor = wgpu::InstanceDescriptor {
        backends: attempt.backends,
        flags: mako_render::instance_flags(),
        ..descriptor
    }
    .with_env();
    PendingGpu::start(descriptor, attempt.power(), list)
        .map_err(|error| log::warn!("cannot start the graphics thread: {error}"))
        .ok()
}

/// The graphics before the window is there.
pub struct GraphicsStart(Fallback<PendingGpu>);

impl GraphicsStart {
    pub fn new(candidates: &[Backends]) -> Self {
        let choice = choice();
        Self(Fallback::new(
            candidates,
            choice.chosen,
            choice.forced,
            System::CURRENT,
            Journal::open(choice.dir.as_deref(), choice.version),
        ))
    }

    /// Begins with the first graphics API while the game loads, where it needs no window.
    pub fn early(candidates: &[Backends]) -> Self {
        let mut this = Self::new(candidates);
        this.0.head_start(|attempt| {
            PendingGpu::opens_without_window(attempt.backends)
                .then(|| {
                    start(
                        wgpu::InstanceDescriptor::new_without_display_handle(),
                        attempt,
                        false,
                    )
                })
                .flatten()
        });
        this
    }
}

/// The journal of the graphics that opened, until their first frame shows they work.
static UNPROVEN: Mutex<Option<Journal>> = Mutex::new(None);
static ANY_UNPROVEN: AtomicBool = AtomicBool::new(false);

fn take_unproven() -> Option<Journal> {
    if !ANY_UNPROVEN.swap(false, Ordering::AcqRel) {
        return None;
    }
    UNPROVEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// A frame is on screen: what drew it works.
pub fn first_frame() {
    if let Some(mut journal) = take_unproven() {
        journal.worked();
    }
}

/// The game ends on its own terms before it drew anything.
pub fn clean_exit() {
    if let Some(mut journal) = take_unproven() {
        journal.forget();
    }
}

/// What the title screen says when the graphics API the player chose is not the one that opened.
fn skipped_choice(
    chosen: Option<Backends>,
    used: wgpu::Backend,
) -> Option<&'static [&'static str]> {
    macro_rules! notice {
        ($api:literal) => {
            &[
                "Graphics API not used",
                concat!($api, " did not start here,"),
                "so Mako uses another one.",
                "Set Graphics API to Automatic",
                "in the launcher.",
            ]
        };
    }
    let chosen = chosen.filter(|chosen| !chosen.contains(Backends::from(used)))?;
    Some(match Attempt::new(chosen).key() {
        "dx12" => notice!("DirectX 12"),
        "vulkan" => notice!("Vulkan"),
        "gl" => notice!("OpenGL"),
        _ => return None,
    })
}

/// A window whose graphics are opening.
pub struct WindowOpening {
    window: Arc<Window>,
    title: String,
    start: GraphicsStart,
    vsync: bool,
    low_latency: bool,
    shown: Option<Attempt>,
    held: Vec<WindowEvent>,
    notice: Option<&'static [&'static str]>,
}

impl WindowOpening {
    pub fn new(
        window: Arc<Window>,
        title: String,
        start: GraphicsStart,
        vsync: bool,
        low_latency: bool,
    ) -> Self {
        Self {
            window,
            title,
            start,
            vsync,
            low_latency,
            shown: None,
            held: Vec::new(),
            notice: None,
        }
    }

    /// Call from the event loop until it answers.
    pub fn poll(&mut self) -> Option<Result<OpenedGpu, Failure>> {
        let size = self.window.inner_size();
        let context = Surfacing {
            window: self.window.clone(),
            settings: SurfaceSettings {
                size: (size.width, size.height),
                vsync: self.vsync,
                low_latency: self.low_latency,
                refresh_millihertz: self
                    .window
                    .current_monitor()
                    .or_else(|| self.window.available_monitors().next())
                    .and_then(|monitor| monitor.refresh_rate_millihertz()),
            },
        };
        let window = &self.window;
        let step = self
            .start
            .0
            .poll(Instant::now(), LIMIT, &context, &mut |attempt, list| {
                start(
                    wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone())),
                    attempt,
                    list,
                )
            });
        match step {
            Step::Pending => {
                self.say_what_is_tried();
                None
            }
            Step::Opened(gpu) => {
                if self.start.0.tried.iter().any(|&(_, hung)| hung) {
                    log::warn!(
                        "graphics fell back to {:?} because another did not answer",
                        gpu.adapter_info().backend
                    );
                }
                self.window.set_title(&self.title);
                let chosen = self.start.0.chosen.map(|chosen| chosen.backends);
                self.notice = skipped_choice(chosen, gpu.adapter_info().backend);
                if let Some(notice) = self.notice {
                    log::warn!("{}", notice.join(" "));
                }
                let journal = &mut self.start.0.journal;
                let journal = std::mem::replace(journal, Journal::open(None, ""));
                *UNPROVEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(journal);
                ANY_UNPROVEN.store(true, Ordering::Release);
                Some(Ok(*gpu))
            }
            Step::Failed(failure) => {
                log::error!("{failure}");
                if choice().interactive {
                    self.window.set_visible(false);
                    mako_sysmem::alert::show(ALERT_TITLE, &failure.message());
                }
                Some(Err(failure))
            }
        }
    }

    /// The title bar is all there is to write on before the graphics work.
    fn say_what_is_tried(&mut self) {
        let current = self.start.0.current();
        if self.start.0.tried.is_empty() || current == self.shown {
            return;
        }
        self.shown = current;
        if let Some(attempt) = current {
            self.window.set_title(&format!(
                "{} - starting graphics with {}",
                self.title,
                attempt.name()
            ));
        }
    }

    /// When to call [`Self::poll`] again.
    pub fn next_poll() -> Instant {
        Instant::now() + POLL
    }

    /// Keeps an event for the game. True when the player closes the window.
    pub fn hold(&mut self, event: WindowEvent) -> bool {
        match event {
            WindowEvent::CloseRequested => return true,
            WindowEvent::RedrawRequested => {}
            event => self.held.push(event),
        }
        false
    }

    pub fn quit(mut self) {
        self.start.0.quit(Instant::now());
    }

    pub fn into_window(self) -> Opened {
        Opened {
            window: self.window,
            held: self.held,
            notice: self.notice,
        }
    }
}

/// What is left of a [`WindowOpening`] once it answered.
pub struct Opened {
    pub window: Arc<Window>,
    /// The events of the window that came before there was a game to take them.
    pub held: Vec<WindowEvent>,
    /// Something to tell the player on the title screen.
    pub notice: Option<&'static [&'static str]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[derive(Clone, Copy)]
    enum Driver {
        Works,
        Hangs,
        Fails,
    }

    impl Open for Driver {
        type Context = ();
        type Gpu = ();

        fn poll(&mut self, (): &()) -> Option<Result<(), RenderError>> {
            match self {
                Self::Works => Some(Ok(())),
                Self::Hangs => None,
                Self::Fails => Some(Err(RenderError::UnsupportedSurface)),
            }
        }
    }

    const DX12: Attempt = Attempt::new(Backends::DX12);
    const VULKAN: Attempt = Attempt::new(Backends::VULKAN);
    const GL: Attempt = Attempt::new(Backends::GL);

    fn auto() -> [Backends; 2] {
        [Backends::DX12, Backends::all()]
    }

    fn fallback(
        candidates: &[Backends],
        chosen: Option<Backends>,
        forced: bool,
        system: System,
        dir: Option<&Path>,
    ) -> Fallback<Driver> {
        Fallback::new(candidates, chosen, forced, system, Journal::open(dir, "1"))
    }

    /// Runs on a clock that moves a second per poll and returns what was opened, in order.
    fn run(
        fallback: &mut Fallback<Driver>,
        driver: impl Fn(Attempt) -> Driver,
    ) -> (Vec<Attempt>, Result<(), Failure>) {
        let begun = Instant::now();
        let mut opened = Vec::new();
        for second in 0..200 {
            let step = fallback.poll(begun + SECOND * second, SECOND * 3, &(), &mut |a, _| {
                opened.push(a);
                Some(driver(a))
            });
            match step {
                Step::Pending => {}
                Step::Opened(_) => return (opened, Ok(())),
                Step::Failed(failure) => return (opened, Err(failure)),
            }
        }
        panic!("the fallback never ended");
    }

    #[test]
    fn a_working_start_opens_only_the_first_and_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut start = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
        let (opened, result) = run(&mut start, |_| Driver::Works);
        assert!(result.is_ok());
        assert_eq!(opened, [DX12]);
        start.journal.worked();
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn a_hang_goes_on_to_the_next_and_the_next_start_goes_there_straight() {
        let dir = tempfile::tempdir().unwrap();
        let driver = |a: Attempt| {
            if a == DX12 {
                Driver::Hangs
            } else {
                Driver::Works
            }
        };
        let mut start = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
        let (opened, result) = run(&mut start, driver);
        assert!(result.is_ok());
        assert_eq!(opened, [DX12, VULKAN]);
        start.journal.worked();

        let mut next = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
        assert_eq!(run(&mut next, driver).0, [VULKAN]);
    }

    #[test]
    fn a_game_closed_while_it_started_moves_on_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut start = fallback(
            &[Backends::all()],
            None,
            false,
            System::Linux,
            Some(dir.path()),
        );
        let step = start.poll(Instant::now(), LIMIT, &(), &mut |_, _| Some(Driver::Hangs));
        assert!(matches!(step, Step::Pending));
        drop(start);

        let mut next = fallback(
            &[Backends::all()],
            None,
            false,
            System::Linux,
            Some(dir.path()),
        );
        assert_eq!(run(&mut next, |_| Driver::Works).0, [VULKAN]);
    }

    #[test]
    fn closing_early_is_not_held_against_the_graphics_but_closing_a_hung_game_is() {
        for (waited, expected) in [(SECOND, DX12), (PATIENCE, VULKAN)] {
            let dir = tempfile::tempdir().unwrap();
            let mut start = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
            let begun = Instant::now();
            start.poll(begun, LIMIT, &(), &mut |_, _| Some(Driver::Hangs));
            start.quit(begun + waited);
            drop(start);
            let mut next = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
            assert_eq!(run(&mut next, |_| Driver::Works).0, [expected]);
        }
    }

    #[test]
    fn when_nothing_answers_each_is_tried_once_and_the_player_is_told() {
        let mut start = fallback(&auto(), None, false, System::Windows, None);
        let (opened, result) = run(&mut start, |_| Driver::Hangs);
        assert_eq!(opened, fallbacks(System::Windows));
        let message = result.unwrap_err().message();
        assert!(
            message.contains("- DirectX 12: did not answer"),
            "{message}"
        );
        assert!(message.contains("- Vulkan on the integrated graphics: did not answer"));
        assert!(message.contains("choose another Graphics API"));
    }

    #[test]
    fn errors_alone_keep_the_order_and_are_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let mut start = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
        let (opened, result) = run(&mut start, |_| Driver::Fails);
        assert!(result.is_err());
        assert_eq!(opened, [DX12, Attempt::new(Backends::all())]);
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn a_forced_api_has_no_fallback() {
        let mut start = fallback(&[Backends::VULKAN], None, true, System::Windows, None);
        let (opened, result) = run(&mut start, |_| Driver::Hangs);
        assert_eq!(opened, [VULKAN]);
        assert!(result.is_err());
    }

    #[test]
    fn a_choice_is_tried_first_once_after_it_hung_on_automatic() {
        let dir = tempfile::tempdir().unwrap();
        let hangs = |a: Attempt| {
            if a == DX12 {
                Driver::Hangs
            } else {
                Driver::Works
            }
        };
        let mut start = fallback(&auto(), None, false, System::Windows, Some(dir.path()));
        assert!(run(&mut start, hangs).1.is_ok());
        start.journal.worked();

        let chosen = [Backends::DX12, Backends::all()];
        let mut asked = fallback(
            &chosen,
            Some(Backends::DX12),
            false,
            System::Windows,
            Some(dir.path()),
        );
        assert_eq!(run(&mut asked, hangs).0, [DX12, VULKAN]);
        asked.journal.worked();

        let mut again = fallback(
            &chosen,
            Some(Backends::DX12),
            false,
            System::Windows,
            Some(dir.path()),
        );
        assert_eq!(run(&mut again, hangs).0, [VULKAN]);
    }

    #[test]
    fn a_head_start_that_fails_without_a_window_is_tried_again_with_one() {
        let mut start = fallback(&auto(), None, false, System::Windows, None);
        start.head_start(|_| Some(Driver::Fails));
        assert_eq!(run(&mut start, |_| Driver::Works).0, [DX12]);
    }

    #[test]
    fn a_head_start_that_found_no_adapter_is_not_asked_again() {
        struct NoAdapter;
        impl Open for NoAdapter {
            type Context = ();
            type Gpu = ();

            fn poll(&mut self, (): &()) -> Option<Result<(), RenderError>> {
                let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                    backends: Backends::empty(),
                    ..wgpu::InstanceDescriptor::new_without_display_handle()
                });
                let missing = pollster::block_on(instance.request_adapter(&Default::default()))
                    .map(drop)
                    .map_err(RenderError::Adapter);
                Some(missing)
            }
        }
        let mut start: Fallback<NoAdapter> = Fallback::new(
            &auto(),
            None,
            false,
            System::Windows,
            Journal::open(None, "1"),
        );
        start.head_start(|_| Some(NoAdapter));
        let mut asked = Vec::new();
        let step = start.poll(Instant::now(), LIMIT, &(), &mut |attempt, _| {
            asked.push(attempt);
            Some(NoAdapter)
        });
        assert!(matches!(step, Step::Failed(_)));
        assert_eq!(asked, [Attempt::new(Backends::all())]);
    }

    #[test]
    fn the_player_is_told_when_their_choice_did_not_open() {
        use wgpu::Backend;

        let notice = skipped_choice(Some(Backends::VULKAN), Backend::Dx12);
        assert!(notice.is_some_and(|lines| lines[1].starts_with("Vulkan")));
        assert_eq!(
            skipped_choice(Some(Backends::VULKAN), Backend::Vulkan),
            None
        );
        assert_eq!(skipped_choice(None, Backend::Dx12), None);
    }

    #[test]
    fn an_update_forgets_what_hung() {
        let mut memory = Memory::default();
        memory.stick(Stuck {
            id: GL.id(),
            chosen: false,
        });
        assert_eq!(Memory::parse(&memory.text("1"), "1"), memory);
        assert_eq!(Memory::parse(&memory.text("1"), "2"), Memory::default());
    }
}
