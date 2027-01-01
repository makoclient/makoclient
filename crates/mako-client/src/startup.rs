//! The start of the game: its stages in the log, the files read ahead for it, and the first frame on screen, which
//! work that can wait holds out for.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use mako_assets::MinecraftDir;
pub use mako_client_base::startup::{begin, mark, since_spawn};
use mako_protocol::ProtocolVersion;

use crate::game_options::GameOptions;

/// A start that never draws, for example a run without a window, must not hold work back for good.
const FIRST_FRAME_LIMIT: Duration = Duration::from_secs(15);
/// With this many cores or fewer, large jobs the first frame does not need run after it, not beside it.
const FEW_CORES: usize = 4;
/// The memory of the start is given back this long after the first frame, once its last jobs have ended.
const SETTLE: Duration = Duration::from_secs(4);

const READ_CHUNK: usize = 256 * 1024;
const MAX_SETTINGS_FILE: u64 = 256 * 1024;
const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;
const READ_BUDGET: u64 = 160 * 1024 * 1024;

static FIRST_FRAME: Gate = Gate::new();

/// Opens once and lets everyone through from then on.
struct Gate {
    open: Mutex<bool>,
    opened: Condvar,
}

impl Gate {
    const fn new() -> Self {
        Self {
            open: Mutex::new(false),
            opened: Condvar::new(),
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.opened.notify_all();
    }

    fn wait(&self, limit: Duration) {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.opened.wait_timeout_while(open, limit, |open| !*open));
    }
}

/// The first frame is on screen: work that waited for it starts, and the memory of the start is given back soon.
pub fn first_frame_drawn() {
    FIRST_FRAME.open();
    in_background("mako-settle", || {
        mako_sysmem::background::lower_current_thread();
        std::thread::sleep(SETTLE);
        crate::teardown::give_back();
    });
}

/// Holds a worker thread until the first frame is on screen, for work nobody waits for.
pub fn wait_for_first_frame() {
    FIRST_FRAME.wait(FIRST_FRAME_LIMIT);
}

/// Holds a worker thread until the first frame is on screen when there are no cores to spare, for large jobs the
/// player needs soon after it.
pub fn wait_on_few_cores() {
    if std::thread::available_parallelism().is_ok_and(|cores| cores.get() <= FEW_CORES) {
        wait_for_first_frame();
    }
}

fn in_background(name: &str, job: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new().name(name.into()).spawn(job);
    if let Err(error) = spawned {
        log::warn!("cannot start the {name} thread: {error}");
    }
}

/// Whether the 1.8.9 files are installed, looked up on a thread while the start goes on: it opens the game's archive,
/// the first use of the disk that takes long when nothing is cached.
pub struct GameFiles {
    search: Option<JoinHandle<bool>>,
    found: bool,
}

impl GameFiles {
    pub fn look() -> Self {
        fn installed() -> bool {
            MinecraftDir::locate().is_ok_and(|dir| dir.has_game_files())
        }
        let search = std::thread::Builder::new()
            .name("mako-game-files".into())
            .spawn(installed);
        match search {
            Ok(search) => Self {
                search: Some(search),
                found: false,
            },
            Err(_) => Self {
                search: None,
                found: installed(),
            },
        }
    }

    pub fn found(&mut self) -> bool {
        if let Some(search) = self.search.take() {
            self.found = search.join().unwrap_or(false);
        }
        self.found
    }
}

/// Reads the files of the start into the system's file cache, each from front to back. The threads that load them pick
/// small pieces out of large archives, and on a hard disk every piece is a seek of its own. `modern` adds the files of
/// 1.21.11. `MAKO_READ_AHEAD=0` turns it off.
pub fn read_ahead(modern: bool) {
    if std::env::var_os("MAKO_READ_AHEAD").is_some_and(|value| value == "0") {
        return;
    }
    in_background("mako-read-ahead", move || {
        ReadAhead::new(READ_BUDGET).start_files(modern);
    });
}

struct ReadAhead {
    buffer: Vec<u8>,
    left: u64,
}

