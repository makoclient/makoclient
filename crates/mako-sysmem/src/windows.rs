#![allow(unsafe_code)]

use std::mem::size_of;

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{
    GetProductInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessorNumber, GetCurrentThread, SetThreadPriority,
    THREAD_PRIORITY_BELOW_NORMAL,
};

pub fn process_memory() -> Option<u64> {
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
    (ok != 0).then_some(counters.WorkingSetSize as u64)
}

pub fn current_cpu() -> u32 {
    // SAFETY: GetCurrentProcessorNumber takes no arguments and only reads the current CPU.
    unsafe { GetCurrentProcessorNumber() }
}

pub fn total_memory() -> Option<u64> {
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
    (ok != 0).then_some(status.ullTotalPhys)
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
}
