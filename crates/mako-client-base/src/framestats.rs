use std::fmt::{self, Write as _};
use std::mem::{Discriminant, discriminant};
use std::time::{Duration, Instant};

use mako_protocol::client::ServerEvent;
use mako_render::GpuTimings;
use mako_world::{BlockState, Entity, EntityKind, FixedPos, SectionPos, World};
use rustc_hash::FxHashMap;

pub const PHASES: [&str; 13] = [
    "game tick",
    "build: hud",
    "build: ui",
    "build: mesh",
    "acquire",
    "uploads",
    "build: draw",
    "submit",
    "present",
    "gpu wait",
    "title",
    "input",
    "finish",
];

pub const LOOP_GAP: usize = 11;

pub const RECORD_PHASES: [&str; 4] = ["network", "build: entities", "build: labels", "events"];
pub const NETWORK: usize = PHASES.len();
pub const ENTITIES: usize = NETWORK + 1;
pub const LABELS: usize = ENTITIES + 1;
pub const EVENTS: usize = LABELS + 1;
pub const RECORD_STAGES: usize = PHASES.len() + RECORD_PHASES.len();

const SLOW_INPUT_MS: f32 = 1.0;
const PACKET_TYPES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlowInput {
    pub event: &'static str,
    pub screen: &'static str,
    pub ms: f32,
}

impl SlowInput {
    pub fn slower(kept: Option<Self>, next: Self) -> Option<Self> {
        let beats = next.ms >= SLOW_INPUT_MS && kept.is_none_or(|kept| next.ms > kept.ms);
        if beats { Some(next) } else { kept }
    }
}

#[derive(Debug, Default)]
pub struct StageRecord(Option<[Duration; RECORD_STAGES]>);

impl StageRecord {
    pub fn set_on(&mut self, on: bool) {
        if on != self.on() {
            self.0 = on.then(Default::default);
        }
    }

    pub fn on(&self) -> bool {
        self.0.is_some()
    }

    pub fn add(&mut self, stage: usize, spent: Duration) {
        if let Some(slot) = self.0.as_mut().and_then(|stages| stages.get_mut(stage)) {
            *slot += spent;
        }
    }

    pub fn take(&mut self) -> Option<[Duration; RECORD_STAGES]> {
        self.0.as_mut().map(std::mem::take)
    }
}

#[derive(Default)]
struct NameWriter {
    name: String,
}

impl fmt::Write for NameWriter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            if !(c.is_ascii_alphanumeric() || c == '_') || self.name.len() >= 48 {
                return Err(fmt::Error);
            }
            self.name.push(c);
        }
        Ok(())
    }
}

/// Counts the packets of one game by their kind, for the performance recording.
pub struct PacketCounter<E = ServerEvent> {
    enabled: bool,
    arrived: bool,
    index: FxHashMap<Discriminant<E>, usize>,
    names: Vec<String>,
    counts: Vec<u32>,
}

impl<E> Default for PacketCounter<E> {
    fn default() -> Self {
        Self {
            enabled: false,
            arrived: false,
            index: FxHashMap::with_capacity_and_hasher(PACKET_TYPES, Default::default()),
            names: Vec::with_capacity(PACKET_TYPES),
            counts: Vec::with_capacity(PACKET_TYPES),
        }
    }
}

impl<E: fmt::Debug> PacketCounter<E> {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Whether a packet came in since the last call, recorder on or off.
    pub fn take_arrived(&mut self) -> bool {
        std::mem::take(&mut self.arrived)
    }

    pub fn count(&mut self, event: &E) {
        self.arrived = true;
        if !self.enabled {
            return;
        }
        let key = discriminant(event);
        let slot = match self.index.get(&key) {
            Some(&slot) => slot,
            None => self.add(key, event),
        };
        if let Some(count) = self.counts.get_mut(slot) {
            *count = count.saturating_add(1);
        }
    }

    fn add(&mut self, key: Discriminant<E>, event: &E) -> usize {
        let mut writer = NameWriter::default();
        let _ = write!(writer, "{event:?}");
        let slot = self.names.len();
        self.names.push(writer.name);
        self.counts.push(0);
        self.index.insert(key, slot);
        slot
    }

