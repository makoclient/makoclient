use std::path::PathBuf;
use std::sync::OnceLock;

use mako_render::{Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::v774_edit::{Field, Mods};
use crate::v774_frames;
use crate::v774_options::{draw_button, draw_text_at, shadowed};
use crate::widgets::Rect;

pub struct ShopRow<'a> {
    pub title: &'a str,
    pub author: &'a str,
    pub downloads: &'a str,
    pub installed: bool,
}

pub trait PackShop {
    fn search(&mut self, query: &str);
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn row(&self, row: usize) -> Option<ShopRow<'_>>;
    fn installing(&self) -> Option<usize>;
    fn install(&mut self, row: usize);
    fn sort_label(&self) -> &str;
    fn next_sort(&mut self);
    fn page_text(&self) -> &str;
    fn turn_page(&mut self, forward: bool);
    fn status(&self) -> Option<(&str, bool)>;
    fn poll(&mut self) -> Option<String>;
}

pub type MakeShop = fn(PathBuf) -> Box<dyn PackShop>;

static SHOP: OnceLock<MakeShop> = OnceLock::new();

pub fn set_pack_shop(shop: MakeShop) {
    let _ = SHOP.set(shop);
}

pub(crate) fn available() -> bool {
    SHOP.get().is_some()
}

const QUERY_MAX: usize = 64;
const SIZE: f32 = 8.0;
const TOP: f32 = 40.0;
const BOTTOM: f32 = 46.0;
const ROW: f32 = 24.0;
const WIDTH: f32 = 300.0;
const INSTALL_W: f32 = 60.0;
const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xa0a0a0;
const TEXT: u32 = 0xe0e0e0;
const RED: u32 = 0xff5555;

pub(crate) struct ShopView {
    shop: Box<dyn PackShop>,
    query: Field,
    first: usize,
}

impl ShopView {
    pub fn open(folder: PathBuf) -> Option<Self> {
        SHOP.get().map(|make| Self::new(make(folder)))
    }

    fn new(shop: Box<dyn PackShop>) -> Self {
        Self {
            shop,
            query: Field::new(QUERY_MAX),
            first: 0,
        }
    }

    pub fn poll(&mut self) -> Option<String> {
        self.shop.poll()
    }

