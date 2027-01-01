use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use mako_now_playing::{Clock, Finder, Found, Lyrics, Song, Update, Watcher};
use mako_render::Renderer;
use mako_render::sky_words::{SkyWords, SmoothFont, WordsPicture};

use crate::book::wrap;
use crate::font::BitmapFont;
use crate::visual::{NowPlayingLook, SkyLyricsColor};

/// How wide the box is when it shows lyrics.
pub const WORDS_WIDTH: f32 = 144.0;
/// The colour of a song without a cover.
pub const ACCENT: u32 = 0xff8ad8;
/// A line comes up a moment before it is sung, in seconds.
const AHEAD: f64 = 0.1;
/// In the sky a line makes room a little before the next one comes up.
const ROOM: f64 = 0.25;
/// What comes sooner than this after the last line leaves no time for that.
const SHORT: f64 = 1.0;
/// A longer line ends in a part that nobody sings.
const LONGEST_LINE: f64 = 10.0;
/// A clock that is set back by less stands still until the song is there again. No line comes twice.
const SET_BACK: f64 = 1.0;

/// What the box shows of the song that plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NowPlayingView<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    /// The strongest colour of the cover, which the renderer has; none without a cover.
    pub cover: Option<u32>,
    pub progress: Option<f32>,
    /// For how many seconds this song is shown.
    pub age: f32,
    pub words: Option<Words<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Words<'a> {
    /// What is sung, and below it the rest of that or the line that comes next.
    pub rows: [&'a str; 2],
    pub next_below: bool,
    /// Seconds since the first row came.
    pub age: f32,
    /// How much of a pause is over when nothing is sung.
    pub pause: Option<f32>,
}

/// The song that plays on the computer, with its cover and lyrics. The system and the lyrics service are
/// asked on threads that only run while the mod shows something.
#[derive(Default)]
pub struct NowPlaying(Option<Running>);

/// A helper that could not start stays away: it is not tried again every frame.
#[derive(Default)]
struct Running {
    watcher: Option<Option<Watcher>>,
    finder: Option<Option<Finder>>,
    track: Track,
    rows: Option<Rows>,
    sky: Option<Sky>,
}

impl NowPlaying {
    /// Goes on by a frame. Without a look everything stops, also in the renderer.
    pub fn update(
        &mut self,
        look: Option<NowPlayingLook>,
        font: &BitmapFont,
        renderer: &mut Renderer,
    ) {
        if let Some(look) = look {
            let running = self.0.get_or_insert_default();
            running.update(look, font, renderer);
        } else if self.0.take().is_some() {
            renderer.set_song_cover(None);
            renderer.set_sky_words(None);
        }
    }

    /// A made-up song at some second of it. Nobody is asked for anything.
    pub fn record(
        &mut self,
        (seconds, length): (f64, f64),
        lyrics: &str,
        accent: u32,
        look: NowPlayingLook,
        font: &BitmapFont,
        renderer: &mut Renderer,
    ) {
        let now = Instant::now();
        let running = self.0.get_or_insert_with(|| Running {
            watcher: Some(None),
            finder: Some(None),
            ..Running::default()
        });
        running.track = Track {
            song: Some(Arc::new(Song {
                id: 1,
                title: "Paper Boats".to_owned(),
                artist: "The Examples".to_owned(),
            })),
            since: now.checked_sub(std::time::Duration::from_secs_f64(seconds)),
            age: 0.0,
            playing: true,
            clock: Some(Clock::new(now, seconds, 0.0, length)),
            seconds,
            accent: Some(accent),
            asked: None,
            lyrics: Lyrics::parse(lyrics).map(Arc::new),
        };
        running.update(look, font, renderer);
    }

    pub fn view(&self) -> Option<NowPlayingView<'_>> {
        let Running { track, rows, .. } = self.0.as_ref()?;
        let song = track.song.as_ref().filter(|_| track.playing)?;
        Some(NowPlayingView {
            title: &song.title,
            artist: &song.artist,
            cover: track.accent,
            progress: track
                .clock
                .map(|clock| (track.seconds / clock.length) as f32),
            age: track.age,
            words: rows.as_ref().and_then(|rows| rows.words(track.seconds)),
        })
    }
}

