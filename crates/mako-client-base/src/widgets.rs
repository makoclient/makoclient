use mako_assets::{GUI_BACKGROUND, GUI_WIDGETS};
use mako_inventory::text_edit::{Clipboard, EditKey, TextEdit};
use mako_render::{Color, Ui, rgb, rgba};

use crate::font::BitmapFont;
use crate::text_field::{self, FieldView};
use winit::keyboard::KeyCode;

const TEXT: u32 = 0xe0e0e0;
const DISABLED: u32 = 0xa0a0a0;
const HOVER: u32 = 0xffffa0;
pub const BUTTON_H: f32 = 20.0;
pub const FIELD_H: f32 = 20.0;
const KNOB: f32 = 8.0;
const TILE: f32 = 32.0;
const SCROLLBAR_W: f32 = 6.0;
const SHADOW: [f32; 4] = [0.875, 0.625, 0.375, 0.125];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            x: x.floor(),
            y: y.floor(),
            w,
            h,
        }
    }

    pub fn contains(&self, (px, py): (f32, f32)) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

fn widget(u: f32, v: f32, w: f32, h: f32) -> [f32; 4] {
    [GUI_WIDGETS.x as f32 + u, GUI_WIDGETS.y as f32 + v, w, h]
}

pub fn button(
    ui: &mut Ui,
    font: &BitmapFont,
    rect: Rect,
    label: &str,
    enabled: bool,
    cursor: (f32, f32),
) {
    let hover = enabled && rect.contains(cursor);
    if !font.has_atlas() {
        let palette = crate::menu_theme::Palette::new(mako_mods::DEFAULT_ACCENT);
        title_button(ui, font, rect, label, enabled, hover, palette);
        return;
    }
    let v = match (enabled, hover) {
        (false, _) => 46.0,
        (true, false) => 66.0,
        (true, true) => 86.0,
    };
    let half = (rect.w / 2.0).floor();
    ui.sprite(
        rect.x,
        rect.y,
        half,
        rect.h,
        widget(0.0, v, half, 20.0),
        rgb(0xffffff),
    );
    ui.sprite(
        rect.x + half,
        rect.y,
        half,
        rect.h,
        widget(200.0 - half, v, half, 20.0),
        rgb(0xffffff),
    );
    let color = match (enabled, hover) {
        (false, _) => DISABLED,
        (true, true) => HOVER,
        (true, false) => TEXT,
    };
    font.draw_centered(
        ui,
        rect.x + (rect.w / 2.0).floor(),
        rect.y + (rect.h - 8.0) / 2.0,
        label,
        rgb(color),
    );
}

pub fn title_button(
    ui: &mut Ui,
    font: &BitmapFont,
    rect: Rect,
    label: &str,
    enabled: bool,
    hover: bool,
    palette: crate::menu_theme::Palette,
) {
    let Rect { x, y, w, h } = rect;
    let hover = enabled && hover;
    let tinted = |color: Color, alpha: f32| [color[0], color[1], color[2], alpha];
    let (fill, edge, text) = match (enabled, hover) {
        (false, _) => (
            tinted(palette.lobby, 0.8),
            tinted(palette.highlight, 0.1),
            rgb(DISABLED),
        ),
        (true, false) => (
            tinted(palette.lobby, 0.92),
            tinted(palette.highlight, 0.3),
            rgb(TEXT),
        ),
        (true, true) => (
            tinted(palette.lobby_hover, 0.95),
            palette.highlight,
            palette.hover_text,
        ),
    };
    ui.stroke(x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(0, 0.75), 0.0, 1.0);
    ui.rect(x, y, w, h, fill, 0.0);
    ui.stroke(x, y, w, h, edge, 0.0, 1.0);
    if enabled {
        let shade: Color = rgba(0, if hover { 0.2 } else { 0.28 });
        ui.rect(x + 1.0, y + h - 2.0, w - 2.0, 1.0, shade, 0.0);
    }
    if hover {
        ui.rect(x + 1.0, y + 1.0, w - 2.0, 1.0, rgba(0xffffff, 0.14), 0.0);
    }
    font.draw_centered(ui, x + (w / 2.0).floor(), y + (h - 8.0) / 2.0, label, text);
}