impl ReadAhead {
    fn new(budget: u64) -> Self {
        Self {
            buffer: vec![0; READ_CHUNK],
            left: budget,
        }
    }

    /// In the order the start needs them: the settings, the game's archive, then the player's resource packs.
    fn start_files(&mut self, modern: bool) {
        if let Some(dir) = crate::menu::config_dir() {
            self.folder(&dir);
            self.folder(&dir.join("mods"));
        }
        let Ok(game) = MinecraftDir::locate() else {
            return;
        };
        self.version(&game, mako_assets::GAME_VERSION);
        let index = format!("{}.json", mako_assets::ASSET_INDEX);
        self.file(
            &game.root().join("assets").join("indexes").join(index),
            MAX_ARCHIVE,
        );
        let packs = game.resource_pack_dir();
        let options = GameOptions::load(crate::wheel::options_path().as_deref());
        for name in options
            .resource_packs
            .iter()
            .filter_map(|name| pack_file(name))
        {
            self.file(&packs.join(name), MAX_ARCHIVE);
        }
        if modern {
            wait_on_few_cores();
            let id = ProtocolVersion::V1_21_11.game_version();
            self.version(&game, id);
            let reports = [
                game.blocks_report_path(id),
                game.items_report_path(id),
                game.registries_report_path(id),
            ];
            for report in reports.into_iter().flatten() {
                self.file(&report, MAX_ARCHIVE);
            }
        }
    }

    fn version(&mut self, game: &MinecraftDir, id: &str) {
        if let Ok(jar) = game.version_jar_path(id) {
            self.file(&jar, MAX_ARCHIVE);
        }
    }

    /// The small files directly in `dir`.
    fn folder(&mut self, dir: &Path) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            self.file(&entry.path(), MAX_SETTINGS_FILE);
        }
    }

    fn file(&mut self, path: &Path, limit: u64) {
        let size = match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta.len(),
            _ => return,
        };
        if size > limit.min(self.left) {
            return;
        }
        let Ok(file) = File::open(path) else {
            return;
        };
        self.left -= size;
        let mut file = file.take(size);
        while file.read(&mut self.buffer).is_ok_and(|count| count > 0) {}
    }
}

/// The file name of a pack in `options.txt`, unless it could leave the folder.
fn pack_file(name: &str) -> Option<&str> {
    let name = name.strip_prefix("file/").unwrap_or(name);
    let plain =
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0']);
    plain.then_some(name)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn a_gate_holds_until_it_opens_and_never_again() {
        let gate = Gate::new();
        let limit = Duration::from_millis(20);
        let before = Instant::now();
        gate.wait(limit);
        assert!(before.elapsed() >= limit);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| gate.wait(Duration::from_secs(60)));
            gate.open();
            assert!(waiting.join().is_ok());
        });
        let before = Instant::now();
        gate.wait(Duration::from_secs(60));
        assert!(before.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn reading_ahead_skips_large_files_and_stays_in_its_budget() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, size: usize| {
            let path = dir.path().join(name);
            std::fs::write(&path, vec![1; size]).unwrap();
            path
        };
        let small = file("small", 100);
        let large = file("large", 1000);
        let mut ahead = ReadAhead::new(150);
        ahead.file(&large, 500);
        ahead.file(&large, 5000);
        ahead.file(dir.path(), 500);
        ahead.file(&dir.path().join("missing"), 500);
        assert_eq!(ahead.left, 150);
        ahead.file(&small, 500);
        assert_eq!(ahead.left, 50);
        ahead.folder(dir.path());
        assert_eq!(ahead.left, 50);
    }

    #[test]
    fn only_plain_pack_names_are_read() {
        assert_eq!(pack_file("Faithful.zip"), Some("Faithful.zip"));
        assert_eq!(pack_file("file/New Pack.zip"), Some("New Pack.zip"));
        for bad in ["", ".", "..", "../x.zip", "a/b.zip", "a\\b.zip", "C:x.zip"] {
            assert_eq!(pack_file(bad), None, "{bad}");
        }
    }
}
