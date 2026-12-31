use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

struct Queue {
    waiting: VecDeque<(PathBuf, Vec<u8>)>,
    writing: Option<PathBuf>,
    worker: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    waiting: VecDeque::new(),
    writing: None,
    worker: false,
});
static ASKED: Condvar = Condvar::new();
static WRITTEN: Condvar = Condvar::new();

pub fn save_behind(path: &Path, bytes: Vec<u8>) {
    let mut queue = lock();
    let asked = queue
        .waiting
        .iter()
        .position(|(waiting, _)| waiting == path);
    match asked.and_then(|index| queue.waiting.get_mut(index)) {
        Some((_, waiting)) => *waiting = bytes,
        None => queue.waiting.push_back((path.to_path_buf(), bytes)),
    }
    if !queue.worker {
        queue.worker = std::thread::Builder::new()
            .name("mako-save".into())
            .spawn(write_waiting)
            .is_ok();
    }
    if queue.worker {
        ASKED.notify_one();
        return;
    }
    while let Some((path, bytes)) = queue.waiting.pop_front() {
        write(&path, &bytes);
    }
}

/// Returns once no write of `path` is left, so that a read or another write sees the last save.
pub fn settle(path: &Path) {
    let mut queue = lock();
    while queue.writing.as_deref() == Some(path)
        || queue.waiting.iter().any(|(waiting, _)| waiting == path)
    {
        queue = WRITTEN.wait(queue).unwrap_or_else(PoisonError::into_inner);
    }
}

pub fn settle_all() {
    let mut queue = lock();
    while queue.writing.is_some() || !queue.waiting.is_empty() {
        queue = WRITTEN.wait(queue).unwrap_or_else(PoisonError::into_inner);
    }
}

fn lock() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_waiting() {
    let mut queue = lock();
    loop {
        let Some((path, bytes)) = queue.waiting.pop_front() else {
            queue = ASKED.wait(queue).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        queue.writing = Some(path.clone());
        drop(queue);
        write(&path, &bytes);
        queue = lock();
        queue.writing = None;
        WRITTEN.notify_all();
    }
}

fn write(path: &Path, bytes: &[u8]) {
    if let Err(error) = replace(path, bytes) {
        log::warn!("cannot save {}: {error}", path.display());
    }
}

fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".saving");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(temp, path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_last_save_is_what_the_file_holds() {
        let dir = folder("last");
        let path = dir.join("deep").join("options.txt");
        for step in 0..100 {
            save_behind(&path, step.to_string().into_bytes());
        }
        settle(&path);
        assert_eq!(std::fs::read(&path).unwrap(), b"99");
        assert!(!dir.join("deep").join("options.txt.saving").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_save_that_cannot_be_written_does_not_hold_up_the_next() {
        let dir = folder("taken");
        let taken = dir.join("taken");
        std::fs::create_dir(&taken).unwrap();
        let path = dir.join("mods.json");
        save_behind(&taken, b"a".to_vec());
        save_behind(&path, b"b".to_vec());
        settle_all();
        assert_eq!(std::fs::read(&path).unwrap(), b"b");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
