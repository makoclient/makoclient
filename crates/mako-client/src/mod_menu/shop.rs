use std::borrow::Cow;
use std::sync::Arc;

use std::f32::consts::TAU;

use mako_render::{Color, Renderer, Ui, Weight, rgb, rgba};

use super::locker::{
    COIN, COIN_RIM, CapeRow, EDGE, Pill, PillIcon, ROW_GAP, TILE_H, TILE_RADIUS, TILE_W, backdrop,
    category_icon, glass, pill_width,
};
use super::{
    Hit, ModMenu, STORE_BUTTON_H, STORE_CLAIM_H, STORE_CLAIM_W, StoreView, TEXT, alpha,
    centered_text, fit, wrap,
};
use crate::cosmetics::{CapeChoice, ItemMeta, Source};
use crate::mod_preview::LockerPreview;
use crate::store::{Item, Offer};
use crate::widgets::Rect;

struct Entry {
    name: Arc<str>,
    about: Arc<str>,
    offer: Offer,
    cape: Option<CapeChoice>,
    hat: Option<Arc<str>>,
    owned: bool,
    equipped: bool,
    meta: Option<ItemMeta>,
    how: Arc<str>,
    id: Arc<str>,
    sub: Cow<'static, str>,
}

fn entry_total(items: &[Item]) -> usize {
    items.len() + crate::model_cosmetics::items().len()
}

fn creator_name(meta: &ItemMeta) -> Option<Arc<str>> {
    let id = meta.creator.clone()?;
    let creators = crate::cosmetics::creators();
    Some(
        creators
            .iter()
            .find(|creator| creator.id == id)
            .map_or(id, |creator| creator.name.clone()),
    )
}

fn sub_line(meta: Option<&ItemMeta>, hat: bool) -> Cow<'static, str> {
    match meta.and_then(creator_name) {
        Some(name) => Cow::Owned(format!("by {name}")),
        None if hat => Cow::Borrowed("Hat"),
        None => Cow::Borrowed("Cape"),
    }
}

fn entry_at(items: &[Item], index: usize) -> Option<Entry> {
    if let Some(item) = items.get(index) {
        let owned = item.owned();
        let how = match item.cape {
            Some(cape) if owned => cape.hint(),
            Some(cape) => cape.locked_hint(),
            None => Arc::from(item.note()),
        };
        let meta = item.cape.and_then(|cape| cape.meta());
        return Some(Entry {
            name: item.name.clone(),
            about: item.about.clone(),
            offer: item.offer,
            cape: item.cape,
            hat: None,
            owned,
            equipped: owned && item.cape.is_some_and(|c| crate::cosmetics::current() == c),
            sub: sub_line(meta.as_ref(), false),
            meta,
            how,
            id: item.grant.clone(),
        });
    }
    let hats = crate::model_cosmetics::items();
    let hat = hats.get(index.checked_sub(items.len())?)?;
    let owned = crate::cosmetics::owned().is_some_and(|owned| owned.has(&hat.item));
    let offer = match (hat.meta.source, hat.meta.price_coins) {
        (Source::Coins, Some(price)) => Offer::Coins(price),
        (Source::Free, _) => Offer::Free,
        _ => Offer::Code,
    };
    Some(Entry {
        name: hat.label.clone(),
        about: hat.about.clone(),
        offer,
        cape: None,
        hat: Some(hat.item.clone()),
        owned,
        equipped: crate::model_cosmetics::effective_hat().as_deref() == Some(&*hat.item),
        sub: sub_line(Some(&hat.meta), true),
        meta: Some(hat.meta.clone()),
        id: hat.item.clone(),
        how: if owned {
            hat.hint.clone()
        } else {
            hat.locked.clone()
        },
    })
}

fn matches_chip(entry: &Entry, chip: usize) -> bool {
    let hd = entry.cape.is_some_and(|cape| cape.hd().is_some());
    match chip {
        1 => entry.hat.is_none(),
        2 => entry.hat.is_some(),
        3 | 4 => hd,
        5 => entry.meta.as_ref().is_some_and(|meta| {
            meta.tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case("limited"))
        }),
        _ => true,
    }
}

pub(super) const SLIDE_SECONDS: f32 = 5.0;
const OK: u32 = 0x3fcf8e;
const HERO_H: f32 = 112.0;
const CAT_H: f32 = 52.0;
const CHIPS: [&str; 6] = ["All", "Capes", "Hats", "Animated", "HD", "Limited"];
const BAR_H: f32 = 14.0;
const CORNER: f32 = 11.0;
const CORNER_INSET: f32 = 3.0;
const TABS: [&str; 4] = ["Home", "Explore", "Collections", "Creators"];
const SOON: [(&str, usize); 5] = [
    ("Wings", 1),
    ("Bodywear", 5),
    ("Pets", 6),
    ("Emotes", 8),
    ("Auras", 7),
];
const EARN: [(&str, &str); 5] = [
    (
        "Daily reward",
        "Open Mako every day. Your streak grows, and so does the reward.",
    ),
    (
        "Playing time",
        "Earn coins while you play. A daily cap keeps it fair for everyone.",
    ),
    (
        "Bug reports",
        "Report a bug on GitHub or Discord and we send you coins.",
    ),
    (
        "Creator codes",
        "Use the code of a creator you like to get coins and support them.",
    ),
    (
        "Events",
        "Join Mako events for bonus coins and limited capes.",
    ),
];

pub(super) fn corner_accents(ui: &mut Ui, rect: Rect, color: Color) {
    let rect = Rect::new(
        rect.x + CORNER_INSET,
        rect.y + CORNER_INSET,
        rect.w - 2.0 * CORNER_INSET,
        rect.h - 2.0 * CORNER_INSET,
    );
    for (width, glow) in [(2.6, 0.16), (0.8, 0.9)] {
        let c = alpha(color, glow);
        ui.rect(rect.x, rect.y, CORNER, width, c, 0.0);
        ui.rect(rect.x, rect.y, width, CORNER, c, 0.0);
        ui.rect(
            rect.x + rect.w - CORNER,
            rect.y + rect.h - width,
            CORNER,
            width,
            c,
            0.0,
        );
        ui.rect(
            rect.x + rect.w - width,
            rect.y + rect.h - CORNER,
            width,
            CORNER,
            c,
            0.0,
        );
    }
}

