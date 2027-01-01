#![allow(unsafe_code)]

use std::cell::Cell;
use std::mem::{offset_of, size_of};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows_sys::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{
    CACHE_RELATIONSHIP, GetLogicalProcessorInformationEx, GetProductInfo,
    GetSystemCpuSetInformation, GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW,
    RelationCache, SYSTEM_CPU_SET_INFORMATION, SYSTEM_CPU_SET_INFORMATION_0_0,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows_sys::Win32::System::SystemServices::{
    HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessorNumberEx, GetCurrentThread, GetProcessAffinityMask,
    SetThreadPriority, SetThreadSelectedCpuSets, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows_sys::core::BOOL;

use crate::cache_groups::Cache;
use crate::cores::HardwareThread;
use crate::trim::is_short;

pub fn process_memory() -> Option<u64> {
    memory_counters().map(|counters| counters.WorkingSetSize as u64)
}

pub fn private_memory() -> Option<u64> {
    memory_counters().map(|counters| counters.PagefileUsage as u64)
}

fn memory_counters() -> Option<PROCESS_MEMORY_COUNTERS> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    // SAFETY: the pseudo handle from GetCurrentProcess is always valid, `counters` is a live
    // struct whose `cb` field holds its exact size, and the call only writes into it.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (ok != 0).then_some(counters)
}

/// Windows counts it too (`PeakWorkingSetSize`), but no report has ever had it there.
pub fn peak_memory() -> Option<u64> {
    None
}

/// Windows keeps the name in its registry only. The reports use `PROCESSOR_IDENTIFIER` instead.
pub fn cpu() -> Option<crate::Cpu> {
    None
}

pub fn current_cpu() -> Option<u32> {
    let mut current = PROCESSOR_NUMBER::default();
    // SAFETY: `current` is a live struct that the call only writes into.
    unsafe { GetCurrentProcessorNumberEx(&mut current) };
    Some(cpu_number(current.Group, current.Number))
}

pub fn total_memory() -> Option<u64> {
    memory_status().map(|status| status.ullTotalPhys)
}

pub fn memory_is_short() -> bool {
    memory_status().is_some_and(|status| is_short(status.ullAvailPhys, status.ullTotalPhys))
}

/// The graphics driver allocates from the process heaps, which keep freed memory in their caches.
pub fn release_system_heap() {
    let wanted = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
        Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        Flags: 0,
    };
    // SAFETY: a null heap means every heap of the process, `wanted` is a live struct of the given
    // size that the call only reads, and it may be made at any time from any thread.
    unsafe {
        HeapSetInformation(
            null_mut(),
            HeapOptimizeResources,
            (&raw const wanted).cast(),
            size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
        )
    };
}

fn memory_status() -> Option<MEMORYSTATUSEX> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    // SAFETY: `status` is a live struct whose `dwLength` field holds its exact size, and the
    // call only writes into it.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status)
}

pub fn version() -> Option<crate::WindowsVersion> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        dwMajorVersion: 0,
        dwMinorVersion: 0,
        dwBuildNumber: 0,
        dwPlatformId: 0,
        szCSDVersion: [0; 128],
    };
    // SAFETY: `info` is a live struct whose size field holds its exact size, and the call only writes into it.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != 0 {
        return None;
    }
    let mut product = 0;
    // SAFETY: `product` is a live u32 that the call writes to; the other arguments are plain numbers.
    let known =
        unsafe { GetProductInfo(info.dwMajorVersion, info.dwMinorVersion, 0, 0, &mut product) };
    Some(crate::WindowsVersion {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
        product: if known != 0 { product } else { 0 },
    })
}

pub fn system_version() -> Option<crate::SystemVersion> {
    version().map(|windows| crate::SystemVersion {
        major: windows.major,
        minor: windows.minor,
        patch: windows.build,
    })
}

