//! The free part of a screen and the window in front, as Windows knows them. The launcher asks here because winit
//! knows screens only with their taskbar, and says nothing about which program is in front.
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    GetCursorPos, GetForegroundWindow, HTCAPTION, PostMessageW, WM_NCLBUTTONDOWN,
};

/// The part of a screen that is left for windows, without the taskbar, in pixels of the whole desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    /// The `HMONITOR` of the screen.
    pub monitor: isize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

fn work_area(monitor: HMONITOR) -> Option<WorkArea> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is valid for the call and says its own size. A bad handle only makes the call fail.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let RECT {
        left,
        top,
        right,
        bottom,
    } = info.rcWork;
    Some(WorkArea {
        monitor: monitor as isize,
        x: left,
        y: top,
        width: u32::try_from(right - left).ok()?,
        height: u32::try_from(bottom - top).ok()?,
    })
}

/// The free part of the screen the mouse pointer is on.
pub fn work_area_at_pointer() -> Option<WorkArea> {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: the call writes one POINT to a pointer that is valid for it. MonitorFromPoint takes any point.
    let monitor = unsafe {
        GetCursorPos(&mut at);
        MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY)
    };
    work_area(monitor)
}

/// The free part of the screen that shows most of the window with this `HWND`.
pub fn work_area_of_window(window: isize) -> Option<WorkArea> {
    // SAFETY: the call reads no memory of ours. It answers for a window that is gone with the nearest screen.
    let monitor = unsafe { MonitorFromWindow(window as HWND, MONITOR_DEFAULTTONEAREST) };
    work_area(monitor)
}

/// Whether the player's keys go to the window with this `HWND`.
pub fn is_in_front(window: isize) -> bool {
    // SAFETY: the call takes nothing and only answers.
    window != 0 && unsafe { GetForegroundWindow() } as isize == window
}

/// Starts the system's own move of the window with this `HWND` while the left button is down, as a press on a title
/// bar does. Call from the window's thread. Nothing is remembered, so a press that starts no move costs nothing.
pub fn start_window_move(window: isize) {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: the call writes one POINT to a pointer that is valid for it.
    if unsafe { GetCursorPos(&mut at) } == 0 {
        return;
    }
    let point = u32::from(at.x as u16) | (u32::from(at.y as u16) << 16);
    // SAFETY: both calls take plain values. A window that is gone only makes the post fail.
    unsafe {
        ReleaseCapture();
        PostMessageW(
            window as HWND,
            WM_NCLBUTTONDOWN,
            HTCAPTION as usize,
            point as isize,
        );
    }
}

/// Lets the taskbar button of the window with this `HWND` blink until the window is in front.
pub fn blink(window: isize) {
    let flash = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd: window as HWND,
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: 0,
        dwTimeout: 0,
    };
    // SAFETY: `flash` is valid for the call and says its own size.
    unsafe {
        FlashWindowEx(&flash);
    }
}

/// Windows lets only the program in front put another window there. This passes that right on to one process.
pub fn let_come_to_front(process: u32) {
    // SAFETY: the call takes a number. It fails when this process does not have the right itself.
    unsafe {
        AllowSetForegroundWindow(process);
    }
}
