pub mod background;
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