const AVATAR_SLOTS: usize = 12;
const AVATAR_BASE: u16 = crate::importer::PEAKSTONE_ICON_BASE - AVATAR_SLOTS as u16;
const NO_SLOT: u16 = u16::MAX;
const HOP_SECONDS: f32 = 2.4;
const HOP_LIFT: f32 = 2.4;
const HOP_KEYS: [(f32, f32, f32, f32); 6] = [
    (0.0, 0.0, 1.0, 1.0),
    (0.6, 0.0, 1.0, 1.0),
    (0.7, 0.0, 1.06, 0.94),
    (0.8, -HOP_LIFT, 0.97, 1.03),
    (0.9, 0.0, 1.03, 0.97),
    (1.0, 0.0, 1.0, 1.0),
];

fn hop(time: f32) -> (f32, f32, f32) {
    let t = (time % HOP_SECONDS) / HOP_SECONDS;
    for pair in HOP_KEYS.windows(2) {
        let ((t0, l0, x0, y0), (t1, l1, x1, y1)) = (pair[0], pair[1]);
        if t >= t0 && t <= t1 {
            let k = (t - t0) / (t1 - t0);
            return (l0 + (l1 - l0) * k, x0 + (x1 - x0) * k, y0 + (y1 - y0) * k);
        }
    }
    (0.0, 1.0, 1.0)
}

fn dashed_rect(ui: &mut Ui, rect: Rect, color: Color) {
    let (dash, gap, width) = (4.0, 3.0, 0.7);
    let mut x = rect.x + 4.0;
    while x + dash < rect.x + rect.w - 4.0 {
        ui.rect(x, rect.y, dash, width, color, 0.0);
        ui.rect(x, rect.y + rect.h - width, dash, width, color, 0.0);
        x += dash + gap;
    }
    let mut y = rect.y + 4.0;
    while y + dash < rect.y + rect.h - 4.0 {
        ui.rect(rect.x, y, width, dash, color, 0.0);
        ui.rect(rect.x + rect.w - width, y, width, dash, color, 0.0);
        y += dash + gap;
    }
}

fn coin(ui: &mut Ui, (cx, cy): (f32, f32), d: f32) {
    ui.rect(cx - d / 2.0, cy - d / 2.0, d, d, rgb(COIN), d / 2.0);
    let inner = d * 0.5;
    ui.rect(
        cx - inner / 2.0,
        cy - inner / 2.0,
        inner,
        inner,
        rgb(COIN_RIM),
        inner / 2.0,
    );
}

impl ModMenu {
    pub(super) fn draw_store(&mut self, ui: &mut Ui, body: Rect, gui_scale: f32) {
        let items = crate::store::items();
        self.draw_store_bar(ui, Rect::new(body.x, body.y, body.w, BAR_H));
        let view = Rect::new(
            body.x,
            body.y + BAR_H + 10.0,
            body.w,
            (body.h - BAR_H - 10.0).max(0.0),
        );
        match self.store_view {
            StoreView::Home => self.draw_store_home(ui, view, &items, gui_scale),
            StoreView::Explore => self.draw_store_explore(ui, view, &items, gui_scale),
            StoreView::Collections => self.draw_store_empty(
                ui,
                view,
                "No collections yet",
                "Themed sets of capes will show up here.",
            ),
            StoreView::Creators => self.draw_store_creators(ui, view),
            StoreView::Creator(index) => {
                self.draw_store_creator(ui, view, &items, index, gui_scale)
            }
            StoreView::Detail(index) => {
                self.draw_store_detail(ui, view, &items, index, gui_scale);
            }
            StoreView::Coins => self.draw_store_coins(ui, view),
        }
        ui.split_for_models();
    }

    fn draw_store_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let size = 5.8;
        let ty = bar.y + (bar.h - ui.line_height(size)) / 2.0;
        let mut x = bar.x + 1.0;
        let active = match self.store_view {
            StoreView::Home => Some(0),
            StoreView::Explore => Some(1),
            StoreView::Collections => Some(2),
            StoreView::Creators | StoreView::Creator(_) => Some(3),
            _ => None,
        };
        for (i, label) in TABS.into_iter().enumerate() {
            let hit = Hit::StoreTab(i);
            let w = ui.text_width(label, size, Weight::SemiBold);
            let rect = Rect::new(x - 3.0, bar.y, w + 6.0, bar.h);
            let on = active == Some(i);
            let color = if on || self.is_hovered(hit) {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            ui.text(x, ty, label, size, Weight::SemiBold, color);
            if on {
                ui.rect(x, bar.y + bar.h - 1.0, w, 1.0, self.palette.accent, 0.5);
            }
            if self.is_focused(hit) {
                super::outline(ui, rect, self.palette.accent, 3.0);
            }
            self.push(rect, hit);
            x += w + 14.0;
        }
        let balance = "0";
        let text_w = ui.text_width(balance, size, Weight::SemiBold);
        let d = 8.0;
        let pill_w = d + text_w + 15.0;
        let pill = Rect::new(bar.x + bar.w - pill_w, bar.y, pill_w, bar.h);
        let hit = Hit::StoreCoins;
        let fill = if self.is_hovered(hit) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(pill.x, pill.y, pill.w, pill.h, fill, pill.h / 2.0);
        coin(ui, (pill.x + 5.0 + d / 2.0, pill.y + pill.h / 2.0), d);
        ui.text(
            pill.x + 8.0 + d,
            pill.y + (pill.h - ui.line_height(size)) / 2.0,
            balance,
            size,
            Weight::SemiBold,
            rgb(TEXT),
        );
        if self.is_focused(hit) {
            super::outline(ui, pill, self.palette.accent, pill.h / 2.0);
        }
        self.push(pill, hit);
        let room = pill.x - 8.0 - x - 8.0;
        let claim_w = STORE_CLAIM_W.min(150.0).min(room);
        if claim_w >= 90.0 {
            let claim = Rect::new(
                pill.x - 8.0 - claim_w,
                bar.y + (bar.h - STORE_CLAIM_H) / 2.0,
                claim_w,
                STORE_CLAIM_H,
            );
            self.draw_claim(ui, claim);
        }
    }

