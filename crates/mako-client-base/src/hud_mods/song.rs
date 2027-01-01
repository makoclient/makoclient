use mako_mods::{ModConfig, NOW_PLAYING};
use mako_render::{rgb, rgba};

use super::{DIM, HudFrame, Painter, TEXT_H, WHITE};
use crate::now_playing::{ACCENT, NowPlayingView, WORDS_WIDTH, Words};
use crate::visual::lyrics_places;
use crate::widgets::Rect;

const COVER: f32 = 24.0;
const GAP: f32 = 5.0;
const ROW: f32 = 10.0;
const LEAST_TEXT: f32 = 75.0;
const MOST_TEXT: f32 = 120.0;
const BAR: f32 = 2.0;
const NO_COVER: (u32, u32) = (0x6f5bd6, 0x2f2a63);
/// Two notes with a beam, for songs without a cover: left, top, width, height and corner radius.
const NOTES: [[f32; 5]; 5] = [
    [9.0, 6.0, 9.0, 2.0, 0.0],
    [9.0, 6.0, 1.0, 11.0, 0.0],
    [17.0, 6.0, 1.0, 10.0, 0.0],
    [6.0, 15.0, 4.0, 3.0, 1.5],
    [14.0, 14.0, 4.0, 3.0, 1.5],
];
const COMING: f32 = 0.3;

fn sample(words: bool) -> NowPlayingView<'static> {
    NowPlayingView {
        title: "Song title",
        artist: "Artist",
        cover: None,
        progress: Some(0.4),
        age: 0.0,
        words: words.then_some(Words {
            rows: ["The words show up here", "in time with the song"],
            next_below: true,
            age: COMING,
            pause: None,
        }),
    }
}

/// The song that plays: its cover, title, artist and how far it is, and below that its lyrics.
pub(super) fn draw(config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    if !config.flag(NOW_PLAYING, "box") {
        return None;
    }
    let song = match frame.now_playing {
        Some(song) => song,
        None if frame.sample => sample(lyrics_places(config).0),
        None => return None,
    };
    let cover = config.flag(NOW_PLAYING, "cover");
    let left = if cover { COVER + GAP } else { 0.0 };
    let room = if song.words.is_some() {
        WORDS_WIDTH - left
    } else {
        let widest = p.font.width(song.title).max(p.font.width(song.artist));
        (widest - 1.0).ceil().clamp(LEAST_TEXT, MOST_TEXT)
    };
    if cover {
        picture(p, song.cover.is_some());
    }
    let top = if cover { 1.0 } else { 0.0 };
    let middle = if song.artist.is_empty() {
        ROW / 2.0
    } else {
        0.0
    };
    sliding(p, (left, top + middle), room, song.title, p.ink, song.age);
    sliding(p, (left, top + ROW), room, song.artist, DIM, song.age);
    let bar = top + 2.0 * ROW + 1.0;
    p.grow(left + room, bar + BAR);
    if let Some(progress) = song.progress {
        let themed = config.flag(NOW_PLAYING, "match_theme");
        let own = song.cover.unwrap_or(ACCENT);
        let accent = if themed { p.label } else { own };
        let way = Rect::new(left, bar, room, BAR);
        p.rect(way, rgba(p.ink, 0.22), BAR / 2.0);
        let done = way.w * progress.clamp(0.0, 1.0);
        p.rect(Rect { w: done, ..way }, rgb(accent), BAR / 2.0);
    }
    if let Some(song_words) = &song.words {
        words(p, bar + BAR + 5.0, song_words);
    }
    Some(())
}

fn picture(p: &mut Painter, known: bool) {
    p.grow(COVER, COVER);
    let (x, y) = p.origin;
    let Some(ui) = p.ui.as_deref_mut() else {
        return;
    };
    if known {
        ui.song_cover(x, y, COVER, rgb(WHITE), 2.0);
        return;
    }
    let colors = (rgb(NO_COVER.0), rgb(NO_COVER.1));
    ui.gradient_rect((x, y, COVER, COVER), colors, 2.0);
    for [left, top, w, h, radius] in NOTES {
        ui.rect(x + left, y + top, w, h, rgb(WHITE), radius);
    }
}

