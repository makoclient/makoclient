use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use mako_render::{Screenshot, rgb};

use crate::chat::{self, Click, Hover, Span, Styled};
use crate::font::Format;
use crate::image_clipboard::ImageClipboard;
use crate::screenshot_panel::Publisher;

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const LINK_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xaaaaaa;
const DISABLED: u32 = 0x555555;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    Copy,
    Upload,
    Delete,
}

impl Action {
    const ALL: [Action; 4] = [Action::Open, Action::Copy, Action::Upload, Action::Delete];

    pub fn label(self) -> &'static str {
        match self {
            Action::Open => "Open",
            Action::Copy => "Copy",
            Action::Upload => "Upload",
            Action::Delete => "Delete",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Action::Open => 0x55ff55,
            Action::Copy => 0x55ffff,
            Action::Upload => 0xffaa00,
            Action::Delete => 0xff5555,
        }
    }

    pub fn hover(self) -> &'static str {
        match self {
            Action::Open => "Open the screenshot in your image viewer",
            Action::Copy => "Copy the image to the clipboard",
            Action::Upload => "Upload the screenshot and copy a link (valid 24 h)",
            Action::Delete => "Delete the screenshot file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Notice(String),
    Link(String),
    Deleted(PathBuf),
}

enum Kind {
    Loaded(Result<Arc<Screenshot>, String>),
    Copied(Result<(), String>),
    Uploaded(Result<String, String>),
}

struct Finished {
    path: PathBuf,
    kind: Kind,
}

pub struct ScreenshotActions {
    clipboard: ImageClipboard,
    open: fn(&Path) -> io::Result<()>,
    publisher: Option<Publisher>,
    links: HashMap<PathBuf, (String, Instant)>,
    uploading: HashMap<PathBuf, Instant>,
    link_lifetime: Duration,
    sender: Sender<Finished>,
    finished: Receiver<Finished>,
}

fn piece(text: &str, color: u32, format: Format, click: Option<Click>, hover: &str) -> Styled {
    let hover = if hover.is_empty() {
        None
    } else {
        Some(Arc::new(Hover::Text(chat::legacy(hover, rgb(WHITE)))))
    };
    Styled {
        span: Span {
            text: text.to_owned(),
            color: rgb(color),
            format,
        },
        click: click.map(Arc::new),
        hover,
    }
}

fn plain(text: &str, color: u32) -> Option<Styled> {
    (!text.is_empty()).then(|| piece(text, color, Format::default(), None, ""))
}

pub fn line(pattern: &str, path: &Path, upload_enabled: bool) -> Vec<Styled> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (before, after) = pattern.split_once("%s").unwrap_or((pattern, ""));
    let mut out: Vec<Styled> = plain(before, WHITE).into_iter().collect();
    out.push(piece(
        &name,
        WHITE,
        Format {
            underline: true,
            ..Format::default()
        },
        Some(Click::Screenshot(Action::Open, path.to_owned())),
        Action::Open.hover(),
    ));
    out.extend(plain(after, WHITE));
    for action in Action::ALL {
        out.extend(plain(" ", WHITE));
        out.extend(plain("[", GRAY));
        if action == Action::Upload && !upload_enabled {
            out.push(piece(
                action.label(),
                DISABLED,
                Format::default(),
                None,
                crate::screenshot_upload::NOT_AVAILABLE,
            ));
        } else {
            out.push(piece(
                action.label(),
                action.color(),
                Format::default(),
                Some(Click::Screenshot(action, path.to_owned())),
                action.hover(),
            ));
        }
        out.extend(plain("]", GRAY));
    }
    out
}

fn failure(error: &str) -> String {
    format!("\u{a7}c{error}")
}

fn load(path: &Path) -> Result<Screenshot, String> {
    let unreadable = || "Cannot read the screenshot".to_string();
    let meta = fs::metadata(path).map_err(|_| "The screenshot file is missing".to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(unreadable());
    }
    let bytes = fs::read(path).map_err(|_| unreadable())?;
    let image = mako_assets::decode_png(&bytes).map_err(|_| unreadable())?;
    Ok(Screenshot {
        width: image.width,
        height: image.height,
        rgba: image.rgba,
    })
}

impl ScreenshotActions {
    pub fn new(
        clipboard: ImageClipboard,
        open: fn(&Path) -> io::Result<()>,
        publisher: Option<Publisher>,
    ) -> Self {
        let (sender, finished) = channel();
        Self {
            clipboard,
            open,
            publisher,
            links: HashMap::new(),
            uploading: HashMap::new(),
            link_lifetime: LINK_LIFETIME,
            sender,
            finished,
        }
    }

