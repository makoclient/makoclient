pub mod alert;
pub mod background;
pub mod cache_groups;
pub mod cores;
#[cfg(windows)]
pub mod desktop;
#[allow(unsafe_code)]
pub mod helpers;
pub mod keyboard;
pub mod motion;
pub mod power;
pub mod quit;
#[cfg(any(windows, test))]
pub mod raw_mouse;
pub mod threads;
mod trim;
#[cfg(windows)]
pub mod user_secret;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as os;
#[cfg(target_os = "macos")]
use self::macos as os;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use self::other as os;
#[cfg(windows)]
use self::windows as os;

pub use trim::{memory_is_short, release_freed_memory, start_returning_memory};

/// The memory this process holds in RAM now.
pub fn process_memory() -> Option<u64> {
    os::process_memory()
}

/// The memory that only this process holds: the commit charge on Windows, anonymous pages in RAM on Linux.
pub fn private_memory() -> Option<u64> {
    os::private_memory()
}

/// The most this process has held in RAM at once. `None` on Windows.
pub fn peak_memory() -> Option<u64> {
    os::peak_memory()
}

/// The RAM of the machine that the system can use.
pub fn total_memory() -> Option<u64> {
    os::total_memory()
}

/// The processor as its maker names it, such as `AMD Ryzen 7 5800X 8-Core Processor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub name: String,
    /// The hardware threads the system runs, also those this process may not use.
    pub threads: usize,
}

/// `None` on Windows, and on Linux where the kernel does not know the name (most ARM processors).
pub fn cpu() -> Option<Cpu> {
    os::cpu()
}

/// What Windows says about itself: the version `RtlGetVersion` reports (it is not changed by compatibility
/// shims) and the product type from `GetProductInfo`, which names the edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub product: u32,
}

#[cfg(windows)]
pub fn windows_version() -> Option<WindowsVersion> {
    windows::version()
}

#[cfg(not(windows))]
pub fn windows_version() -> Option<WindowsVersion> {
    None
}

/// The edition a `GetProductInfo` product type stands for. Only the editions a player can have are named.
pub fn windows_edition(product: u32) -> &'static str {
    match product {
        0x62..=0x65 => "Home",
        0x30 | 0x31 | 0xA1 | 0xA2 => "Pro",
        0x04 | 0x1B | 0x46 | 0x7D | 0x7E => "Enterprise",
        0x79 | 0x7A | 0xA4 | 0xA5 => "Education",
        _ => "Other",
    }
}

/// A version number that can be compared: the Windows version (`patch` is the build), the Linux kernel release
/// or the macOS product version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SystemVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

pub fn system_version() -> Option<SystemVersion> {
    os::system_version()
}

/// Reads `7.3.8-300.fc45.x86_64`, `15.1.1` or `26.0`: parts that are missing count as 0.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn parse_version(text: &str) -> Option<SystemVersion> {
    let mut parts = text.trim().splitn(3, '.').map(|part| {
        let end = part.find(|c: char| !c.is_ascii_digit());
        part[..end.unwrap_or(part.len())].parse::<u32>().ok()
    });
    Some(SystemVersion {
        major: parts.next()??,
        minor: parts.next().flatten().unwrap_or(0),
        patch: parts.next().flatten().unwrap_or(0),
    })
}

/// The CPU time the calling thread has used.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
pub fn thread_cpu_time() -> Option<std::time::Duration> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given, which lives on this stack frame.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut now) };
    (result == 0).then(|| {
        std::time::Duration::new(
            u64::try_from(now.tv_sec).unwrap_or(0),
            u32::try_from(now.tv_nsec).unwrap_or(0),
        )
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn thread_cpu_time() -> Option<std::time::Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_process_uses_some_memory_below_the_machine_total() {
        let used = process_memory().unwrap_or(0);
        let total = total_memory().unwrap_or(0);
        assert!(used > 0);
        assert!(total > used);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_peak_is_at_least_what_was_held_before_it_was_read() {
        let used = process_memory().unwrap_or(0);
        // The kernel adds pages up per processor, so two readings differ by a little.
        assert!(peak_memory().unwrap_or(0) + (8 << 20) >= used);
    }

    #[test]
    fn versions_are_read_from_kernel_releases_and_product_versions() {
        let version = |major, minor, patch| {
            Some(SystemVersion {
                major,
                minor,
                patch,
            })
        };
        assert_eq!(parse_version("7.3.8-300.fc45.x86_64\n"), version(7, 3, 8));
        assert_eq!(parse_version("6.17-rc2"), version(6, 17, 0));
        assert_eq!(parse_version("15.1.1"), version(15, 1, 1));
        assert_eq!(parse_version("26"), version(26, 0, 0));
        assert_eq!(parse_version("unknown"), None);
        assert!(version(15, 0, 0) > version(14, 6, 1));
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_system_has_a_version() {
        assert!(system_version().is_some_and(|version| version.major > 0));
    }

    #[test]
    fn the_editions_a_player_has_are_named() {
        assert_eq!(windows_edition(0x65), "Home");
        assert_eq!(windows_edition(0x62), "Home");
        assert_eq!(windows_edition(0x30), "Pro");
        assert_eq!(windows_edition(0x04), "Enterprise");
        assert_eq!(windows_edition(0x79), "Education");
        assert_eq!(windows_edition(0x7), "Other");
    }
}
