#![allow(unsafe_code)]

use std::fs;
use std::io;
use std::path::Path;

use crate::cache_groups::Cache;
use crate::cores::HardwareThread;
use crate::trim::is_short;

const CPUS: &str = "/sys/devices/system/cpu";

pub fn process_memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/self/statm").ok()?;
    let resident: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf takes a plain number and only looks up a value.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    resident.checked_mul(u64::try_from(page).ok()?)
}

pub fn private_memory() -> Option<u64> {
    meminfo(&fs::read_to_string("/proc/self/status").ok()?, "RssAnon")
}

pub fn peak_memory() -> Option<u64> {
    meminfo(&fs::read_to_string("/proc/self/status").ok()?, "VmHWM")
}

pub fn total_memory() -> Option<u64> {
    meminfo(&fs::read_to_string("/proc/meminfo").ok()?, "MemTotal")
}

pub fn memory_is_short() -> bool {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    match (meminfo(&text, "MemAvailable"), meminfo(&text, "MemTotal")) {
        (Some(available), Some(total)) => is_short(available, total),
        _ => false,
    }
}

/// The graphics driver allocates from the C library, which keeps freed memory for itself.
#[cfg(target_env = "gnu")]
pub fn release_system_heap() {
    // SAFETY: malloc_trim takes a plain number and may be called at any time from any thread.
    unsafe { libc::malloc_trim(0) };
}

#[cfg(not(target_env = "gnu"))]
pub fn release_system_heap() {}

/// Where the system hands out 2 MiB pages by itself, a few KiB in use can hold 2 MiB of RAM. The
/// speed they bring is not worth that on a machine with 4 GB, so this process opts out there.
pub fn use_small_pages_on_small_machines() {
    const SMALL: u64 = 6 << 30;
    if total_memory().is_none_or(|total| total >= SMALL) {
        return;
    }
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: this prctl takes four plain numbers and only sets a flag of this process.
    unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, on, unused, unused, unused) };
}

/// The bytes behind `name` in `/proc/meminfo` or `/proc/self/status`, whose sizes are in KiB.
fn meminfo(text: &str, name: &str) -> Option<u64> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
    let kib: u64 = value.trim().trim_end_matches("kB").trim().parse().ok()?;
    kib.checked_mul(1024)
}

pub fn cpu() -> Option<crate::Cpu> {
    cpuinfo(&fs::read_to_string("/proc/cpuinfo").ok()?)
}

fn cpuinfo(text: &str) -> Option<crate::Cpu> {
    let (_, name) = text
        .lines()
        .find_map(|line| line.strip_prefix("model name"))?
        .split_once(':')?;
    let threads = text.lines().filter(|line| line.starts_with("processor"));
    Some(crate::Cpu {
        name: name.trim().to_string(),
        threads: threads.count(),
    })
}

pub fn system_version() -> Option<crate::SystemVersion> {
    crate::parse_version(&fs::read_to_string("/proc/sys/kernel/osrelease").ok()?)
}

pub fn current_cpu() -> Option<u32> {
    // SAFETY: sched_getcpu takes no arguments and only returns the current CPU, or -1.
    u32::try_from(unsafe { libc::sched_getcpu() }).ok()
}

pub fn lower_current_thread() -> io::Result<()> {
    use_batch_scheduling();
    lower_priority()
}

/// A batch thread does not interrupt a running one when it wakes up, so a worker that gets a job
/// waits for a free core instead of pushing a frame thread off its own. Without it the worker only
/// runs at a lower priority, so a refusal is not an error.
fn use_batch_scheduling() {
    // SAFETY: sched_getscheduler only returns the policy; 0 is the calling thread.
    if unsafe { libc::sched_getscheduler(0) } != libc::SCHED_OTHER {
        return;
    }
    // SAFETY: the struct holds only integers and time values, for which zero is valid.
    let param: libc::sched_param = unsafe { std::mem::zeroed() };
    // SAFETY: `param` is a live struct that the call only reads; 0 is the calling thread.
    unsafe { libc::sched_setscheduler(0, libc::SCHED_BATCH, &raw const param) };
}