    pub fn upload_enabled(&self) -> bool {
        self.publisher.is_some()
    }

    pub fn system(publish_endpoint: Option<&str>) -> Self {
        Self::new(
            ImageClipboard::system(),
            crate::links::open_file,
            crate::screenshot_upload::publisher(publish_endpoint),
        )
    }

    pub fn run(&mut self, action: Action, path: &Path) -> Option<Update> {
        match action {
            Action::Open => match (self.open)(path) {
                Ok(()) => None,
                Err(error) => {
                    log::warn!("cannot open {}: {error}", path.display());
                    Some(Update::Notice(failure("Cannot open the screenshot")))
                }
            },
            Action::Delete => match fs::remove_file(path) {
                Ok(()) => Some(Update::Deleted(path.to_owned())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Some(Update::Deleted(path.to_owned()))
                }
                Err(error) => {
                    log::warn!("cannot delete {}: {error}", path.display());
                    Some(Update::Notice(failure("Cannot delete the screenshot")))
                }
            },
            Action::Copy => {
                let sender = self.sender.clone();
                let owned = path.to_owned();
                let spawned = std::thread::Builder::new()
                    .name("screenshot-load".into())
                    .spawn(move || {
                        let result = load(&owned).map(Arc::new);
                        let _ = sender.send(Finished {
                            path: owned,
                            kind: Kind::Loaded(result),
                        });
                    });
                match spawned {
                    Ok(_) => None,
                    Err(error) => {
                        log::warn!("cannot start the screenshot thread: {error}");
                        Some(Update::Notice(failure("Cannot copy the screenshot")))
                    }
                }
            }
            Action::Upload => {
                let Some(publisher) = &self.publisher else {
                    return Some(Update::Notice(format!(
                        "\u{a7}7{}",
                        crate::screenshot_upload::NOT_AVAILABLE
                    )));
                };
                let now = Instant::now();
                match self.links.get(path) {
                    Some((link, until)) if now < *until => {
                        return Some(Update::Link(link.clone()));
                    }
                    Some(_) => {
                        self.links.remove(path);
                    }
                    None => {}
                }
                if self.uploading.contains_key(path) {
                    return Some(Update::Notice("\u{a7}7Already uploading...".into()));
                }
                self.uploading.insert(path.to_owned(), now);
                let sender = self.sender.clone();
                let publisher = Arc::clone(publisher);
                let owned = path.to_owned();
                let spawned = std::thread::Builder::new()
                    .name("screenshot-upload".into())
                    .spawn(move || {
                        let result = load(&owned).and_then(|shot| publisher(&shot));
                        let _ = sender.send(Finished {
                            path: owned,
                            kind: Kind::Uploaded(result),
                        });
                    });
                match spawned {
                    Ok(_) => Some(Update::Notice("\u{a7}7Uploading...".into())),
                    Err(error) => {
                        log::warn!("cannot start the upload thread: {error}");
                        self.uploading.remove(path);
                        Some(Update::Notice(failure("Cannot start the upload")))
                    }
                }
            }
        }
    }

