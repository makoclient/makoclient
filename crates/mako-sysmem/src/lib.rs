pub mod background;
#[allow(unsafe_code)]
pub mod helpers;
pub mod power;
pub mod threads;
#[cfg(windows)]
mod windows;

/// Makes the allocator (mimalloc, the client's global one) return freed
/// memory to the system now, including the heaps of threads that ended.
/// Without it a closed world's pages stay in the process for a long while.
#[allow(unsafe_code)]
pub fn release_freed_memory() {
    // SAFETY: `mi_collect` takes no pointers and may be called at any time from any thread.
    unsafe { libmimalloc_sys::mi_collect(true) };
}

#[cfg(windows)]
pub fn process_memory() -> Option<u64> {
    windows::process_memory()
}

#[cfg(windows)]
pub fn total_memory() -> Option<u64> {
    windows::total_memory()
}

#[cfg(not(windows))]
pub fn process_memory() -> Option<u64> {
    None
}

#[cfg(not(windows))]
pub fn total_memory() -> Option<u64> {
    None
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

#[cfg(target_os = "linux")]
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

#[cfg(not(target_os = "linux"))]
pub fn thread_cpu_time() -> Option<std::time::Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