    pub fn key(&mut self, code: KeyCode, text: Option<&str>, mods: Mods) {
        if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            self.first = 0;
            self.shop.search(self.query.text());
        } else {
            self.query.key(code, text, mods);
        }
    }

    fn visible(size: (f32, f32)) -> usize {
        (((size.1 - TOP - BOTTOM) / ROW).floor() as usize).max(1)
    }

    pub fn scroll(&mut self, size: (f32, f32), notches: i32) {
        let last = self.shop.len().saturating_sub(Self::visible(size));
        let next = self.first as i64 - i64::from(notches);
        self.first = next.clamp(0, last as i64) as usize;
    }

    fn search_box(size: (f32, f32)) -> Rect {
        Rect::new((size.0 / 2.0 - 100.0).floor(), 18.0, 200.0, 15.0)
    }

    fn row_rect(size: (f32, f32), slot: usize) -> Rect {
        let width = WIDTH.min(size.0 - 20.0);
        Rect::new(
            ((size.0 - width) / 2.0).floor(),
            TOP + slot as f32 * ROW,
            width,
            ROW - 2.0,
        )
    }

    fn install_rect(row: Rect) -> Rect {
        Rect::new(row.x + row.w - INSTALL_W, row.y + 1.0, INSTALL_W, 20.0)
    }

    fn footer(size: (f32, f32)) -> [Rect; 4] {
        let left = (size.0 / 2.0).floor() - 156.0;
        let y = size.1 - 26.0;
        [(0.0, 60.0), (64.0, 120.0), (188.0, 60.0), (252.0, 60.0)]
            .map(|(x, width)| Rect::new(left + x, y, width, 20.0))
    }

    pub fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) -> bool {
        let [previous, sort, back, next] = Self::footer(size);
        if back.contains(cursor) {
            return true;
        }
        if sort.contains(cursor) {
            self.first = 0;
            self.shop.next_sort();
        } else if previous.contains(cursor) || next.contains(cursor) {
            self.first = 0;
            self.shop.turn_page(next.contains(cursor));
        } else {
            for slot in 0..Self::visible(size) {
                let index = self.first + slot;
                if Self::install_rect(Self::row_rect(size, slot)).contains(cursor)
                    && self.shop.row(index).is_some_and(|row| !row.installed)
                {
                    self.shop.install(index);
                }
            }
        }
        false
    }

    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32)) {
        let size = ui.size();
        draw_text_at(ui, 4.0, "Download Resource Packs", WHITE);
        let field = Self::search_box(size);
        v774_frames::field(ui, field, true);
        let inside = (field.x + 4.0, field.y + 3.0, field.w - 8.0, 11.0);
        self.query.draw(ui, inside, TEXT, 0x000000, true);
        let installing = self.shop.installing();
        for slot in 0..Self::visible(size) {
            let index = self.first + slot;
            let Some(pack) = self.shop.row(index) else {
                break;
            };
            let rect = Self::row_rect(size, slot);
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgba(0x000000, 0.4), 0.0);
            let room = rect.w - INSTALL_W - 8.0;
            ui.set_clip(Some((rect.x, rect.y, room, rect.h)));
            shadowed(ui, rect.x + 3.0, rect.y + 2.0, pack.title, WHITE);
            let by = rect.x + 3.0;
            let y = rect.y + 12.0;
            ui.text(by, y, pack.author, SIZE, Weight::Regular, rgb(GRAY));
            let after = by + ui.text_width(pack.author, SIZE, Weight::Regular) + 8.0;
            ui.text(after, y, pack.downloads, SIZE, Weight::Regular, rgb(GRAY));
            let unit = after + ui.text_width(pack.downloads, SIZE, Weight::Regular) + 3.0;
            ui.text(unit, y, "downloads", SIZE, Weight::Regular, rgb(GRAY));
            ui.set_clip(None);
            let cancels = installing == Some(index);
            let label = if cancels {
                "Cancel"
            } else if pack.installed {
                "Installed"
            } else {
                "Install"
            };
            let enabled = cancels || (installing.is_none() && !pack.installed);
            let button = Self::install_rect(rect);
            let hover = enabled && button.contains(cursor);
            draw_button(ui, button, label, enabled, hover, TEXT);
        }
        if let Some((status, failed)) = self.shop.status() {
            let color = if failed { RED } else { TEXT };
            draw_text_at(ui, size.1 - 40.0, status, color);
        } else {
            draw_text_at(ui, size.1 - 40.0, self.shop.page_text(), GRAY);
        }
        let labels = ["Previous", self.shop.sort_label(), "Back", "Next"];
        for (rect, label) in Self::footer(size).into_iter().zip(labels) {
            draw_button(ui, rect, label, true, rect.contains(cursor), TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    struct Fake(Rc<RefCell<Vec<String>>>);

    impl PackShop for Fake {
        fn search(&mut self, query: &str) {
            self.0.borrow_mut().push(format!("search {query}"));
        }

        fn len(&self) -> usize {
            10
        }

        fn row(&self, row: usize) -> Option<ShopRow<'_>> {
            (row < 10).then_some(ShopRow {
                title: "Pack",
                author: "by someone",
                downloads: "1 download",
                installed: row == 1,
            })
        }

        fn installing(&self) -> Option<usize> {
            None
        }

        fn install(&mut self, row: usize) {
            self.0.borrow_mut().push(format!("install {row}"));
        }

        fn sort_label(&self) -> &str {
            "Sort"
        }

        fn next_sort(&mut self) {
            self.0.borrow_mut().push("sort".into());
        }

        fn page_text(&self) -> &str {
            ""
        }

        fn turn_page(&mut self, forward: bool) {
            self.0.borrow_mut().push(format!("page {forward}"));
        }

        fn status(&self) -> Option<(&str, bool)> {
            None
        }

        fn poll(&mut self) -> Option<String> {
            None
        }
    }

    const SCREEN: (f32, f32) = (427.0, 240.0);

    fn middle(rect: Rect) -> (f32, f32) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn presses_and_keys_reach_the_shop() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let mut view = ShopView::new(Box::new(Fake(calls.clone())));
        view.key(KeyCode::KeyA, Some("a"), Mods::default());
        view.key(KeyCode::Enter, None, Mods::default());
        let row = |slot| ShopView::install_rect(ShopView::row_rect(SCREEN, slot));
        assert!(!view.press(middle(row(0)), SCREEN));
        assert!(!view.press(middle(row(1)), SCREEN));
        view.scroll(SCREEN, -20);
        assert!(!view.press(middle(row(0)), SCREEN));
        let [previous, sort, back, next] = ShopView::footer(SCREEN);
        view.press(middle(sort), SCREEN);
        view.press(middle(next), SCREEN);
        view.press(middle(previous), SCREEN);
        assert!(view.press(middle(back), SCREEN));
        let first = 10 - ShopView::visible(SCREEN);
        assert_eq!(
            *calls.borrow(),
            [
                "search a".to_string(),
                "install 0".into(),
                format!("install {first}"),
                "sort".into(),
                "page true".into(),
                "page false".into(),
            ]
        );
    }
}
