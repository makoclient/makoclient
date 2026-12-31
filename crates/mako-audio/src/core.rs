use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_queue::ArrayQueue;

use crate::catalog::{Catalog, bare};
use crate::category::{Category, Volumes};
use crate::decode::{OggStream, Sample, decode};
use crate::live::Live;
use crate::mixer::{STREAM_QUEUE_FRAMES, Spatial, StreamBuffer, Voice, clamp_pitch};
use crate::music::{MusicContext, Scheduler};
use crate::user_sound::load_user_sound;

/// Decoded sounds kept, as 16 bit values: 32 MiB.
const MAX_CACHE_VALUES: usize = 16 * 1024 * 1024;
const OWN_FILE_NAME: &str = "mako:own_file";
const STREAM_REFILL_MARGIN: usize = 4096;
pub(crate) const SOUND_PREFIX: &str = "minecraft/sounds/";

pub trait SoundFiles: Send + 'static {
    fn read(&self, path: &str) -> Option<Vec<u8>>;

    fn read_layers(&self, path: &str) -> Vec<Vec<u8>> {
        self.read(path).into_iter().collect()
    }

    /// The namespaces besides `minecraft` that have a sound list of their own.
    fn namespaces(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether a sound file is there. A sound list's entry for a file that is not is left out.
    fn has(&self, _path: &str) -> bool {
        true
    }
}