pub fn slider_value(rect: Rect, x: f32) -> f32 {
    ((x - (rect.x + KNOB / 2.0)) / (rect.w - KNOB)).clamp(0.0, 1.0)
}

pub fn slider(
    ui: &mut Ui,
    font: &BitmapFont,
    rect: Rect,
    label: &str,
    value: f32,
    enabled: bool,
    cursor: (f32, f32),
) {
    let half = (rect.w / 2.0).floor();
    let white = rgb(0xffffff);
    ui.sprite(
        rect.x,
        rect.y,
        half,
        rect.h,
        widget(0.0, 46.0, half, 20.0),
        white,
    );
    ui.sprite(
        rect.x + half,
        rect.y,
        half,
        rect.h,
        widget(200.0 - half, 46.0, half, 20.0),
        white,
    );
    let knob = rect.x + (value.clamp(0.0, 1.0) * (rect.w - KNOB)).floor();
    let side = KNOB / 2.0;
    ui.sprite(
        knob,
        rect.y,
        side,
        rect.h,
        widget(0.0, 66.0, side, 20.0),
        white,
    );
    ui.sprite(
        knob + side,
        rect.y,
        side,
        rect.h,
        widget(200.0 - side, 66.0, side, 20.0),
        white,
    );
    let color = match (enabled, rect.contains(cursor)) {
        (false, _) => DISABLED,
        (true, true) => HOVER,
        (true, false) => TEXT,
    };
    font.draw_centered(
        ui,
        rect.x + (rect.w / 2.0).floor(),
        rect.y + (rect.h - 8.0) / 2.0,
        label,
        rgb(color),
    );
}

fn dirt(ui: &mut Ui, from: f32, to: f32, offset: f32, tint: u32) {
    let w = ui.size().0;
    let texel = GUI_BACKGROUND.size as f32 / TILE;
    let mut y = -offset.rem_euclid(TILE);
    while y < to {
        let top = y.max(from);
        let bottom = (y + TILE).min(to);
        if bottom > top {
            let src = [
                GUI_BACKGROUND.x as f32,
                GUI_BACKGROUND.y as f32 + (top - y) * texel,
                GUI_BACKGROUND.size as f32,
                (bottom - top) * texel,
            ];
            let mut x = 0.0;
            while x < w {
                ui.sprite(x, top, TILE, bottom - top, src, rgb(tint));
                x += TILE;
            }
        }
        y += TILE;
    }
}

pub fn background(ui: &mut Ui) {
    let h = ui.size().1;
    background_band(ui, 0.0, h);
}