impl Running {
    fn update(&mut self, look: NowPlayingLook, font: &BitmapFont, renderer: &mut Renderer) {
        let now = Instant::now();
        if let Some(watcher) = self.watcher.get_or_insert_with(Watcher::start) {
            while let Some(update) = watcher.poll() {
                if let Update::Cover(cover) = &update {
                    renderer.set_song_cover(cover.as_ref().map(|cover| &cover.rgba[..]));
                }
                self.track.hear(update, now);
            }
        }
        self.track.tick(now);
        if look.box_lyrics || look.sky_lyrics.is_some() {
            if let Some(finder) = self.finder.get_or_insert_with(Finder::start) {
                if let Some((song, length)) = self.track.question() {
                    finder.ask(song, length);
                }
                while let Some(found) = finder.poll() {
                    self.track.answer(found);
                }
            }
        } else {
            self.finder = None;
            self.track.asked = None;
            self.track.lyrics = None;
        }
        let sung = self.track.sung();
        self.rows = match &sung {
            Some((song, lyrics, moment)) if look.box_lyrics => {
                let rows = self.rows.take();
                Some(Rows::fit(rows, *song, lyrics, *moment, font))
            }
            _ => None,
        };
        let Some(look) = look.sky_lyrics else {
            if self.sky.take().is_some() {
                renderer.set_sky_words(None);
            }
            return;
        };
        let sky = self.sky.get_or_insert_default();
        let line = sung.and_then(|(song, lyrics, moment)| {
            let key = |line| Key {
                song,
                line,
                font: font.generation(),
                pixels: look.pixels,
            };
            let line = moment.line_in_the_sky(self.track.seconds);
            sky.line(line.map(key), moment.next.map(key), &lyrics, font)
        });
        renderer.set_sky_words(Some(SkyWords {
            line,
            size: look.size,
            color: match look.color {
                SkyLyricsColor::Sky => None,
                SkyLyricsColor::Cover => self.track.accent.map(|accent| {
                    let [r, g, b, _] = mako_render::rgb(accent);
                    [r, g, b]
                }),
                SkyLyricsColor::Own(color) => Some(color),
            },
        }));
    }
}

/// What is known about the song.
#[derive(Default)]
struct Track {
    song: Option<Arc<Song>>,
    since: Option<Instant>,
    age: f32,
    playing: bool,
    clock: Option<Clock>,
    seconds: f64,
    accent: Option<u32>,
    /// The song and the whole seconds of its length that the lyrics were asked for.
    asked: Option<(u64, u32)>,
    lyrics: Option<Arc<Lyrics>>,
}

impl Track {
    fn hear(&mut self, update: Update, now: Instant) {
        match update {
            // The cover of the last song stays until it is known whether this one has another.
            Update::Song(song) => {
                *self = Self {
                    song: Some(song),
                    since: Some(now),
                    playing: self.playing,
                    accent: self.accent,
                    ..Self::default()
                };
            }
            Update::Clock(clock) => self.clock = clock,
            Update::Cover(cover) => self.accent = cover.map(|cover| cover.accent),
            Update::Playing(playing) => self.playing = playing,
        }
    }

    fn tick(&mut self, now: Instant) {
        if let Some(since) = self.since {
            self.age = now.saturating_duration_since(since).as_secs_f32();
        }
        if let Some(clock) = self.clock {
            let seconds = clock.seconds(now);
            if !(0.0..SET_BACK).contains(&(self.seconds - seconds)) {
                self.seconds = seconds;
            }
        }
    }

    /// What the lyrics have to be asked for, once for each song and length.
    fn question(&mut self) -> Option<(Arc<Song>, f64)> {
        let song = self.song.as_ref()?;
        let length = self.clock?.length;
        let asked = (song.id, length.round() as u32);
        if self.asked == Some(asked) {
            return None;
        }
        self.asked = Some(asked);
        Some((song.clone(), length))
    }

    fn answer(&mut self, found: Found) {
        if self.song.as_ref().is_some_and(|song| song.id == found.song) {
            self.lyrics = found.lyrics;
        }
    }

