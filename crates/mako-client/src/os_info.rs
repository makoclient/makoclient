//! Which operating system the game runs on, for the anonymous statistics: the exact Windows build and
//! edition, the macOS version, the Linux distribution, version, kernel and desktop. Nothing here is read from
//! the user's files except the system's own release files, and nothing that names the machine or its owner.

use std::sync::OnceLock;

pub const MAX_NAME: usize = 40;
pub const MAX_VERSION: usize = 32;
const MAX_KERNEL: usize = 64;
const MAX_DESKTOP: usize = 24;

/// A description of the system that holds only what many players share.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsInfo {
    /// `Windows 11`, `macOS` or the distribution name, such as `Fedora Linux`.
    pub name: String,
    /// The Windows build number, the macOS version or the distribution's version number.
    pub version: String,
    /// The Windows edition (`Home`, `Pro`, ...); empty elsewhere.
    pub edition: String,
    /// The Linux kernel release; empty elsewhere.
    pub kernel: String,
    /// The Linux desktop (`GNOME`, `KDE`, ...); empty elsewhere.
    pub desktop: String,
}

static INFO: OnceLock<OsInfo> = OnceLock::new();

/// Reads the system once. It reads a few small files, so call it off the render thread.
pub fn detect() -> &'static OsInfo {
    INFO.get_or_init(read)
}

fn read() -> OsInfo {
    if cfg!(target_os = "windows") {
        return windows_info(mako_sysmem::windows_version());
    }
    if cfg!(target_os = "macos") {
        let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
            .unwrap_or_default();
        return OsInfo {
            name: "macOS".into(),
            version: plist_value(&plist, "ProductVersion")
                .map(|v| plain(&v, MAX_VERSION))
                .unwrap_or_default(),
            ..OsInfo::default()
        };
    }
    if cfg!(target_os = "linux") {
        let release = std::fs::read_to_string("/etc/os-release")
            .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
            .unwrap_or_default();
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        return linux_info(&release, &kernel, &desktop);
    }
    OsInfo {
        name: plain(std::env::consts::OS, MAX_NAME),
        ..OsInfo::default()
    }
}

pub fn windows_info(version: Option<mako_sysmem::WindowsVersion>) -> OsInfo {
    let Some(v) = version else {
        return OsInfo {
            name: "Windows".into(),
            ..OsInfo::default()
        };
    };
    // Windows 11 still says 10.0; its builds start at 22000.
    let name = match (v.major, v.minor) {
        (10, 0) if v.build >= 22000 => "Windows 11".to_owned(),
        (10, 0) => "Windows 10".to_owned(),
        (major, minor) => format!("Windows {major}.{minor}"),
    };
    let edition = if v.product == 0 {
        ""
    } else {
        mako_sysmem::windows_edition(v.product)
    };
    OsInfo {
        name,
        version: v.build.to_string(),
        edition: edition.to_owned(),
        ..OsInfo::default()
    }
}

pub fn linux_info(os_release: &str, kernel: &str, desktop: &str) -> OsInfo {
    let name = os_release_value(os_release, "NAME").unwrap_or_else(|| "Linux".into());
    // Rolling distributions have no VERSION_ID; their build id (or nothing) stands in.
    let version = os_release_value(os_release, "VERSION_ID")
        .or_else(|| os_release_value(os_release, "BUILD_ID"))
        .unwrap_or_default();
    OsInfo {
        name: plain(&name, MAX_NAME),
        version: plain(&version, MAX_VERSION),
        kernel: plain(kernel.trim(), MAX_KERNEL),
        desktop: plain(desktop.split(':').next().unwrap_or(""), MAX_DESKTOP),
        ..OsInfo::default()
    }
}

/// The value of `KEY=value` in an os-release file, without its quotes.
fn os_release_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix(key)?.strip_prefix('=')?;
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// The string after `<key>name</key>` in an Apple property list.
fn plist_value(text: &str, name: &str) -> Option<String> {
    let rest = text.split_once(&format!("<key>{name}</key>"))?.1;
    let rest = rest.split_once("<string>")?.1;
    Some(rest.split_once("</string>")?.0.trim().to_owned())
}

/// Keeps the characters the statistics service accepts (letters, digits and a few signs) and cuts the text to
/// `max` characters, so a strange release file cannot make a report the service refuses.
pub fn plain(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if allowed(c) { c } else { '_' })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '(' | ')' | '+' | '/' | '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_sysmem::WindowsVersion;

    #[test]
    fn a_fedora_release_file_gives_name_version_kernel_and_desktop() {
        let release = "NAME=\"Fedora Linux\"\nVERSION=\"44 (Workstation Edition)\"\nID=fedora\nVERSION_ID=44\n";
        let info = linux_info(release, "7.3.8-200.fc44.x86_64\n", "GNOME");
        assert_eq!(info.name, "Fedora Linux");
        assert_eq!(info.version, "44");
        assert_eq!(info.kernel, "7.3.8-200.fc44.x86_64");
        assert_eq!(info.desktop, "GNOME");
        assert_eq!(info.edition, "");
    }

    #[test]
    fn a_rolling_distribution_has_no_version_id() {
        let release = "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nBUILD_ID=rolling\n";
        let info = linux_info(release, "6.17.2-2-cachyos", "KDE");
        assert_eq!(info.name, "CachyOS Linux");
        assert_eq!(info.version, "rolling");
        let none = linux_info("NAME=Arch Linux\n", "6.1.0", "");
        assert_eq!(none.name, "Arch Linux");
        assert_eq!(none.version, "");
    }

    #[test]
    fn a_missing_release_file_still_says_linux() {
        let info = linux_info("", "", "");
        assert_eq!(info.name, "Linux");
        assert_eq!(info.kernel, "");
    }

    #[test]
    fn the_desktop_keeps_its_first_name_only() {
        assert_eq!(linux_info("", "", "ubuntu:GNOME").desktop, "ubuntu");
        assert_eq!(linux_info("", "", "KDE").desktop, "KDE");
    }

    #[test]
    fn strange_text_is_made_plain_and_short() {
        assert_eq!(plain("Pop!_OS", 40), "Pop__OS");
        assert_eq!(plain("a\nb\"<script>", 40), "a_b__script_");
        assert_eq!(plain(&"x".repeat(100), 10).len(), 10);
        assert_eq!(plain("  padded  ", 40), "padded");
    }

    #[test]
    fn windows_eleven_is_told_apart_by_its_build() {
        let version = |build, product| {
            Some(WindowsVersion {
                major: 10,
                minor: 0,
                build,
                product,
            })
        };
        let ten = windows_info(version(19045, 0x65));
        assert_eq!(ten.name, "Windows 10");
        assert_eq!(ten.version, "19045");
        assert_eq!(ten.edition, "Home");
        let eleven = windows_info(version(26100, 0x30));
        assert_eq!(eleven.name, "Windows 11");
        assert_eq!(eleven.edition, "Pro");
        assert_eq!(windows_info(version(22631, 0)).edition, "");
        assert_eq!(windows_info(None).name, "Windows");
    }

    #[test]
    fn the_mac_version_is_read_from_the_property_list() {
        let plist = "<dict>\n<key>ProductName</key>\n<string>macOS</string>\n<key>ProductVersion</key>\n<string>15.1.1</string>\n</dict>";
        assert_eq!(
            plist_value(plist, "ProductVersion").as_deref(),
            Some("15.1.1")
        );
        assert_eq!(plist_value(plist, "Missing"), None);
    }
}
