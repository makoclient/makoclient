//! How long the start takes and what it costs, written to `launcher.log` in the log folder.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, OnceLock};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, RenderingState};

use crate::ui::AppWindow;

pub const FILE_NAME: &str = "launcher.log";
const MAX_LOG: u64 = 64 * 1024;
/// After the start animation and the first answers.
const SETTLED: Duration = Duration::from_secs(5);

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);
static LOG: OnceLock<PathBuf> = OnceLock::new();
static THEME: AtomicBool = AtomicBool::new(false);
static PAGE: AtomicBool = AtomicBool::new(false);

/// Call first, so that the times count from the start of the process.
pub fn begin() {
    LazyLock::force(&STARTED);
}

pub fn open_log(logs: &Path) {
    let path = logs.join(FILE_NAME);
    if fs::create_dir_all(logs).is_err() {
        return;
    }
    if fs::metadata(&path).is_ok_and(|file| file.len() > MAX_LOG) {
        let _ = fs::remove_file(&path);
    }
    if LOG.set(path).is_ok() {
        note(&format!("Mako Launcher {}", crate::VERSION));
    }
}

pub fn note(what: &str) {
    if let Some(path) = LOG.get() {
        append(path, STARTED.elapsed(), what);
    }
}

fn append(path: &Path, at: Duration, what: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "+{} ms {what}", at.as_millis());
    }
}

pub fn theme_ready(app: &AppWindow) {
    ready(app, &THEME);
}

pub fn page_ready(app: &AppWindow) {
    ready(app, &PAGE);
}

fn ready(app: &AppWindow, part: &AtomicBool) {
    if !part.swap(true, Ordering::Relaxed) && LOG.get().is_some() {
        app.window().request_redraw();
    }
}

#[derive(Default)]
struct Frames {
    first: bool,
    content: bool,
}

impl Frames {
    fn drawn(&mut self, theme: bool, page: bool) -> [Option<&'static str>; 2] {
        let first = (!self.first).then_some("first frame");
        self.first = true;
        let content = (!self.content && theme && page).then_some("content ready");
        self.content |= content.is_some();
        [first, content]
    }
}

/// Call before the window shows.
pub fn watch(app: &AppWindow) {
    let mut frames = Frames::default();
    let watching = app.window().set_rendering_notifier(move |state, _| {
        if matches!(state, RenderingState::AfterRendering) && !frames.content {
            let theme = THEME.load(Ordering::Relaxed);
            let page = PAGE.load(Ordering::Relaxed);
            for what in frames.drawn(theme, page).into_iter().flatten() {
                note(what);
            }
        }
    });
    if watching.is_err() {
        note("this renderer reports no frames");
    }
}

/// Notes the memory once the start is over, hands freed memory back to the system and notes it again.
pub fn settle() {
    std::thread::spawn(|| {
        std::thread::sleep(SETTLED);
        note(&memory("after the start"));
        mako_sysmem::release_freed_memory();
        note(&memory("after returning freed memory"));
    });
}

fn memory(when: &str) -> String {
    let megabytes = |bytes: Option<u64>| {
        bytes.map_or_else(|| "?".to_owned(), |bytes| (bytes >> 20).to_string())
    };
    format!(
        "memory {when}: private {} MB, resident {} MB",
        megabytes(mako_sysmem::private_memory()),
        megabytes(mako_sysmem::process_memory())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_moment_is_noted_once() {
        let mut frames = Frames::default();
        assert_eq!(frames.drawn(false, true), [Some("first frame"), None]);
        assert_eq!(frames.drawn(true, true), [None, Some("content ready")]);
        assert_eq!(frames.drawn(true, true), [None, None]);
    }

    #[test]
    fn lines_are_added_with_their_time() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(FILE_NAME);
        append(&path, Duration::from_millis(12), "first frame");
        append(&path, Duration::from_secs(1), "content ready");
        assert_eq!(
            fs::read_to_string(&path)?,
            "+12 ms first frame\n+1000 ms content ready\n"
        );
        Ok(())
    }
}