/// A text that goes to its end and back again when its room is too narrow.
fn sliding(p: &mut Painter, (x, y): (f32, f32), room: f32, text: &str, color: u32, seconds: f32) {
    p.grow(x + room, y + TEXT_H);
    let (x, y) = (p.origin.0 + x, p.origin.1 + y);
    let Some(ui) = p.ui.as_deref_mut() else {
        return;
    };
    let over = p.font.width(text) - 1.0 - room;
    if over <= 0.0 {
        p.font.draw(ui, x, y, text, rgb(color));
        return;
    }
    let clip = ui.narrow_clip((x, y, room + 1.0, TEXT_H + 1.0));
    let left = x - whole_pixels(slide(over, seconds), ui.scale());
    p.font.draw(ui, left, y, text, rgb(color));
    ui.restore_clip(clip);
}

/// How far to the left such a text is, after some seconds.
fn slide(over: f32, seconds: f32) -> f32 {
    const REST: f32 = 2.5;
    const SPEED: f32 = 16.0;
    let way = over / SPEED;
    let at = seconds.rem_euclid(2.0 * (REST + way));
    let (there, back) = (at - REST, at - 2.0 * REST - way);
    if back > 0.0 {
        over - back * SPEED
    } else {
        (there * SPEED).clamp(0.0, over)
    }
}

fn whole_pixels(length: f32, scale: f32) -> f32 {
    (length * scale).round() / scale
}

/// The next line stands below in grey, and moves up into the light when it is sung. Only then comes
/// the one after it.
fn words(p: &mut Painter, top: f32, words: &Words) {
    p.grow(WORDS_WIDTH, top + ROW + TEXT_H);
    let come = (words.age / COMING).clamp(0.0, 1.0);
    let come = 1.0 - (1.0 - come).powi(3);
    if let Some(part) = words.pause {
        for dot in 0..3 {
            let lit = (part * 3.0 - dot as f32).clamp(0.0, 1.0);
            let place = Rect::new(1.0 + 5.0 * dot as f32, top + 3.0, 2.0, 2.0);
            p.rect(place, rgba(p.ink, (0.25 + 0.65 * lit) * come), 1.0);
        }
    } else {
        let scale = p.ui.as_deref().map_or(1.0, mako_render::Ui::scale);
        let lower = whole_pixels((1.0 - come) * ROW, scale);
        p.faded(0.0, top + lower, words.rows[0], p.ink, 0.4 + 0.6 * come);
    }
    let (color, alpha) = if words.next_below {
        (DIM, 0.7)
    } else {
        (p.ink, 1.0)
    };
    let late = (2.0 * come - 1.0).max(0.0);
    p.faded(0.0, top + ROW, words.rows[1], color, alpha * late);
}

#[cfg(test)]
mod tests {
    use mako_mods::SettingValue;
    use mako_render::Ui;
    use mako_world::Inventory;

    use super::super::tests::frame as empty_frame;
    use super::super::{element_size, hud_ids, paint};
    use super::*;
    use crate::chat::Translations;
    use crate::font::BitmapFont;
    use crate::items::ItemIcons;

    const SONG: NowPlayingView = NowPlayingView {
        title: "Blue kite",
        artist: "Nobody",
        cover: Some(0xff8800),
        progress: Some(0.5),
        age: 3.0,
        words: None,
    };
    const WORDS: Words = Words {
        rows: ["the kite is blue", "and the wind is up"],
        next_below: true,
        age: 1.0,
        pause: None,
    };

    fn with_frame<T>(
        song: Option<NowPlayingView>,
        sample: bool,
        then: impl FnOnce(&HudFrame) -> T,
    ) -> T {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let frame = HudFrame {
            now_playing: song,
            ..empty_frame(&font, &items, &inventory, &lang, sample)
        };
        then(&frame)
    }

    fn size(config: &ModConfig, song: Option<NowPlayingView>) -> Option<(f32, f32)> {
        with_frame(song, false, |frame| {
            element_size(NOW_PLAYING, config, frame)
        })
    }

