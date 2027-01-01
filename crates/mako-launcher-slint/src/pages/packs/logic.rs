//! What the Packs page shows for a search result. Pure data in, pure data out. The rules follow
//! `launcher/packs-ui.js`.

use mako_launcher_core::packs::{InstalledPack, Page, Reach};

/// The values of the "Sort by" drop-down, in its order.
pub const SORTS: [&str; 5] = ["relevance", "downloads", "follows", "newest", "updated"];

pub fn sort_for(index: i32) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|index| SORTS.get(index))
        .copied()
        .unwrap_or(SORTS[0])
}

/// One pack as a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: Option<u64>,
    pub license: String,
    pub license_id: String,
    pub icon_url: Option<String>,
    /// The file the launcher saved the pack as, if it is installed.
    pub installed: Option<String>,
}

/// A search result, or the answer when there was none.
#[derive(Clone, Debug)]
pub struct View {
    pub unavailable: bool,
    pub packs: Vec<Card>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
    pub installed: Vec<InstalledPack>,
}

impl View {
    pub fn from_page(page: Page) -> Self {
        Self {
            unavailable: page.reach == Reach::Unavailable,
            packs: page
                .packs
                .into_iter()
                .map(|pack| Card {
                    id: pack.id,
                    title: pack.title,
                    author: pack.author,
                    description: pack.description,
                    downloads: Some(pack.downloads),
                    license: pack.license,
                    license_id: pack.license_id,
                    icon_url: pack.icon_url,
                    installed: pack.installed,
                })
                .collect(),
            total: page.total,
            offset: page.offset,
            limit: page.limit,
            installed: page.installed,
        }
    }

    /// No answer from Modrinth: the packs the player installed are still known.
    pub fn failed(offset: u32, installed: Vec<InstalledPack>) -> Self {
        Self {
            unavailable: true,
            packs: Vec::new(),
            total: 0,
            offset,
            limit: mako_launcher_core::packs::PAGE_SIZE,
            installed,
        }
    }
}

/// 1234 -> "1.2K", 3400000 -> "3.4M".
pub fn short_count(n: u64) -> String {
    let trim = |x: f64| format!("{x:.1}").trim_end_matches(".0").to_owned();
    let value = n as f64;
    if value >= 1e9 {
        format!("{}B", trim(value / 1e9))
    } else if value >= 1e6 {
        format!("{}M", trim(value / 1e6))
    } else if value >= 1e3 {
        format!("{}K", trim(value / 1e3))
    } else {
        n.to_string()
    }
}

pub fn downloads_text(n: u64) -> String {
    format!(
        "{} {}",
        short_count(n),
        if n == 1 { "download" } else { "downloads" }
    )
}

/// The license line every card shows. The core crate already turned the SPDX id into words.
pub fn license_text(card: &Card) -> String {
    let name = match card.license.trim() {
        "" => card.license_id.trim(),
        name => name,
    };
    format!(
        "License: {}",
        if name.is_empty() {
            "Custom license"
        } else {
            name
        }
    )
}

/// What a card's button does: remove a pack the launcher installed, otherwise install.
pub fn is_installed(card: &Card) -> bool {
    card.installed.is_some()
}

/// The installed packs as cards, for the "Installed" view (works offline).
pub fn installed_cards(view: &View) -> Vec<Card> {
    view.installed
        .iter()
        .map(|pack| Card {
            id: pack.id.clone(),
            title: if pack.title.is_empty() {
                pack.file.clone()
            } else {
                pack.title.clone()
            },
            author: String::new(),
            description: pack.file.clone(),
            downloads: None,
            license: pack.license.clone(),
            license_id: pack.license_id.clone(),
            icon_url: None,
            installed: Some(pack.file.clone()),
        })
        .collect()
}

pub fn cards_for(view: &View, installed_view: bool) -> Vec<Card> {
    if installed_view {
        installed_cards(view)
    } else {
        view.packs.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageInfo {
    pub current: u64,
    pub pages: u64,
    pub has_prev: bool,
    pub has_next: bool,
    pub prev_offset: u32,
    pub next_offset: u32,
}

pub fn page_info(view: &View) -> PageInfo {
    let limit = u64::from(view.limit.max(1));
    let offset = u64::from(view.offset);
    let pages = view.total.div_ceil(limit).max(1);
    PageInfo {
        current: pages.min(offset / limit + 1),
        pages,
        has_prev: offset > 0,
        has_next: offset + limit < view.total,
        prev_offset: view.offset.saturating_sub(view.limit),
        next_offset: view.offset.saturating_add(view.limit),
    }
}

pub fn page_text(view: &View) -> String {
    if view.total == 0 {
        return String::new();
    }
    let info = page_info(view);
    if info.pages > 1 {
        format!("Page {} of {}", info.current, info.pages)
    } else {
        String::new()
    }
}

/// 42000 -> "42,000".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn count_text(view: &View, installed_view: bool, version: &str) -> String {
    if installed_view {
        return match view.installed.len() {
            0 => String::new(),
            n => format!("{n} installed"),
        };
    }
    if view.total == 0 {
        return String::new();
    }
    format!(
        "{} {} for {version}",
        grouped(view.total),
        if view.total == 1 { "pack" } else { "packs" }
    )
}

/// Why the list is empty, if it is.
pub fn empty_note(view: &View, installed_view: bool, query: &str) -> Option<&'static str> {
    if installed_view {
        return view
            .installed
            .is_empty()
            .then_some("No packs installed from here yet.");
    }
    if view.unavailable {
        return Some("Modrinth is offline. Packs you installed still work.");
    }
    if view.packs.is_empty() {
        return Some(if query.trim().is_empty() {
            "No packs found."
        } else {
            "No matches."
        });
    }
    None
}