pub fn background_band(ui: &mut Ui, from: f32, to: f32) {
    dirt(ui, from, to, 0.0, 0x404040);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct List {
    pub top: f32,
    pub bottom: f32,
    pub slot: f32,
    pub rows: usize,
    pub bar_x: f32,
    /// Extra space above the first row, inside the scrolling area (the Statistics column header icons).
    pub lead: f32,
}

impl List {
    pub fn max_scroll(&self) -> f32 {
        (self.rows as f32 * self.slot + self.lead - (self.bottom - self.top - 4.0)).max(0.0)
    }

    pub fn clamp(&self, scroll: f32) -> f32 {
        scroll.clamp(0.0, self.max_scroll())
    }

    pub fn row_y(&self, row: usize, scroll: f32) -> f32 {
        self.top + 4.0 + self.lead - scroll.trunc() + row as f32 * self.slot
    }

    pub fn holds(&self, y: f32) -> bool {
        y >= self.top && y <= self.bottom
    }

    pub fn wheel(&self, scroll: f32, notches: i32) -> f32 {
        self.clamp(scroll - notches as f32 * (self.slot / 2.0).floor())
    }

    pub fn draw_back(&self, ui: &mut Ui, scroll: f32) {
        dirt(ui, self.top, self.bottom, scroll.trunc(), 0x202020);
    }

    pub fn draw_front(&self, ui: &mut Ui, scroll: f32) {
        let (w, h) = ui.size();
        dirt(ui, 0.0, self.top, 0.0, 0x404040);
        dirt(ui, self.bottom, h, 0.0, 0x404040);
        for (i, alpha) in SHADOW.iter().enumerate() {
            let i = i as f32;
            ui.rect(0.0, self.top + i, w, 1.0, rgba(0, *alpha), 0.0);
            ui.rect(0.0, self.bottom - 1.0 - i, w, 1.0, rgba(0, *alpha), 0.0);
        }
        self.draw_scrollbar(ui, scroll);
    }

    pub fn scrollbar_thumb(&self) -> Option<f32> {
        let span = self.bottom - self.top;
        (self.max_scroll() > 0.0 && span > 8.0).then(|| {
            let content = self.rows as f32 * self.slot + self.lead;
            (span * span / content)
                .floor()
                .clamp(32.0_f32.min(span - 8.0), span - 8.0)
        })
    }

    pub fn draw_scrollbar(&self, ui: &mut Ui, scroll: f32) {
        let Some(thumb) = self.scrollbar_thumb() else {
            return;
        };
        let span = self.bottom - self.top;
        let y = (scroll.trunc() * (span - thumb) / self.max_scroll() + self.top)
            .floor()
            .max(self.top);
        ui.rect(self.bar_x, self.top, SCROLLBAR_W, span, rgb(0), 0.0);
        ui.rect(self.bar_x, y, SCROLLBAR_W, thumb, rgb(0x808080), 0.0);
        ui.rect(
            self.bar_x,
            y,
            SCROLLBAR_W - 1.0,
            thumb - 1.0,
            rgb(0xc0c0c0),
            0.0,
        );
    }
}

pub fn gradient(ui: &mut Ui, top: u32, bottom: u32) {
    let (w, h) = ui.size();
    let rows = h.ceil().max(1.0) as u32;
    let channel = |argb: u32, shift: u32| ((argb >> shift) & 0xff) as f32;
    for row in 0..rows {
        let t = (row as f32 + 0.5) / rows as f32;
        let mix = |shift: u32| {
            let (a, b) = (channel(top, shift), channel(bottom, shift));
            a + (b - a) * t
        };
        let color = ((mix(16).round() as u32) << 16)
            | ((mix(8).round() as u32) << 8)
            | mix(0).round() as u32;
        ui.rect(0.0, row as f32, w, 1.0, rgba(color, mix(24) / 255.0), 0.0);
    }
}

pub fn dim(ui: &mut Ui) {
    gradient(ui, 0xc010_1010, 0xd010_1010);
}

pub fn field_box(ui: &mut Ui, rect: Rect, focused: bool) {
    ui.rect(
        rect.x - 1.0,
        rect.y - 1.0,
        rect.w + 2.0,
        rect.h + 2.0,
        rgb(0xa0a0a0), // grey whether focused or not, like the real text fields
        0.0,
    );
    ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(0), 0.0);
    if focused {
        ui.typing_at(rect.x, rect.y, rect.w, rect.h);
    }
}

