use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use thiserror::Error;

pub const REPORT_VERSION: &str = "1.21.11";
const MIN_JAVA: u32 = 21;
const REPORT_FILES: [&str; 3] = ["blocks.json", "items.json", "registries.json"];
const REQUIRED_FILES: [&str; 2] = ["blocks.json", "items.json"];
const MAX_REPORT_BYTES: u64 = 256 * 1024 * 1024;
const RUN_LIMIT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(100);
const LOG_TAIL: usize = 600;

#[derive(Debug, Error)]
pub enum ReportError {
    #[error(
        "Minecraft 1.21.11 needs Java {MIN_JAVA} or newer once, to build its block list. {0} Install Java {MIN_JAVA} (for example Temurin from adoptium.net), then press Play again."
    )]
    NoJava(String),
    #[error("Mojang's data generator failed: {0}")]
    Generator(String),
    #[error("the data generator did not write {0}")]
    Missing(&'static str),
    #[error("{0} is larger than {MAX_REPORT_BYTES} bytes")]
    TooLarge(String),
    #[error("download was cancelled")]
    Cancelled,
    #[error("disk error: {0}")]
    Io(#[from] std::io::Error),
}

pub fn required(version_id: &str) -> bool {
    version_id == REPORT_VERSION
}

pub fn reports_dir(minecraft_dir: &Path, version_id: &str) -> PathBuf {
    minecraft_dir
        .join("versions")
        .join(version_id)
        .join("reports")
}

pub fn present(minecraft_dir: &Path, version_id: &str) -> bool {
    let dir = reports_dir(minecraft_dir, version_id);
    REQUIRED_FILES.iter().all(|name| dir.join(name).is_file())
}

pub fn parse_java_major(output: &str) -> Option<u32> {
    let after = output.split("version \"").nth(1)?;
    let raw = after.split('"').next()?;
    let mut parts = raw.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn java_major(java: &Path) -> Option<u32> {
    let output = quiet(Command::new(java).arg("-version")).output().ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    parse_java_major(&text)
}

fn candidates() -> Vec<PathBuf> {
    let exe = format!("java{}", std::env::consts::EXE_SUFFIX);
    let mut list = Vec::new();
    if let Some(value) = std::env::var_os("MAKO_JAVA").filter(|v| !v.is_empty()) {
        list.push(PathBuf::from(value));
    }
    if let Some(value) = std::env::var_os("JAVA_HOME").filter(|v| !v.is_empty()) {
        list.push(PathBuf::from(value).join("bin").join(&exe));
    }
    list.push(PathBuf::from(exe));
    list
}

pub fn find_java() -> Result<PathBuf, ReportError> {
    let mut found = None;
    for path in candidates() {
        match java_major(&path) {
            Some(major) if major >= MIN_JAVA => return Ok(path),
            Some(major) => found = Some(major),
            None => {}
        }
    }
    Err(ReportError::NoJava(match found {
        Some(major) => format!("The Java on this computer is version {major}."),
        None => "No Java was found on this computer.".to_string(),
    }))
}

fn log_tail(path: &Path) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let mut text = String::new();
    let _ = file.read_to_string(&mut text);
    let text = text.trim();
    let start = text
        .char_indices()
        .rev()
        .nth(LOG_TAIL)
        .map_or(0, |(index, _)| index);
    text[start..].to_string()
}

pub fn generate(
    java: &Path,
    server_jar: &Path,
    work_dir: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, ReportError> {
    let output = work_dir.join("generated");
    let log_path = work_dir.join("generator.log");
    let log = File::create(&log_path)?;
    let mut child = quiet(
        Command::new(java)
            .current_dir(work_dir)
            .arg("-DbundlerMainClass=net.minecraft.data.Main")
            .arg("-jar")
            .arg(server_jar)
            .arg("--reports")
            .arg("--output")
            .arg(&output)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log),
    )
    .spawn()?;
    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ReportError::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > RUN_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ReportError::Generator("it took too long".into()));
        }
        std::thread::sleep(POLL);
    };
    if !status.success() {
        return Err(ReportError::Generator(format!(
            "exit {}. {}",
            status.code().map_or("unknown".into(), |c| c.to_string()),
            log_tail(&log_path)
        )));
    }
    Ok(output.join("reports"))
}

pub fn install(generated: &Path, dest: &Path) -> Result<(), ReportError> {
    for name in REQUIRED_FILES {
        if !generated.join(name).is_file() {
            return Err(ReportError::Missing(name));
        }
    }
    for name in REPORT_FILES {
        if let Ok(meta) = fs::metadata(generated.join(name))
            && meta.len() > MAX_REPORT_BYTES
        {
            return Err(ReportError::TooLarge(name.to_string()));
        }
    }
    let staging = dest.with_file_name("reports.new");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    for name in REPORT_FILES {
        let path = generated.join(name);
        if path.is_file() {
            fs::copy(&path, staging.join(name))?;
        }
    }
    let _ = fs::remove_dir_all(dest);
    fs::rename(&staging, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_java_major_version() {
        assert_eq!(
            parse_java_major("openjdk version \"25.0.4.1\" 2026-08-18 LTS\nOpenJDK Runtime"),
            Some(25)
        );
        assert_eq!(
            parse_java_major("openjdk version \"21\" 2023-09-19"),
            Some(21)
        );
        assert_eq!(parse_java_major("openjdk version \"21-ea\" 2023"), Some(21));
        assert_eq!(
            parse_java_major("java version \"1.8.0_301\"\nJava(TM) SE"),
            Some(8)
        );
        assert_eq!(parse_java_major("not java"), None);
        assert_eq!(parse_java_major("version \"\""), None);
    }

    #[test]
    fn only_1_21_11_needs_reports() {
        assert!(required("1.21.11"));
        assert!(!required("1.8.9"));
    }

    #[test]
    fn installs_generated_reports_next_to_the_version() {
        let root = tempfile::tempdir().unwrap();
        let generated = root.path().join("generated/reports");
        fs::create_dir_all(&generated).unwrap();
        fs::write(generated.join("blocks.json"), b"{}").unwrap();
        let dest = reports_dir(root.path(), "1.21.11");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        assert!(matches!(
            install(&generated, &dest),
            Err(ReportError::Missing("items.json"))
        ));
        assert!(!present(root.path(), "1.21.11"));
        fs::write(generated.join("items.json"), b"{}").unwrap();
        fs::write(generated.join("packets.json"), b"{}").unwrap();
        install(&generated, &dest).unwrap();
        assert!(present(root.path(), "1.21.11"));
        assert!(!dest.join("packets.json").exists());
        install(&generated, &dest).unwrap();
        assert!(present(root.path(), "1.21.11"));
        assert!(!dest.with_file_name("reports.new").exists());
    }

    #[test]
    fn a_missing_java_fails_to_start() {
        let cancel = AtomicBool::new(false);
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("no-such-java");
        let result = generate(
            &missing,
            &root.path().join("server.jar"),
            root.path(),
            &cancel,
        );
        assert!(matches!(result, Err(ReportError::Io(_))));
    }
}
