//! A message the player cannot miss, for when the game has no window to draw it in.

/// Shows `text` in a message box of the system and returns once the player closed it. Where the system has
/// none the message stays in the log.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn show(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings end in zero and live until the call returns; no owner window is given.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(target_os = "macos")]
pub fn show(title: &str, text: &str) {
    let script = "on run argv\ndisplay alert (item 1 of argv) message (item 2 of argv)\nend run";
    run("osascript", &["-e", script, title, text]);
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn show(title: &str, text: &str) {
    let title_flag = format!("--title={title}");
    let text_flag = format!("--text={text}");
    let _ = run(
        "zenity",
        &["--error", "--no-markup", &title_flag, &text_flag],
    ) || run("kdialog", &["--title", title, "--error", text])
        || run("xmessage", &["-center", text]);
}

#[cfg(not(windows))]
fn run(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .status()
        .is_ok()
}