fn lower_priority() -> io::Result<()> {
    const NICE: libc::c_int = 5;
    // SAFETY: gettid takes no arguments and only returns the id of the calling thread.
    let tid = unsafe { libc::gettid() };
    // SAFETY: getpriority only reads its integer arguments; on Linux a thread id selects one thread.
    let current = unsafe { libc::getpriority(libc::PRIO_PROCESS, tid as libc::id_t) };
    // A thread that is already at least this nice (the game started under `nice -n 10`) must stay
    // so: raising its priority again needs privileges the process does not have and would fail.
    // getpriority returns -1 on error too, but then the thread is not "nicer" and we try anyway.
    if current >= NICE {
        return Ok(());
    }
    // SAFETY: as above.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, NICE) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The processors the calling thread may run on, in rising order.
fn affinity() -> Option<Vec<u32>> {
    // SAFETY: cpu_set_t holds only integers, for which zero is valid.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::cpu_set_t>();
    // SAFETY: `set` is a live struct of the given size that the call only writes into; 0 is the
    // calling thread.
    if unsafe { libc::sched_getaffinity(0, size, &raw mut set) } != 0 {
        return None;
    }
    let all = 0..libc::CPU_SETSIZE as usize;
    // SAFETY: every number is below CPU_SETSIZE, so it is inside the set.
    let allowed = all.filter(|&cpu| unsafe { libc::CPU_ISSET(cpu, &set) });
    Some(allowed.map(|cpu| cpu as u32).collect())
}

fn set_affinity(cpus: impl IntoIterator<Item = u32>) -> io::Result<()> {
    // SAFETY: cpu_set_t holds only integers, for which zero is valid.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    for cpu in cpus {
        if cpu < libc::CPU_SETSIZE as u32 {
            // SAFETY: the number is below CPU_SETSIZE, so it is inside the set.
            unsafe { libc::CPU_SET(cpu as usize, &mut set) };
        }
    }
    let size = std::mem::size_of::<libc::cpu_set_t>();
    // SAFETY: `set` is a live struct of the given size that the call only reads; 0 is the calling
    // thread.
    if unsafe { libc::sched_setaffinity(0, size, &raw const set) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether nobody has limited the calling thread to some of the processors.
pub fn may_place() -> bool {
    let online = fs::read_to_string(Path::new(CPUS).join("online")).unwrap_or_default();
    affinity().is_some_and(|allowed| allowed == cpu_list(&online))
}

/// Moves the calling thread into the group and lifts the limit again at once. The scheduler wakes a
/// thread near the cache it ran on last, so it mostly stays, and threads that this one starts later
/// (the graphics driver, the network) inherit no limit.
pub fn keep_frame_thread_in(cpus: &[u32]) {
    if current_cpu().is_none_or(|cpu| cpus.contains(&cpu)) || !may_place() {
        return;
    }
    let moved =
        set_affinity(cpus.iter().copied()).and_then(|()| set_affinity(0..libc::CPU_SETSIZE as u32));
    if let Err(error) = moved {
        log::debug!("cannot move a frame thread to its cache group: {error}");
    }
}

pub fn keep_worker_in(cpus: &[u32]) {
    if may_place()
        && let Err(error) = set_affinity(cpus.iter().copied())
    {
        log::debug!("cannot keep a worker in the cache group: {error}");
    }
}

/// AMD's drivers rate every core. The best one tells how fast its chiplet is.
pub fn rank(cpus: &[u32]) -> u32 {
    let rating = |cpu: &u32| -> Option<u32> {
        let dir = Path::new(CPUS).join(format!("cpu{cpu}"));
        let text = fs::read_to_string(dir.join("cpufreq/amd_pstate_prefcore_ranking"))
            .or_else(|_| fs::read_to_string(dir.join("acpi_cppc/highest_perf")))
            .ok()?;
        text.trim().parse().ok()
    };
    cpus.iter().filter_map(rating).max().unwrap_or(0)
}

/// The kernel lists the efficiency cores of Intel processors in one file; on ARM every core has a
/// capacity, where 1024 is the fastest.
pub fn hardware_threads() -> Vec<HardwareThread> {
    let atom = fs::read_to_string("/sys/devices/cpu_atom/cpus").unwrap_or_default();
    let atom = cpu_list(&atom);
    affinity()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|cpu| {
            let dir = Path::new(CPUS).join(format!("cpu{cpu}"));
            let siblings = fs::read_to_string(dir.join("topology/thread_siblings_list")).ok()?;
            let core = *cpu_list(&siblings).first()?;
            let speed = if atom.is_empty() {
                fs::read_to_string(dir.join("cpu_capacity"))
                    .ok()
                    .and_then(|capacity| capacity.trim().parse().ok())
                    .unwrap_or(1)
            } else {
                u32::from(!atom.contains(&cpu))
            };
            Some(HardwareThread { cpu, core, speed })
        })
        .collect()
}

pub fn l3_caches(threads: &[HardwareThread]) -> Vec<Cache> {
    let mut caches: Vec<Cache> = Vec::new();
    for thread in threads {
        if caches.iter().any(|cache| cache.cpus.contains(&thread.cpu)) {
            continue;
        }
        let dir = Path::new(CPUS).join(format!("cpu{}/cache", thread.cpu));
        caches.extend(l3_cache(&dir));
    }
    caches
}

fn l3_cache(dir: &Path) -> Option<Cache> {
    for index in 0.. {
        let dir = dir.join(format!("index{index}"));
        let level = fs::read_to_string(dir.join("level")).ok()?;
        if level.trim() == "3" {
            let size = fs::read_to_string(dir.join("size")).unwrap_or_default();
            return Some(Cache {
                cpus: cpu_list(&fs::read_to_string(dir.join("shared_cpu_list")).ok()?),
                bytes: cache_size(&size).unwrap_or(0),
            });
        }
    }
    None
}

/// Reads sizes such as `32768K`.
fn cache_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = match text.strip_suffix('K') {
        Some(number) => (number, 1 << 10),
        None => (text.strip_suffix('M')?, 1 << 20),
    };
    number.parse::<u64>().ok()?.checked_mul(unit)
}

