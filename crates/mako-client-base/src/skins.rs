use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mako_assets::{Image, MAX_TEXTURE_BYTES, player_cape, player_skin_189};
use mako_auth::{Auth, Endpoints, texture_hash};
use mako_protocol::play::players::parse_textures;
use mako_render::{Renderer, SKIN_SLOTS};
use mako_world::{SkinModel, SkinTextures, SkullOwner};
use rustc_hash::FxHashMap;

use crate::heads;

const WORKERS: usize = 3;
const MAX_KNOWN: usize = 4096;
const UPLOADS_PER_FRAME: usize = 8;
const MAX_SKULL_NAMES: usize = 1024;
const SKULL_LOOKUP_INTERVAL: Duration = Duration::from_secs(1);
const SKULL_PROFILE_TTL: Duration = Duration::from_secs(1800);
const MISSING_SKULL_PROFILE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Skin,
    Cape,
}

type Key = (Kind, String);

struct Job {
    key: Key,
    url: String,
}

struct Done {
    key: Key,
    image: Option<Image>,
}

#[derive(Debug)]
enum State {
    Loading,
    Missing,
    Decoded(Image),
    Ready(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub model: SkinModel,
    pub skin: Option<u16>,
    pub cape: Option<u16>,
}

#[derive(Debug, Default)]
struct States([FxHashMap<String, State>; 2]);

impl States {
    fn get(&self, kind: Kind, hash: &str) -> Option<&State> {
        self.0[kind as usize].get(hash)
    }

    fn insert(&mut self, (kind, hash): Key, state: State) {
        self.0[kind as usize].insert(hash, state);
    }

    fn remove(&mut self, (kind, hash): &Key) -> Option<State> {
        self.0[*kind as usize].remove(hash)
    }

    fn len(&self) -> usize {
        self.0.iter().map(FxHashMap::len).sum()
    }

    fn forget_unused(&mut self) {
        for map in &mut self.0 {
            map.retain(|_, s| !matches!(s, State::Missing | State::Decoded(_)));
        }
    }
}

#[derive(Debug)]
struct CachedSkullProfile {
    url: Option<Arc<str>>,
    until: Instant,
}

#[derive(Debug, Default)]
struct SkullProfiles {
    cached: FxHashMap<String, CachedSkullProfile>,
    pending: Option<(String, Receiver<Option<Arc<str>>>)>,
    next_lookup: Option<Instant>,
}

impl SkullProfiles {
    fn url(
        &mut self,
        name: &str,
        now: Instant,
        fetch: impl FnOnce(&str) -> Option<Receiver<Option<Arc<str>>>>,
    ) -> Option<Arc<str>> {
        self.receive(now);
        if let Some(profile) = self.cached.get(name).filter(|profile| now < profile.until) {
            return profile.url.clone();
        }
        if self.pending.is_none() && self.next_lookup.is_none_or(|next| now >= next) {
            self.next_lookup = Some(now + SKULL_LOOKUP_INTERVAL);
            self.pending = fetch(name).map(|result| (name.to_owned(), result));
        }
        None
    }