    /// A packet that reaches the game in another shape than an event.
    pub fn count_named(&mut self, name: &str) {
        self.arrived = true;
        if !self.enabled {
            return;
        }
        let slot = match self.names.iter().position(|known| known == name) {
            Some(slot) => slot,
            None => {
                self.names.push(name.to_owned());
                self.counts.push(0);
                self.names.len() - 1
            }
        };
        if let Some(count) = self.counts.get_mut(slot) {
            *count = count.saturating_add(1);
        }
    }
}

pub trait CountedPackets {
    /// Adds what was counted since the last call to `totals` and returns how much that was.
    fn drain_into(&mut self, totals: &mut FxHashMap<String, u32>) -> u32;
}

impl<E> CountedPackets for PacketCounter<E> {
    fn drain_into(&mut self, totals: &mut FxHashMap<String, u32>) -> u32 {
        let mut all = 0u32;
        for (name, count) in self.names.iter().zip(self.counts.iter_mut()) {
            if *count == 0 {
                continue;
            }
            all = all.saturating_add(*count);
            match totals.get_mut(name.as_str()) {
                Some(total) => *total = total.saturating_add(*count),
                None => {
                    totals.insert(name.clone(), *count);
                }
            }
            *count = 0;
        }
        all
    }
}

/// Times the stages of one frame. Without a start it never reads the clock,
/// so a game that is not measured pays nothing for it.
pub struct Lap(Option<Instant>);

impl Lap {
    pub fn start(on: bool) -> Self {
        Self(on.then(Instant::now))
    }

    /// The time since the last lap (or the start), and a new lap begins.
    pub fn lap(&mut self) -> Duration {
        match &mut self.0 {
            Some(last) => {
                let now = Instant::now();
                let spent = now.saturating_duration_since(*last);
                *last = now;
                spent
            }
            None => Duration::ZERO,
        }
    }
}

const DEFAULT_SECONDS: u64 = 15;
const DEFAULT_WARMUP_SECONDS: u64 = 4;
const RESERVED_FRAMES: usize = 1 << 18;
const WORST_FRAMES: usize = 8;
const MOUSE_INTERVAL: Duration = Duration::from_millis(1);
const TICK_INTERVAL: Duration = Duration::from_millis(50);
const MAX_BACKLOG: Duration = Duration::from_millis(100);
pub const MOUSE_COUNTS_PER_EVENT: f64 = 1.0;
const HEAVY_PLAYERS: i32 = 200;
const HEAVY_MOBS: i32 = 100;
const HEAVY_BLOCKS_PER_TICK: i32 = 6;
const HEAVY_MOB_KIND: u8 = 54;
const STONE: BlockState = BlockState::new(1, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Menu,
    Still,
    Turn,
    Heavy,
}

impl Scene {
    fn parse(name: Option<&str>, demo: bool) -> Self {
        match name {
            Some("still") => Self::Still,
            Some("turn") => Self::Turn,
            Some("heavy") => Self::Heavy,
            _ if demo => Self::Still,
            _ => Self::Menu,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Still => "still",
            Self::Turn => "turn",
            Self::Heavy => "heavy",
        }
    }
}

struct Schedule {
    interval: Duration,
    next: Option<Instant>,
}

impl Schedule {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            next: None,
        }
    }

    fn due(&mut self, now: Instant) -> Option<Instant> {
        let next = self.next.get_or_insert(now);
        if now.saturating_duration_since(*next) > MAX_BACKLOG {
            *next = now;
        }
        if *next > now {
            return None;
        }
        let at = *next;
        *next += self.interval;
        Some(at)
    }
}