pub fn lower_current_thread() -> std::io::Result<()> {
    // SAFETY: the pseudo handle from GetCurrentThread is always valid for the calling thread,
    // and SetThreadPriority only changes that thread's scheduling priority.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

type GetProcessDefaultCpuSets = unsafe extern "system" fn(HANDLE, *mut u32, u32, *mut u32) -> BOOL;

/// Asked for while the game runs, because Wine and Proton do not have it: linked in, the first call
/// would end the game there.
fn default_cpu_sets() -> Option<GetProcessDefaultCpuSets> {
    static FOUND: OnceLock<Option<GetProcessDefaultCpuSets>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let library = c"kernel32.dll".as_ptr().cast();
        let name = c"GetProcessDefaultCpuSets".as_ptr().cast();
        // SAFETY: both names end with a zero, and kernel32 stays loaded as long as the process runs.
        let found = unsafe { GetProcAddress(GetModuleHandleA(library), name) }?;
        // SAFETY: the function has had these parameters since Windows 10 brought it.
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetProcessDefaultCpuSets>(
                found,
            )
        })
    })
}

/// Whether nobody has limited this process to some of the processors, with an affinity mask or with
/// CPU sets, which is what Process Lasso uses. Where the system cannot say, threads stay as they are.
pub fn may_place() -> bool {
    let Some(default_cpu_sets) = default_cpu_sets() else {
        return false;
    };
    let mut sets = 0;
    // SAFETY: the pseudo handle from GetCurrentProcess is always valid, and with no buffer the call
    // only writes the number of sets into `sets`.
    unsafe { default_cpu_sets(GetCurrentProcess(), null_mut(), 0, &mut sets) };
    sets == 0 && affinity_limit().is_none()
}

/// CPU sets are a preference: the thread still runs elsewhere when Windows needs it to, and threads
/// that it starts do not inherit them. They would override the sets of a tool, so they go away when
/// one steps in.
pub fn keep_frame_thread_in(cpus: &[u32]) {
    thread_local! {
        static PLACED: Cell<bool> = const { Cell::new(false) };
    }
    let place = may_place();
    if place == PLACED.replace(place) {
        return;
    }
    let ids: Vec<u32> = if place {
        cpu_sets()
            .iter()
            .filter(|set| cpus.contains(&cpu_number(set.Group, set.LogicalProcessorIndex)))
            .map(|set| set.Id)
            .collect()
    } else {
        Vec::new()
    };
    let list = if ids.is_empty() { null() } else { ids.as_ptr() };
    // SAFETY: the pseudo handle from GetCurrentThread is always valid, and `list` is either null,
    // which clears the sets, or points to `ids.len()` live numbers that the call only reads.
    let ok = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), list, ids.len() as u32) };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        log::debug!("cannot choose the cache group of a thread: {error}");
    }
}

pub fn keep_worker_in(cpus: &[u32]) {
    keep_frame_thread_in(cpus);
}

/// Windows gives faster cores of the same kind a higher scheduling class. The best core tells how
/// fast its chiplet is.
pub fn rank(cpus: &[u32]) -> u32 {
    cpu_sets()
        .iter()
        .filter(|set| cpus.contains(&cpu_number(set.Group, set.LogicalProcessorIndex)))
        // SAFETY: both variants of the union hold only integers, and the call filled all of it.
        .map(|set| u32::from(unsafe { set.Anonymous2.SchedulingClass }))
        .max()
        .unwrap_or(0)
}

/// Windows numbers processors within groups of 64.
fn cpu_number(group: u16, number: u8) -> u32 {
    u32::from(group) * 64 + u32::from(number)
}

fn cpu_sets() -> Vec<SYSTEM_CPU_SET_INFORMATION_0_0> {
    let entry = size_of::<SYSTEM_CPU_SET_INFORMATION>();
    let mut bytes = 0;
    // SAFETY: with no buffer and length 0 the call only writes the size it needs into `bytes`; a
    // null process means no process in particular.
    unsafe { GetSystemCpuSetInformation(null_mut(), 0, &mut bytes, null_mut(), 0) };
    let mut sets = vec![SYSTEM_CPU_SET_INFORMATION::default(); bytes as usize / entry];
    let length = (sets.len() * entry) as u32;
    // SAFETY: `sets` is a live, aligned buffer of `length` bytes and the call writes at most that
    // many into it.
    let ok =
        unsafe { GetSystemCpuSetInformation(sets.as_mut_ptr(), length, &mut bytes, null_mut(), 0) };
    // A later Windows may use longer entries, which this layout would misread.
    if ok == 0 || sets.iter().any(|set| set.Size as usize != entry) {
        return Vec::new();
    }
    // SAFETY: `CpuSet` is the only variant of the union and holds only integers.
    let known = sets.iter().map(|set| unsafe { set.Anonymous.CpuSet });
    known.collect()
}