    pub fn poll(&mut self) -> Option<Update> {
        while let Ok(done) = self.finished.try_recv() {
            match done.kind {
                Kind::Loaded(Ok(shot)) => {
                    let sender = self.sender.clone();
                    let path = done.path;
                    self.clipboard.copy(shot, move |result| {
                        let _ = sender.send(Finished {
                            path,
                            kind: Kind::Copied(result),
                        });
                    });
                }
                Kind::Loaded(Err(error)) | Kind::Copied(Err(error)) => {
                    return Some(Update::Notice(failure(&error)));
                }
                Kind::Copied(Ok(())) => {
                    return Some(Update::Notice("\u{a7}aCopied to the clipboard".into()));
                }
                Kind::Uploaded(Ok(link)) => {
                    if let Some(started) = self.uploading.remove(&done.path) {
                        self.links
                            .insert(done.path, (link.clone(), started + self.link_lifetime));
                    }
                    return Some(Update::Link(link));
                }
                Kind::Uploaded(Err(error)) => {
                    self.uploading.remove(&done.path);
                    return Some(Update::Notice(failure(&error)));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let unique = format!("mako-shot-actions-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_shot(dir: &Path) -> PathBuf {
        let shot = Screenshot {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let path = dir.join("2026-11-18_10.00.00.png");
        crate::screenshot::write_png(&path, &shot).unwrap();
        path
    }

    fn no_open(_: &Path) -> io::Result<()> {
        Ok(())
    }

    fn failing_open(_: &Path) -> io::Result<()> {
        Err(io::Error::other("no viewer"))
    }

    fn actions(
        sink: crate::image_clipboard::Sink,
        publisher: Publisher,
        open: fn(&Path) -> io::Result<()>,
    ) -> ScreenshotActions {
        ScreenshotActions::new(ImageClipboard::new(sink), open, Some(publisher))
    }

    fn idle_sink() -> crate::image_clipboard::Sink {
        Box::new(|_| Ok(()))
    }

    fn idle_publisher() -> Publisher {
        Arc::new(|_| Err("offline".to_owned()))
    }

    fn wait(actions: &mut ScreenshotActions) -> Update {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(update) = actions.poll() {
                return update;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no update arrived");
    }

    #[test]
    fn the_chat_line_has_four_clickable_actions_with_hover_text() {
        let path = PathBuf::from("/shots/2026-11-18_10.00.00.png");
        let pieces = line("Saved screenshot as %s", &path, true);
        let text: String = pieces.iter().map(|p| p.span.text.as_str()).collect();
        assert_eq!(
            text,
            "Saved screenshot as 2026-11-18_10.00.00.png [Open] [Copy] [Upload] [Delete]"
        );
        let name = &pieces[1];
        assert!(name.span.format.underline);
        assert_eq!(
            name.click.as_deref(),
            Some(&Click::Screenshot(Action::Open, path.clone()))
        );
        let clickable: Vec<_> = pieces.iter().filter(|p| p.click.is_some()).collect();
        assert_eq!(clickable.len(), 5);
        for (piece, action) in clickable[1..].iter().zip(Action::ALL) {
            assert_eq!(piece.span.text, action.label());
            assert_eq!(
                piece.click.as_deref(),
                Some(&Click::Screenshot(action, path.clone()))
            );
            assert!(matches!(piece.hover.as_deref(), Some(Hover::Text(_))));
        }
        assert!(
            pieces
                .iter()
                .filter(|p| p.click.is_none())
                .all(|p| p.hover.is_none())
        );
    }

    #[test]
    fn a_disabled_upload_is_grey_with_coming_soon_and_does_nothing() {
        let path = PathBuf::from("/shots/a.png");
        let pieces = line("Saved screenshot as %s", &path, false);
        let upload = pieces
            .iter()
            .find(|p| p.span.text == "Upload")
            .expect("upload piece");
        assert!(upload.click.is_none());
        assert_eq!(upload.span.color, rgb(DISABLED));
        match upload.hover.as_deref() {
            Some(Hover::Text(spans)) => {
                assert_eq!(chat::plain(spans), crate::screenshot_upload::NOT_AVAILABLE)
            }
            other => panic!("unexpected hover {other:?}"),
        }
        assert_eq!(pieces.iter().filter(|p| p.click.is_some()).count(), 4);

        let mut actions = ScreenshotActions::new(ImageClipboard::new(idle_sink()), no_open, None);
        assert!(!actions.upload_enabled());
        assert_eq!(
            actions.run(Action::Upload, &path),
            Some(Update::Notice(
                "\u{a7}7Publishing is not available yet".into()
            ))
        );
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(actions.poll(), None);
    }

    #[test]
    fn a_pattern_without_a_placeholder_still_builds_a_line() {
        let pieces = line("Saved", Path::new("/a/b.png"), true);
        assert_eq!(pieces[0].span.text, "Saved");
        assert!(pieces.iter().any(|p| p.span.text == "b.png"));
    }

    #[test]
    fn servers_cannot_create_screenshot_clicks() {
        let pieces = chat::parse_styled(
            r#"{"text":"x","clickEvent":{"action":"screenshot","value":"/etc/passwd"}}"#,
            &chat::Translations::default(),
        );
        assert!(pieces.iter().all(|p| p.click.is_none()));
    }

    #[test]
    fn delete_removes_the_file_and_reports_it() {
        let dir = temp_dir("delete");
        let path = write_shot(&dir);
        let mut actions = actions(idle_sink(), idle_publisher(), no_open);
        assert_eq!(
            actions.run(Action::Delete, &path),
            Some(Update::Deleted(path.clone()))
        );
        assert!(!path.exists());
        assert_eq!(
            actions.run(Action::Delete, &path),
            Some(Update::Deleted(path.clone()))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_delete_keeps_the_line() {
        let dir = temp_dir("delete-dir");
        let mut actions = actions(idle_sink(), idle_publisher(), no_open);
        let update = actions.run(Action::Delete, &dir);
        assert!(matches!(update, Some(Update::Notice(_))));
        assert!(dir.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_uses_the_opener_and_reports_failures() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn counting(_: &Path) -> io::Result<()> {
            CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        let path = Path::new("/a/b.png");
        let mut ok = actions(idle_sink(), idle_publisher(), counting);
        assert_eq!(ok.run(Action::Open, path), None);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        let mut bad = actions(idle_sink(), idle_publisher(), failing_open);
        assert!(matches!(
            bad.run(Action::Open, path),
            Some(Update::Notice(_))
        ));
    }

    #[test]
    fn copy_sends_the_saved_image_to_the_clipboard() {
        let dir = temp_dir("copy");
        let path = write_shot(&dir);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = Arc::clone(&seen);
        let mut actions = actions(
            Box::new(move |shot| {
                sink_seen.lock().map_err(|_| "poisoned".to_string())?.push((
                    shot.width,
                    shot.height,
                    shot.rgba.clone(),
                ));
                Ok(())
            }),
            idle_publisher(),
            no_open,
        );
        assert_eq!(actions.run(Action::Copy, &path), None);
        assert_eq!(
            wait(&mut actions),
            Update::Notice("\u{a7}aCopied to the clipboard".into())
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].0, seen[0].1), (2, 1));
        assert_eq!(seen[0].2[..4], [255, 0, 0, 255]);
        drop(seen);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn copy_of_a_missing_file_reports_an_error() {
        let dir = temp_dir("copy-missing");
        let mut actions = actions(idle_sink(), idle_publisher(), no_open);
        assert_eq!(actions.run(Action::Copy, &dir.join("gone.png")), None);
        let update = wait(&mut actions);
        assert!(matches!(update, Update::Notice(text) if text.starts_with("\u{a7}c")));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn upload_returns_the_link_and_a_second_click_reuses_it() {
        let dir = temp_dir("upload");
        let path = write_shot(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let mut actions = actions(
            idle_sink(),
            Arc::new(move |shot: &Screenshot| {
                counted.fetch_add(1, Ordering::SeqCst);
                assert_eq!((shot.width, shot.height), (2, 1));
                Ok("https://example.com/s/abc".into())
            }),
            no_open,
        );
        assert!(matches!(
            actions.run(Action::Upload, &path),
            Some(Update::Notice(_))
        ));
        assert_eq!(
            wait(&mut actions),
            Update::Link("https://example.com/s/abc".into())
        );
        assert_eq!(
            actions.run(Action::Upload, &path),
            Some(Update::Link("https://example.com/s/abc".into()))
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_expired_link_is_uploaded_again() {
        let dir = temp_dir("upload-expired");
        let path = write_shot(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let mut actions = actions(
            idle_sink(),
            Arc::new(move |_: &Screenshot| {
                let n = counted.fetch_add(1, Ordering::SeqCst);
                Ok(format!("https://example.com/s/{n}"))
            }),
            no_open,
        );
        actions.link_lifetime = Duration::ZERO;
        actions.run(Action::Upload, &path);
        assert_eq!(
            wait(&mut actions),
            Update::Link("https://example.com/s/0".into())
        );
        assert!(matches!(
            actions.run(Action::Upload, &path),
            Some(Update::Notice(text)) if text.contains("Uploading")
        ));
        assert_eq!(
            wait(&mut actions),
            Update::Link("https://example.com/s/1".into())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_upload_can_be_retried() {
        let dir = temp_dir("upload-fail");
        let path = write_shot(&dir);
        let mut actions = actions(idle_sink(), idle_publisher(), no_open);
        actions.run(Action::Upload, &path);
        assert_eq!(wait(&mut actions), Update::Notice("\u{a7}coffline".into()));
        assert!(matches!(
            actions.run(Action::Upload, &path),
            Some(Update::Notice(text)) if text.contains("Uploading")
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn running_actions_needs_no_network_handle() {
        let dir = temp_dir("local-only");
        let path = write_shot(&dir);
        let mut actions = actions(idle_sink(), idle_publisher(), no_open);
        actions.run(Action::Open, &path);
        actions.run(Action::Delete, &path);
        assert!(!path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
