//! One search over everything the menu can reach. The index is built on the first letter of a search and every
//! later letter only filters it.

use super::{
    BUILTIN, FILTERS, Glyph, Hit, Item, ModMenu, Page, Rect, Row, SECTIONS, SWITCH_H, SWITCH_W,
    SettingKind, StoreView, TEXT, Ui, Weight, centered_text, chevron_right, contains_query,
    glyph_icon, locker, mod_icon, outline, profiles, query_offset, rgb, rgba, search_query, shop,
    split_line,
};
use crate::mods::Mods;
use crate::options_menu::{OptionsMenu, Spot};
use mako_inventory::text_edit::TextEdit;
use mako_render::Color;

const ICON_W: f32 = 30.0;
const RESULT_H: f32 = 38.0;
const HEAD_H: f32 = 20.0;

/// The heading a result is listed under.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Group {
    Pages,
    Mods,
    Settings,
    Controls,
    Store,
    Peakstone,
}

impl Group {
    const COUNT: usize = 6;

    fn of(target: Target, parent: &str) -> Self {
        match target {
            Target::Place(_) => Self::Pages,
            Target::Mod(..) => Self::Mods,
            Target::Section(_) if parent == "Controls" => Self::Controls,
            Target::Row(..) | Target::Option(_) if parent == "Controls" => Self::Controls,
            Target::Section(_) | Target::Row(..) | Target::Option(_) => Self::Settings,
            Target::Store(_)
            | Target::Collection(_)
            | Target::Creator(_)
            | Target::LockerTab(_) => Self::Store,
            Target::Installed(_) | Target::Catalog(_) => Self::Peakstone,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Pages => "Pages",
            Self::Mods => "Mods",
            Self::Settings => "Settings",
            Self::Controls => "Controls",
            Self::Store => "Store",
            Self::Peakstone => "Peakstone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Place(Place),
    Section(usize),
    Row(usize, usize),
    Mod(usize, Option<Item>),
    Store(usize),
    Collection(usize),
    Creator(usize),
    LockerTab(usize),
    Installed(usize),
    Catalog(usize),
    Option(Spot),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    Mods,
    Peakstone,
    Locker,
    Store(StoreView),
    EditHud,
    Profiles,
    Themes,
}

const PLACES: [(Place, &str, &str, &str); 11] = [
    (Place::Mods, "Mods", "Every Mako mod", "home"),
    (
        Place::Peakstone,
        "Peakstone",
        "Mods from the Peakstone catalog",
        "plugins install download mpk",
    ),
    (
        Place::Locker,
        "Cosmetics",
        "Your capes and hats",
        "locker wardrobe skin equip",
    ),
    (
        Place::Store(StoreView::Home),
        "Store",
        "Capes and hats",
        "shop cosmetics buy",
    ),
    (
        Place::Store(StoreView::Explore),
        "Explore the store",
        "Every item in the store",
        "shop cosmetics browse",
    ),
    (
        Place::Store(StoreView::Collections),
        "Collections",
        "Store items that belong together",
        "shop cosmetics",
    ),
    (
        Place::Store(StoreView::Creators),
        "Creators",
        "Items made with creators",
        "shop cosmetics youtube twitch",
    ),
    (
        Place::Store(StoreView::Coins),
        "Mako Coins",
        "Your balance and how to earn more",
        "shop money daily reward redeem code",
    ),
    (
        Place::EditHud,
        "Edit HUD",
        "Move and resize what is on the screen",
        "layout position drag widgets",
    ),
    (
        Place::Profiles,
        "Profiles",
        "Saved sets of mods and their settings",
        "config preset share code",
    ),
    (
        Place::Themes,
        "Themes",
        "The look of the menus and the title screen",
        "appearance launcher theme share code file sakura autumn winter",
    ),
];

struct Entry {
    target: Target,
    group: Group,
    name: String,
    parent: String,
    hint: String,
    help: String,
    name_low: String,
    head_low: String,
    body_low: String,
}

impl Entry {
    fn score(&self, query: &str) -> Option<u8> {
        let all = |low: &[&str]| {
            query
                .split(' ')
                .all(|word| low.iter().any(|text| text.contains(word)))
        };
        if self.name_low.starts_with(query) {
            Some(0)
        } else if self
            .name_low
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(query))
        {
            Some(1)
        } else if self.name_low.contains(query) {
            Some(2)
        } else if all(&[&self.head_low]) {
            Some(3)
        } else if self.body_low.contains(query) {
            Some(4)
        } else if all(&[&self.head_low, &self.body_low]) {
            Some(5)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Index(Vec<Entry>);

impl Index {
    fn add(
        &mut self,
        target: Target,
        name: &str,
        parent: &str,
        (hint, help): (&str, &str),
        keywords: &str,
    ) {
        self.0.push(Entry {
            target,
            group: match target {
                Target::Section(_) => Group::of(target, name),
                _ => Group::of(target, parent),
            },
            name: name.to_owned(),
            parent: parent.to_owned(),
            hint: hint.to_owned(),
            help: help.to_owned(),
            name_low: name.to_lowercase(),
            head_low: format!("{name} {parent} {keywords}").to_lowercase(),
            body_low: format!("{hint} {help}").to_lowercase(),
        });
    }
}

pub(super) struct Search {
    pub(super) edit: TextEdit,
    pub(super) text: String,
    query: String,
    index: Index,
    results: Vec<(u8, u32)>,
    /// The top of every result in the list, and of the heading above each group.
    tops: Vec<f32>,
    heads: Vec<(f32, Group)>,
    pub(super) selected: usize,
    view: f32,
    /// How many installed and catalog mods the index was built from. Both can arrive while the player types.
    peakstone: (usize, usize),
}

impl Search {
    pub(super) fn new() -> Self {
        Self {
            edit: TextEdit::new(super::MAX_SEARCH_CHARS),
            text: String::new(),
            query: String::new(),
            index: Index::default(),
            results: Vec::new(),
            tops: Vec::new(),
            heads: Vec::new(),
            selected: 0,
            view: 0.0,
            peakstone: (0, 0),
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.edit.clear();
        self.text.clear();
        self.query.clear();
        self.index.0.clear();
        self.results.clear();
        self.selected = 0;
    }

    pub(super) fn chosen(&self) -> Option<Target> {
        let &(_, at) = self.results.get(self.selected)?;
        Some(self.index.0[at as usize].target)
    }

    #[cfg(test)]
    pub(super) fn groups(&self) -> Vec<Group> {
        self.results
            .iter()
            .map(|&(_, at)| self.index.0[at as usize].group)
            .collect()
    }

    #[cfg(test)]
    pub(super) fn found(&self) -> Vec<Target> {
        self.results
            .iter()
            .map(|&(_, at)| self.index.0[at as usize].target)
            .collect()
    }

    /// One or two letters match far too many descriptions, so they only look at names.
    fn filter(&mut self) {
        let weakest = if self.query.chars().count() < 3 {
            2
        } else {
            u8::MAX
        };
        self.results.clear();
        self.results.extend(
            self.index
                .0
                .iter()
                .zip(0u32..)
                .filter_map(|(entry, at)| Some((entry.score(&self.query)?, at)))
                .filter(|&(score, _)| score <= weakest),
        );
        let mut best = [(u8::MAX, u32::MAX); Group::COUNT];
        for &(score, at) in &self.results {
            let group = self.index.0[at as usize].group as usize;
            best[group] = best[group].min((score, at));
        }
        let index = &self.index.0;
        self.results.sort_unstable_by_key(|&(score, at)| {
            (best[index[at as usize].group as usize], score, at)
        });
        self.tops.clear();
        self.heads.clear();
        let mut y = 0.0;
        for &(_, at) in &self.results {
            let group = self.index.0[at as usize].group;
            if self.heads.last().is_none_or(|&(_, last)| last != group) {
                self.heads.push((y, group));
                y += HEAD_H;
            }
            self.tops.push(y);
            y += RESULT_H;
        }
        self.selected = 0;
    }

    fn height(&self) -> f32 {
        self.tops.last().map_or(0.0, |top| top + RESULT_H)
    }
}

fn match_text(
    ui: &mut Ui,
    (mut x, y): (f32, f32),
    mut text: &str,
    query: &str,
    size: f32,
    weight: Weight,
    (base, accent): (Color, Color),
) {
    while !query.is_empty()
        && let Some(start) = query_offset(text, query)
        && let Some((before, rest)) = text.split_at_checked(start)
        && let Some((matched, after)) = rest.split_at_checked(query.len())
    {
        x += ui.text(x, y, before, size, weight, base);
        x += ui.text(x, y, matched, size, weight, accent);
        text = after;
    }
    ui.text(x, y, text, size, weight, base);
}

/// The part of the query to light up in `text`: all of it, or else its first word that is there.
fn marked<'a>(text: &str, query: &'a str) -> &'a str {
    if contains_query(text, query) {
        return query;
    }
    query
        .split(' ')
        .find(|word| contains_query(text, word))
        .unwrap_or("")
}

impl ModMenu {
    pub(super) fn searching(&self) -> bool {
        self.search.active()
            && !self.themes_only
            && matches!(self.page, Page::Mods | Page::Settings | Page::Peakstone)
    }

    /// The game keeps the installed Peakstone mods up to date while this is true.
    pub fn searching_peakstone(&self) -> bool {
        self.open && self.searching() && self.only.is_none()
    }

    pub(super) fn refresh_search(&mut self) {
        self.search.text = self.search.edit.text();
        self.search.query = search_query(&self.search.text);
        self.list_scroll.reset();
        self.picker = None;
        self.focus = None;
        if self.search.query.is_empty() {
            self.search.index.0.clear();
            self.search.results.clear();
            self.search.selected = 0;
            return;
        }
        if self.search.index.0.is_empty() {
            self.build_index();
        }
        self.search.filter();
    }

    fn peakstone_counts(&self) -> (usize, usize) {
        (self.peakstone.installed.len(), self.peakstone.catalog.len())
    }

    fn build_index(&mut self) {
        let mut index = std::mem::take(&mut self.search.index);
        index.0.clear();
        let everything = self.only.is_none();
        if everything && self.peakstone.reach.is_none() {
            self.open_peakstone();
        }
        for (place, name, hint, keywords) in PLACES {
            if everything || matches!(place, Place::Locker | Place::Store(_)) {
                index.add(Target::Place(place), name, "Page", (hint, ""), keywords);
            }
        }
        let offered: Vec<_> = BUILTIN
            .iter()
            .enumerate()
            .filter(|(_, info)| self.offers(info.id))
            .collect();
        for &(at, info) in &offered {
            index.add(
                Target::Mod(at, None),
                info.name,
                "Mods",
                (info.description, ""),
                info.category.name(),
            );
        }
        self.index_settings(&mut index);
        self.index_locker(&mut index);
        self.index_cosmetics(&mut index);
        if everything {
            for (at, status) in self.peakstone.installed.iter().enumerate() {
                index.add(
                    Target::Installed(at),
                    &status.name,
                    "Peakstone, installed",
                    ("", ""),
                    &status.id,
                );
            }
            for (at, view) in self.peakstone.catalog.iter().enumerate() {
                index.add(
                    Target::Catalog(at),
                    &view.name,
                    "Peakstone catalog",
                    (&view.summary, ""),
                    &format!("{} {}", view.author, view.categories.join(" ")),
                );
            }
        }
        for &(at, info) in &offered {
            for item in self.mod_items(info) {
                let (label, hint) = match item {
                    Item::Setting(slot) => {
                        let def = &info.settings[slot];
                        (def.label, def.help)
                    }
                    Item::AutoText { slot, .. } => {
                        let def = &info.settings[slot];
                        (def.label, def.help)
                    }
                    Item::Scale => ("Scale", "Size of the HUD widget"),
                    Item::NickText => ("Name text", "Name to show when Nick hider is on"),
                    Item::ShaderPack => ("Shader pack", "The shader pack to run"),
                    Item::ShaderOptions => ("Pack options", "The settings of the shader pack"),
                    Item::Section(_) | Item::ShaderStatus => continue,
                };
                index.add(
                    Target::Mod(at, Some(item)),
                    label,
                    info.name,
                    (hint, ""),
                    "",
                );
            }
        }
        self.search.index = index;
        self.search.peakstone = self.peakstone_counts();
    }

    /// Mako's own settings, then the Minecraft option screens. An option both have is listed once, as Mako's.
    fn index_settings(&self, index: &mut Index) {
        let first = index.0.len();
        for (at, (section, name, description, _)) in SECTIONS.into_iter().enumerate() {
            if !self.offers_section(at) {
                continue;
            }
            index.add(
                Target::Section(at),
                name,
                "Settings",
                (description, ""),
                "options",
            );
            for (slot, row) in self.rows_of(section).iter().enumerate() {
                let (label, hint) = row.text();
                index.add(Target::Row(at, slot), label, name, (hint, row.help()), "");
            }
        }
        if self.only.is_some() {
            return;
        }
        let own = index.0.len();
        for found in OptionsMenu::search_entries(&self.game) {
            let name = found.name.to_lowercase();
            if index.0[first..own]
                .iter()
                .any(|entry| entry.name_low == name)
            {
                continue;
            }
            index.add(
                Target::Option(found.spot),
                &found.name,
                found.screen,
                (&found.detail, ""),
                found.keywords,
            );
        }
    }

    fn index_cosmetics(&self, index: &mut Index) {
        for (at, name, about, kind) in shop::search_items() {
            index.add(
                Target::Store(at),
                &name,
                &kind,
                (&about, ""),
                "store cosmetics locker",
            );
        }
        for (at, collection) in crate::cosmetics::collections().iter().enumerate() {
            index.add(
                Target::Collection(at),
                &collection.title,
                "Store collection",
                (&collection.subtitle, ""),
                "cosmetics",
            );
        }
        for (at, creator) in crate::cosmetics::creators().iter().enumerate() {
            index.add(
                Target::Creator(at),
                &creator.name,
                "Store creator",
                ("", ""),
                "cosmetics",
            );
        }
    }

    fn index_locker(&self, index: &mut Index) {
        for (at, (name, _)) in locker::TABS.into_iter().enumerate() {
            index.add(Target::LockerTab(at), name, "Cosmetics", ("", ""), "locker");
        }
    }

    /// The on/off switch a result carries: what pressing it does and whether it is on.
    pub(super) fn result_switch(&self, target: Target, mods: &Mods) -> Option<(Hit, bool)> {
        Some(match target {
            Target::Mod(at, None) => {
                let id = BUILTIN[at].id;
                if mods.reason(id).is_some() {
                    return None;
                }
                (Hit::Toggle(at), mods.config.enabled(id))
            }
            Target::Mod(at, Some(Item::Setting(slot))) => {
                let info = &BUILTIN[at];
                let def = &info.settings[slot];
                if !matches!(def.kind, SettingKind::Toggle { .. }) {
                    return None;
                }
                let on = mods.config.flag(info.id, def.key);
                (Hit::Setting(at, slot, 1), on)
            }
            Target::Row(section, slot) => {
                let editor = mods.config.hud_editor;
                match *self.rows_of(SECTIONS[section].0).get(slot)? {
                    Row::Flag(flag) => (Hit::Flag(flag), flag.get(&self.game)),
                    Row::Blur => (Hit::EditorBlur, editor.blur),
                    Row::CopyScreenshots => (Hit::CopyScreenshots, mods.config.copy_screenshots),
                    Row::Guides => (Hit::EditorGuides, editor.guides),
                    Row::Snap => (Hit::EditorSnap, editor.snap),
                    Row::LauncherTheme => {
                        let on = mods.config.launcher_theme;
                        (Hit::LauncherTheme(!on), on)
                    }
                    _ => return None,
                }
            }
            Target::Installed(at) => {
                let status = self.peakstone.installed.get(at)?;
                (Hit::PeakstoneToggle(at), status.enabled)
            }
            Target::Option(spot) => {
                let on = OptionsMenu::switched_on(spot, &self.game)?;
                (Hit::OptionSwitch(spot), on)
            }
            _ => return None,
        })
    }

    pub(super) fn select_result(&mut self, delta: isize) {
        let len = self.search.results.len();
        if len == 0 {
            return;
        }
        let next = (self.search.selected as isize + delta).clamp(0, len as isize - 1) as usize;
        self.search.selected = next;
        self.focus = None;
        let Some(&top) = self.search.tops.get(next) else {
            return;
        };
        let head = self.search.heads.iter().any(|&(at, _)| at + HEAD_H == top);
        let from = if head { top - HEAD_H } else { top };
        self.list_scroll
            .reveal(from, top + RESULT_H, self.search.view);
    }

    pub(super) fn go_to(&mut self, target: Target, mods: &mut crate::mods::Mods) {
        let from = self.page;
        match target {
            Target::Mod(at, _) => {
                self.show(Page::Mod(at));
                self.crosshair_editor = false;
                self.from_search = Some(from);
                self.search_target = Some(target);
            }
            Target::Option(spot) => {
                self.search.clear();
                self.options_request = Some(spot);
                return;
            }
            Target::Place(Place::Themes) => {
                self.show(Page::Settings);
                self.themes_only = true;
                self.theme_share.reset();
                self.from_search = Some(from);
            }
            _ => {
                self.search.clear();
                match target {
                    Target::Place(place) => self.go_to_place(place, mods),
                    Target::Section(section) | Target::Row(section, _) => {
                        self.show(Page::Settings);
                        self.select_section(section);
                    }
                    Target::Store(at) => {
                        self.show_store();
                        self.open_store_item(at);
                    }
                    Target::Collection(at) => {
                        self.show_store();
                        self.enter_store(StoreView::Collection(at));
                    }
                    Target::Creator(at) => {
                        self.show_store();
                        self.enter_store(StoreView::Creator(at));
                    }
                    Target::LockerTab(tab) => {
                        self.go_to_place(Place::Locker, mods);
                        self.set_locker_tab(tab);
                    }
                    Target::Installed(_) | Target::Catalog(_) => self.show(Page::Peakstone),
                    Target::Mod(..) | Target::Option(_) => {}
                }
                self.search_target = Some(target);
            }
        }
        self.spot = Some((target, 0.0));
    }

    fn show_store(&mut self) {
        self.show(Page::Store);
        self.store_from_tab = true;
    }

    fn go_to_place(&mut self, place: Place, mods: &mut crate::mods::Mods) {
        match place {
            Place::Mods => {
                self.filter = FILTERS
                    .iter()
                    .position(|(_, label, _)| *label == "All")
                    .unwrap_or(0);
                self.show(Page::Mods);
            }
            Place::Peakstone => self.show(Page::Peakstone),
            Place::Locker => {
                self.locker_only = true;
                self.show(Page::Locker);
            }
            Place::Store(view) => {
                self.show_store();
                if view != StoreView::Home {
                    self.enter_store(view);
                }
            }
            Place::EditHud => self.show(Page::HudEditor),
            Place::Profiles => {
                self.show(Page::Mods);
                self.profile_action(profiles::ProfileHit::Chip, mods);
            }
            Place::Themes => {}
        }
    }

    fn result_icon(&self, ui: &mut Ui, target: Target, center: (f32, f32), color: Color) {
        let glyph = match target {
            Target::Mod(at, _) => {
                mod_icon(ui, BUILTIN[at].id, center, 9.0, color);
                return;
            }
            Target::Section(section) | Target::Row(section, _) => SECTIONS[section].3,
            Target::Store(_) | Target::Collection(_) | Target::Creator(_) => Glyph::Cart,
            Target::LockerTab(_) => Glyph::Locker,
            Target::Installed(_) | Target::Catalog(_) => Glyph::Peak,
            Target::Option(_) => Glyph::Gear,
            Target::Place(place) => match place {
                Place::Mods | Place::Profiles => Glyph::All,
                Place::Peakstone => Glyph::Peak,
                Place::Locker => Glyph::Locker,
                Place::Store(_) => Glyph::Cart,
                Place::EditHud => Glyph::Hud,
                Place::Themes => Glyph::Palette,
            },
        };
        glyph_icon(ui, glyph, center, 7.2, color);
    }

    pub(super) fn draw_results(&mut self, ui: &mut Ui, list: Rect, mods: &Mods) {
        if self.peakstone_counts() != self.search.peakstone {
            let selected = self.search.selected;
            self.build_index();
            self.search.filter();
            self.search.selected = selected.min(self.search.results.len().saturating_sub(1));
        }
        let total = self.search.results.len();
        let content = self.search.height();
        self.search.view = list.h;
        self.list_scroll.set_max(content - list.h);
        if total == 0 {
            centered_text(
                ui,
                list,
                "Nothing matches your search.",
                6.5,
                Weight::Regular,
                self.palette.muted,
            );
            return;
        }

        let offset = self.list_scroll.offset();
        let first = self
            .search
            .tops
            .partition_point(|top| top + RESULT_H <= offset);
        let last = self
            .search
            .tops
            .partition_point(|&top| top < offset + list.h);
        self.set_clip(ui, Some(list));
        for &(top, group) in &self.search.heads {
            if top + HEAD_H <= offset || top >= offset + list.h {
                continue;
            }
            let y = list.y + top - offset;
            let title = group.title();
            ui.text(
                list.x + 8.0,
                y + 7.0,
                title,
                6.8,
                Weight::SemiBold,
                self.palette.accent_text,
            );
            let after = list.x + 14.0 + ui.text_width(title, 6.8, Weight::SemiBold);
            let width = list.x + list.w - 8.0 - after;
            ui.rect(after, y + 12.0, width, 0.6, self.palette.divider, 0.0);
        }
        for row in first..last {
            let at = self.search.results[row].1 as usize;
            let target = self.search.index.0[at].target;
            let y = list.y + self.search.tops[row] - offset;
            let rect = Rect::new(list.x, y, list.w - 8.0, RESULT_H);
            let hit = Hit::SearchResult(target);
            let switch = self.result_switch(target, mods);
            let hovered =
                self.is_hovered(hit) || switch.is_some_and(|(switch, _)| self.is_hovered(switch));
            let selected = row == self.search.selected && self.focus.is_none();
            if hovered || selected {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.card_hover, 5.0);
            }
            if selected {
                let bar = RESULT_H - 12.0;
                ui.rect(rect.x, y + 6.0, 1.8, bar, self.palette.accent, 0.9);
            }
            if self.is_focused(hit) {
                outline(ui, rect, self.palette.accent, 4.0);
            }
            let icon_color = if hovered || selected {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            self.result_icon(
                ui,
                target,
                (rect.x + ICON_W / 2.0 + 4.0, y + RESULT_H / 2.0),
                icon_color,
            );
            chevron_right(
                ui,
                (rect.x + rect.w - 10.0, y + RESULT_H / 2.0),
                2.7,
                self.palette.muted,
            );

            let control = Rect::new(
                rect.x + rect.w - 20.0 - SWITCH_W,
                y + (RESULT_H - SWITCH_H) / 2.0,
                SWITCH_W,
                SWITCH_H,
            );
            let entry = &self.search.index.0[at];
            let query = &self.search.query;
            let right = match switch {
                Some(_) => control.x - 8.0,
                None => rect.x + rect.w - 22.0,
            };
            let source = ui.text_width(&entry.parent, 6.2, Weight::SemiBold);
            ui.text(
                right - source,
                y + 7.0,
                &entry.parent,
                6.2,
                Weight::SemiBold,
                rgba(TEXT, 0.62),
            );
            let x = rect.x + ICON_W + 10.0;
            let label = Rect::new(x, y, (right - source - x - 8.0).max(0.0), RESULT_H);
            let outer = ui.narrow_clip((label.x, label.y, label.w, label.h));
            match_text(
                ui,
                (x, y + 6.0),
                &entry.name,
                marked(&entry.name, query),
                7.8,
                Weight::SemiBold,
                (rgb(TEXT), self.palette.accent_text),
            );
            ui.restore_clip(outer);
            let text = if marked(&entry.hint, query).is_empty() && !entry.help.is_empty() {
                &entry.help
            } else {
                &entry.hint
            };
            let part = marked(text, query);
            let (mut line, _) = split_line(ui, text, 6.4, right - x);
            if !contains_query(line, part)
                && let Some(start) = query_offset(text, part)
                && let Some(rest) = text.get(start..)
            {
                (line, _) = split_line(ui, rest, 6.4, right - x);
            }
            match_text(
                ui,
                (x, y + 22.0),
                line,
                part,
                6.4,
                Weight::Regular,
                (rgba(TEXT, 0.72), self.palette.accent_text),
            );
            self.push(rect, hit);
            if let Some((switch, on)) = switch {
                self.toggle(ui, control, switch, on);
            }
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            super::scrollbar::Scroller::List,
            content,
        );
    }
}