/// The processors that the player or a tool limited this process to, if any. Processes that span
/// several groups of 64 processors have no such mask.
fn affinity_limit() -> Option<usize> {
    let (mut process, mut system) = (0, 0);
    // SAFETY: the pseudo handle from GetCurrentProcess is always valid, and the call only writes
    // into the two live numbers.
    let ok = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) };
    (ok != 0 && process != system).then_some(process)
}

pub fn hardware_threads() -> Vec<HardwareThread> {
    let limit = affinity_limit();
    cpu_sets()
        .iter()
        .filter(|set| limit.is_none_or(|mask| (mask >> set.LogicalProcessorIndex) & 1 == 1))
        .map(|set| HardwareThread {
            cpu: cpu_number(set.Group, set.LogicalProcessorIndex),
            core: cpu_number(set.Group, set.CoreIndex),
            speed: u32::from(set.EfficiencyClass),
        })
        .collect()
}

pub fn l3_caches(_threads: &[HardwareThread]) -> Vec<Cache> {
    const HEADER: usize = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let mut bytes = 0;
    // SAFETY: with no buffer the call only writes the size it needs into `bytes`.
    unsafe { GetLogicalProcessorInformationEx(RelationCache, null_mut(), &mut bytes) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
    // SAFETY: `buffer` is live, aligned and at least `bytes` long, and the call writes at most that
    // many bytes into it.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(RelationCache, buffer.as_mut_ptr().cast(), &mut bytes)
    };
    let end = if ok == 0 {
        0
    } else {
        (bytes as usize).min(buffer.len() * size_of::<u64>())
    };
    let mut caches = Vec::new();
    let mut offset = 0;
    // The entries have different lengths, and each one says how long it is.
    while offset + HEADER + size_of::<CACHE_RELATIONSHIP>() <= end {
        // SAFETY: the loop condition keeps both reads inside the part of `buffer` that was written,
        // and both types hold only integers, for which any bytes are valid.
        let (size, cache) = unsafe {
            let entry = buffer.as_ptr().cast::<u8>().add(offset);
            let size = entry.add(offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size));
            (
                size.cast::<u32>().read_unaligned(),
                entry
                    .add(HEADER)
                    .cast::<CACHE_RELATIONSHIP>()
                    .read_unaligned(),
            )
        };
        if cache.Level == 3 {
            // SAFETY: both variants of the union start with this struct of integers.
            let members = unsafe { cache.Anonymous.GroupMask };
            caches.push(Cache {
                cpus: (0..usize::BITS as u8)
                    .filter(|&number| (members.Mask >> number) & 1 == 1)
                    .map(|number| cpu_number(members.Group, number))
                    .collect(),
                bytes: u64::from(cache.CacheSize),
            });
        }
        if size == 0 {
            break;
        }
        offset += size as usize;
    }
    caches
}

pub fn on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 0,
        BatteryLifePercent: 0,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: `status` is a live struct and the call only writes into it.
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    ok != 0 && status.ACLineStatus == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_uses_some_memory_below_the_machine_total() {
        let used = process_memory().unwrap_or(0);
        let total = total_memory().unwrap_or(0);
        assert!(used > 0);
        assert!(total > used);
    }

    /// Run under Wine too, this ends the process if the function is linked in.
    #[test]
    fn threads_are_placed_only_where_windows_knows_the_sets_of_a_process() {
        let known = default_cpu_sets().is_some();
        assert_eq!(known, !is_wine());
        assert!(known || !may_place());
        keep_frame_thread_in(&[0]);
    }

    fn is_wine() -> bool {
        // SAFETY: both names end with a zero, and ntdll is loaded in every process.
        let version = unsafe {
            let library = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            GetProcAddress(library, c"wine_get_version".as_ptr().cast())
        };
        version.is_some()
    }
}