    fn receive(&mut self, now: Instant) {
        let Some((_, result)) = &self.pending else {
            return;
        };
        let url = match result.try_recv() {
            Ok(url) => url,
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return,
        };
        let Some((name, _)) = self.pending.take() else {
            return;
        };
        let ttl = if url.is_some() {
            SKULL_PROFILE_TTL
        } else {
            MISSING_SKULL_PROFILE_TTL
        };
        if self.cached.len() >= MAX_SKULL_NAMES {
            self.cached.retain(|_, profile| profile.until > now);
            if self.cached.len() >= MAX_SKULL_NAMES
                && let Some(oldest) = self
                    .cached
                    .iter()
                    .min_by_key(|(_, profile)| profile.until)
                    .map(|(name, _)| name.clone())
            {
                self.cached.remove(&oldest);
            }
        }
        self.cached.insert(
            name,
            CachedSkullProfile {
                url,
                until: now + ttl,
            },
        );
    }
}

fn fetch_skull_profile(name: &str) -> Option<Receiver<Option<Arc<str>>>> {
    let name = name.to_owned();
    let (sender, receiver) = channel();
    std::thread::Builder::new()
        .name("mako-skull-profile".into())
        .spawn(move || {
            let url = Auth::new(Endpoints::default())
                .and_then(|auth| auth.named_profile_textures(&name))
                .ok()
                .flatten()
                .and_then(|value| mako_protocol::skull::skin_url(&value))
                .map(Arc::from);
            let _ = sender.send(url);
        })
        .ok()?;
    Some(receiver)
}

#[derive(Debug)]
struct Inner {
    jobs: Option<Sender<Job>>,
    done: Receiver<Done>,
    done_sender: Sender<Done>,
    states: States,
    decoded: Vec<Key>,
    slots: Vec<Option<(Key, u64)>>,
    frame: u64,
    profile: Option<Receiver<Option<SkinTextures>>>,
    own: Option<SkinTextures>,
    profile_for: Option<String>,
    skull_profiles: SkullProfiles,
    others: FxHashMap<String, Other>,
    /// Slots written since the last [`Skins::take_uploads`]: the 64 x 64 skin, or `None` for anything else.
    uploads: Vec<(u16, Option<Image>)>,
    /// The 64 x 64 skin in each skin slot, for building 3D skin layers again when the mod changes.
    skin_images: FxHashMap<u16, Image>,
}

#[derive(Debug)]
enum Other {
    Loading(Receiver<Option<SkinTextures>>),
    Done(Option<SkinTextures>),
}

const MAX_OTHERS: usize = 16;

#[derive(Debug)]
pub struct Skins {
    cache: Option<PathBuf>,
    inner: Mutex<Inner>,
}

impl Default for Skins {
    fn default() -> Self {
        Self::new(None)
    }
}

pub fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("MAKO_CACHE_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("mako-client"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|h| h.join("Library/Caches/mako-client"));
    }
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".cache")))
        .map(|d| d.join("mako-client"))
}

fn decode(kind: Kind, bytes: &[u8]) -> Option<Image> {
    let image = match kind {
        Kind::Skin => player_skin_189(bytes),
        Kind::Cape => player_cape(bytes),
    };
    image.ok()
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXTURE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_TEXTURE_BYTES).then_some(bytes)
}

fn write_cached(path: &Path, bytes: &[u8]) {
    let Some(dir) = path.parent() else { return };
    let temp = path.with_extension("part");
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&temp, bytes))
        .and_then(|()| std::fs::rename(&temp, path));
    if let Err(error) = written {
        log::debug!("cannot cache a skin texture: {error}");
        let _ = std::fs::remove_file(&temp);
    }
}

fn load(auth: Option<&Auth>, cache: Option<&Path>, job: &Job) -> Option<Image> {
    let (kind, hash) = (&job.key.0, &job.key.1);
    let path = cache.map(|dir| dir.join("skins").join(format!("{hash}.png")));
    if let Some(path) = &path
        && let Some(bytes) = read_cached(path)
    {
        if let Some(image) = decode(*kind, &bytes) {
            return Some(image);
        }
        let _ = std::fs::remove_file(path);
    }
    let bytes = match auth?.fetch_skin(&job.url) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::debug!("cannot download a {kind:?} texture: {error}");
            return None;
        }
    };
    let image = decode(*kind, &bytes)?;
    if let Some(path) = &path {
        write_cached(path, &bytes);
    }
    Some(image)
}