/// Where the text of a field starts and how much room it has.
pub fn field_text(rect: Rect) -> (f32, f32, f32) {
    (rect.x + 4.0, rect.y + (rect.h - 8.0) / 2.0, rect.w - 10.0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    edit: TextEdit,
    max: usize,
}

impl Field {
    pub fn new(text: &str, max: usize) -> Self {
        let mut edit = TextEdit::new(max.max(text.encode_utf16().count()));
        edit.set(text);
        Self { edit, max }
    }

    pub fn text(&self) -> String {
        self.edit.text()
    }

    pub fn before_cursor(&self) -> String {
        self.edit.before_cursor()
    }

    pub fn after_cursor(&self) -> String {
        self.edit.slice(self.edit.cursor(), self.edit.len())
    }

    pub fn place_cursor(&mut self, at: usize) {
        self.edit.place_cursor(at, false);
    }

    pub fn type_text(&mut self, text: &str) {
        if !text.is_empty() && !text.chars().all(char::is_control) {
            self.edit.insert(text);
        }
    }

    pub fn backspace(&mut self) {
        self.edit.backspace(false);
    }

    pub fn apply(
        &mut self,
        key: EditKey,
        word: bool,
        select: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        self.edit.apply(key, word, select, clipboard)
    }

    pub fn press(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        shift: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        let key = match code {
            KeyCode::Backspace => EditKey::Backspace,
            _ => match text_field::edit_key(code, ctrl) {
                Some(key) => key,
                None => return false,
            },
        };
        self.edit.apply(key, ctrl, shift, clipboard);
        true
    }

    pub fn draw(&self, ui: &mut Ui, font: &BitmapFont, rect: Rect, focused: bool, blink: bool) {
        field_box(ui, rect, focused);
        self.draw_line(ui, font, field_text(rect), TEXT, focused && blink);
    }

    pub fn draw_line(
        &self,
        ui: &mut Ui,
        font: &BitmapFont,
        at: (f32, f32, f32),
        color: u32,
        show_cursor: bool,
    ) {
        text_field::draw(
            ui,
            font,
            &self.edit,
            &mut FieldView::default(),
            at,
            color,
            show_cursor,
            self.max,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_hit_test_is_half_open() {
        let r = Rect::new(10.4, 10.6, 20.0, 20.0);
        assert_eq!((r.x, r.y), (10.0, 10.0));
        assert!(r.contains((10.0, 10.0)));
        assert!(!r.contains((30.0, 15.0)));
    }

    #[test]
    fn fields_limit_and_filter_input() {
        let mut f = Field::new("abc\n", 5);
        assert_eq!(f.text(), "abc");
        f.type_text("defgh");
        assert_eq!(f.text(), "abcde");
        f.backspace();
        assert_eq!(f.text(), "abcd");
    }

    #[test]
    fn a_saved_text_is_never_cut() {
        let name = format!("{}A", "\u{1f600}".repeat(16));
        let mut f = Field::new(&name, 32);
        assert_eq!(f.text(), name);
        f.type_text("x");
        assert_eq!(f.text(), name);
    }

    #[test]
    fn fields_support_paste_selection_and_the_cursor() {
        struct Board(Option<String>);
        impl Clipboard for Board {
            fn get(&mut self) -> Option<String> {
                self.0.clone()
            }
            fn set(&mut self, text: &str) {
                self.0 = Some(text.to_string());
            }
        }
        let mut board = Board(Some("mc.example.net\n".into()));
        let mut f = Field::new("old", 32);
        assert!(f.press(KeyCode::KeyA, true, false, &mut board));
        assert!(f.press(KeyCode::KeyV, true, false, &mut board));
        assert_eq!(f.text(), "mc.example.net");
        assert!(!f.press(KeyCode::KeyV, false, false, &mut board));
        f.press(KeyCode::Home, false, false, &mut board);
        f.type_text("x");
        assert_eq!(f.text(), "xmc.example.net");
        f.press(KeyCode::End, false, true, &mut board);
        f.press(KeyCode::KeyX, true, false, &mut board);
        assert_eq!(f.text(), "x");
        assert_eq!(board.0.as_deref(), Some("mc.example.net"));
        f.press(KeyCode::Backspace, true, false, &mut board);
        assert_eq!(f.text(), "");
    }

    #[test]
    fn widgets_draw_without_panicking() {
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        let font = BitmapFont::from_atlas(&[]);
        background(&mut ui);
        dim(&mut ui);
        button(
            &mut ui,
            &font,
            Rect::new(10.0, 10.0, 98.0, BUTTON_H),
            "Done",
            true,
            (20.0, 15.0),
        );
        Field::new("127.0.0.1", 64).draw(
            &mut ui,
            &font,
            Rect::new(10.0, 40.0, 200.0, FIELD_H),
            true,
            true,
        );
    }
}