    #[test]
    fn the_box_is_only_there_while_a_song_plays() {
        let mut config = ModConfig::default();
        assert!(hud_ids().any(|id| id == NOW_PLAYING));
        assert!(!config.enabled(NOW_PLAYING));
        assert_eq!(size(&config, None), None);
        assert_eq!(size(&config, Some(SONG)), Some((110.0, 30.0)));
        assert!(config.set_value(NOW_PLAYING, "box", SettingValue::Bool(false)));
        assert_eq!(size(&config, Some(SONG)), None);
    }

    #[test]
    fn the_box_has_the_same_size_for_all_of_a_song() {
        let config = ModConfig::default();
        let sized = |song| size(&config, Some(song));
        let full = sized(SONG);
        for song in [
            NowPlayingView {
                cover: None,
                ..SONG
            },
            NowPlayingView {
                progress: None,
                ..SONG
            },
            NowPlayingView {
                progress: Some(0.0),
                ..SONG
            },
            NowPlayingView { artist: "", ..SONG },
        ] {
            assert_eq!(sized(song), full, "{song:?}");
        }
        let long = NowPlayingView {
            title: "A title that is a lot wider than all the room there is for it",
            ..SONG
        };
        assert_eq!(sized(long), Some((155.0, 30.0)));
        for words in [
            WORDS,
            Words {
                rows: ["", "and the wind is up"],
                pause: Some(0.5),
                ..WORDS
            },
            Words {
                rows: ["the kite is blue", ""],
                ..WORDS
            },
        ] {
            let song = NowPlayingView {
                words: Some(words),
                ..SONG
            };
            assert_eq!(sized(song), Some((150.0, 53.0)), "{words:?}");
            let long = NowPlayingView {
                words: Some(words),
                ..long
            };
            assert_eq!(sized(long), sized(song));
        }
    }

    #[test]
    fn the_sample_has_lyrics_when_the_player_wants_them_in_the_box() {
        let mut config = ModConfig::default();
        let sampled = |config: &ModConfig| {
            with_frame(None, true, |frame| element_size(NOW_PLAYING, config, frame))
        };
        assert_eq!(sampled(&config), Some((110.0, 30.0)));
        for (place, height) in [(1, 53.0), (2, 30.0), (3, 53.0)] {
            assert!(config.set_value(NOW_PLAYING, "lyrics", SettingValue::Choice(place)));
            assert_eq!(sampled(&config).unwrap().1, height, "{place}");
        }
    }

    #[test]
    fn everything_is_drawn_inside_the_box() {
        let mut config = ModConfig::default();
        let long = "A title that is a lot wider than all the room there is for it";
        for cover in [true, false] {
            assert!(config.set_value(NOW_PLAYING, "cover", SettingValue::Bool(cover)));
            for age in [0.0, 0.1, 4.0, 9.0] {
                let song = NowPlayingView {
                    title: long,
                    age,
                    words: Some(Words { age, ..WORDS }),
                    ..SONG
                };
                let size = size(&config, Some(song)).unwrap();
                let mut ui = Ui::new();
                ui.begin(854, 480, 2.0);
                with_frame(Some(song), false, |frame| {
                    paint(&mut ui, NOW_PLAYING, &config, frame, (10.0, 20.0), size);
                });
                let [_, y, _, h] = ui.extent_since(0).unwrap();
                assert!(y >= 19.0 && y + h <= 21.0 + size.1, "{cover} {age}");
            }
        }
    }

    #[test]
    fn a_wide_title_goes_to_its_end_and_back() {
        let at = |seconds| slide(32.0, seconds);
        for (seconds, left) in [
            (0.0, 0.0),
            (2.5, 0.0),
            (3.5, 16.0),
            (4.5, 32.0),
            (6.9, 32.0),
            (8.0, 16.0),
            (9.0, 0.0),
            (11.0, 0.0),
            (12.5, 16.0),
        ] {
            assert!(
                (at(seconds) - left).abs() < 1e-3,
                "{seconds}: {}",
                at(seconds)
            );
        }
    }
}
