#![allow(unsafe_code)]

use std::ffi::{CStr, c_int, c_void};
use std::io;
use std::mem::{MaybeUninit, size_of};
use std::ptr::null_mut;

/// The number Activity Monitor shows as "Memory". On Apple silicon it includes the Metal buffers and
/// textures of the process, which live in the same RAM.
pub fn process_memory() -> Option<u64> {
    usage().map(|usage| usage.ri_phys_footprint)
}

pub fn private_memory() -> Option<u64> {
    process_memory()
}

pub fn peak_memory() -> Option<u64> {
    usage().map(|usage| usage.ri_lifetime_max_phys_footprint)
}

fn usage() -> Option<libc::rusage_info_v4> {
    let pid = c_int::try_from(std::process::id()).ok()?;
    let mut usage = MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `usage` is a live buffer of the type that flavor V4 stands for, and the call only
    // writes into it.
    let result =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) };
    // SAFETY: the struct holds only integers, so it is valid from its zeroed start on.
    (result == 0).then(|| unsafe { usage.assume_init() })
}

pub fn total_memory() -> Option<u64> {
    sysctl_number(c"hw.memsize")
}

/// The system rates the memory pressure itself: 1 is normal, 2 a warning and 4 critical.
pub fn memory_is_short() -> bool {
    sysctl_number(c"kern.memorystatus_vm_pressure_level").is_some_and(|level| level >= 2)
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Metal and the other frameworks allocate from the system's zones, which keep freed memory.
pub fn release_system_heap() {
    // SAFETY: a null zone means every zone and goal 0 as much as possible; the call may be made at
    // any time from any thread.
    unsafe { malloc_zone_pressure_relief(null_mut(), 0) };
}

/// Integers in sysctl are 4 or 8 bytes long. Every Mac is little-endian, so both kinds read
/// correctly into a zeroed `u64`.
fn sysctl_number(name: &CStr) -> Option<u64> {
    let mut value = 0u64;
    let mut size = size_of::<u64>();
    // SAFETY: `name` ends with a nul byte, `size` holds the exact size of `value`, and the call
    // writes at most that many bytes.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut value).cast(),
            &raw mut size,
            null_mut(),
            0,
        )
    };
    (result == 0 && matches!(size, 4 | 8)).then_some(value)
}

fn sysctl_text(name: &CStr) -> Option<String> {
    let mut text = [0u8; 128];
    let mut size = text.len();
    // SAFETY: `name` ends with a nul byte, `size` holds the exact size of `text`, and the call
    // writes at most that many bytes.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            text.as_mut_ptr().cast(),
            &raw mut size,
            null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    let text = CStr::from_bytes_until_nul(&text).ok()?.to_str().ok()?;
    Some(text.trim().to_string())
}

pub fn system_version() -> Option<crate::SystemVersion> {
    crate::parse_version(&sysctl_text(c"kern.osproductversion")?)
}

pub fn cpu() -> Option<crate::Cpu> {
    Some(crate::Cpu {
        name: sysctl_text(c"machdep.cpu.brand_string")?,
        threads: usize::try_from(sysctl_number(c"hw.logicalcpu")?).ok()?,
    })
}

/// macOS names a CPU only from version 11 on, and the number is for measuring only.
pub fn current_cpu() -> Option<u32> {
    None
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative_priority: c_int) -> c_int;
}

/// `QOS_CLASS_UTILITY`: work the player does not wait for. Apple silicon prefers its efficiency
/// cores for it and uses the performance cores that are free.
pub fn lower_current_thread() -> io::Result<()> {
    set_quality_of_service(0x11)
}

/// `QOS_CLASS_USER_INTERACTIVE`: the class of the main thread of an app. A new thread starts one
/// below it and may be put on an efficiency core.
pub fn raise_frame_thread() -> io::Result<()> {
    set_quality_of_service(0x21)
}

fn set_quality_of_service(class: u32) -> io::Result<()> {
    // SAFETY: the call takes plain numbers and changes only the scheduling of the calling thread.
    match unsafe { pthread_set_qos_class_self_np(class, 0) } {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

/// Level 0 is the fastest kind of core on Apple silicon. Intel Macs have no levels.
pub fn cores() -> Option<crate::cores::Cores> {
    let number = |name| sysctl_number(name).and_then(|value| usize::try_from(value).ok());
    let physical = number(c"hw.physicalcpu")?;
    Some(crate::cores::Cores {
        logical: number(c"hw.logicalcpu")?,
        physical,
        fast: number(c"hw.perflevel0.physicalcpu").unwrap_or(physical),
    })
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSGetTimeRemainingEstimate() -> f64;
}

/// The system answers with the seconds left, -1 while it still works them out, or -2 when the Mac
/// draws from a charger or has no battery.
pub fn on_battery() -> bool {
    const UNLIMITED: f64 = -2.0;
    // SAFETY: the call takes no arguments and returns a plain number.
    unsafe { IOPSGetTimeRemainingEstimate() > UNLIMITED }
}