/// Reads the kernel's lists of CPUs, such as `0-3,8`.
fn cpu_list(text: &str) -> Vec<u32> {
    let mut cpus = Vec::new();
    for part in text.trim().split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(first), Ok(last)) = (first.parse::<u32>(), last.parse::<u32>()) {
            cpus.extend(first..=last.min(first.saturating_add(4096)));
        }
    }
    cpus
}

pub fn on_battery() -> bool {
    crate::power::linux_on_battery(Path::new("/sys/class/power_supply"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists_may_hold_ranges_and_single_numbers() {
        assert_eq!(cpu_list("0-3,8,10-11\n"), [0, 1, 2, 3, 8, 10, 11]);
        assert_eq!(cpu_list("5\n"), [5]);
        assert!(cpu_list("\n").is_empty());
        assert!(cpu_list("a-b").is_empty());
    }

    #[test]
    fn a_moved_frame_thread_may_still_use_every_processor() {
        let before = affinity();
        let last = before.iter().flatten().next_back().copied();
        assert!(last.is_some());
        keep_frame_thread_in(last.as_slice());
        assert_eq!(affinity(), before);
    }

    #[test]
    fn cache_sizes_have_a_unit() {
        assert_eq!(cache_size("32768K\n"), Some(32 << 20));
        assert_eq!(cache_size("96M\n"), Some(96 << 20));
        assert_eq!(cache_size("32768\n"), None);
        assert_eq!(cache_size(""), None);
    }

    #[test]
    fn the_l3_cache_is_found_behind_the_smaller_ones() {
        let root = std::env::temp_dir().join(format!("mako-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let write = |index: u32, level: &str, size: &str, cpus: &str| {
            let dir = root.join(format!("index{index}"));
            fs::create_dir_all(&dir).unwrap_or_default();
            fs::write(dir.join("level"), level).unwrap_or_default();
            fs::write(dir.join("size"), size).unwrap_or_default();
            fs::write(dir.join("shared_cpu_list"), cpus).unwrap_or_default();
        };
        write(0, "1\n", "32K\n", "0,16\n");
        write(1, "2\n", "1024K\n", "0,16\n");
        assert!(l3_cache(&root).is_none());
        write(2, "3\n", "98304K\n", "0-7,16-23\n");
        let cache = l3_cache(&root);
        let _ = fs::remove_dir_all(&root);
        let cache = cache.map(|cache| (cache.bytes, cache.cpus.len()));
        assert_eq!(cache, Some((96 << 20, 16)));
    }

    #[test]
    fn meminfo_values_are_found_by_their_whole_name() {
        let text = "MemTotal:       14204928 kB\nMemFree:          512340 kB\nMemAvailable:    6291456 kB\nHugePages_Total:       0\n";
        assert_eq!(meminfo(text, "MemTotal"), Some(14_204_928 * 1024));
        assert_eq!(meminfo(text, "MemAvailable"), Some(6 << 30));
        assert_eq!(meminfo(text, "Mem"), None);
        assert_eq!(meminfo("MemTotal: lots kB\n", "MemTotal"), None);
        let text = "MemTotal:  2048 kB\nMemFree: 1 kB\n";
        assert_eq!(meminfo(text, "MemTotal"), Some(2 << 20));
        assert_eq!(meminfo("nothing", "MemTotal"), None);
    }

    #[test]
    fn the_sizes_of_a_process_are_read_in_bytes() {
        let status = "Name:\tx\nVmHWM:\t    2048 kB\nVmRSS:\t1024 kB\n";
        assert_eq!(meminfo(status, "VmRSS"), Some(1024 * 1024));
        assert_eq!(meminfo(status, "VmHWM"), Some(2048 * 1024));
        assert_eq!(meminfo(status, "VmSwap"), None);
    }

    #[test]
    fn the_processor_has_a_name_and_a_number_of_threads() {
        let thread = |number: u32| {
            format!(
                "processor\t: {number}\nvendor_id\t: AuthenticAMD\n\
                 model\t\t: 80\nmodel name\t: AMD Ryzen 5 5600U: test \nflags\t\t: fpu\n\n"
            )
        };
        let text = [thread(0), thread(1)].concat();
        let expected = crate::Cpu {
            name: "AMD Ryzen 5 5600U: test".into(),
            threads: 2,
        };
        assert_eq!(cpuinfo(&text), Some(expected));
        assert_eq!(cpuinfo("processor\t: 0\nCPU part\t: 0xd08\n"), None);
    }
}
