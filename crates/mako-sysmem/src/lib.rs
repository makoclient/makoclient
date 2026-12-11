pub mod background;
#[allow(unsafe_code)]
pub mod helpers;
pub mod power;
pub mod threads;
#[cfg(windows)]
mod windows;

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
