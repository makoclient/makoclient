const MAX_STEM_BYTES: usize = 95;

/// Turns a pack file name from the network into a plain `.zip` name that stays inside its folder.
pub fn pack_file_name(raw: &str) -> Option<String> {
    let at = raw.len().checked_sub(4)?;
    if !raw.get(at..)?.eq_ignore_ascii_case(".zip") {
        return None;
    }
    let mut stem = String::new();
    let mut chars = raw[..at].chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '\u{a7}' => {
                chars.next();
                continue;
            }
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => continue,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if !(matches!(c, ' ' | '.') && stem.ends_with(c)) {
            stem.push(c);
        }
    }
    let mut stem = stem.trim_matches([' ', '.']).to_string();
    if stem.is_empty() {
        stem.push_str("pack");
    }
    if is_device_name(&stem) {
        stem.insert(0, '_');
    }
    let mut end = stem.len().min(MAX_STEM_BYTES);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    stem.truncate(end);
    Some(format!("{}.zip", stem.trim_end_matches([' ', '.'])))
}

fn is_device_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_ascii_uppercase();
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || port.is_some_and(|n| {
        let mut digits = n.chars();
        matches!(digits.next(), Some('0'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> String {
        pack_file_name(raw).unwrap()
    }

    #[test]
    fn names_of_real_packs_become_file_names() {
        let cases = [
            ("! §bOverflow [32x] edit.zip", "! Overflow [32x] edit.zip"),
            ("§c WSZ1.0.zip", "WSZ1.0.zip"),
            (
                "§dlooshy §7[§f1.8.9§7] [v0.3.5].zip",
                "looshy [1.8.9] [v0.3.5].zip",
            ),
            ("!          §5Pxrple §d[16x] .zip", "! Pxrple [16x].zip"),
            ("! §3Blue§  FPS.zip", "! Blue FPS.zip"),
            (
                ".§4Wynnic §cFables & Legends 2.3.1 VCIT.zip",
                "Wynnic Fables & Legends 2.3.1 VCIT.zip",
            ),
            (
                "150% Saturated 1.6.1-1.8.9.zip",
                "150% Saturated 1.6.1-1.8.9.zip",
            ),
            (
                "Crosshair V3 1.6.1 – 1.8.9.zip",
                "Crosshair V3 1.6.1 – 1.8.9.zip",
            ),
            (
                "Death of The Beds v0.1:1.8.9.zip",
                "Death of The Beds v0.1_1.8.9.zip",
            ),
            (
                "Voidhead | Resource Lite.zip",
                "Voidhead _ Resource Lite.zip",
            ),
            (
                "Katana «Flower of the Sea».zip",
                "Katana «Flower of the Sea».zip",
            ),
            ("🐔ClukinCHICKS🐤.zip", "🐔ClukinCHICKS🐤.zip"),
            (
                "music-and-melody-26.1-r1.0..zip",
                "music-and-melody-26.1-r1.0.zip",
            ),
        ];
        for (raw, wanted) in cases {
            assert_eq!(name(raw), wanted, "{raw}");
        }
    }

    #[test]
    fn names_cannot_leave_the_folder_or_name_a_device() {
        assert_eq!(name("a/b\\c.ZIP"), "a_b_c.zip");
        assert_eq!(name("../../evil.zip"), "_._evil.zip");
        assert_eq!(name("..\\evil.zip"), "_evil.zip");
        assert_eq!(name("C:pack.zip"), "C_pack.zip");
        assert_eq!(name("pa\0c\nk.zip"), "pa_c_k.zip");
        assert_eq!(name(".\u{202e}.zip"), "pack.zip");
        assert_eq!(name(".zip"), "pack.zip");
        assert_eq!(name("§a§b.zip"), "pack.zip");
        for device in ["con", "NUL", "com1", "lpt9", "COM¹", "aux.old", "§acon "] {
            assert!(name(&format!("{device}.zip")).starts_with('_'), "{device}");
        }
        assert_eq!(name("console.zip"), "console.zip");
    }

    #[test]
    fn only_zip_files_are_packs() {
        for raw in ["", "zip", "pack.jar", "pack.zip.exe", "pack", "a€zip"] {
            assert_eq!(pack_file_name(raw), None, "{raw}");
        }
    }

    #[test]
    fn long_names_are_cut_and_a_safe_name_stays_the_same() {
        let long = "Retrosonic - Manifest Fix and Removal of Legacy Folders cuz i accidentally \
                    re-included them there, doesnt change the pack functionally.zip";
        for raw in [
            long.to_string(),
            format!("{}.zip", "资".repeat(200)),
            format!("con.{}.zip", "x".repeat(200)),
            "§c WSZ1.0.zip".to_string(),
            "../../evil.zip".to_string(),
        ] {
            let clean = name(&raw);
            assert!(clean.len() <= MAX_STEM_BYTES + 4, "{clean}");
            assert_eq!(name(&clean), clean);
        }
    }
}