fn spawn_workers(cache: Option<PathBuf>, done: &Sender<Done>) -> Option<Sender<Job>> {
    let (jobs, queue) = channel::<Job>();
    let queue = Arc::new(Mutex::new(queue));
    let mut started = false;
    for i in 0..WORKERS {
        let queue = Arc::clone(&queue);
        let done = done.clone();
        let cache = cache.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("mako-skins-{i}"))
            .spawn(move || {
                let auth = Auth::new(Endpoints::default()).ok();
                loop {
                    let job = match queue.lock() {
                        Ok(queue) => queue.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    let image = load(auth.as_ref(), cache.as_deref(), &job);
                    if done
                        .send(Done {
                            key: job.key,
                            image,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            });
        started |= spawned.is_ok();
    }
    started.then_some(jobs)
}

impl Skins {
    pub fn new(cache: Option<PathBuf>) -> Self {
        let (done_sender, done) = channel();
        Self {
            cache,
            inner: Mutex::new(Inner {
                jobs: None,
                done,
                done_sender,
                states: States::default(),
                decoded: Vec::new(),
                slots: vec![None; usize::from(SKIN_SLOTS)],
                frame: 0,
                profile: None,
                own: None,
                profile_for: None,
                skull_profiles: SkullProfiles::default(),
                others: FxHashMap::default(),
                uploads: Vec::new(),
                skin_images: FxHashMap::default(),
            }),
        }
    }

    pub fn texture(&self, kind: Kind, url: &str) -> Option<u16> {
        let hash = texture_hash(url)?;
        let inner = &mut *self.inner.lock().ok()?;
        let frame = inner.frame;
        match inner.states.get(kind, hash) {
            Some(State::Ready(slot)) => {
                let slot = *slot;
                if let Some(Some((_, used))) = inner.slots.get_mut(usize::from(slot)) {
                    *used = frame;
                }
                Some(slot)
            }
            Some(_) => None,
            None => {
                if inner.states.len() >= MAX_KNOWN {
                    inner.states.forget_unused();
                    if inner.states.len() >= MAX_KNOWN {
                        return None;
                    }
                }
                if inner.jobs.is_none() {
                    inner.jobs = spawn_workers(self.cache.clone(), &inner.done_sender);
                }
                let key = (kind, hash.to_string());
                let job = Job {
                    key: key.clone(),
                    url: url.to_string(),
                };
                let sent = inner.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
                let state = if sent { State::Loading } else { State::Missing };
                inner.states.insert(key, state);
                None
            }
        }
    }

    pub fn skull(&self, owner: &SkullOwner) -> Option<u16> {
        match owner {
            SkullOwner::Texture(url) => self.texture(Kind::Skin, url),
            SkullOwner::Name(name) => {
                let url = self.inner.lock().ok()?.skull_profiles.url(
                    name,
                    Instant::now(),
                    fetch_skull_profile,
                )?;
                self.texture(Kind::Skin, &url)
            }
        }
    }

    pub fn embedded_cape(&self, name: &str, png: &[u8]) -> Option<u16> {
        let inner = &mut *self.inner.lock().ok()?;
        let frame = inner.frame;
        match inner.states.get(Kind::Cape, name) {
            Some(State::Ready(slot)) => {
                let slot = *slot;
                if let Some(Some((_, used))) = inner.slots.get_mut(usize::from(slot)) {
                    *used = frame;
                }
                Some(slot)
            }
            Some(_) => None,
            None => {
                let key = (Kind::Cape, name.to_string());
                match player_cape(png) {
                    Ok(image) => {
                        inner.decoded.push(key.clone());
                        inner.states.insert(key, State::Decoded(image));
                    }
                    Err(error) => {
                        log::warn!("cannot read the cape {name}: {error}");
                        inner.states.insert(key, State::Missing);
                    }
                }
                None
            }
        }
    }

    pub fn look(&self, uuid: u128, textures: Option<&SkinTextures>) -> Look {
        let skin = textures
            .and_then(|t| t.skin_url.as_deref())
            .and_then(|url| self.texture(Kind::Skin, url));
        let cape = textures
            .and_then(|t| t.cape_url.as_deref())
            .and_then(|url| self.texture(Kind::Cape, url));
        let model = match (skin, textures) {
            (Some(_), Some(t)) => t.model,
            _ => SkinModel::default_for(uuid),
        };
        Look { model, skin, cape }
    }

    pub fn own_profile(&self, session_uuid: &str) -> Option<SkinTextures> {
        self.own_profile_with(session_uuid, |uuid| {
            Auth::new(Endpoints::default())
                .and_then(|auth| auth.profile_textures(&uuid))
                .map_err(|error| log::debug!("cannot read the own profile: {error}"))
                .ok()
                .flatten()
                .and_then(|value| parse_textures(&value))
        })
    }

    fn own_profile_with(
        &self,
        session_uuid: &str,
        fetch: impl FnOnce(String) -> Option<SkinTextures> + Send + 'static,
    ) -> Option<SkinTextures> {
        let inner = &mut *self.inner.lock().ok()?;
        if inner.profile_for.as_deref() != Some(session_uuid) {
            inner.profile_for = Some(session_uuid.to_string());
            inner.own = None;
            inner.profile = None;
            let (sender, receiver) = channel();
            let uuid = session_uuid.to_string();
            let spawned = std::thread::Builder::new()
                .name("mako-profile".into())
                .spawn(move || {
                    let _ = sender.send(fetch(uuid));
                });
            if spawned.is_ok() {
                inner.profile = Some(receiver);
            }
        }
        if let Some(receiver) = &inner.profile {
            match receiver.try_recv() {
                Ok(textures) => {
                    inner.own = textures;
                    inner.profile = None;
                }
                Err(TryRecvError::Disconnected) => inner.profile = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        inner.own.clone()
    }

    pub fn profile_of(&self, uuid: &str) -> Option<SkinTextures> {
        let inner = &mut *self.inner.lock().ok()?;
        if let Some(Other::Loading(receiver)) = inner.others.get(uuid) {
            match receiver.try_recv() {
                Ok(textures) => {
                    inner.others.insert(uuid.to_string(), Other::Done(textures));
                }
                Err(TryRecvError::Disconnected) => {
                    inner.others.insert(uuid.to_string(), Other::Done(None));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        match inner.others.get(uuid) {
            Some(Other::Done(textures)) => return textures.clone(),
            Some(Other::Loading(_)) => return None,
            None => {}
        }
        if inner.others.len() >= MAX_OTHERS || crate::net_types::parse_uuid(uuid).is_none() {
            return None;
        }
        let (sender, receiver) = channel();
        let wanted = uuid.to_string();
        let spawned = std::thread::Builder::new()
            .name("mako-profile-other".into())
            .spawn(move || {
                let textures = Auth::new(Endpoints::default())
                    .and_then(|auth| auth.profile_textures(&wanted))
                    .map_err(|error| log::debug!("cannot read a listed profile: {error}"))
                    .ok()
                    .flatten()
                    .and_then(|value| parse_textures(&value));
                let _ = sender.send(textures);
            });
        let state = if spawned.is_ok() {
            Other::Loading(receiver)
        } else {
            Other::Done(None)
        };
        inner.others.insert(uuid.to_string(), state);
        None
    }

    pub fn pump(&self, renderer: &Renderer) {
        let Ok(ref mut inner) = self.inner.lock() else {
            return;
        };
        inner.frame += 1;
        while let Ok(Done { key, image }) = inner.done.try_recv() {
            match image {
                Some(image) => {
                    inner.decoded.push(key.clone());
                    inner.states.insert(key, State::Decoded(image));
                }
                None => {
                    inner.states.insert(key, State::Missing);
                }
            }
        }
        for _ in 0..UPLOADS_PER_FRAME {
            let Some(key) = inner.decoded.pop() else {
                break;
            };
            if !matches!(inner.states.get(key.0, &key.1), Some(State::Decoded(_))) {
                continue;
            }
            let Some(slot) = inner.free_slot() else {
                inner.decoded.push(key);
                break;
            };
            let Some(State::Decoded(image)) = inner.states.remove(&key) else {
                continue;
            };
            if renderer.set_skin_slot(slot, &image) {
                let skin = (key.0 == Kind::Skin && image.width == 64 && image.height == 64)
                    .then(|| image.clone());
                match &skin {
                    Some(image) => inner.skin_images.insert(slot, image.clone()),
                    None => inner.skin_images.remove(&slot),
                };
                inner.uploads.push((slot, skin));
                if key.0 == Kind::Skin
                    && let (Some(face), Some(origin)) =
                        (heads::face(&image), heads::slot_origin(slot))
                {
                    let face = mako_assets::Image {
                        width: heads::HEAD_SIZE,
                        height: heads::HEAD_SIZE,
                        rgba: face.to_vec(),
                    };
                    renderer.set_gui_region(origin.0, origin.1, &face);
                }
                let frame = inner.frame;
                inner.slots[usize::from(slot)] = Some((key.clone(), frame));
                inner.states.insert(key, State::Ready(slot));
            } else {
                inner.states.insert(key, State::Missing);
            }
        }
    }

    /// Skin slots written since the last call: the 64 x 64 skin, or `None` when the slot now holds something else.
    pub fn take_uploads(&self) -> Vec<(u16, Option<Image>)> {
        self.inner
            .lock()
            .map(|mut inner| std::mem::take(&mut inner.uploads))
            .unwrap_or_default()
    }

    /// Every skin slot that holds a 64 x 64 skin now.
    pub fn skin_images(&self) -> Vec<(u16, Image)> {
        self.inner
            .lock()
            .map(|inner| {
                let mut all: Vec<_> = inner
                    .skin_images
                    .iter()
                    .map(|(slot, image)| (*slot, image.clone()))
                    .collect();
                all.sort_by_key(|(slot, _)| *slot);
                all
            })
            .unwrap_or_default()
    }

    pub fn seed_skin(&self, url: &str, image: Image) -> bool {
        let (Some(hash), Ok(mut inner)) = (texture_hash(url), self.inner.lock()) else {
            return false;
        };
        let key = (Kind::Skin, hash.to_owned());
        inner.decoded.push(key.clone());
        inner.states.insert(key, State::Decoded(image));
        true
    }
}

impl Inner {
    fn free_slot(&mut self) -> Option<u16> {
        if let Some(free) = self.slots.iter().position(Option::is_none) {
            return u16::try_from(free).ok();
        }
        let frame = self.frame;
        let (oldest, _) = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|(_, used)| (i, *used)))
            .filter(|&(_, used)| used + 1 < frame)
            .min_by_key(|&(_, used)| used)?;
        if let Some((key, _)) = self.slots[oldest].take() {
            self.states.remove(&key);
        }
        u16::try_from(oldest).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textures(skin: Option<&str>, model: SkinModel, cape: Option<&str>) -> SkinTextures {
        SkinTextures {
            skin_url: skin.map(str::to_owned),
            model,
            cape_url: cape.map(str::to_owned),
        }
    }

    #[test]
    fn the_own_skin_follows_an_account_switch() {
        use std::time::{Duration, Instant};
        const MAIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        const ALT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let skins = Skins::new(None);
        let fetch = |uuid: String| {
            Some(textures(
                Some(&format!("https://textures.minecraft.net/texture/{uuid}")),
                SkinModel::Slim,
                None,
            ))
        };
        let own = |uuid: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(found) = skins.own_profile_with(uuid, fetch) {
                    return found.skin_url;
                }
                if Instant::now() > deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let skin_of = |uuid: &str| Some(format!("https://textures.minecraft.net/texture/{uuid}"));
        assert_eq!(own(MAIN), skin_of(MAIN));
        assert_eq!(own(ALT), skin_of(ALT));
        assert_eq!(own(MAIN), skin_of(MAIN));
    }

    #[test]
    fn players_without_a_loaded_skin_use_the_default_by_uuid() {
        let skins = Skins::new(None);
        let slim_uuid = 1;
        assert_eq!(SkinModel::default_for(slim_uuid), SkinModel::Slim);
        let look = skins.look(slim_uuid, None);
        assert_eq!(
            look,
            Look {
                model: SkinModel::Slim,
                skin: None,
                cape: None
            }
        );
        let foreign = textures(Some("https://evil.example/x.png"), SkinModel::Classic, None);
        assert_eq!(skins.look(slim_uuid, Some(&foreign)).model, SkinModel::Slim);
        assert_eq!(skins.inner.lock().unwrap().states.len(), 0);
    }

    #[test]
    fn a_loaded_skin_takes_the_model_from_the_textures() {
        let skins = Skins::new(None);
        let url = "http://textures.minecraft.net/texture/abc1";
        let key = (Kind::Skin, "abc1".to_string());
        skins
            .inner
            .lock()
            .unwrap()
            .states
            .insert(key, State::Ready(7));
        let slim = textures(Some(url), SkinModel::Slim, None);
        let look = skins.look(0, Some(&slim));
        assert_eq!(look.skin, Some(7));
        assert_eq!(look.model, SkinModel::Slim);
    }

    #[test]
    fn skull_name_lookups_stop_while_pending_and_cache_hits_and_misses() {
        let mut profiles = SkullProfiles::default();
        let now = Instant::now();
        let (alice_tx, alice_rx) = channel();
        assert!(profiles.url("alice", now, |_| Some(alice_rx)).is_none());
        let unexpected = |_: &str| panic!("profile cache requested another lookup");
        assert!(
            profiles
                .url("bob", now + SKULL_LOOKUP_INTERVAL, unexpected)
                .is_none()
        );

        let url: Arc<str> = "https://textures.minecraft.net/texture/abc1".into();
        alice_tx.send(Some(url.clone())).unwrap();
        assert_eq!(profiles.url("alice", now, unexpected), Some(url));
        assert!(profiles.url("bob", now, unexpected).is_none());

        let later = now + SKULL_LOOKUP_INTERVAL;
        let (bob_tx, bob_rx) = channel();
        assert!(profiles.url("bob", later, |_| Some(bob_rx)).is_none());
        bob_tx.send(None).unwrap();
        assert!(profiles.url("bob", later, unexpected).is_none());
        assert!(
            profiles
                .url("bob", later + SKULL_LOOKUP_INTERVAL, unexpected)
                .is_none()
        );
        let (_, retry) = channel();
        assert!(
            profiles
                .url("bob", later + MISSING_SKULL_PROFILE_TTL, |_| Some(retry))
                .is_none()
        );
        assert_eq!(
            profiles.pending.as_ref().map(|(name, _)| name.as_str()),
            Some("bob")
        );
    }

    #[test]
    fn the_least_recently_used_slot_is_reused_when_full() {
        let skins = Skins::new(None);
        let mut inner = skins.inner.lock().unwrap();
        inner.frame = 10;
        for (i, slot) in inner.slots.iter_mut().enumerate() {
            *slot = Some(((Kind::Skin, format!("{i:x}")), 9));
        }
        inner.slots[5] = Some(((Kind::Skin, "old".into()), 2));
        inner
            .states
            .insert((Kind::Skin, "old".into()), State::Ready(5));
        assert_eq!(inner.free_slot(), Some(5));
        assert!(inner.states.get(Kind::Skin, "old").is_none());
        inner.slots[5] = Some(((Kind::Skin, "new".into()), 10));
        assert_eq!(inner.free_slot(), None, "skins drawn this frame stay");
    }

    #[test]
    fn cached_textures_are_read_back_and_bad_files_are_dropped() {
        let dir = std::env::temp_dir().join(format!("mako-skin-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let job = Job {
            key: (Kind::Cape, "c0ffee".into()),
            url: "http://textures.minecraft.net/texture/c0ffee".into(),
        };
        let cape = Image {
            width: 64,
            height: 32,
            rgba: vec![200; 64 * 32 * 4],
        };
        let path = dir.join("skins").join("c0ffee.png");
        write_cached(&path, &mako_assets::encode_png(&cape).unwrap());
        assert_eq!(load(None, Some(&dir), &job), Some(cape));
        std::fs::write(&path, b"broken").unwrap();
        assert_eq!(load(None, Some(&dir), &job), None);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
