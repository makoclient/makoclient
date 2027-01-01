//! What the Mods and Packs pages share: icons loaded off the UI thread and cached, and the pure helpers both lists
//! use.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer};

use crate::ui::ListRow;

/// Icons are drawn 3 rem (48 px) wide; 96 px stays sharp on a 2x screen.
const ICON_SIDE: u32 = 96;
const WORKERS: usize = 3;
/// Decoded icons are about 36 KB each.
const MAX_ICONS: usize = 256;

type Job = Box<dyn FnOnce() -> Option<String> + Send>;
type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// How long a failed icon fetch is remembered before the next try.
const FAILED_RETRY: Duration = Duration::from_secs(60);

struct Entry {
    /// `None`: the fetch failed or there is no icon, so the letter stays.
    pixels: Option<Pixels>,
    at: Instant,
}

impl Entry {
    fn usable(&self, now: Instant) -> bool {
        self.pixels.is_some() || now.duration_since(self.at) < FAILED_RETRY
    }
}

fn keep(cache: &mut HashMap<String, Entry>, key: String, entry: Entry) {
    if cache.len() >= MAX_ICONS
        && !cache.contains_key(&key)
        && let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.at)
            .map(|(key, _)| key.clone())
    {
        cache.remove(&oldest);
    }
    cache.insert(key, entry);
}

/// Decoded icons by key and the keys being fetched.
pub struct Icons {
    cache: Mutex<HashMap<String, Entry>>,
    queued: Mutex<HashSet<String>>,
    jobs: Sender<(String, Job)>,
}

impl Icons {
    /// Starts the worker threads. `ready` runs (on a worker) whenever an icon has arrived; it should hop to the
    /// event loop and call [`apply`] with the cache it is given.
    pub fn start(ready: impl Fn(Arc<Icons>) + Send + Sync + 'static) -> Arc<Self> {
        let (jobs, receiver) = mpsc::channel::<(String, Job)>();
        let icons = Arc::new(Self {
            cache: Mutex::new(HashMap::new()),
            queued: Mutex::new(HashSet::new()),
            jobs,
        });
        let receiver = Arc::new(Mutex::new(receiver));
        let ready = Arc::new(ready);
        for _ in 0..WORKERS {
            let (icons, receiver, ready) = (icons.clone(), receiver.clone(), ready.clone());
            std::thread::spawn(move || {
                loop {
                    let next = receiver.lock().map(|receiver| receiver.recv());
                    let Ok(Ok((key, job))) = next else { return };
                    let pixels = job().and_then(|uri| decode(&uri));
                    if let Ok(mut cache) = icons.cache.lock() {
                        keep(
                            &mut cache,
                            key.clone(),
                            Entry {
                                pixels,
                                at: Instant::now(),
                            },
                        );
                    }
                    if let Ok(mut queued) = icons.queued.lock() {
                        queued.remove(&key);
                    }
                    ready(icons.clone());
                }
            });
        }
        icons
    }

    /// The icon for `key` if it is loaded. Otherwise the loader `load` is queued (once) and the answer is `None`.
    pub fn get(&self, key: &str, load: impl FnOnce() -> Job) -> Option<Pixels> {
        if let Ok(cache) = self.cache.lock()
            && let Some(known) = cache.get(key)
            && known.usable(Instant::now())
        {
            return known.pixels.clone();
        }
        if let Ok(mut queued) = self.queued.lock()
            && queued.insert(key.to_owned())
        {
            let _ = self.jobs.send((key.to_owned(), load()));
        }
        None
    }

    fn cached(&self, key: &str) -> Option<Pixels> {
        self.cache.lock().ok()?.get(key)?.pixels.clone()
    }

    /// Drops the cached icons whose key starts with `prefix`, so they load again.
    pub fn forget_prefix(&self, prefix: &str) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|key, _| !key.starts_with(prefix));
        }
    }
}

/// Puts the icons that have arrived into the rows that wait for them. Main thread.
pub fn apply(rows: &ModelRc<ListRow>, icons: &Icons) {
    for index in 0..rows.row_count() {
        let Some(mut row) = rows.row_data(index) else {
            continue;
        };
        if row.has_icon || row.icon_key.is_empty() {
            continue;
        }
        if let Some(pixels) = icons.cached(row.icon_key.as_str()) {
            row.icon = Image::from_rgba8(pixels);
            row.has_icon = true;
            rows.set_row_data(index, row);
        }
    }
}