    /// The lyrics and where they are, while the song plays.
    fn sung(&self) -> Option<(u64, Arc<Lyrics>, Moment)> {
        let song = self.song.as_ref().filter(|_| self.playing)?;
        let lyrics = self.lyrics.clone().filter(|_| self.clock.is_some())?;
        let moment = Moment::of(&lyrics, self.seconds);
        Some((song.id, lyrics, moment))
    }
}

/// A line of the lyrics or a pause between two, with the time it takes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Moment {
    line: Option<usize>,
    /// The next line that has a text.
    next: Option<usize>,
    from: f64,
    to: f64,
}

impl Moment {
    fn of(lyrics: &Lyrics, seconds: f64) -> Self {
        let lines = lyrics.lines();
        let at = lyrics.at(seconds + AHEAD);
        let after = at.map_or(0, |at| at + 1);
        let next = (after..lines.len()).find(|&line| !lines[line].text.is_empty());
        let start = |line: Option<usize>| {
            let line = line.and_then(|line| lines.get(line));
            line.map_or(f64::INFINITY, |line| line.start - AHEAD)
        };
        let pause = |from| Self {
            line: None,
            next,
            from,
            to: start(next),
        };
        let Some(at) = at else {
            return pause(0.0);
        };
        let from = start(Some(at));
        if lines[at].text.is_empty() {
            return pause(from);
        }
        let over = from + LONGEST_LINE;
        if seconds >= over {
            return pause(over);
        }
        Self {
            line: Some(at),
            next,
            from,
            to: start(Some(after)).min(over),
        }
    }

    /// How much of it is over.
    fn part(&self, seconds: f64) -> f64 {
        ((seconds - self.from) / (self.to - self.from)).clamp(0.0, 1.0)
    }

    fn line_in_the_sky(&self, seconds: f64) -> Option<usize> {
        let room = if self.to - self.from > SHORT {
            ROOM
        } else {
            0.0
        };
        self.line.filter(|_| seconds < self.to - room)
    }
}

/// The texts of a moment, cut to the width of the box.
struct Rows {
    of: (u64, Option<usize>, Option<usize>, u64),
    moment: Moment,
    sung: Vec<String>,
    next: Option<String>,
}

impl Rows {
    /// The same rows as `before` as long as the texts are the same.
    fn fit(
        before: Option<Self>,
        song: u64,
        lyrics: &Lyrics,
        moment: Moment,
        font: &BitmapFont,
    ) -> Self {
        let of = (song, moment.line, moment.next, font.generation());
        if let Some(same) = before.filter(|before| before.of == of) {
            return Self { moment, ..same };
        }
        let cut = |line: usize| wrap(font, &lyrics.lines()[line].text, WORDS_WIDTH);
        Self {
            of,
            moment,
            sung: moment.line.map(cut).unwrap_or_default(),
            next: moment.next.and_then(|line| cut(line).into_iter().next()),
        }
    }

    /// Two rows at a time; a longer line is turned over like pages while it is sung.
    fn words(&self, seconds: f64) -> Option<Words<'_>> {
        let next = self.next.as_deref();
        let part = self.moment.part(seconds);
        if self.moment.line.is_none() {
            return next.map(|next| Words {
                rows: ["", next],
                next_below: true,
                age: (seconds - self.moment.from) as f32,
                pause: Some(part as f32),
            });
        }
        let pages = self.sung.len().div_ceil(2).max(1);
        let page = ((part * pages as f64) as usize).min(pages - 1);
        let row = |row: usize| self.sung.get(2 * page + row).map(String::as_str);
        let turned = (self.moment.to - self.moment.from) * page as f64 / pages as f64;
        Some(Words {
            rows: [row(0).unwrap_or(""), row(1).or(next).unwrap_or("")],
            next_below: row(1).is_none(),
            age: (seconds - self.moment.from - turned) as f32,
            pause: None,
        })
    }
}

/// A line of a song in some letters.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    song: u64,
    line: usize,
    font: u64,
    pixels: bool,
}