impl SoundFiles for mako_assets::AssetStore {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        mako_assets::AssetStore::read(self, path).ok()
    }

    fn read_layers(&self, path: &str) -> Vec<Vec<u8>> {
        match mako_assets::AssetStore::read_layers(self, path) {
            Ok(layers) => layers,
            Err(error) => {
                log::warn!("cannot read {path}: {error}");
                self.read(path).into_iter().collect()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayRequest {
    pub event: String,
    pub at: Option<[f64; 3]>,
    pub volume: f32,
    pub pitch: f32,
    pub category: Option<Category>,
    pub seed: Option<i64>,
    pub range: Option<f32>,
}

/// A sound its owner steers while it plays, see [`crate::LiveSound`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveRequest {
    pub event: String,
    pub category: Category,
    /// Heard at its place; without one it is as loud everywhere.
    pub placed: bool,
    pub looping: bool,
}

pub enum Command {
    Play(Voice),
    Stop(Option<Category>, Option<Box<str>>),
}

struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

// splitmix64 finalizer on the packet seed; the top 24 bits are a uniform
// roll in [0, 1), so every client that sees the same seed picks the same
// sound variant.
fn seeded_roll(seed: i64) -> f32 {
    let mut x = seed as u64;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

struct Cached {
    sample: Arc<Sample>,
    used: u64,
}

/// How a stream sounds, to give it another voice on a new output.
struct Tone {
    volume: f32,
    category: Category,
    spatial: Option<Spatial>,
    name: Arc<str>,
}

impl Tone {
    fn voice(&self, buffer: &Arc<StreamBuffer>, stream: &OggStream, out_rate: u32) -> Voice {
        Voice::stream_at(
            buffer.clone(),
            stream.rate,
            out_rate,
            self.volume,
            self.category,
            self.spatial,
        )
        .named_shared(self.name.clone())
    }

    fn is_stopped_by(&self, category: Option<Category>, name: Option<&str>) -> bool {
        stops(category, name, self.category, &self.name)
    }
}

/// Whether a stop of `category` and `name`, each of them all when `None`, means this sound.
fn stops(category: Option<Category>, name: Option<&str>, own: Category, event: &str) -> bool {
    category.is_none_or(|category| category == own)
        && name.is_none_or(|name| bare(name) == bare(event))
}

struct Playing {
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    tone: Tone,
    context: MusicContext,
    pending: Pending,
}

struct Track {
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    tone: Tone,
    pending: Pending,
}

struct Record {
    at: [i32; 3],
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    tone: Tone,
    pending: Pending,
}

/// A followed sound that is read from its file while it plays.
struct LiveStream {
    /// The file again, for the next round of a loop.
    again: Option<Vec<u8>>,
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    pending: Pending,
    live: Arc<Live>,
}

pub const MAX_RECORDS: usize = 8;
pub const RECORD_VOLUME: f32 = 4.0;

/// The last decoded packet and how far it has been handed to the mixer.
#[derive(Default)]
struct Pending {
    packet: Vec<i16>,
    at: usize,
}

fn refill(buffer: &StreamBuffer, stream: &mut OggStream, pending: &mut Pending) -> bool {
    let channels = usize::from(stream.channels);
    while buffer.queue.len() + STREAM_REFILL_MARGIN < STREAM_QUEUE_FRAMES {
        if pending.at + channels > pending.packet.len() {
            match stream.next_packet() {
                Ok(Some(packet)) => *pending = Pending { packet, at: 0 },
                Ok(None) => return true,
                Err(error) => {
                    log::warn!("stream: {error}");
                    return true;
                }
            }
        }
        while let Some(frame) = pending.packet.get(pending.at..pending.at + channels) {
            let pair = [
                f32::from(frame[0]) / 32768.0,
                f32::from(frame[channels - 1]) / 32768.0,
            ];
            if buffer.queue.push(pair).is_err() {
                return false;
            }
            pending.at += channels;
        }
    }
    false
}

pub struct Core<F: SoundFiles> {
    files: F,
    catalog: Catalog,
    volumes: Arc<Volumes>,
    commands: Arc<ArrayQueue<Command>>,
    out_rate: u32,
    cache: HashMap<String, Cached>,
    cached_values: usize,
    uses: u64,
    failed: HashSet<String>,
    rng: Rng,
    scheduler: Scheduler,
    music: Option<Playing>,
    track: Option<Track>,
    records: Vec<Record>,
    live_streams: Vec<LiveStream>,
    /// The followed sounds without an end, to start them again on another output.
    loops: Vec<(LiveRequest, Arc<Live>)>,
    retired_lives: Vec<Arc<Live>>,
    /// Shared with voices in the mixer: freed here once it let go, never on the audio thread.
    retired_samples: Vec<Arc<Sample>>,
    retired_streams: Vec<Arc<StreamBuffer>>,
    names: HashSet<Arc<str>>,
}

impl<F: SoundFiles> Core<F> {
    /// Goes on at another output, which has a queue and a sample rate of its own. The voices went
    /// with the old one: streams get another, loops start over, and short sounds are left out,
    /// which would come late.
    pub(crate) fn move_to(&mut self, commands: Arc<ArrayQueue<Command>>, out_rate: u32) {
        let old = std::mem::replace(&mut self.commands, commands);
        while old.pop().is_some() {}
        self.out_rate = out_rate;
        let music = self
            .music
            .iter()
            .map(|it| (&it.buffer, &it.stream, &it.tone));
        let track = self
            .track
            .iter()
            .map(|it| (&it.buffer, &it.stream, &it.tone));
        let records = self.records.iter();
        let records = records.map(|it| (&it.buffer, &it.stream, &it.tone));
        for (buffer, stream, tone) in music.chain(track).chain(records) {
            let voice = tone.voice(buffer, stream, out_rate);
            if self.commands.push(Command::Play(voice)).is_err() {
                log::debug!("sound queue is full");
            }
        }
        for playing in self.live_streams.drain(..) {
            self.retired_streams.push(playing.buffer);
        }
        for (request, live) in std::mem::take(&mut self.loops) {
            if !live.stopped() {
                live.revive();
                self.start_or_end(&request, live);
            }
        }
    }

    pub fn new(
        files: F,
        catalog: Catalog,
        volumes: Arc<Volumes>,
        commands: Arc<ArrayQueue<Command>>,
        out_rate: u32,
        seed: u64,
    ) -> Self {
        Self {
            files,
            catalog,
            volumes,
            commands,
            out_rate,
            cache: HashMap::new(),
            cached_values: 0,
            uses: 0,
            failed: HashSet::new(),
            rng: Rng(seed | 1),
            scheduler: Scheduler::new(0.0),
            music: None,
            track: None,
            records: Vec::new(),
            live_streams: Vec::new(),
            loops: Vec::new(),
            retired_lives: Vec::new(),
            retired_samples: Vec::new(),
            retired_streams: Vec::new(),
            names: HashSet::new(),
        }
    }

    fn sample(&mut self, file: &str) -> Option<Arc<Sample>> {
        self.uses += 1;
        if let Some(cached) = self.cache.get_mut(file) {
            cached.used = self.uses;
            return Some(cached.sample.clone());
        }
        if self.failed.contains(file) {
            return None;
        }
        let path = format!("{SOUND_PREFIX}{file}.ogg");
        let loaded = self
            .files
            .read(&path)
            .ok_or_else(|| "missing file".to_string())
            .and_then(|bytes| decode(&bytes).map_err(|e| e.to_string()));
        match loaded {
            Ok(sample) => {
                self.make_room(sample.data.len(), MAX_CACHE_VALUES);
                self.cached_values += sample.data.len();
                let sample = Arc::new(sample);
                let cached = Cached {
                    sample: sample.clone(),
                    used: self.uses,
                };
                self.cache.insert(file.to_string(), cached);
                Some(sample)
            }
            Err(error) => {
                log::warn!("sound {file}: {error}");
                self.failed.insert(file.to_string());
                None
            }
        }
    }

    /// Drops the sounds used longest ago until `values` more fit in `budget`.
    fn make_room(&mut self, values: usize, budget: usize) {
        if self.cached_values + values <= budget {
            return;
        }
        let mut oldest: Vec<(u64, String)> = self
            .cache
            .iter()
            .map(|(file, cached)| (cached.used, file.clone()))
            .collect();
        oldest.sort_unstable();
        // A little more than needed, so that the next misses do not sort again.
        let target = budget.saturating_sub(values).min(budget - budget / 8);
        for (_, file) in oldest {
            if self.cached_values <= target {
                break;
            }
            if let Some(cached) = self.cache.remove(&file) {
                self.cached_values -= cached.sample.data.len();
                if Arc::strong_count(&cached.sample) > 1 {
                    self.retired_samples.push(cached.sample);
                }
            }
        }
    }

    /// Frees the decoded sounds; the next play of one decodes its file again.
    pub(crate) fn forget_sounds(&mut self) {
        let playing = self.cache.drain().map(|(_, cached)| cached.sample);
        self.retired_samples
            .extend(playing.filter(|sample| Arc::strong_count(sample) > 1));
        self.cache.shrink_to_fit();
        self.cached_values = 0;
    }

    /// One copy of each event name, so that a voice never frees its own.
    fn name(&mut self, event: &str) -> Arc<str> {
        if let Some(name) = self.names.get(event) {
            return name.clone();
        }
        let name: Arc<str> = Arc::from(event);
        self.names.insert(name.clone());
        name
    }

    fn sweep(&mut self) {
        self.retired_samples
            .retain(|sample| Arc::strong_count(sample) > 1);
        self.retired_streams
            .retain(|buffer| Arc::strong_count(buffer) > 1);
        self.loops.retain(|(_, live)| !live.stopped());
        self.retired_lives
            .retain(|live| Arc::strong_count(live) > 1);
    }

    /// Starts a sound that `live` steers. It ends at once when it cannot play.
    pub(crate) fn play_live(&mut self, request: &LiveRequest, live: Arc<Live>) {
        self.retired_lives.push(live.clone());
        self.start_or_end(request, live);
    }

    fn start_or_end(&mut self, request: &LiveRequest, live: Arc<Live>) {
        if self.start_live(request, &live).is_none() {
            live.end();
        } else if request.looping {
            self.loops.push((request.clone(), live));
        }
    }

    fn start_live(&mut self, request: &LiveRequest, live: &Arc<Live>) -> Option<()> {
        let roll = self.rng.next_f32();
        let picked = self.catalog.pick(&request.event, roll)?;
        if self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(request.category) <= 0.0 {
            return None;
        }
        let state = live.state();
        let volume = picked.volume.clamp(0.0, 1.0);
        let spatial = request
            .placed
            .then(|| Spatial::with_distance(state.at, 1.0, picked.attenuation));
        let name = self.name(&request.event);
        if !picked.stream {
            let sample = self.sample(&picked.file)?;
            let voice = Voice::sample(
                sample,
                self.out_rate,
                state.pitch,
                volume,
                request.category,
                spatial,
            )
            .named_shared(name)
            .followed(live.clone(), request.looping, picked.pitch);
            return self.commands.push(Command::Play(voice)).ok();
        }
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("sound {}: missing file", picked.file);
            return None;
        };
        let again = request.looping.then(|| bytes.clone());
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("sound {}: {error}", picked.file);
                return None;
            }
        };
        let buffer = StreamBuffer::new();
        let voice = Voice::stream_at(
            buffer.clone(),
            stream.rate,
            self.out_rate,
            volume,
            request.category,
            spatial,
        )
        .named_shared(name)
        .followed(live.clone(), false, picked.pitch);
        self.commands.push(Command::Play(voice)).ok()?;
        self.live_streams.push(LiveStream {
            again,
            buffer,
            stream,
            pending: Pending::default(),
            live: live.clone(),
        });
        Some(())
    }

    fn pump_live(&mut self) {
        self.live_streams.retain_mut(|playing| {
            if playing.live.stopped() || playing.live.ended() {
                playing.buffer.stopped.store(true, Ordering::Release);
                self.retired_streams.push(playing.buffer.clone());
                return false;
            }
            if !refill(&playing.buffer, &mut playing.stream, &mut playing.pending) {
                return true;
            }
            let next = playing
                .again
                .as_ref()
                .and_then(|bytes| OggStream::open(bytes.clone()).ok());
            if let Some(stream) = next {
                playing.stream = stream;
                playing.pending = Pending::default();
                return true;
            }
            playing.buffer.finished.store(true, Ordering::Release);
            self.retired_streams.push(playing.buffer.clone());
            false
        });
    }

    pub fn play(&mut self, request: &PlayRequest) {
        let roll = match request.seed {
            Some(seed) => seeded_roll(seed),
            None => self.rng.next_f32(),
        };
        let Some(picked) = self.catalog.pick(&request.event, roll) else {
            return;
        };
        if picked.stream {
            return;
        }
        let category = request.category.unwrap_or(picked.category);
        if self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(category) <= 0.0 {
            return;
        }
        let Some(sample) = self.sample(&picked.file) else {
            return;
        };
        let requested = if request.volume.is_finite() {
            request.volume.max(0.0)
        } else {
            1.0
        };
        let volume = (requested.min(1.0) * picked.volume).clamp(0.0, 1.0);
        let pitch = clamp_pitch(request.pitch * picked.pitch);
        let spatial = request.at.map(|pos| match request.range {
            Some(range) if range.is_finite() && range > 0.0 => Spatial { pos, range },
            _ => Spatial::with_distance(pos, requested, picked.attenuation),
        });
        let name = self.name(&request.event);
        let voice = Voice::sample(sample, self.out_rate, pitch, volume, category, spatial)
            .named_shared(name);
        if self.commands.push(Command::Play(voice)).is_err() {
            log::debug!("sound queue is full");
        }
    }

    pub fn play_file(&mut self, path: &Path, volume: f32) {
        if !volume.is_finite() || self.volumes.get(Category::Master) <= 0.0 {
            return;
        }
        let sample = match load_user_sound(path) {
            Ok(sample) => Arc::new(sample),
            Err(error) => {
                log::warn!("sound file: {error}");
                return;
            }
        };
        self.retired_samples.push(sample.clone());
        let name = self.name(OWN_FILE_NAME);
        let volume = volume.clamp(0.0, 1.0);
        let voice = Voice::sample(sample, self.out_rate, 1.0, volume, Category::Master, None)
            .named_shared(name);
        if self.commands.push(Command::Play(voice)).is_err() {
            log::debug!("sound queue is full");
        }
    }

    pub fn stop_sound(&mut self, category: Option<Category>, name: Option<&str>) {
        self.forget_stopped(category, name);
        if self
            .commands
            .push(Command::Stop(category, name.map(Box::from)))
            .is_err()
        {
            log::debug!("sound queue is full");
        }
    }

    /// What a stop means is over here too, or it would come back on the next output.
    fn forget_stopped(&mut self, category: Option<Category>, name: Option<&str>) {
        let stopped = |tone: &Tone| tone.is_stopped_by(category, name);
        if self.music.as_ref().is_some_and(|it| stopped(&it.tone)) {
            self.stop_music();
        }
        if self.track.as_ref().is_some_and(|it| stopped(&it.tone)) {
            self.stop_track();
        }
        for record in self.records.extract_if(.., |it| stopped(&it.tone)) {
            record.buffer.stopped.store(true, Ordering::Release);
            self.retired_streams.push(record.buffer);
        }
        self.loops
            .retain(|(request, _)| !stops(category, name, request.category, &request.event));
    }

    pub fn set_music(&mut self, context: Option<MusicContext>, now: f64) {
        let roll = self.rng.next_f32();
        self.scheduler.set_context(context, now, roll);
    }

    pub fn tick(&mut self, now: f64) {
        self.sweep();
        self.pump_track();
        self.pump_records();
        self.pump_live();
        self.tick_music(now);
    }

    /// Starts a background track by its sound event, stopping the one playing.
    /// It starts even when the music volume is zero, so the timers run.
    pub fn play_track(&mut self, event: &str) -> Option<String> {
        self.stop_track();
        let picked = self.catalog.pick(event, self.rng.next_f32())?;
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("music {}: missing file", picked.file);
            return None;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("music {}: {error}", picked.file);
                return None;
            }
        };
        let buffer = StreamBuffer::new();
        let file = picked.file.to_string();
        let tone = Tone {
            volume: picked.volume.clamp(0.0, 1.0),
            category: Category::Music,
            spatial: None,
            name: self.name(event),
        };
        let voice = tone.voice(&buffer, &stream, self.out_rate);
        if self.commands.push(Command::Play(voice)).is_err() {
            return None;
        }
        self.track = Some(Track {
            buffer,
            stream,
            tone,
            pending: Pending::default(),
        });
        Some(file)
    }

    pub fn stop_track(&mut self) {
        if let Some(track) = self.track.take() {
            track.buffer.stopped.store(true, Ordering::Release);
            self.retired_streams.push(track.buffer);
        }
    }

    pub fn track_playing(&self) -> bool {
        self.track.is_some()
    }

    fn pump_track(&mut self) {
        let Some(track) = &mut self.track else {
            return;
        };
        if refill(&track.buffer, &mut track.stream, &mut track.pending) {
            track.buffer.finished.store(true, Ordering::Release);
            self.retired_streams.push(track.buffer.clone());
            self.track = None;
        }
    }

    pub fn playing_music(&self) -> bool {
        self.music.is_some()
    }

    fn stop_music(&mut self) {
        if let Some(playing) = self.music.take() {
            playing.buffer.stopped.store(true, Ordering::Release);
            self.retired_streams.push(playing.buffer);
        }
    }

    fn tick_music(&mut self, now: f64) {
        let silent =
            self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(Category::Music) <= 0.0;
        let wanted = self.scheduler.context();
        if let Some(playing) = &self.music
            && (silent || wanted != Some(playing.context))
        {
            self.stop_music();
        }
        if self.music.is_some() {
            self.pump_music(now);
            return;
        }
        if !silent && self.scheduler.due(now) {
            self.start_music(now);
        }
    }

    fn start_music(&mut self, now: f64) {
        let Some(context) = self.scheduler.context() else {
            return;
        };
        let roll = self.rng.next_f32();
        self.scheduler.track_started(now, roll);
        let Some(picked) = self.catalog.pick(context.event(), self.rng.next_f32()) else {
            return;
        };
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("music {}: missing file", picked.file);
            return;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("music {}: {error}", picked.file);
                return;
            }
        };
        let buffer = StreamBuffer::new();
        let tone = Tone {
            volume: picked.volume.clamp(0.0, 1.0),
            category: picked.category,
            spatial: None,
            name: self.name(context.event()),
        };
        let voice = tone.voice(&buffer, &stream, self.out_rate);
        if self.commands.push(Command::Play(voice)).is_err() {
            return;
        }
        self.music = Some(Playing {
            buffer,
            stream,
            tone,
            context,
            pending: Pending::default(),
        });
    }

    fn pump_music(&mut self, now: f64) {
        let Some(playing) = &mut self.music else {
            return;
        };
        if refill(&playing.buffer, &mut playing.stream, &mut playing.pending) {
            playing.buffer.finished.store(true, Ordering::Release);
            self.retired_streams.push(playing.buffer.clone());
            self.music = None;
            let roll = self.rng.next_f32();
            self.scheduler.track_ended(now, roll);
        }
    }

    pub fn play_record(&mut self, event: &str, at: [i32; 3]) {
        self.stop_record(at);
        if self.records.len() >= MAX_RECORDS {
            return;
        }
        if self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(Category::Record) <= 0.0 {
            return;
        }
        let Some(picked) = self.catalog.pick(event, self.rng.next_f32()) else {
            return;
        };
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("record {}: missing file", picked.file);
            return;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("record {}: {error}", picked.file);
                return;
            }
        };
        let buffer = StreamBuffer::new();
        let centre = [
            f64::from(at[0]) + 0.5,
            f64::from(at[1]) + 0.5,
            f64::from(at[2]) + 0.5,
        ];
        let tone = Tone {
            volume: picked.volume.clamp(0.0, 1.0),
            category: Category::Record,
            spatial: Some(Spatial::new(centre, RECORD_VOLUME)),
            name: self.name(event),
        };
        let voice = tone.voice(&buffer, &stream, self.out_rate);
        if self.commands.push(Command::Play(voice)).is_err() {
            return;
        }
        self.records.push(Record {
            at,
            buffer,
            stream,
            tone,
            pending: Pending::default(),
        });
    }

    pub fn stop_record(&mut self, at: [i32; 3]) {
        self.records.retain(|record| {
            let keep = record.at != at;
            if !keep {
                record.buffer.stopped.store(true, Ordering::Release);
                self.retired_streams.push(record.buffer.clone());
            }
            keep
        });
    }

    pub fn stop_all_records(&mut self) {
        for record in self.records.drain(..) {
            record.buffer.stopped.store(true, Ordering::Release);
            self.retired_streams.push(record.buffer);
        }
    }

    pub(crate) fn streaming(&self) -> bool {
        self.music.is_some()
            || self.track.is_some()
            || !self.records.is_empty()
            || !self.live_streams.is_empty()
    }

    pub fn records_playing(&self) -> usize {
        self.records.len()
    }

    fn pump_records(&mut self) {
        self.records.retain_mut(|record| {
            let ended = refill(&record.buffer, &mut record.stream, &mut record.pending);
            if ended {
                record.buffer.finished.store(true, Ordering::Release);
                self.retired_streams.push(record.buffer.clone());
            }
            !ended
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::live::{LiveSound, LiveState};
    use crate::mixer::Mixer;

    const MONO: &[u8] = include_bytes!("../tests/fixtures/sine-mono.ogg");
    const STEREO: &[u8] = include_bytes!("../tests/fixtures/sine-stereo.ogg");

    struct Files;

    impl SoundFiles for Files {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            match path {
                "minecraft/sounds/test/mono.ogg" => Some(MONO.to_vec()),
                "minecraft/sounds/test/tune.ogg" => Some(STEREO.to_vec()),
                "minecraft/sounds/test/broken.ogg" => Some(vec![1, 2, 3]),
                _ => None,
            }
        }
    }

    const CATALOG: &str = r#"{
        "t.mono": {"category": "block", "sounds": ["test/mono"]},
        "t.quiet": {"category": "player", "sounds": [{"name": "test/mono", "volume": 0.5, "pitch": 4.0}]},
        "t.broken": {"category": "block", "sounds": ["test/broken"]},
        "t.missing": {"category": "block", "sounds": ["test/gone"]},
        "music.menu": {"category": "music", "sounds": [{"name": "test/tune", "stream": true}]},
        "records.t": {"category": "record", "sounds": [{"name": "test/tune", "stream": true}]}
    }"#;

    fn core() -> (Core<Files>, Arc<Volumes>, Arc<ArrayQueue<Command>>) {
        let volumes = Arc::new(Volumes::default());
        let queue = Arc::new(ArrayQueue::new(16));
        let catalog = Catalog::parse(CATALOG.as_bytes()).unwrap();
        (
            Core::new(Files, catalog, volumes.clone(), queue.clone(), 48_000, 7),
            volumes,
            queue,
        )
    }

    fn request(event: &str, at: Option<[f64; 3]>, volume: f32, pitch: f32) -> PlayRequest {
        PlayRequest {
            event: event.to_string(),
            at,
            volume,
            pitch,
            category: None,
            seed: None,
            range: None,
        }
    }

    fn loudest(mixer: &mut Mixer, frames: usize) -> f32 {
        let mut out = vec![0.0; frames * 2];
        mixer.render(&mut out, 2);
        out.iter().fold(0.0f32, |a, v| a.max(v.abs()))
    }

    fn drain(queue: &ArrayQueue<Command>, mixer: &mut Mixer) {
        while let Some(command) = queue.pop() {
            match command {
                Command::Play(voice) => {
                    mixer.add(voice);
                }
                Command::Stop(category, name) => {
                    mixer.stop_matching(category, name.as_deref());
                }
            }
        }
    }

    #[test]
    fn plays_an_event_through_the_mixer() {
        let (mut core, volumes, queue) = core();
        core.play(&request("t.mono", None, 1.0, 1.0));
        let mut mixer = Mixer::new(48_000, volumes);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        assert!(loudest(&mut mixer, 2_000) > 0.1);
    }

    #[test]
    fn unknown_missing_and_broken_sounds_are_ignored() {
        let (mut core, _, queue) = core();
        core.play(&request("nope", None, 1.0, 1.0));
        core.play(&request("t.missing", None, 1.0, 1.0));
        core.play(&request("t.broken", None, 1.0, 1.0));
        core.play(&request("t.broken", None, 1.0, 1.0));
        assert!(queue.is_empty());
    }

    #[test]
    fn muted_categories_are_not_decoded() {
        let (mut core, volumes, queue) = core();
        volumes.set(Category::Block, 0.0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert!(queue.is_empty());
        assert!(core.cache.is_empty());
        volumes.set(Category::Block, 1.0);
        volumes.set(Category::Master, 0.0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert!(queue.is_empty());
    }

    #[test]
    fn the_cache_drops_the_sound_used_longest_ago() {
        let (mut core, _, _) = core();
        core.sample("test/mono").unwrap();
        core.sample("test/tune").unwrap();
        core.sample("test/mono").unwrap();
        let held = core.cached_values;
        core.make_room(1, held);
        assert!(core.cache.contains_key("test/mono"));
        assert!(!core.cache.contains_key("test/tune"));
        assert_eq!(
            core.cached_values,
            core.cache["test/mono"].sample.data.len()
        );
    }

    #[test]
    fn forgotten_sounds_play_on_and_are_decoded_again() {
        let (mut core, volumes, queue) = core();
        core.play(&request("t.mono", None, 1.0, 1.0));
        core.forget_sounds();
        assert!(core.cache.is_empty());
        assert_eq!(core.cached_values, 0);
        assert_eq!(core.retired_samples.len(), 1);
        let mut mixer = Mixer::new(48_000, volumes);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 2_000) > 0.1);
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert!(core.cached_values > 0);
        core.forget_sounds();
        drop(mixer);
        while queue.pop().is_some() {}
        core.tick(0.0);
        assert!(core.retired_samples.is_empty());
    }

    #[test]
    fn decoded_sounds_are_cached() {
        let (mut core, _, queue) = core();
        core.play(&request("t.mono", None, 1.0, 1.0));
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert_eq!(core.cache.len(), 1);
        assert_eq!(queue.len(), 2);
    }

    const HERE: LiveState = LiveState {
        volume: 1.0,
        pitch: 1.0,
        at: [0.0; 3],
    };

    fn followed(event: &str, placed: bool, looping: bool) -> LiveRequest {
        LiveRequest {
            event: event.to_string(),
            category: Category::Block,
            placed,
            looping,
        }
    }

    #[test]
    fn a_followed_sound_loops_and_takes_its_owners_volume_and_place() {
        for event in ["t.mono", "records.t"] {
            let (mut core, volumes, queue) = core();
            let mut mixer = Mixer::new(48_000, volumes);
            let (sound, live) = LiveSound::new(HERE);
            core.play_live(&followed(event, true, true), live);
            let round = |core: &mut Core<Files>, mixer: &mut Mixer| {
                core.tick(0.0);
                drain(&queue, mixer);
                loudest(mixer, 4_000)
            };
            for _ in 0..200 {
                round(&mut core, &mut mixer);
            }
            assert!(!sound.ended() && mixer.active() == 1, "{event}");
            let near = round(&mut core, &mut mixer);
            sound.set(LiveState {
                volume: 0.25,
                ..HERE
            });
            round(&mut core, &mut mixer);
            let quiet = round(&mut core, &mut mixer);
            assert!(
                near > 0.05 && (quiet / near - 0.25).abs() < 0.03,
                "{event} {near} {quiet}"
            );
            sound.set(LiveState {
                at: [40.0, 0.0, 0.0],
                ..HERE
            });
            round(&mut core, &mut mixer);
            assert_eq!(round(&mut core, &mut mixer), 0.0, "{event}");
            assert_eq!(mixer.active(), 1, "{event}");
            sound.set(HERE);
            round(&mut core, &mut mixer);
            assert!(round(&mut core, &mut mixer) > 0.05, "{event}");
            drop(sound);
            round(&mut core, &mut mixer);
            core.tick(0.0);
            assert_eq!(mixer.active(), 0, "{event}");
            assert!(core.live_streams.is_empty() && core.retired_lives.is_empty());
        }
    }

    #[test]
    fn a_followed_sound_that_cannot_play_or_runs_out_has_ended() {
        for event in ["nope", "t.missing", "t.broken"] {
            let (mut core, _, _) = core();
            let (sound, live) = LiveSound::new(HERE);
            core.play_live(&followed(event, false, true), live);
            assert!(sound.ended(), "{event}");
        }
        for event in ["t.mono", "records.t"] {
            let (mut core, volumes, queue) = core();
            let mut mixer = Mixer::new(48_000, volumes);
            let (sound, live) = LiveSound::new(HERE);
            core.play_live(&followed(event, false, false), live);
            assert!(!sound.ended());
            for _ in 0..200 {
                core.tick(0.0);
                drain(&queue, &mut mixer);
                loudest(&mut mixer, 4_000);
            }
            assert!(sound.ended(), "{event}");
        }
    }

    #[test]
    fn a_stop_and_a_full_mixer_end_followed_sounds() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        for _ in 0..crate::mixer::MAX_VOICES + 4 {
            core.play(&request("t.mono", None, 1.0, 1.0));
            drain(&queue, &mut mixer);
        }
        assert_eq!(mixer.active(), crate::mixer::MAX_VOICES);
        let sounds: Vec<LiveSound> = (0..12)
            .map(|_| {
                let (sound, live) = LiveSound::new(HERE);
                core.play_live(&followed("t.mono", false, true), live);
                drain(&queue, &mut mixer);
                sound
            })
            .collect();
        assert_eq!(sounds.iter().filter(|s| !s.ended()).count(), 8);
        core.stop_sound(None, Some("t.mono"));
        drain(&queue, &mut mixer);
        assert!(sounds.iter().all(LiveSound::ended));
    }

    /// Another output opens: its queue and mixer, which nothing of the old one reaches.
    fn next_output(core: &mut Core<Files>, volumes: &Arc<Volumes>) -> Mixer {
        let queue = Arc::new(ArrayQueue::new(16));
        core.move_to(queue.clone(), 44_100);
        let mut mixer = Mixer::new(44_100, volumes.clone());
        core.tick(6.0);
        drain(&queue, &mut mixer);
        mixer
    }

    #[test]
    fn music_and_jukeboxes_go_on_at_the_next_output() {
        type Start = fn(&mut Core<Files>);
        let starts: [Start; 3] = [
            |core| {
                core.play_track("music.menu");
            },
            |core| {
                core.set_music(Some(MusicContext::Menu), 0.0);
                core.tick_music(6.0);
            },
            |core| core.play_record("records.t", [0, 0, 0]),
        ];
        for (at, start) in starts.into_iter().enumerate() {
            let (mut core, volumes, queue) = core();
            start(&mut core);
            let mut lost = Mixer::new(48_000, volumes.clone());
            drain(&queue, &mut lost);
            assert_eq!(lost.active(), 1, "{at}");
            drop(lost);
            let mut mixer = next_output(&mut core, &volumes);
            assert_eq!(mixer.active(), 1, "{at}");
            assert!(loudest(&mut mixer, 4_000) > 0.05, "{at}");
        }
    }

    #[test]
    fn loops_go_on_at_the_next_output_and_short_sounds_do_not() {
        for event in ["t.mono", "records.t"] {
            let (mut core, volumes, queue) = core();
            let (sound, live) = LiveSound::new(HERE);
            core.play_live(&followed(event, true, true), live);
            let (short, live) = LiveSound::new(HERE);
            core.play_live(&followed(event, true, false), live);
            core.tick(0.0);
            let mut lost = Mixer::new(48_000, volumes.clone());
            drain(&queue, &mut lost);
            drop(lost);
            // The worker may tick before it knows that the device is gone.
            core.tick(0.0);
            let mut mixer = next_output(&mut core, &volumes);
            assert!(!sound.ended() && short.ended(), "{event}");
            assert_eq!(mixer.active(), 1, "{event}");
            assert!(loudest(&mut mixer, 4_000) > 0.05, "{event}");
            drop((sound, short));
            loudest(&mut mixer, 64);
            core.tick(0.0);
            core.tick(0.0);
            assert_eq!(mixer.active(), 0, "{event}");
            assert!(core.live_streams.is_empty() && core.loops.is_empty());
            assert!(core.retired_lives.is_empty() && core.retired_streams.is_empty());
        }
    }

    #[test]
    fn sounds_that_waited_for_a_lost_output_are_left_out() {
        let (mut core, volumes, queue) = core();
        while !queue.is_full() {
            core.play(&request("t.mono", None, 1.0, 1.0));
        }
        assert_eq!(next_output(&mut core, &volumes).active(), 0);
    }

    #[test]
    fn what_the_server_stopped_does_not_come_back_with_the_next_output() {
        let (mut core, volumes, _) = core();
        core.play_track("music.menu");
        core.play_record("records.t", [0, 0, 0]);
        let (_sound, live) = LiveSound::new(HERE);
        core.play_live(&followed("t.mono", false, true), live);
        core.stop_sound(Some(Category::Music), None);
        assert!(!core.track_playing() && core.records_playing() == 1);
        core.stop_sound(None, Some("minecraft:t.mono"));
        assert_eq!(next_output(&mut core, &volumes).active(), 1);
        core.stop_sound(None, None);
        assert_eq!(next_output(&mut core, &volumes).active(), 0);
    }

    fn alone(event: &str, at: Option<[f64; 3]>, volume: f32, pitch: f32) -> (f32, usize) {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.play(&request(event, at, volume, pitch));
        drain(&queue, &mut mixer);
        let peak = loudest(&mut mixer, 2_000);
        for _ in 0..14 {
            loudest(&mut mixer, 2_000);
        }
        (peak, mixer.active())
    }

    #[test]
    fn variant_volume_and_pitch_apply_and_pitch_is_clamped() {
        let (full, _) = alone("t.mono", None, 1.0, 1.0);
        let (half, _) = alone("t.quiet", None, 1.0, 1.0);
        assert!((half / full - 0.5).abs() < 0.15, "{half} {full}");
        let (_, normal_left) = alone("t.mono", None, 1.0, 1.0);
        let (_, fast_left) = alone("t.mono", None, 1.0, 40.0);
        assert_eq!((normal_left, fast_left), (0, 0));
        let (peak, _) = alone("t.mono", None, 0.25, 1.0);
        assert!((peak / full - 0.25).abs() < 0.05);
    }

    #[test]
    fn loud_server_sounds_get_a_longer_range() {
        let far = Some([30.0, 0.0, 0.0]);
        assert!(alone("t.mono", far, 4.0, 1.0).0 > 0.01);
        assert!(alone("t.mono", far, 1.0, 1.0).0 < 1e-4);
    }

    #[test]
    fn packet_category_overrides_the_catalog() {
        let (mut core, volumes, queue) = core();
        volumes.set(Category::Hostile, 0.0);
        let mut hostile = request("t.mono", None, 1.0, 1.0);
        hostile.category = Some(Category::Hostile);
        core.play(&hostile);
        assert!(queue.is_empty());
        volumes.set(Category::Hostile, 1.0);
        core.play(&hostile);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn seeded_picks_are_deterministic() {
        let catalog = Catalog::parse(
            br#"{"t.two": {"category": "block", "sounds": [
                {"name": "test/mono", "weight": 1},
                {"name": "test/tune", "weight": 1}]}}"#,
        )
        .unwrap();
        let first = catalog.pick("t.two", seeded_roll(42)).unwrap();
        let again = catalog.pick("t.two", seeded_roll(42)).unwrap();
        assert_eq!(first, again);
        let rolls: Vec<f32> = (0..64).map(seeded_roll).collect();
        assert!(rolls.iter().all(|r| *r >= 0.0 && *r < 1.0));
        let mut seen = std::collections::HashSet::new();
        assert!(rolls.iter().all(|r| seen.insert(r.to_bits())));
    }

    #[test]
    fn fixed_range_overrides_volume_scaling() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        mixer.set_listener(crate::mixer::Listener::default());
        let mut fixed = request("t.mono", Some([8.0, 0.0, 0.0]), 4.0, 1.0);
        fixed.range = Some(8.0);
        core.play(&fixed);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 2_000) < 1e-4);
        let mut scaled = request("t.mono", Some([8.0, 0.0, 0.0]), 4.0, 1.0);
        scaled.range = Some(f32::NAN);
        core.play(&scaled);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 2_000) > 0.01);
    }

    #[test]
    fn stop_sound_travels_the_command_queue() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.play(&request("t.mono", None, 1.0, 1.0));
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.stop_sound(None, Some("minecraft:t.mono"));
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        core.stop_sound(Some(Category::Player), None);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.stop_sound(Some(Category::Block), None);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 0);
    }

    #[test]
    fn music_streams_to_the_end_then_waits() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.set_music(Some(MusicContext::Menu), 0.0);
        core.tick(0.5);
        assert!(!core.playing_music());
        core.tick(6.0);
        assert!(core.playing_music());
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.tick(6.1);
        assert!(!core.playing_music());
        let mut heard = 0.0f32;
        for _ in 0..40 {
            heard = heard.max(loudest(&mut mixer, 1_024));
        }
        assert!(heard > 0.05);
        assert_eq!(mixer.active(), 0);
    }

    #[test]
    fn a_record_streams_from_its_block_and_stops_on_request() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        mixer.set_listener(crate::mixer::Listener::default());
        core.play_record("records.t", [30, 0, 0]);
        assert_eq!(core.records_playing(), 1);
        core.play_record("records.t", [30, 0, 0]);
        assert_eq!(core.records_playing(), 1);
        core.tick(0.0);
        drain(&queue, &mut mixer);
        drain(&queue, &mut mixer);
        assert!(mixer.active() >= 1);
        let heard = (0..8).fold(0.0f32, |peak, _| peak.max(loudest(&mut mixer, 1_024)));
        assert!(heard > 0.001, "{heard}");
        core.stop_record([30, 0, 0]);
        assert_eq!(core.records_playing(), 0);
        for _ in 0..8 {
            loudest(&mut mixer, 1_024);
        }
        assert_eq!(mixer.active(), 0);
    }

    /// The 1.21.11 sound list names no categories.
    #[test]
    fn a_jukebox_obeys_its_slider_without_a_category_in_the_sound_list() {
        let catalog = Catalog::parse(
            br#"{"music_disc.t": {"sounds": [{"name": "test/tune", "stream": true}]}}"#,
        )
        .unwrap();
        let volumes = Arc::new(Volumes::default());
        let queue = Arc::new(ArrayQueue::new(16));
        let mut core = Core::new(Files, catalog, volumes.clone(), queue.clone(), 48_000, 7);
        let mut mixer = Mixer::new(48_000, volumes.clone());
        mixer.set_listener(crate::mixer::Listener::default());
        core.play_record("music_disc.t", [0, 0, 0]);
        core.tick(0.0);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 1_024) > 0.0);
        volumes.set(Category::Record, 0.0);
        loudest(&mut mixer, 1_024);
        assert_eq!(loudest(&mut mixer, 1_024), 0.0);
        core.play_record("music_disc.t", [1, 0, 0]);
        assert_eq!(core.records_playing(), 0);
    }

    #[test]
    fn stopping_all_records_silences_every_jukebox() {
        let (mut core, _volumes, _queue) = core();
        core.play_record("records.t", [30, 0, 0]);
        core.play_record("records.t", [40, 0, 0]);
        assert_eq!(core.records_playing(), 2);
        core.stop_all_records();
        assert_eq!(core.records_playing(), 0);
    }

    #[test]
    fn records_are_capped_and_unknown_events_ignored() {
        let (mut core, _, _) = core();
        core.play_record("records.nope", [0, 0, 0]);
        assert_eq!(core.records_playing(), 0);
        for x in 0..20 {
            core.play_record("records.t", [x, 0, 0]);
        }
        assert_eq!(core.records_playing(), MAX_RECORDS);
    }

    #[test]
    fn music_stops_on_silence_or_context_change() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes.clone());
        core.set_music(Some(MusicContext::Menu), 0.0);
        core.tick(6.0);
        drain(&queue, &mut mixer);
        core.set_music(None, 7.0);
        core.tick(7.0);
        assert!(!core.playing_music());
        loudest(&mut mixer, 64);
        assert_eq!(mixer.active(), 0);
        core.set_music(Some(MusicContext::Menu), 8.0);
        volumes.set(Category::Music, 0.0);
        core.tick(100.0);
        assert!(!core.playing_music());
        assert!(queue.is_empty());
    }
}