pub fn job(load: impl FnOnce() -> Option<String> + Send + 'static) -> Job {
    Box::new(load)
}

/// A `data:image/...;base64,...` address (what the core crate returns for icons) as pixels, at most 96 px wide.
fn decode(uri: &str) -> Option<Pixels> {
    let (_, data) = uri.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    pixels(bytes, ICON_SIDE)
}

/// The pixels of a picture file, made smaller when a side is longer than `side`.
pub fn pixels(bytes: Vec<u8>, side: u32) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    // The files are not large, but a small file can still unpack to a huge picture.
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = if picture.width() > side || picture.height() > side {
        picture.thumbnail(side, side)
    } else {
        picture
    };
    let rgba = picture.into_rgba8();
    let mut pixels = Pixels::new(rgba.width(), rgba.height());
    pixels.make_mut_bytes().copy_from_slice(rgba.as_raw());
    Some(pixels)
}

/// The first letter of a name, upper case, for an icon without a picture (`[...name][0]?.toUpperCase()`).
pub fn letter(name: &str) -> String {
    name.chars()
        .next()
        .map(|first| first.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_owned())
}

/// `localeCompare` for plain names: case-insensitive first, then lower case before upper case.
pub fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_icon_makes_room_when_the_cache_is_full() {
        let start = Instant::now();
        let entry = |age: u64| Entry {
            pixels: None,
            at: start + Duration::from_secs(age),
        };
        let mut cache = HashMap::new();
        for at in 0..MAX_ICONS as u64 {
            keep(&mut cache, at.to_string(), entry(at));
        }
        keep(&mut cache, "1".into(), entry(1000));
        assert_eq!(cache.len(), MAX_ICONS);
        assert!(cache.contains_key("0"));
        keep(&mut cache, "new".into(), entry(1001));
        assert_eq!(cache.len(), MAX_ICONS);
        assert!(!cache.contains_key("0") && cache.contains_key("new"));
    }

    #[test]
    fn a_failed_icon_is_tried_again_after_a_while() {
        let failed = Entry {
            pixels: None,
            at: Instant::now(),
        };
        assert!(failed.usable(failed.at));
        assert!(!failed.usable(failed.at + FAILED_RETRY));
        let loaded = Entry {
            pixels: Some(Pixels::new(1, 1)),
            at: failed.at,
        };
        assert!(loaded.usable(failed.at + FAILED_RETRY * 10));
    }

    #[test]
    fn forgetting_a_prefix_keeps_the_other_icons() {
        let icons = Icons::start(|_| {});
        if let Ok(mut cache) = icons.cache.lock() {
            for key in ["local:a:1.8.9", "catalog:a:1.8.9"] {
                cache.insert(
                    key.into(),
                    Entry {
                        pixels: Some(Pixels::new(1, 1)),
                        at: Instant::now(),
                    },
                );
            }
        }
        icons.forget_prefix("local:");
        assert!(icons.cached("local:a:1.8.9").is_none());
        assert!(icons.cached("catalog:a:1.8.9").is_some());
    }

    #[test]
    fn letters() {
        assert_eq!(letter("travel stats"), "T");
        assert_eq!(letter(""), "?");
    }

    #[test]
    fn names_sort_like_the_web_launcher() {
        let mut names = vec!["beta", "Alpha", "alpha", "Charlie"];
        names.sort_by(|a, b| locale_cmp(a, b));
        assert_eq!(names, ["alpha", "Alpha", "beta", "Charlie"]);
    }

    #[test]
    fn bad_icons_do_not_decode() {
        assert!(decode("not an address").is_none());
        assert!(decode("data:image/png;base64,AAAA").is_none());
    }

    #[test]
    fn a_png_icon_decodes_and_shrinks() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 200, 100);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let Ok(mut writer) = encoder.write_header() else {
                panic!("png header");
            };
            assert!(writer.write_image_data(&vec![255; 200 * 100 * 4]).is_ok());
        }
        let uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        let Some(pixels) = decode(&uri) else {
            panic!("icon did not decode");
        };
        assert_eq!((pixels.width(), pixels.height()), (96, 48));
    }
}