struct Job {
    key: Key,
    text: String,
    font: BitmapFont,
}

/// Draws lines for the sky on a thread of its own that ends with this.
struct Writer {
    jobs: Sender<Job>,
    done: Receiver<(Key, Arc<WordsPicture>)>,
}

impl Writer {
    fn start() -> Option<Self> {
        let (jobs, work) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("sky-words".into())
            .spawn(move || {
                mako_sysmem::background::lower_current_thread();
                write(&work, &finished);
            });
        match spawned {
            Ok(_) => Some(Self { jobs, done }),
            Err(error) => {
                log::warn!("cannot start the thread that draws words for the sky: {error}");
                None
            }
        }
    }
}

fn write(jobs: &Receiver<Job>, finished: &Sender<(Key, Arc<WordsPicture>)>) {
    let mut smooth = None;
    for Job { key, text, font } in jobs {
        let smooth = if key.pixels {
            None
        } else {
            smooth.get_or_insert_with(SmoothFont::load).as_ref()
        };
        let picture = smooth
            .and_then(|smooth| WordsPicture::smooth(&text, smooth))
            .unwrap_or_else(|| WordsPicture::pixels(&text, |c| font.letter(c)));
        if finished.send((key, Arc::new(picture))).is_err() {
            return;
        }
    }
}

/// The line that is sung and the one that comes next, as pictures for the sky.
#[derive(Default)]
struct Sky {
    writer: Option<Option<Writer>>,
    asked: Vec<Key>,
    pictures: Vec<(Key, Arc<WordsPicture>)>,
}