pub fn installed_text(card: &Card) -> String {
    card.installed
        .as_ref()
        .map(|file| format!("Installed as {file}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> Card {
        Card {
            id: id.into(),
            title: id.into(),
            author: String::new(),
            description: String::new(),
            downloads: Some(1),
            license: String::new(),
            license_id: String::new(),
            icon_url: None,
            installed: None,
        }
    }

    fn view(total: u64, offset: u32) -> View {
        View {
            unavailable: false,
            packs: vec![card("a")],
            total,
            offset,
            limit: 20,
            installed: Vec::new(),
        }
    }

    #[test]
    fn counts_are_short() {
        assert_eq!(short_count(999), "999");
        assert_eq!(short_count(1234), "1.2K");
        assert_eq!(short_count(2_000), "2K");
        assert_eq!(short_count(3_400_000), "3.4M");
        assert_eq!(short_count(2_000_000_000), "2B");
        assert_eq!(downloads_text(1), "1 download");
        assert_eq!(downloads_text(18_200), "18.2K downloads");
        assert_eq!(grouped(42), "42");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn license_line_always_shows_something() {
        let mut pack = card("a");
        assert_eq!(license_text(&pack), "License: Custom license");
        pack.license_id = "MIT".into();
        assert_eq!(license_text(&pack), "License: MIT");
        pack.license = "MIT License".into();
        assert_eq!(license_text(&pack), "License: MIT License");
    }

    #[test]
    fn paging() {
        let first = page_info(&view(42, 0));
        assert_eq!((first.current, first.pages), (1, 3));
        assert!(!first.has_prev && first.has_next);
        assert_eq!(first.next_offset, 20);
        let last = page_info(&view(42, 40));
        assert_eq!(last.current, 3);
        assert!(last.has_prev && !last.has_next);
        assert_eq!(last.prev_offset, 20);
        assert_eq!(page_text(&view(42, 20)), "Page 2 of 3");
        assert_eq!(page_text(&view(5, 0)), "");
        assert_eq!(page_text(&view(0, 0)), "");
    }

    #[test]
    fn texts() {
        assert_eq!(count_text(&view(1, 0), false, "1.8.9"), "1 pack for 1.8.9");
        assert_eq!(
            count_text(&view(42_000, 0), false, "1.8.9"),
            "42,000 packs for 1.8.9"
        );
        assert_eq!(count_text(&view(0, 0), false, "1.8.9"), "");
        assert_eq!(count_text(&view(5, 0), true, "1.8.9"), "");
        assert_eq!(
            empty_note(&view(5, 0), true, ""),
            Some("No packs installed from here yet.")
        );
        let mut empty = view(0, 0);
        empty.packs.clear();
        assert_eq!(empty_note(&empty, false, ""), Some("No packs found."));
        assert_eq!(empty_note(&empty, false, " x "), Some("No matches."));
        empty.unavailable = true;
        assert!(empty_note(&empty, false, "").is_some_and(|n| n.contains("offline")));
        assert_eq!(empty_note(&view(5, 0), false, ""), None);
    }

    #[test]
    fn installed_cards_come_from_the_manifest() {
        let mut shown = view(5, 0);
        shown.installed.push(InstalledPack {
            id: "faithful".into(),
            title: String::new(),
            file: "Faithful.zip".into(),
            dir: Default::default(),
            version: "1.0".into(),
            license_id: "MIT".into(),
            license: "MIT License".into(),
        });
        let cards = installed_cards(&shown);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Faithful.zip");
        assert_eq!(cards[0].downloads, None);
        assert!(is_installed(&cards[0]));
        assert_eq!(installed_text(&cards[0]), "Installed as Faithful.zip");
        assert_eq!(count_text(&shown, true, "1.8.9"), "1 installed");
        assert_eq!(sort_for(1), "downloads");
        assert_eq!(sort_for(9), "relevance");
        assert_eq!(sort_for(-1), "relevance");
    }
}