    fn finish_scroll(&mut self, ui: &mut Ui, view: Rect, end: f32, offset: f32) {
        self.set_clip(ui, None);
        let content = end + offset - view.y;
        self.list_scroll.set_max(content - view.h);
        self.scrollbar(
            ui,
            Rect::new(view.x + view.w - 2.5, view.y, 2.5, view.h),
            self.list_scroll,
            content,
        );
    }

    fn label(&self, ui: &mut Ui, x: f32, y: f32, text: &str) -> f32 {
        ui.text(x + 1.0, y, text, 6.0, Weight::SemiBold, rgb(TEXT));
        y + ui.line_height(6.0) + 4.0
    }

    fn draw_store_home(&mut self, ui: &mut Ui, view: Rect, items: &[Item], gui_scale: f32) {
        let offset = self.list_scroll.offset();
        let mut y = view.y - offset;
        let w = view.w - 4.0;
        self.set_clip(ui, Some(view));
        self.draw_store_hero(ui, Rect::new(view.x, y, w, HERO_H), view, items);
        y += HERO_H + 4.0;
        let search = Rect::new((view.x + w - 130.0).max(view.x), y, 130.0, 12.0);
        self.draw_search_box(ui, search);
        y = self.draw_store_chips(ui, y, view) + 6.0;
        y = self.draw_store_rows(ui, view, y, items, (self.store_chip, None), gui_scale) + 10.0;
        y = self.label(ui, view.x, y, "Categories");
        y = self.draw_store_categories(ui, Rect::new(view.x, y, w, CAT_H), view, items, gui_scale);
        y += 8.0;
        y = self.draw_coins_strip(ui, Rect::new(view.x, y, w, 36.0)) + 10.0;
        y = self.label(ui, view.x, y, "Creators");
        y = self.draw_creators(ui, view, y);
        self.finish_scroll(ui, view, y + 4.0, offset);
    }

    fn draw_search_box(&self, ui: &mut Ui, rect: Rect) {
        ui.rect(rect.x, rect.y, rect.w, rect.h, glass(false), 7.0);
        let cy = rect.y + rect.h / 2.0;
        let muted = self.palette.muted;
        super::ring(ui, (rect.x + 8.0, cy - 0.5), 2.1, 0.8, 0.0, TAU, muted);
        ui.line(
            (rect.x + 9.6, cy + 1.1),
            (rect.x + 11.2, cy + 2.7),
            0.9,
            muted,
        );
        let size = 5.2;
        ui.text(
            rect.x + 15.0,
            cy - ui.line_height(size) / 2.0,
            "Search capes, hats and creators",
            size,
            Weight::Regular,
            muted,
        );
    }