pub struct FrameStats {
    phases: Vec<Vec<f32>>,
    intervals: Vec<f32>,
    begins: Vec<f32>,
    reported: bool,
    input_delays: Vec<f32>,
    present_intervals: Vec<f32>,
    last_present: Option<Instant>,
    started: Instant,
    last_begin: Option<Instant>,
    last_end: Option<Instant>,
    warmup: Duration,
    run: Duration,
    recording: bool,
    presented_start: Option<u64>,
    presented_end: u64,
    mouse: Schedule,
    ticks: Schedule,
    tick: u64,
    pub scene: Scene,
    pub no_hud: bool,
    pub fullscreen: bool,
    pub window: Option<(u32, u32)>,
    pub fps_limit: Option<u32>,
    world: Option<String>,
    entered: bool,
    pub benchmark: bool,
    summary: Option<Summary>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Summary {
    pub frames: usize,
    pub seconds: f64,
    pub fps: f64,
    pub presented_per_second: f64,
    pub low_1_percent_fps: f64,
    pub low_01_percent_fps: f64,
    pub average_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
    pub histogram: Vec<(String, usize)>,
    pub frames_per_second: Vec<usize>,
    pub gpu: Option<GpuSummary>,
    pub threads: Vec<ThreadSummary>,
    pub phases: Vec<PhaseSummary>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PhaseSummary {
    pub name: &'static str,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p99_ms: f64,
    pub share_percent: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct GpuSummary {
    pub mode: &'static str,
    pub frames: u64,
    pub skipped_frames: u64,
    pub avg_frame_ms: f64,
    pub max_frame_ms: f64,
    pub sections: Vec<GpuSection>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct GpuSection {
    pub name: &'static str,
    pub avg_ms: f64,
    pub max_ms: f64,
    pub share_percent: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ThreadSummary {
    pub name: &'static str,
    pub samples: u64,
    pub moves: u64,
    pub sleeps: u64,
    pub cpus: Vec<(u32, u64)>,
}

fn thread_summaries() -> Vec<ThreadSummary> {
    use mako_sysmem::threads::{FrameThread, usage};
    if let Some(line) = mako_sysmem::cache_groups::report() {
        eprintln!("{line}");
    }
    FrameThread::ALL
        .into_iter()
        .map(|thread| {
            let used = usage(thread);
            let cpus = used
                .cpus
                .iter()
                .map(|&(cpu, count)| format!("{cpu}:{count}"))
                .collect::<Vec<_>>();
            eprintln!(
                "thread {}: cpus {} ({} samples), {} moves, {} sleeps",
                thread.name(),
                cpus.join(" "),
                used.samples,
                used.moves,
                used.sleeps,
            );
            ThreadSummary {
                name: thread.name(),
                samples: used.samples,
                moves: used.moves,
                sleeps: used.sleeps,
                cpus: used.cpus,
            }
        })
        .collect()
}

impl GpuSummary {
    fn from_timings(timings: &GpuTimings) -> Self {
        let total = timings.avg_frame_ms.max(f64::MIN_POSITIVE);
        Self {
            mode: timings.mode.name(),
            frames: timings.frames,
            skipped_frames: timings.skipped_frames,
            avg_frame_ms: timings.avg_frame_ms,
            max_frame_ms: timings.max_frame_ms,
            sections: timings
                .sections
                .iter()
                .map(|s| GpuSection {
                    name: s.name,
                    avg_ms: s.avg_ms,
                    max_ms: s.max_ms,
                    share_percent: s.avg_ms * 100.0 / total,
                })
                .collect(),
        }
    }
}

const HISTOGRAM_MS: [f32; 9] = [0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0];

fn histogram(intervals: &[f32]) -> Vec<(String, usize)> {
    let mut counts = vec![0usize; HISTOGRAM_MS.len() + 1];
    for &ms in intervals {
        let bucket = HISTOGRAM_MS.iter().position(|&edge| ms < edge);
        counts[bucket.unwrap_or(HISTOGRAM_MS.len())] += 1;
    }
    let mut lower = 0.0;
    let mut rows = Vec::with_capacity(counts.len());
    for (index, count) in counts.into_iter().enumerate() {
        let label = match HISTOGRAM_MS.get(index) {
            Some(&upper) => format!("{lower}-{upper} ms"),
            None => format!("{lower} ms and more"),
        };
        if let Some(&upper) = HISTOGRAM_MS.get(index) {
            lower = upper;
        }
        rows.push((label, count));
    }
    rows
}

fn frames_per_second(begins: &[f32], warmup: f32) -> Vec<usize> {
    let mut seconds = Vec::new();
    for &at in begins {
        let second = (at - warmup).max(0.0) as usize;
        if seconds.len() <= second {
            seconds.resize(second + 1, 0);
        }
        seconds[second] += 1;
    }
    seconds
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Demo,
    Benchmark,
    World(String),
}

impl FrameStats {
    pub fn from_env() -> Option<Self> {
        Self::from_vars(|key| std::env::var(key).ok())
    }

    fn from_vars(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        var("MAKO_FRAME_STATS")?;
        let seconds = |key: &str, default: u64| {
            Duration::from_secs(var(key).and_then(|v| v.parse().ok()).unwrap_or(default))
        };
        let flag = |key: &str| var(key).is_some();
        let window = var("MAKO_FRAME_STATS_WINDOW").and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        });
        let world = var("MAKO_FRAME_STATS_WORLD").filter(|folder| !folder.is_empty());
        let scene = Scene::parse(
            var("MAKO_FRAME_STATS_SCENE").as_deref(),
            flag("MAKO_FRAME_STATS_DEMO") || world.is_some(),
        );
        Some(Self {
            phases: PHASES
                .iter()
                .map(|_| Vec::with_capacity(RESERVED_FRAMES))
                .collect(),
            intervals: Vec::with_capacity(RESERVED_FRAMES),
            begins: Vec::with_capacity(RESERVED_FRAMES),
            reported: false,
            input_delays: Vec::with_capacity(RESERVED_FRAMES),
            present_intervals: Vec::with_capacity(RESERVED_FRAMES),
            last_present: None,
            started: Instant::now(),
            last_begin: None,
            last_end: None,
            warmup: seconds("MAKO_FRAME_STATS_WARMUP", DEFAULT_WARMUP_SECONDS),
            run: seconds("MAKO_FRAME_STATS_SECONDS", DEFAULT_SECONDS),
            recording: false,
            presented_start: None,
            presented_end: 0,
            mouse: Schedule::new(MOUSE_INTERVAL),
            ticks: Schedule::new(TICK_INTERVAL),
            tick: 0,
            scene,
            no_hud: flag("MAKO_FRAME_STATS_NOHUD"),
            fullscreen: flag("MAKO_FRAME_STATS_FULLSCREEN"),
            window,
            fps_limit: var("MAKO_FRAME_STATS_FPS_LIMIT").and_then(|v| v.parse().ok()),
            world,
            entered: false,
            benchmark: false,
            summary: None,
        })
    }

    pub fn benchmark(
        warmup: u64,
        seconds: u64,
        window: Option<(u32, u32)>,
        fullscreen: bool,
    ) -> Self {
        let warmup = warmup.to_string();
        let seconds = seconds.to_string();
        let mut stats = Self::from_vars(|key| match key {
            "MAKO_FRAME_STATS" | "MAKO_FRAME_STATS_DEMO" => Some("1".into()),
            "MAKO_FRAME_STATS_WARMUP" => Some(warmup.clone()),
            "MAKO_FRAME_STATS_SECONDS" => Some(seconds.clone()),
            _ => None,
        })
        .unwrap_or_else(|| unreachable!("the frame stats switch is set"));
        stats.window = window;
        stats.fullscreen = fullscreen;
        stats.benchmark = true;
        stats
    }

    /// Starts the clock over: the 1.21.11 game calls this once the world has
    /// loaded, so the warmup does not run out while the server starts.
    pub fn restart(&mut self, now: Instant) {
        self.started = now;
    }

    pub fn summary(&self) -> Option<&Summary> {
        self.summary.as_ref()
    }

    pub fn recording(&self) -> bool {
        self.recording
    }

    pub fn add_gpu(&mut self, timings: &GpuTimings) {
        let Some(summary) = &mut self.summary else {
            return;
        };
        if summary.gpu.is_some() {
            return;
        }
        let gpu = GpuSummary::from_timings(timings);
        if gpu.frames == 0 {
            eprintln!("gpu timing ({}): no frames measured", gpu.mode);
        } else {
            eprintln!(
                "gpu timing ({}): {} frames, avg {:.4} ms, worst {:.4} ms, {} frames not measured",
                gpu.mode, gpu.frames, gpu.avg_frame_ms, gpu.max_frame_ms, gpu.skipped_frames
            );
            eprintln!(
                "{:<16} {:>9} {:>9} {:>7}",
                "gpu section", "mean ms", "max ms", "share"
            );
            for s in &gpu.sections {
                eprintln!(
                    "{:<16} {:>9.4} {:>9.4} {:>6.1}%",
                    s.name, s.avg_ms, s.max_ms, s.share_percent
                );
            }
        }
        summary.gpu = Some(gpu);
    }

    pub fn entry(&mut self) -> Option<Entry> {
        if self.entered || self.scene == Scene::Menu {
            return None;
        }
        self.entered = true;
        if self.benchmark {
            return Some(Entry::Benchmark);
        }
        Some(self.world.clone().map_or(Entry::Demo, Entry::World))
    }

    pub fn next_mouse_event(&mut self, now: Instant) -> Option<Instant> {
        if matches!(self.scene, Scene::Turn | Scene::Heavy) {
            self.mouse.due(now)
        } else {
            None
        }
    }

    pub fn next_heavy_tick(&mut self, now: Instant) -> Option<u64> {
        if self.scene != Scene::Heavy {
            return None;
        }
        self.ticks.due(now)?;
        self.tick += 1;
        Some(self.tick)
    }

    pub fn begin(&mut self, now: Instant) {
        let was_recording = self.recording;
        self.recording = now.duration_since(self.started) >= self.warmup;
        if self.recording && !was_recording {
            mako_sysmem::threads::reset();
        }
        if was_recording {
            if let Some(last) = self.last_begin {
                self.intervals
                    .push(now.saturating_duration_since(last).as_secs_f32() * 1000.0);
                self.begins
                    .push(last.saturating_duration_since(self.started).as_secs_f32());
            }
            if let Some(end) = self.last_end {
                self.phase(LOOP_GAP, now.saturating_duration_since(end));
            }
        }
        self.last_begin = Some(now);
    }

    pub fn phase(&mut self, index: usize, d: Duration) {
        if self.recording {
            self.phases[index].push(d.as_secs_f32() * 1000.0);
        }
    }

    pub fn presented(&mut self, at: Instant, inputs: &[Instant]) {
        if !self.recording {
            self.last_present = None;
            return;
        }
        for input in inputs {
            self.input_delays
                .push(at.saturating_duration_since(*input).as_secs_f32() * 1000.0);
        }
        if let Some(last) = self.last_present.replace(at) {
            self.present_intervals
                .push(at.saturating_duration_since(last).as_secs_f32() * 1000.0);
        }
    }

    pub fn end(&mut self, now: Instant, presented: u64) -> bool {
        self.last_end = Some(now);
        if self.recording {
            self.presented_start.get_or_insert(presented);
            self.presented_end = presented;
        }
        if now.duration_since(self.started) < self.warmup + self.run {
            return false;
        }
        if !std::mem::replace(&mut self.reported, true) {
            self.report();
        }
        true
    }

    fn report(&mut self) {
        let frames = self.intervals.len();
        if frames == 0 {
            eprintln!("frame stats: no frames recorded");
            return;
        }
        let total: f64 = self.intervals.iter().map(|&ms| f64::from(ms)).sum();
        let average = total / frames as f64;
        let stutters = self
            .intervals
            .iter()
            .filter(|&&ms| f64::from(ms) > average * 2.0)
            .count();
        self.report_worst();
        let per_second = frames_per_second(&self.begins, self.warmup.as_secs_f32());
        let buckets = histogram(&self.intervals);
        self.intervals.sort_by(|a, b| b.total_cmp(a));
        let low = |share: usize| {
            let worst = &self.intervals[..frames.div_ceil(share)];
            let sum: f64 = worst.iter().map(|&ms| f64::from(ms)).sum();
            worst.len() as f64 * 1000.0 / sum
        };
        let (low_1, low_01) = (low(100), low(1000));
        let drawn = frames as f64 * 1000.0 / total;
        let presented = self.presented_end - self.presented_start.unwrap_or(self.presented_end);
        let shown = presented as f64 * 1000.0 / total;
        eprintln!(
            "frame stats ({}): {frames} frames in {:.2} s, {drawn:.0} fps (all drawn frames); presented to the screen: {shown:.0} per second",
            self.scene.name(),
            total / 1000.0,
        );
        eprintln!(
            "frame time: avg {average:.4} ms, 1% low {low_1:.0} fps, 0.1% low {low_01:.0} fps, worst frame {:.3} ms, {stutters} frames over 2x the average",
            self.intervals[0],
        );
        self.summary = Some(Summary {
            frames,
            seconds: total / 1000.0,
            fps: drawn,
            presented_per_second: shown,
            low_1_percent_fps: low_1,
            low_01_percent_fps: low_01,
            average_ms: average,
            p99_ms: f64::from(self.intervals[frames / 100]),
            worst_ms: f64::from(self.intervals[0]),
            histogram: buckets,
            frames_per_second: per_second,
            gpu: None,
            threads: thread_summaries(),
            phases: Vec::new(),
        });
        let (shown_p99, shown_worst, shown_over) = self.report_shown();
        self.input_delays.sort_by(f32::total_cmp);
        let (input_avg, input_p99) = if self.input_delays.is_empty() {
            eprintln!("input delay: no input events in this scene");
            (f64::NAN, f64::NAN)
        } else {
            let n = self.input_delays.len();
            let sum: f64 = self.input_delays.iter().map(|&ms| f64::from(ms)).sum();
            let p99 = f64::from(self.input_delays[((n - 1) as f64 * 0.99) as usize]);
            eprintln!(
                "input delay (event to the present call of the first shown frame that uses it): avg {:.3} ms, p99 {p99:.3} ms, worst {:.3} ms, {n} samples",
                sum / n as f64,
                self.input_delays[n - 1],
            );
            (sum / n as f64, p99)
        };
        eprintln!(
            "summary scene={} fps={drawn:.0} presented={shown:.0} low1={low_1:.0} low01={low_01:.0} avg_ms={average:.4} worst_ms={:.3} over2x={stutters} shown_p99_ms={shown_p99:.3} shown_worst_ms={shown_worst:.3} shown_over2x={shown_over} input_avg_ms={input_avg:.3} input_p99_ms={input_p99:.3}",
            self.scene.name(),
            self.intervals[0],
        );
        eprintln!(
            "{:<12} {:>9} {:>9} {:>9} {:>7}  (finish runs on the encode thread, submit and present on the render thread)",
            "stage", "mean ms", "p50 ms", "p99 ms", "share"
        );
        let mut phases = Vec::with_capacity(PHASES.len());
        for (name, samples) in PHASES.iter().zip(&mut self.phases) {
            if samples.is_empty() {
                continue;
            }
            samples.sort_by(f32::total_cmp);
            let at = |q: f64| f64::from(samples[((samples.len() - 1) as f64 * q) as usize]);
            let sum: f64 = samples.iter().map(|&ms| f64::from(ms)).sum();
            let phase = PhaseSummary {
                name,
                mean_ms: sum / samples.len() as f64,
                p50_ms: at(0.5),
                p99_ms: at(0.99),
                share_percent: sum * 100.0 / total,
            };
            eprintln!(
                "{:<12} {:>9.4} {:>9.4} {:>9.4} {:>6.1}%",
                phase.name, phase.mean_ms, phase.p50_ms, phase.p99_ms, phase.share_percent,
            );
            phases.push(phase);
        }
        if let Some(summary) = &mut self.summary {
            summary.phases = phases;
        }
    }
}

impl FrameStats {
    fn report_shown(&mut self) -> (f32, f32, usize) {
        let n = self.present_intervals.len();
        if n == 0 {
            eprintln!("shown frames: none");
            return (f32::NAN, f32::NAN, 0);
        }
        let average = self.present_intervals.iter().sum::<f32>() / n as f32;
        let over = self
            .present_intervals
            .iter()
            .filter(|&&ms| ms > average * 2.0)
            .count();
        self.present_intervals.sort_by(f32::total_cmp);
        let p99 = self.present_intervals[((n - 1) as f64 * 0.99) as usize];
        let worst = self.present_intervals[n - 1];
        eprintln!(
            "shown frames (time between present calls): avg {average:.3} ms, p99 {p99:.3} ms, worst {worst:.3} ms, {over} over 2x the average"
        );
        (p99, worst, over)
    }

    fn report_worst(&self) {
        let mut order: Vec<usize> = (0..self.intervals.len()).collect();
        order.sort_by(|&a, &b| self.intervals[b].total_cmp(&self.intervals[a]));
        for &frame in order.iter().take(WORST_FRAMES) {
            let mut line = format!(
                "worst frame at {:.3} s: {:.3} ms",
                self.begins[frame], self.intervals[frame]
            );
            for (name, samples) in PHASES.iter().zip(&self.phases) {
                let near = samples.iter().skip(frame).take(2).copied();
                let ms = near.fold(0.0, f32::max);
                if ms >= self.intervals[frame] * 0.1 {
                    line.push_str(&format!(", {name} {ms:.3}"));
                }
            }
            eprintln!("{line}");
        }
    }
}

fn heavy_origin(index: i32, columns: i32) -> (i32, i32) {
    (index % columns - columns / 2, 6 + index / columns)
}

pub fn spawn_heavy(world: &mut World) {
    let y = 61 * 32;
    for i in 0..HEAVY_PLAYERS {
        let (x, z) = heavy_origin(i, 20);
        let pos = FixedPos {
            x: x * 48,
            y,
            z: z * 48,
        };
        let kind = EntityKind::Player {
            uuid: i as u128 + 1,
        };
        world.entities.spawn(i + 1, Entity::new(kind, pos, 0, 0));
    }
    for i in 0..HEAVY_MOBS {
        let (x, z) = heavy_origin(i, 10);
        let pos = FixedPos {
            x: x * 64 + 16,
            y,
            z: z * 64 + 16,
        };
        let kind = EntityKind::Mob {
            kind: HEAVY_MOB_KIND,
        };
        world
            .entities
            .spawn(HEAVY_PLAYERS + i + 1, Entity::new(kind, pos, 0, 0));
    }
}

pub fn tick_heavy(world: &mut World, tick: u64, dirty: &mut Vec<SectionPos>) {
    let phase = (tick % 40) as i32;
    let step: i8 = if phase < 20 { 4 } else { -4 };
    for id in 1..=HEAVY_PLAYERS + HEAVY_MOBS {
        let delta = if id % 2 == 0 {
            [step, 0, 0]
        } else {
            [0, 0, step]
        };
        world.entities.move_relative(id, delta, true);
        let yaw = ((tick as i32 * 3 + id * 7) & 0xff) as u8 as i8;
        world.entities.look(id, yaw, 0, true);
        world.entities.head_look(id, yaw);
    }
    let state = if tick.is_multiple_of(2) {
        STONE
    } else {
        BlockState::AIR
    };
    for i in 0..HEAVY_BLOCKS_PER_TICK {
        let (x, y, z) = (-30 + i * 12, 70, 20 + (i % 2) * 14);
        if world.set_block(x, y, z, state).is_some() {
            mako_render::sections_affected_by(x, y, z, dirty);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrival_is_reported_once_with_the_recorder_off() {
        let mut packets: PacketCounter = PacketCounter::default();
        assert!(!packets.take_arrived());
        packets.count(&ServerEvent::Statistics(Vec::new()));
        assert!(packets.names.is_empty());
        assert!(packets.take_arrived());
        assert!(!packets.take_arrived());
    }

    #[test]
    fn packets_counted_by_name_add_up_with_those_counted_by_kind() {
        let mut packets: PacketCounter = PacketCounter::default();
        packets.set_enabled(true);
        packets.count(&ServerEvent::Statistics(Vec::new()));
        packets.count_named("Statistics");
        packets.count_named("Chunk");
        let mut totals = FxHashMap::default();
        assert_eq!(packets.drain_into(&mut totals), 3);
        assert_eq!(totals.get("Statistics"), Some(&2));
        assert_eq!(totals.get("Chunk"), Some(&1));
        assert_eq!(packets.drain_into(&mut totals), 0);
    }

    #[test]
    fn stages_are_kept_only_while_the_recording_is_on() {
        let millisecond = Duration::from_millis(1);
        let mut record = StageRecord::default();
        record.add(NETWORK, millisecond);
        assert_eq!(record.take(), None);
        record.set_on(true);
        record.add(NETWORK, millisecond);
        record.add(NETWORK, millisecond);
        record.add(RECORD_STAGES, millisecond);
        record.set_on(true);
        let taken = record.take().expect("on");
        assert_eq!(taken[NETWORK], millisecond * 2);
        assert_eq!(taken.iter().sum::<Duration>(), millisecond * 2);
        assert_eq!(record.take(), Some(Default::default()));
        record.set_on(false);
        assert!(!record.on());
    }

    fn stats(vars: &[(&str, &str)]) -> Option<FrameStats> {
        FrameStats::from_vars(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn the_scene_is_entered_once_and_a_world_folder_replaces_the_demo() {
        assert!(stats(&[]).is_none());
        let mut menu = stats(&[("MAKO_FRAME_STATS", "1")]).unwrap();
        assert_eq!(menu.entry(), None);
        let mut demo = stats(&[("MAKO_FRAME_STATS", "1"), ("MAKO_FRAME_STATS_DEMO", "1")]).unwrap();
        assert_eq!(demo.entry(), Some(Entry::Demo));
        assert_eq!(demo.entry(), None);
        let mut world = stats(&[
            ("MAKO_FRAME_STATS", "1"),
            ("MAKO_FRAME_STATS_WORLD", "New World"),
        ])
        .unwrap();
        assert_eq!(world.scene, Scene::Still);
        assert_eq!(world.entry(), Some(Entry::World("New World".into())));
        assert_eq!(world.entry(), None);
        let mut empty =
            stats(&[("MAKO_FRAME_STATS", "1"), ("MAKO_FRAME_STATS_WORLD", "")]).unwrap();
        assert_eq!(empty.entry(), None);
    }

    #[test]
    fn a_lap_that_is_off_never_counts_and_one_that_is_on_does() {
        let mut off = Lap::start(false);
        assert_eq!(off.lap(), Duration::ZERO);
        let mut on = Lap::start(true);
        std::thread::sleep(Duration::from_millis(2));
        let first = on.lap();
        assert!(first >= Duration::from_millis(2));
        assert!(on.lap() < first);
    }

    #[test]
    fn a_restart_moves_the_warmup_to_the_new_start() {
        let mut stats =
            stats(&[("MAKO_FRAME_STATS", "1"), ("MAKO_FRAME_STATS_WARMUP", "1")]).unwrap();
        let late = Instant::now() + Duration::from_secs(5);
        stats.begin(late);
        assert!(stats.recording());
        stats.restart(late);
        stats.begin(late + Duration::from_millis(10));
        assert!(!stats.recording());
        stats.begin(late + Duration::from_millis(1100));
        assert!(stats.recording());
    }

    #[test]
    fn the_histogram_puts_each_frame_in_one_bucket() {
        let rows = histogram(&[0.01, 0.07, 0.07, 0.3, 60.0]);
        assert_eq!(rows.len(), HISTOGRAM_MS.len() + 1);
        assert_eq!(rows[0], ("0-0.05 ms".to_string(), 1));
        assert_eq!(rows[1].1, 2);
        assert_eq!(rows[3].1, 1);
        assert_eq!(rows.last().map(|row| row.1), Some(1));
        assert_eq!(rows.iter().map(|row| row.1).sum::<usize>(), 5);
    }

    #[test]
    fn frames_are_counted_per_second_after_the_warmup() {
        assert_eq!(
            frames_per_second(&[4.1, 4.5, 5.2, 6.9, 6.95], 4.0),
            vec![2, 1, 2]
        );
    }

    #[test]
    fn a_benchmark_enters_its_own_world_once() {
        let mut stats = FrameStats::benchmark(10, 60, Some((1280, 720)), false);
        assert!(stats.benchmark);
        assert_eq!(stats.scene, Scene::Still);
        assert_eq!(stats.window, Some((1280, 720)));
        assert_eq!(stats.entry(), Some(Entry::Benchmark));
        assert_eq!(stats.entry(), None);
    }

    #[test]
    fn scene_names_parse_and_the_demo_flag_means_still() {
        assert_eq!(Scene::parse(Some("turn"), false), Scene::Turn);
        assert_eq!(Scene::parse(Some("heavy"), true), Scene::Heavy);
        assert_eq!(Scene::parse(None, true), Scene::Still);
        assert_eq!(Scene::parse(Some("other"), false), Scene::Menu);
    }

    #[test]
    fn a_schedule_fires_once_per_interval_and_keeps_the_planned_time() {
        let mut schedule = Schedule::new(Duration::from_millis(1));
        let start = Instant::now();
        assert_eq!(schedule.due(start), Some(start));
        assert_eq!(schedule.due(start), None);
        let later = start + Duration::from_micros(2500);
        assert_eq!(schedule.due(later), Some(start + Duration::from_millis(1)));
        assert_eq!(schedule.due(later), Some(start + Duration::from_millis(2)));
        assert_eq!(schedule.due(later), None);
    }

    #[test]
    fn a_schedule_drops_a_long_backlog() {
        let mut schedule = Schedule::new(Duration::from_millis(1));
        let start = Instant::now();
        schedule.due(start);
        let late = start + Duration::from_secs(1);
        assert_eq!(schedule.due(late), Some(late));
    }

    #[test]
    fn the_heavy_scene_moves_entities_and_changes_blocks() {
        let mut world = crate::demo::demo_world();
        spawn_heavy(&mut world);
        assert_eq!(world.entities.len(), (HEAVY_PLAYERS + HEAVY_MOBS) as usize);
        let before = world.entities.get(1).map(|e| e.pos);
        let mut dirty = Vec::new();
        tick_heavy(&mut world, 1, &mut dirty);
        assert_ne!(world.entities.get(1).map(|e| e.pos), before);
        assert_eq!(world.block(-30, 70, 20), BlockState::AIR);
        tick_heavy(&mut world, 2, &mut dirty);
        assert!(!dirty.is_empty());
        assert_eq!(world.block(-30, 70, 20), STONE);
    }
}