impl Sky {
    /// Always the same picture for the same line, by which the renderer knows that nothing changed.
    fn line(
        &mut self,
        sung: Option<Key>,
        next: Option<Key>,
        lyrics: &Lyrics,
        font: &BitmapFont,
    ) -> Option<Arc<WordsPicture>> {
        let writer = self.writer.get_or_insert_with(Writer::start).as_ref()?;
        let wanted = |key: &Key| sung.as_ref() == Some(key) || next.as_ref() == Some(key);
        self.asked.retain(wanted);
        self.pictures.retain(|(key, _)| wanted(key));
        for (key, picture) in writer.done.try_iter() {
            let known = self.pictures.iter().any(|(known, _)| *known == key);
            if wanted(&key) && !known {
                self.pictures.push((key, picture));
            }
        }
        for key in [sung, next].into_iter().flatten() {
            if !self.asked.contains(&key) {
                self.asked.push(key);
                let text = lyrics.lines()[key.line].text.clone();
                let font = font.clone();
                let _ = writer.jobs.send(Job { key, text, font });
            }
        }
        let mut pictures = self.pictures.iter();
        let (_, picture) = pictures.find(|(key, _)| Some(*key) == sung)?;
        Some(picture.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const SONG: &str = "[00:10.00]one\n[00:12.00]two\n[00:12.60]three\n[00:20.00]\n[00:30.00]four\n\
                        [00:55.00]five";

    fn lyrics(lrc: &str) -> Arc<Lyrics> {
        Arc::new(Lyrics::parse(lrc).unwrap())
    }

    fn song(id: u64) -> Arc<Song> {
        Arc::new(Song {
            id,
            title: format!("Song {id}"),
            artist: "Nobody".into(),
        })
    }

    fn playing(at: Instant, seconds: f64) -> Track {
        let mut track = Track::default();
        track.hear(Update::Song(song(1)), at);
        let clock = Clock::new(at, seconds, 1.0, 200.0);
        track.hear(Update::Clock(Some(clock)), at);
        track.hear(Update::Playing(true), at);
        track.tick(at);
        track
    }

    #[test]
    fn a_moment_is_a_line_or_a_pause() {
        let lyrics = lyrics(SONG);
        let at = |seconds: f64| {
            let moment = Moment::of(&lyrics, seconds);
            let round = |time: f64| (time * 10.0).round() / 10.0;
            let (from, to) = (round(moment.from), round(moment.to));
            (moment.line, moment.next, from, to)
        };
        assert_eq!(at(3.0), (None, Some(0), 0.0, 9.9));
        assert_eq!(at(9.95), (Some(0), Some(1), 9.9, 11.9));
        assert_eq!(at(12.2), (Some(1), Some(2), 11.9, 12.5));
        assert_eq!(at(19.0), (Some(2), Some(4), 12.5, 19.9));
        assert_eq!(at(25.0), (None, Some(4), 19.9, 29.9));
        assert_eq!(at(35.0), (Some(4), Some(5), 29.9, 39.9));
        assert_eq!(at(45.0), (None, Some(5), 39.9, 54.9));
        assert_eq!(at(60.0), (Some(5), None, 54.9, 64.9));
        assert_eq!(at(70.0), (None, None, 64.9, f64::INFINITY));
    }

    #[test]
    fn a_line_in_the_sky_makes_room_for_the_next_one() {
        let lyrics = lyrics(SONG);
        let line = |seconds: f64| Moment::of(&lyrics, seconds).line_in_the_sky(seconds);
        for (seconds, shown) in [
            (9.0, None),
            (10.0, Some(0)),
            (11.6, Some(0)),
            (11.7, None),
            (11.95, Some(1)),
            (12.45, Some(1)),
            (12.55, Some(2)),
            (39.0, Some(4)),
            (40.0, None),
            (64.0, Some(5)),
            (66.0, None),
        ] {
            assert_eq!(line(seconds), shown, "{seconds}");
        }
    }

    #[test]
    fn the_box_shows_the_line_and_below_it_the_next() {
        let font = BitmapFont::from_atlas(&[]);
        let lyrics = lyrics(SONG);
        let rows = |seconds: f64| Rows::fit(None, 1, &lyrics, Moment::of(&lyrics, seconds), &font);
        let early = rows(5.0);
        let words = early.words(4.95).unwrap();
        assert_eq!((words.rows, words.next_below), (["", "one"], true));
        assert!((words.pause.unwrap() - 0.5).abs() < 1e-3);
        let sung = rows(10.4);
        let words = sung.words(10.4).unwrap();
        assert_eq!((words.rows, words.next_below), (["one", "two"], true));
        assert_eq!(words.pause, None);
        assert!((words.age - 0.5).abs() < 1e-3);
        let last = rows(60.0);
        assert_eq!(last.words(60.0).unwrap().rows, ["five", ""]);
        assert_eq!(rows(100.0).words(100.0), None);
    }

    #[test]
    fn a_long_line_is_turned_over_while_it_is_sung() {
        let font = BitmapFont::from_atlas(&[]);
        let word = "twentyeight letters in a row";
        let lyrics = lyrics(&format!("[00:00.10]{word} {word} {word}\n[00:09.10]end"));
        let moment = Moment::of(&lyrics, 1.0);
        let rows = Rows::fit(None, 1, &lyrics, moment, &font);
        assert_eq!(rows.sung, [word; 3]);
        let first = rows.words(1.0).unwrap();
        assert_eq!((first.rows, first.next_below), ([word; 2], false));
        let second = rows.words(5.5).unwrap();
        assert_eq!((second.rows, second.next_below), ([word, "end"], true));
        assert!((second.age - 1.0).abs() < 1e-3, "{}", second.age);
    }

    #[test]
    fn rows_are_cut_again_only_for_other_texts() {
        let font = BitmapFont::from_atlas(&[]);
        let lyrics = lyrics(SONG);
        let fit = |before, font: &BitmapFont, seconds: f64| {
            Rows::fit(before, 1, &lyrics, Moment::of(&lyrics, seconds), font)
        };
        let rows = fit(None, &font, 10.0);
        let text = rows.sung[0].as_ptr();
        let rows = fit(Some(rows), &font, 11.0);
        assert_eq!(rows.sung[0].as_ptr(), text);
        let other = fit(Some(rows), &BitmapFont::from_atlas(&[]), 11.0);
        assert_eq!(other.sung, ["one"]);
        assert_eq!(fit(Some(other), &font, 12.0).sung, ["two"]);
    }

    #[test]
    fn a_clock_that_is_set_back_a_little_waits() {
        let start = Instant::now();
        let time = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut track = playing(start, 50.0);
        track.tick(time(1.0));
        assert!((track.seconds - 51.0).abs() < 1e-6);
        let clock = |seconds| Update::Clock(Some(Clock::new(time(1.0), seconds, 1.0, 200.0)));
        track.hear(clock(50.7), time(1.0));
        track.tick(time(1.1));
        assert!((track.seconds - 51.0).abs() < 1e-6);
        track.tick(time(2.0));
        assert!((track.seconds - 51.7).abs() < 1e-6);
        track.hear(clock(20.0), time(2.0));
        track.tick(time(2.0));
        assert!((track.seconds - 21.0).abs() < 1e-6);
    }

    #[test]
    fn lyrics_are_asked_for_once_when_the_length_is_known() {
        let now = Instant::now();
        let mut track = Track::default();
        track.hear(Update::Song(song(1)), now);
        assert!(track.question().is_none());
        let length = |length| Update::Clock(Some(Clock::new(now, 0.0, 1.0, length)));
        track.hear(length(180.2), now);
        let (asked, seconds) = track.question().unwrap();
        assert_eq!((asked.id, seconds), (1, 180.2));
        track.hear(length(180.3), now);
        assert!(track.question().is_none());
        track.hear(length(203.0), now);
        assert!(track.question().is_some());
        track.hear(Update::Song(song(2)), now);
        track.hear(length(203.0), now);
        assert_eq!(track.question().unwrap().0.id, 2);
    }

    #[test]
    fn an_answer_for_another_song_is_left_out() {
        let now = Instant::now();
        let mut track = playing(now, 11.0);
        let found = |song| Found {
            song,
            lyrics: Some(lyrics(SONG)),
        };
        track.answer(found(7));
        assert!(track.sung().is_none());
        track.answer(found(1));
        assert_eq!(track.sung().unwrap().2.line, Some(0));
        track.hear(Update::Playing(false), now);
        assert!(track.sung().is_none());
        track.hear(Update::Playing(true), now);
        track.hear(Update::Song(song(2)), now);
        assert!(track.playing && track.sung().is_none());
    }

    #[test]
    fn a_line_keeps_its_picture_and_the_next_one_is_drawn_early() {
        let (jobs, work) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let mut sky = Sky {
            writer: Some(Some(Writer { jobs, done })),
            ..Sky::default()
        };
        let font = BitmapFont::from_atlas(&[]);
        let lyrics = lyrics(SONG);
        let key = |line| {
            Some(Key {
                song: 1,
                line,
                font: 0,
                pixels: true,
            })
        };
        assert!(sky.line(key(0), key(1), &lyrics, &font).is_none());
        assert!(sky.line(key(0), key(1), &lyrics, &font).is_none());
        let asked: Vec<Job> = work.try_iter().collect();
        let texts: Vec<&str> = asked.iter().map(|job| &*job.text).collect();
        assert_eq!(texts, ["one", "two"]);
        for job in asked.iter().chain(&asked) {
            let picture = WordsPicture::pixels(&job.text, |c| job.font.letter(c));
            finished.send((job.key, Arc::new(picture))).unwrap();
        }
        let one = sky.line(key(0), key(1), &lyrics, &font).unwrap();
        let again = sky.line(key(0), key(1), &lyrics, &font).unwrap();
        assert!(Arc::ptr_eq(&one, &again));
        assert!(sky.line(None, key(1), &lyrics, &font).is_none());
        let two = sky.line(key(1), key(2), &lyrics, &font).unwrap();
        assert!(!Arc::ptr_eq(&one, &two));
        let asked: Vec<Job> = work.try_iter().collect();
        assert_eq!((asked.len(), &*asked[0].text), (1, "three"));
        assert_eq!(sky.pictures.len(), 1);
    }

    #[test]
    fn covers_have_the_size_that_the_renderer_takes() {
        assert_eq!(mako_now_playing::COVER_SIDE, mako_render::ui::SONG_COVER);
    }

    #[test]
    fn nothing_is_shown_before_the_mod_runs() {
        assert_eq!(NowPlaying::default().view(), None);
    }
}