    fn draw_store_hero(&mut self, ui: &mut Ui, hero: Rect, view: Rect, items: &[Item]) {
        if hero.y + hero.h <= view.y || hero.y >= view.y + view.h {
            return;
        }
        let capes = items
            .iter()
            .filter(|item| item.cape.is_some())
            .count()
            .min(3);
        if capes == 0 {
            return;
        }
        let slide = self.store_slide % capes;
        let Some((index, item)) = items
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, item)| item.cape.is_some())
            .nth(slide)
        else {
            return;
        };
        ui.rect(hero.x, hero.y, hero.w, hero.h, glass(false), 10.0);
        ui.stroke(hero.x, hero.y, hero.w, hero.h, EDGE, 10.0, 0.5);
        let pad = 14.0;
        let text_w = hero.w * 0.5 - pad;
        let eyebrow = if slide == 0 { "NEW" } else { "FEATURED" };
        let meta = item.cape.and_then(|cape| cape.meta());
        let by = meta.as_ref().and_then(creator_name);
        let mut y = hero.y + 14.0;
        ui.text(
            hero.x + pad,
            y,
            eyebrow,
            4.4,
            Weight::SemiBold,
            rgb(0x7fd8ff),
        );
        y += ui.line_height(4.4) + 2.0;
        let name = fit(ui, &item.name, 13.0, Weight::SemiBold, text_w);
        ui.text(hero.x + pad, y, &name, 13.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(13.0) + 1.0;
        if let Some(by) = by {
            let line = fit(ui, &format!("by {by}"), 5.0, Weight::Regular, text_w);
            ui.text(hero.x + pad, y, &line, 5.0, Weight::Regular, rgb(0xcfd9ea));
        }
        let button = Rect::new(hero.x + pad, hero.y + hero.h - 25.0, 40.0, 12.0);
        let hit = Hit::StoreCard(index);
        let fill = if self.is_hovered(hit) {
            self.palette.accent_text
        } else {
            self.palette.accent
        };
        ui.rect(button.x, button.y, button.w, button.h, fill, 6.0);
        centered_text(ui, button, "View", 5.2, Weight::SemiBold, rgb(TEXT));
        self.push(button, hit);
        let h = hero.h - 8.0;
        let rect = Rect::new(
            hero.x + hero.w * 0.74 - h * 0.4,
            hero.y + (hero.h - h) / 2.0,
            h * 0.8,
            h,
        );
        if let Some(cape) = item.cape {
            self.cape_thumb(ui, cape, rect);
        }
        let progress = (self.store_slide_time / SLIDE_SECONDS).clamp(0.0, 1.0);
        for n in 0..capes {
            let dot = Rect::new(
                hero.x + pad + n as f32 * 14.0,
                hero.y + hero.h - 7.0,
                12.0,
                1.4,
            );
            ui.rect(dot.x, dot.y, dot.w, dot.h, rgba(0xffffff, 0.2), 0.7);
            if n == slide {
                ui.rect(dot.x, dot.y, dot.w * progress, dot.h, rgb(TEXT), 0.7);
            }
            self.push(
                Rect::new(dot.x, dot.y - 3.0, dot.w, dot.h + 6.0),
                Hit::StoreSlide(n),
            );
        }
    }

    fn draw_store_categories(
        &mut self,
        ui: &mut Ui,
        row: Rect,
        view: Rect,
        items: &[Item],
        gui_scale: f32,
    ) -> f32 {
        let gap = 4.0;
        let cell_w = (row.w - 6.0 * gap) / 7.0;
        let cape = items.iter().rev().find_map(|item| item.cape);
        let hats = crate::model_cosmetics::items();
        let names = [
            "Capes", "Hats", "Wings", "Bodywear", "Pets", "Emotes", "Auras",
        ];
        for (n, label) in names.into_iter().enumerate() {
            let cell = Rect::new(row.x + n as f32 * (cell_w + gap), row.y, cell_w, row.h);
            let live = n < 2;
            let hit = Hit::StoreTab(if n == 0 { 1 } else { 4 });
            let hot = live && self.is_hovered(hit);
            let fill = if hot { glass(true) } else { glass(false) };
            ui.rect(cell.x, cell.y, cell.w, cell.h, fill, 8.0);
            let pic = Rect::new(cell.x + 4.0, cell.y + 3.0, cell.w - 8.0, 28.0);
            let dim = alpha(self.palette.muted, 0.45);
            if n == 0 {
                if let Some(cape) = cape {
                    self.cape_thumb(ui, cape, pic);
                }
            } else if n == 1 {
                if let Some(hat) = hats.first() {
                    let key = hat.item.clone();
                    self.hat_thumb(ui, &key, pic, view, (2.2, false), gui_scale);
                }
            } else {
                let kind = SOON[n - 2].1;
                category_icon(ui, kind, (pic.x + pic.w / 2.0, pic.y + 14.0), 8.0, dim);
            }
            let color = if live { rgb(TEXT) } else { dim };
            let label_w = ui.text_width(label, 5.0, Weight::SemiBold);
            let ty = cell.y + 33.0;
            ui.text(
                cell.x + (cell.w - label_w) / 2.0,
                ty,
                label,
                5.0,
                Weight::SemiBold,
                color,
            );
            let count = match n {
                0 => items.len().to_string(),
                1 => hats.len().to_string(),
                _ => "Soon".to_string(),
            };
            let sub = if live {
                format!("{count} items")
            } else {
                count
            };
            let sub_w = ui.text_width(&sub, 4.0, Weight::Regular);
            ui.text(
                cell.x + (cell.w - sub_w) / 2.0,
                ty + ui.line_height(5.0),
                &sub,
                4.0,
                Weight::Regular,
                if live { self.palette.muted } else { dim },
            );
            if live {
                if hot {
                    corner_accents(ui, cell, self.palette.accent);
                }
                self.push(cell, hit);
            }
        }
        row.y + row.h
    }

    fn draw_coins_strip(&mut self, ui: &mut Ui, strip: Rect) -> f32 {
        ui.rect(strip.x, strip.y, strip.w, strip.h, glass(false), 10.0);
        ui.rect(strip.x, strip.y, strip.w, strip.h, rgba(COIN, 0.06), 10.0);
        ui.stroke(strip.x, strip.y, strip.w, strip.h, EDGE, 10.0, 0.5);
        let cy = strip.y + strip.h / 2.0;
        coin(ui, (strip.x + 16.0, cy), 14.0);
        let x = strip.x + 30.0;
        ui.text(
            x,
            strip.y + 6.0,
            "Free coins",
            6.2,
            Weight::SemiBold,
            rgb(TEXT),
        );
        let muted = self.palette.muted;
        for (n, label) in ["Daily reward", "Played today"].into_iter().enumerate() {
            let bx = x + n as f32 * 84.0;
            ui.text(bx, strip.y + 16.0, label, 4.2, Weight::Regular, muted);
            ui.rect(bx, strip.y + 24.0, 74.0, 2.0, rgba(0xffffff, 0.08), 1.0);
        }
        let button = Rect::new(strip.x + strip.w - 54.0, cy - 6.0, 46.0, 12.0);
        let hit = Hit::StoreCoins;
        let fill = if self.is_hovered(hit) {
            rgba(COIN, 0.85)
        } else {
            rgb(COIN)
        };
        ui.rect(button.x, button.y, button.w, button.h, fill, 6.0);
        centered_text(ui, button, "Claim", 5.2, Weight::SemiBold, rgb(0x2a1d00));
        self.push(button, hit);
        strip.y + strip.h
    }

    fn draw_store_chips(&mut self, ui: &mut Ui, y: f32, view: Rect) -> f32 {
        let size = 4.8;
        let height = 12.0;
        let mut x = view.x;
        for (n, label) in CHIPS.into_iter().enumerate() {
            let width = ui.text_width(label, size, Weight::SemiBold) + 14.0;
            let chip = Rect::new(x, y, width, height);
            let hit = Hit::StoreChip(n);
            let on = self.store_chip == n;
            let (fill, color) = if on {
                (self.palette.accent_soft, rgb(0x9cc9ff))
            } else if self.is_hovered(hit) {
                (glass(true), rgb(0xc7d2e4))
            } else {
                (glass(false), rgb(0xc7d2e4))
            };
            ui.rect(chip.x, chip.y, chip.w, chip.h, fill, 5.0);
            centered_text(ui, chip, label, size, Weight::SemiBold, color);
            self.push(chip, hit);
            x += width + 4.0;
        }
        y + height
    }

    fn draw_creators(&mut self, ui: &mut Ui, view: Rect, y: f32) -> f32 {
        let creators = crate::cosmetics::creators();
        let gap = 5.0;
        let card_w = 92.0;
        let card_h = 64.0;
        let columns = (((view.w - 4.0 + gap) / (card_w + gap)).floor() as usize).max(1);
        let total = creators.len().min(8) + 1;
        for n in 0..total {
            let card = Rect::new(
                view.x + (n % columns) as f32 * (card_w + gap),
                y + (n / columns) as f32 * (card_h + gap),
                card_w,
                card_h,
            );
            if card.y + card.h < view.y || card.y > view.y + view.h {
                continue;
            }
            let creator = if n < creators.len().min(8) {
                creators.get(n)
            } else {
                None
            };
            let Some(creator) = creator else {
                dashed_rect(ui, card, alpha(self.palette.muted, 0.5));
                let text = "Become a creator";
                let w = ui.text_width(text, 5.2, Weight::SemiBold);
                ui.text(
                    card.x + (card.w - w) / 2.0,
                    card.y + (card.h - ui.line_height(5.2)) / 2.0,
                    text,
                    5.2,
                    Weight::SemiBold,
                    rgb(TEXT),
                );
                continue;
            };
            let hit = Hit::StoreCreator(n);
            let hot = self.is_hovered(hit);
            ui.rect(card.x, card.y, card.w, card.h, glass(hot), 10.0);
            ui.stroke(card.x, card.y, card.w, card.h, EDGE, 10.0, 0.5);
            let (top, bottom) = backdrop(&creator.name);
            ui.gradient_rect(
                (card.x, card.y, card.w, card.h),
                (rgb(top), rgba(bottom, 0.1)),
                10.0,
            );
            let size = 19.0;
            let slot = self
                .avatar_slots
                .iter()
                .find(|(id, _)| *id == creator.id)
                .map(|entry| entry.1)
                .filter(|slot| *slot != NO_SLOT);
            let speed = if hot { 2.0 } else { 1.0 };
            let time = self.cape_clock * speed + n as f32 * 0.9;
            self.draw_avatar(
                ui,
                (card.x + 6.0 + size / 2.0, card.y + 24.0),
                size,
                slot,
                time,
                false,
            );
            let name = fit(ui, &creator.name, 5.8, Weight::SemiBold, card.w - 12.0);
            ui.text(
                card.x + 6.0,
                card.y + 36.0,
                &name,
                5.8,
                Weight::SemiBold,
                rgb(TEXT),
            );
            ui.text(
                card.x + 6.0,
                card.y + 43.0,
                "Official creator",
                4.2,
                Weight::Regular,
                rgb(0x9cc9ff),
            );
            let count = match creator.items.len() {
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            };
            ui.text(
                card.x + 6.0,
                card.y + 50.0,
                &count,
                4.2,
                Weight::Regular,
                self.palette.muted,
            );
            if hot {
                corner_accents(ui, card, self.palette.accent);
            }
            self.push(card, hit);
        }
        y + total.div_ceil(columns) as f32 * (card_h + gap) - gap
    }

    fn draw_avatar(
        &self,
        ui: &mut Ui,
        (cx, cy): (f32, f32),
        size: f32,
        slot: Option<u16>,
        time: f32,
        still: bool,
    ) {
        let lift = if still { 0.0 } else { hop(time).0 };
        let (w, h) = (size, size);
        let (x, y) = (cx - w / 2.0, cy - h / 2.0 + lift);
        let ring = 1.2;
        ui.rect(
            x - ring,
            y - ring,
            w + 2.0 * ring,
            h + 2.0 * ring,
            rgba(0x0b1426, 0.9),
            (w + 2.0 * ring) / 2.0,
        );
        if let Some(slot) = slot {
            ui.rounded_icon(x, y, w, h, slot, rgb(0xffffff), w / 2.0);
            return;
        }
        let tone = rgba(0xffffff, 0.12);
        ui.rect(x, y, w, h, tone, w / 2.0);
        let head = w * 0.32;
        ui.rect(
            x + (w - head) / 2.0,
            y + h * 0.2,
            head,
            head,
            rgba(0xffffff, 0.28),
            head / 2.0,
        );
        ui.rect(
            x + w * 0.2,
            y + h * 0.6,
            w * 0.6,
            h * 0.22,
            rgba(0xffffff, 0.28),
            w * 0.11,
        );
    }

    pub(super) fn pump_avatars(&mut self, renderer: &Renderer) {
        let creators = crate::cosmetics::creators();
        for creator in creators.iter().take(AVATAR_SLOTS) {
            if self.avatar_slots.len() >= AVATAR_SLOTS {
                break;
            }
            if self.avatar_slots.iter().any(|(id, _)| *id == creator.id) {
                continue;
            }
            let Some(bytes) = &creator.avatar else {
                continue;
            };
            let slot = AVATAR_BASE + self.avatar_slots.len() as u16;
            let placed = mako_assets::decode_png(bytes)
                .ok()
                .and_then(|image| crate::importer::fit_icon(&image))
                .is_some_and(|image| renderer.set_server_icon(slot, &image));
            self.avatar_slots
                .push((creator.id.clone(), if placed { slot } else { NO_SLOT }));
        }
    }

    fn draw_store_creator(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        items: &[Item],
        index: usize,
        gui_scale: f32,
    ) {
        self.back_link(ui, view.x + 1.0, view.y);
        let creators = crate::cosmetics::creators();
        let Some(creator) = creators.get(index) else {
            return;
        };
        let area = Rect::new(
            view.x,
            view.y + ui.line_height(5.4) + 6.0,
            view.w,
            (view.h - ui.line_height(5.4) - 6.0).max(0.0),
        );
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(area));
        let mut y = area.y - offset;
        let w = area.w - 4.0;
        let (top, bottom) = backdrop(&creator.name);
        ui.gradient_rect((area.x, y, w, 40.0), (rgb(top), rgb(bottom)), 10.0);
        let size = 30.0;
        let slot = self
            .avatar_slots
            .iter()
            .find(|(id, _)| *id == creator.id)
            .map(|entry| entry.1)
            .filter(|slot| *slot != NO_SLOT);
        self.draw_avatar(
            ui,
            (area.x + 14.0 + size / 2.0, y + 40.0),
            size,
            slot,
            self.cape_clock,
            true,
        );
        let text_x = area.x + 14.0 + size + 8.0;
        let name = fit(ui, &creator.name, 10.0, Weight::SemiBold, w - 120.0);
        ui.text(text_x, y + 44.0, &name, 10.0, Weight::SemiBold, rgb(TEXT));
        let sub_y = y + 44.0 + ui.line_height(10.0);
        let mut sub = String::from("Official creator");
        if let Some(since) = &creator.since {
            sub.push_str(&format!("  |  Creator since {since}"));
        }
        ui.text(text_x, sub_y, &sub, 4.8, Weight::Regular, rgb(0x9cc9ff));
        let links = [
            ("YouTube", creator.links.youtube.is_some()),
            ("TikTok", creator.links.tiktok.is_some()),
            ("Twitch", creator.links.twitch.is_some()),
            ("Discord", creator.links.discord.is_some()),
        ];
        let mut right = area.x + w - 4.0;
        for (label, present) in links.into_iter().rev() {
            if !present {
                continue;
            }
            let pill = Pill {
                text: label,
                color: self.palette.muted,
                icon: PillIcon::None,
            };
            right -= self.draw_pill(ui, right, y + 50.0, &pill) + 4.0;
        }
        y += 40.0 + 36.0;
        let ids: &[Arc<str>] = &creator.items;
        let end = self.draw_store_rows(ui, area, y, items, (0, Some(ids)), gui_scale);
        self.finish_scroll(ui, area, end + 4.0, offset);
    }

    fn draw_store_creators(&mut self, ui: &mut Ui, view: Rect) {
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(view));
        let end = self.draw_creators(ui, view, view.y - offset);
        self.finish_scroll(ui, view, end + 4.0, offset);
    }

    fn draw_store_explore(&mut self, ui: &mut Ui, view: Rect, items: &[Item], gui_scale: f32) {
        let offset = self.list_scroll.offset();
        let top = view.y - offset;
        self.set_clip(ui, Some(view));
        let size = 5.8;
        let mut x = view.x + 1.0;
        ui.text(x, top, "Capes", size, Weight::SemiBold, rgb(TEXT));
        let w = ui.text_width("Capes", size, Weight::SemiBold);
        ui.rect(
            x,
            top + ui.line_height(size),
            w,
            1.0,
            self.palette.accent,
            0.5,
        );
        x += w + 14.0;
        ui.text(x, top, "Hats", size, Weight::SemiBold, rgb(TEXT));
        x += ui.text_width("Hats", size, Weight::SemiBold) + 14.0;
        for (label, _) in SOON {
            ui.text(
                x,
                top,
                label,
                size,
                Weight::SemiBold,
                alpha(self.palette.muted, 0.4),
            );
            x += ui.text_width(label, size, Weight::SemiBold) + 14.0;
        }
        let y = top + ui.line_height(size) + 9.0;
        let end = self.draw_store_rows(ui, view, y, items, (0, None), gui_scale);
        self.finish_scroll(ui, view, end, offset);
    }

    fn draw_store_empty(&self, ui: &mut Ui, view: Rect, title: &str, text: &str) {
        let cx = view.x + view.w / 2.0;
        let mut y = view.y + view.h * 0.3;
        for (line, size, weight, color) in [
            (title, 7.4, Weight::SemiBold, rgb(TEXT)),
            (text, 5.2, Weight::Regular, self.palette.muted),
        ] {
            let line = fit(ui, line, size, weight, view.w);
            let w = ui.text_width(&line, size, weight);
            ui.text(cx - w / 2.0, y, &line, size, weight, color);
            y += ui.line_height(size) + 3.0;
        }
    }

    fn offer_pill(&self, entry: &Entry) -> (Cow<'static, str>, Color, PillIcon) {
        let accent = rgb(OK);
        if entry.equipped {
            return (Cow::Borrowed("Equipped"), accent, PillIcon::Check);
        }
        if entry.owned {
            return (Cow::Borrowed("Owned"), accent, PillIcon::Check);
        }
        match entry.offer {
            Offer::Code => (Cow::Borrowed("Code"), self.palette.muted, PillIcon::Lock),
            Offer::Free => (Cow::Borrowed("Free"), accent, PillIcon::Check),
            Offer::Coins(amount) => (Cow::Owned(amount.to_string()), rgb(COIN), PillIcon::Coin),
        }
    }

    fn draw_store_rows(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        y: f32,
        items: &[Item],
        (chip, only): (usize, Option<&[Arc<str>]>),
        gui_scale: f32,
    ) -> f32 {
        let columns = (((view.w - 4.0 + ROW_GAP) / (TILE_W + ROW_GAP)).floor() as usize).max(1);
        let row_w = (view.w - 4.0 - (columns - 1) as f32 * ROW_GAP) / columns as f32;
        let total = entry_total(items);
        let mut shown = 0;
        for n in 0..total {
            let Some(entry) = entry_at(items, n) else {
                continue;
            };
            if !matches_chip(&entry, chip) || only.is_some_and(|ids| !ids.contains(&entry.id)) {
                continue;
            }
            let k = shown;
            shown += 1;
            let row = Rect::new(
                view.x + (k % columns) as f32 * (row_w + ROW_GAP),
                y + (k / columns) as f32 * (TILE_H + ROW_GAP),
                row_w,
                TILE_H,
            );
            if row.y + row.h < view.y || row.y > view.y + view.h {
                continue;
            }
            let (text, color, icon) = self.offer_pill(&entry);
            let spec = CapeRow {
                hit: Hit::StoreCard(n),
                choice: entry.cape.unwrap_or(CapeChoice::NONE),
                name: &entry.name,
                status: &entry.sub,
                status_color: alpha(self.palette.muted, 0.8),
                pill: Some(Pill {
                    text: &text,
                    color,
                    icon,
                }),
                hat: entry.hat.clone(),
                selected: false,
                equipped: entry.equipped,
                open: entry.owned,
                phase: n as f32 * 1.7,
            };
            self.draw_cape_row(ui, row, view, &spec, gui_scale);
        }
        y + shown.div_ceil(columns) as f32 * (TILE_H + ROW_GAP) - ROW_GAP
    }

    fn back_link(&mut self, ui: &mut Ui, x: f32, y: f32) {
        let hit = Hit::StoreBack;
        let size = 5.4;
        let w = ui.text_width("< Back", size, Weight::SemiBold);
        let rect = Rect::new(x - 2.0, y - 1.0, w + 4.0, ui.line_height(size) + 2.0);
        let color = if self.is_hovered(hit) {
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        ui.text(x, y, "< Back", size, Weight::SemiBold, color);
        if self.is_focused(hit) {
            super::outline(ui, rect, self.palette.accent, 3.0);
        }
        self.push(rect, hit);
    }

    fn draw_store_detail(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        items: &[Item],
        index: usize,
        gui_scale: f32,
    ) {
        self.back_link(ui, view.x + 1.0, view.y);
        let Some(item) = entry_at(items, index) else {
            return;
        };
        let top = view.y + ui.line_height(5.4) + 6.0;
        let left_w = (view.w * 0.42).floor();
        let toolbar_h = 12.0;
        let model = Rect::new(
            view.x,
            top,
            left_w,
            (view.y + view.h - top - toolbar_h - 6.0).max(0.0),
        );
        if item.cape.is_some() || item.hat.is_some() {
            let hatted = item.hat.is_some() || crate::model_cosmetics::effective_hat().is_some();
            let room = if hatted { 0.78 } else { 0.9 };
            let model_h = (model.h * room).min(model.w * 1.6) * self.store_zoom;
            self.push(model, Hit::LockerStage);
            self.locker_preview = Some(LockerPreview::new(
                ui,
                (model.x + model.w / 2.0, model.y + model.h * 0.96),
                model_h,
                self.locker_yaw,
                item.cape.unwrap_or_else(crate::cosmetics::effective),
                gui_scale,
            ));
            self.preview_hat = item
                .hat
                .clone()
                .or_else(crate::model_cosmetics::effective_hat);
        }
        let buttons = [
            (Hit::PreviewZoom(-1), "-", 14.0),
            (Hit::PreviewZoom(1), "+", 14.0),
            (Hit::PreviewReset, "Reset", 30.0),
        ];
        let total: f32 =
            buttons.iter().map(|b| b.2).sum::<f32>() + 4.0 * (buttons.len() - 1) as f32;
        let mut bx = model.x + (model.w - total) / 2.0;
        let by = model.y + model.h + 6.0;
        for (hit, label, w) in buttons {
            self.button(ui, Rect::new(bx, by, w, toolbar_h), hit, label, false);
            bx += w + 4.0;
        }

        ui.rect(
            model.x,
            model.y,
            model.w,
            model.h + toolbar_h + 12.0,
            glass(false),
            TILE_RADIUS,
        );
        let card_x = view.x + left_w + 10.0;
        let card = Rect::new(
            card_x,
            top,
            view.x + view.w - 4.0 - card_x,
            view.y + view.h - top,
        );
        ui.rect(card.x, card.y, card.w, card.h, glass(false), TILE_RADIUS);
        let x = card.x + 9.0;
        let w = (card.w - 18.0).max(60.0);
        let mut y = top + 8.0;
        let owned = item.owned;
        if !owned {
            let strip = Rect::new(x, y, w, 13.0);
            let hit = Hit::StoreCoins;
            let tint = if self.is_hovered(hit) { 0.2 } else { 0.12 };
            ui.rect(
                strip.x,
                strip.y,
                strip.w,
                strip.h,
                alpha(self.palette.accent, tint),
                5.0,
            );
            let text = fit(
                ui,
                "Want it free? Here is how",
                5.0,
                Weight::SemiBold,
                w - 10.0,
            );
            ui.text(
                strip.x + 6.0,
                strip.y + (strip.h - ui.line_height(5.0)) / 2.0,
                &text,
                5.0,
                Weight::SemiBold,
                self.palette.accent_text,
            );
            if self.is_focused(hit) {
                super::outline(ui, strip, self.palette.accent, 5.0);
            }
            self.push(strip, hit);
            y += strip.h + 8.0;
        }
        let meta = item.meta.clone();
        let name = fit(ui, &item.name, 12.0, Weight::SemiBold, w);
        ui.text(x, y, &name, 12.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(12.0) + 2.0;
        let sub = fit(ui, &item.sub, 5.0, Weight::Regular, w);
        ui.text(x, y, &sub, 5.0, Weight::Regular, self.palette.muted);
        y += ui.line_height(5.0) + 5.0;
        let (text, color, icon) = self.offer_pill(&item);
        let price = match (owned, item.offer) {
            (false, Offer::Code) => "Code only",
            _ => text.as_ref(),
        };
        let price_pill = Pill {
            text: price,
            color,
            icon,
        };
        let pill_right = x + pill_width(ui, &price_pill);
        self.draw_pill(ui, pill_right, y + 5.5, &price_pill);
        y += 11.0 + 7.0;

        let foot = view.y + view.h - STORE_BUTTON_H - 8.0;
        let line = ui.line_height(5.0);
        let about = wrap(ui, &item.about, 5.0, w);
        for text in about.iter().take(4) {
            ui.text(x, y, text, 5.0, Weight::Regular, self.palette.muted);
            y += line;
        }
        y += 8.0;

        let how = fit(ui, &item.how, 4.8, Weight::SemiBold, (w - 46.0).max(20.0));
        let category = if item.hat.is_some() { "Hat" } else { "Cape" };
        y = self.detail_row(ui, x, y, "Category", category);
        if let Some(added) = meta.as_ref().and_then(|meta| meta.added.as_deref()) {
            y = self.detail_row(ui, x, y, "Released", added);
        }
        y = self.detail_row(ui, x, y, "How to get", &how);
        let hd = item.cape.is_some_and(|cape| cape.hd().is_some());
        let tags = meta.as_ref().map_or(&[][..], |meta| &meta.tags[..]);
        let muted = self.palette.muted;
        let mut px = x;
        let animated = hd.then_some("Animated");
        let high = hd.then_some("HD");
        let tag_texts = animated
            .into_iter()
            .chain(high)
            .chain(tags.iter().map(|tag| &**tag));
        for tag in tag_texts.take(6) {
            let pill = Pill {
                text: tag,
                color: muted,
                icon: PillIcon::None,
            };
            let width = pill_width(ui, &pill);
            if px + width > x + w {
                break;
            }
            self.draw_pill(ui, px + width, y + 6.0, &pill);
            px += width + 4.0;
        }
        if px > x {
            y += 11.0 + 6.0;
        }
        y += 6.0;

        let more_h = 14.0 + 26.0;
        let mut shown = 0;
        for other in 0..entry_total(items) {
            if shown >= 4 || y + more_h > foot - 4.0 {
                break;
            }
            if other == index {
                continue;
            }
            let Some(entry) = entry_at(items, other) else {
                continue;
            };
            if entry.hat.is_some() != item.hat.is_some() {
                continue;
            }
            if shown == 0 {
                ui.text(x, y, "More like this", 5.4, Weight::SemiBold, rgb(TEXT));
            }
            let cell = Rect::new(x + shown as f32 * 34.0, y + 14.0, 22.0, 26.0);
            let zone = Rect::new(cell.x - 4.0, cell.y - 1.0, cell.w + 8.0, cell.h + 2.0);
            let hit = Hit::StoreCard(other);
            if self.is_hovered(hit) {
                ui.rect(zone.x, zone.y, zone.w, zone.h, alpha(rgb(TEXT), 0.06), 5.0);
            }
            let phase = 2.1 + shown as f32;
            if let Some(hat) = &entry.hat {
                self.hat_thumb(ui, hat, cell, view, (phase, false), gui_scale);
            } else if let Some(cape) = entry.cape {
                self.cape_thumb(ui, cape, cell);
            }
            self.push(zone, hit);
            shown += 1;
        }

        let button = Rect::new(x, foot, w, STORE_BUTTON_H);
        let equipped = item.equipped;
        if owned && (item.cape.is_some() || item.hat.is_some()) {
            let label = if equipped { "Take off" } else { "Equip" };
            self.button(ui, button, Hit::StoreEquip(index), label, !equipped);
        } else if item.offer == Offer::Code {
            self.button(ui, button, Hit::Redeem, "Redeem a code", true);
        } else {
            let label = match item.offer {
                Offer::Coins(amount) => format!("Get for {amount} coins soon"),
                _ => "Free".to_string(),
            };
            let label = fit(ui, &label, 5.0, Weight::Regular, w);
            let lw = ui.text_width(&label, 5.0, Weight::Regular);
            ui.text(
                button.x + (button.w - lw) / 2.0,
                button.y + (button.h - ui.line_height(5.0)) / 2.0,
                &label,
                5.0,
                Weight::Regular,
                self.palette.muted,
            );
        }
    }

    fn detail_row(&self, ui: &mut Ui, x: f32, y: f32, label: &str, value: &str) -> f32 {
        let size = 4.8;
        ui.text(x, y, label, size, Weight::Regular, self.palette.muted);
        ui.text(x + 46.0, y, value, size, Weight::SemiBold, rgb(TEXT));
        y + ui.line_height(size) + 3.0
    }

    fn draw_store_coins(&mut self, ui: &mut Ui, view: Rect) {
        self.back_link(ui, view.x + 1.0, view.y);
        let x = view.x + 1.0;
        let mut y = view.y + ui.line_height(5.4) + 8.0;
        coin(ui, (x + 6.0, y + 7.0), 12.0);
        ui.text(x + 18.0, y, "Mako Coins", 12.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(12.0) + 1.0;
        ui.text(
            x + 18.0,
            y,
            "Everything is free. Nothing is sold.",
            5.4,
            Weight::Regular,
            self.palette.muted,
        );
        y += ui.line_height(5.4) + 10.0;
        let text_w = (view.w - 40.0).max(60.0);
        let card_h = EARN.len() as f32 * (ui.line_height(6.0) + ui.line_height(5.0) + 7.0) + 12.0;
        ui.rect(
            x - 6.0,
            y - 6.0,
            (view.w - 6.0).max(0.0),
            card_h.min(view.y + view.h - y + 6.0),
            glass(false),
            TILE_RADIUS,
        );
        y += 2.0;
        let x = x + 6.0;
        for (title, text) in EARN {
            if y + 2.0 * ui.line_height(5.0) > view.y + view.h {
                break;
            }
            ui.rect(x, y + 2.0, 2.0, 11.0, self.palette.accent, 1.0);
            ui.text(x + 8.0, y, title, 6.0, Weight::SemiBold, rgb(TEXT));
            y += ui.line_height(6.0);
            let line = fit(ui, text, 5.0, Weight::Regular, text_w);
            ui.text(x + 8.0, y, &line, 5.0, Weight::Regular, self.palette.muted);
            y += ui.line_height(5.0) + 7.0;
        }
        if y + ui.line_height(5.0) <= view.y + view.h {
            ui.text(
                x,
                y + 2.0,
                "Your progress today and your streak will show here.",
                5.0,
                Weight::Regular,
                alpha(self.palette.muted, 0.7),
            );
        }
    }
}
