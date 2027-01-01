use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::cover::Cover;
use crate::system::{Place, Player, Seen};

const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Between two songs many players are silent for a moment.
const GRACE: Duration = Duration::from_millis(1500);
/// A player often names the next song before it has the picture of it.
const COVER_LOOKS: u8 = 6;
const LATE_COVER_LOOKS: u8 = 2;
/// How far off a place may be before the clock is set again. Reports are exact; a player that is asked
/// directly may count in larger steps.
const REPORT_SLACK: f64 = 0.05;
const ASKED_SLACK: f64 = 0.35;
/// After this many looks at the same place the player does not know the place at all.
const STUCK_LOOKS: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    /// Another number for each change of the song.
    pub id: u64,
    pub title: String,
    pub artist: String,
}

/// Where a song is, as a clock that runs on by itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    at: Instant,
    seconds: f64,
    rate: f64,
    pub length: f64,
}

impl Clock {
    pub fn new(at: Instant, seconds: f64, rate: f64, length: f64) -> Self {
        Self {
            at,
            seconds,
            rate,
            length,
        }
    }

    pub fn seconds(&self, now: Instant) -> f64 {
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        (self.seconds + passed * self.rate).clamp(0.0, self.length)
    }

    fn with_rate(self, now: Instant, rate: f64) -> Self {
        Self::new(now, self.seconds(now), rate, self.length)
    }
}

#[derive(Debug, Clone)]
pub enum Update {
    /// Another song, whose clock and picture follow.
    Song(Arc<Song>),
    /// No clock: the player does not say where the song is.
    Clock(Option<Clock>),
    Cover(Option<Arc<Cover>>),
    Playing(bool),
}

/// Asks the system again and again what plays, on a thread of its own that ends with this.
pub struct Watcher {
    updates: Receiver<Update>,
    _running: Sender<()>,
}

impl Watcher {
    pub fn start() -> Option<Self> {
        let (sender, updates) = mpsc::channel();
        let (running, stop) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("now-playing".into())
            .spawn(move || watch(&sender, &stop));
        match spawned {
            Ok(_) => Some(Self {
                updates,
                _running: running,
            }),
            Err(error) => {
                log::warn!("cannot start the thread that looks what plays: {error}");
                None
            }
        }
    }

    pub fn poll(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
}

fn watch(updates: &Sender<Update>, stop: &Receiver<()>) {
    mako_sysmem::background::lower_current_thread();
    let mut player = match Player::open() {
        Ok(player) => player,
        Err(error) => {
            log::warn!("cannot ask the system what plays: {error}");
            return;
        }
    };
    let mut state = State::default();
    loop {
        let seen = player.read();
        let mut heard = true;
        let mut send = |update| heard &= updates.send(update).is_ok();
        if state.look(seen, Instant::now(), &mut send)
            && let Some(update) = state.cover(player.cover())
        {
            send(update);
        }
        if !heard || stop.recv_timeout(LOOK_EVERY) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}

#[derive(Default)]
struct State {
    songs: u64,
    song: Option<Arc<Song>>,
    clock: Option<Clock>,
    place: Option<Place>,
    stuck: u8,
    playing: bool,
    silent_since: Option<Instant>,
    cover: Option<u64>,
    cover_looks: u8,
}

impl State {
    /// Sends what changed, and says whether the picture of the song is worth another look.
    fn look(&mut self, seen: Option<Seen>, now: Instant, send: &mut impl FnMut(Update)) -> bool {
        let Some(seen) = seen else {
            self.silence(now, send);
            return false;
        };
        let same = |song: &Arc<Song>| song.title == seen.title && song.artist == seen.artist;
        if !self.song.as_ref().is_some_and(same) {
            self.songs += 1;
            let song = Arc::new(Song {
                id: self.songs,
                title: seen.title,
                artist: seen.artist,
            });
            self.song = Some(song.clone());
            self.clock = None;
            self.place = None;
            self.stuck = 0;
            self.cover_looks = 0;
            send(Update::Song(song));
        }
        let clock = self.clock_at(seen.place, now);
        if clock != self.clock {
            self.clock = clock;
            send(Update::Clock(clock));
        }
        self.silent_since = None;
        if !self.playing {
            self.playing = true;
            send(Update::Playing(true));
        }
        let worth = self.cover_looks < COVER_LOOKS;
        self.cover_looks += u8::from(worth);
        worth
    }

    fn silence(&mut self, now: Instant, send: &mut impl FnMut(Update)) {
        if let Some(clock) = self.clock.filter(|clock| clock.rate != 0.0) {
            self.clock = Some(clock.with_rate(now, 0.0));
            send(Update::Clock(self.clock));
        }
        if self.playing {
            let since = *self.silent_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= GRACE {
                self.playing = false;
                send(Update::Playing(false));
            }
        }
    }

    fn clock_at(&mut self, place: Option<Place>, now: Instant) -> Option<Clock> {
        let before = std::mem::replace(&mut self.place, place);
        let place = place?;
        let unmoved = before.is_some_and(|before| before.seconds == place.seconds);
        self.stuck = if unmoved && place.report.is_none() {
            self.stuck.saturating_add(1)
        } else {
            0
        };
        if self.stuck >= STUCK_LOOKS {
            return None;
        }
        let fresh = Clock::new(now, place.seconds, place.rate, place.length);
        let Some(clock) = self.clock else {
            return Some(fresh);
        };
        let old_report = place.report.is_some()
            && before.is_some_and(|before| {
                before.report == place.report && before.length == place.length
            });
        let slack = if place.report.is_some() {
            REPORT_SLACK
        } else {
            ASKED_SLACK
        };
        let in_step =
            clock.length == place.length && (clock.seconds(now) - place.seconds).abs() < slack;
        if !old_report && !in_step {
            Some(fresh)
        } else if clock.rate == place.rate {
            Some(clock)
        } else {
            Some(clock.with_rate(now, place.rate))
        }
    }

    fn cover(&mut self, bytes: Option<Vec<u8>>) -> Option<Update> {
        let Some(bytes) = bytes else {
            let late = self.cover_looks < LATE_COVER_LOOKS;
            return (!late && self.cover.take().is_some()).then_some(Update::Cover(None));
        };
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let print = hasher.finish();
        if self.cover == Some(print) {
            return None;
        }
        self.cover = Some(print);
        Some(Update::Cover(Cover::decode(&bytes).map(Arc::new)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Test {
        state: State,
        start: Instant,
        clock: Option<Clock>,
    }

    fn seen(title: &str, place: Option<Place>) -> Option<Seen> {
        Seen::new(title, "Ann", place)
    }

    fn place(seconds: f64, report: Option<i64>) -> Option<Place> {
        Some(Place {
            seconds,
            length: 200.0,
            rate: 1.0,
            report: report.map(|report| (report, 0)),
        })
    }

    impl Test {
        fn new() -> Self {
            Self {
                state: State::default(),
                start: Instant::now(),
                clock: None,
            }
        }

        fn time(&self, seconds: f64) -> Instant {
            self.start + Duration::from_secs_f64(seconds)
        }

        /// The names of the updates.
        fn look(&mut self, at: f64, seen: Option<Seen>) -> Vec<&'static str> {
            let now = self.time(at);
            let mut names = Vec::new();
            let mut clock = self.clock;
            self.state.look(seen, now, &mut |update| {
                names.push(match update {
                    Update::Song(_) => "song",
                    Update::Cover(_) => "cover",
                    Update::Playing(true) => "playing",
                    Update::Playing(false) => "silent",
                    Update::Clock(new) => {
                        clock = new;
                        "clock"
                    }
                });
            });
            self.clock = clock;
            names
        }

        fn seconds(&self, at: f64) -> f64 {
            self.clock.unwrap().seconds(self.time(at))
        }
    }

    #[test]
    fn a_song_is_told_once_and_its_clock_runs_on() {
        let mut test = Test::new();
        let first = test.look(0.0, seen("One", place(10.0, None)));
        assert_eq!(first, ["song", "clock", "playing"]);
        for (at, seconds) in [(0.5, 10.5), (1.0, 11.1), (1.5, 11.3)] {
            let updates = test.look(at, seen("One", place(seconds, None)));
            assert!(updates.is_empty(), "{at}: {updates:?}");
        }
        assert!((test.seconds(1.5) - 11.5).abs() < 1e-6);
        assert_eq!(test.look(2.0, seen("One", place(90.0, None))), ["clock"]);
        assert!((test.seconds(3.0) - 91.0).abs() < 1e-6);
        assert_eq!(
            test.look(2.5, seen("Two", place(0.0, None))),
            ["song", "clock"]
        );
    }

    #[test]
    fn a_clock_stays_inside_its_song() {
        let test = Test::new();
        let clock = Clock::new(test.start, 199.0, 1.0, 200.0);
        assert_eq!(clock.seconds(test.time(30.0)), 200.0);
        assert_eq!(clock.seconds(test.start), 199.0);
    }

    #[test]
    fn a_moment_of_silence_is_not_the_end() {
        let mut test = Test::new();
        test.look(0.0, seen("One", place(10.0, None)));
        assert_eq!(test.look(0.5, None), ["clock"]);
        assert!((test.seconds(0.9) - 10.5).abs() < 1e-6);
        assert!(test.look(1.0, None).is_empty());
        assert_eq!(
            test.look(1.5, seen("Two", place(0.0, None))),
            ["song", "clock"]
        );
        assert_eq!(test.look(2.0, None), ["clock"]);
        assert!(test.look(3.0, None).is_empty());
        assert_eq!(test.look(3.5, None), ["silent"]);
        assert!(test.look(9.0, None).is_empty());
        assert_eq!(
            test.look(9.5, seen("Two", place(0.4, None))),
            ["clock", "playing"]
        );
    }

    #[test]
    fn a_song_goes_on_where_it_was_paused_when_the_report_is_old() {
        let mut test = Test::new();
        test.look(0.0, seen("One", place(10.0, Some(1))));
        assert!(test.look(0.5, seen("One", place(10.5, Some(1)))).is_empty());
        test.look(1.0, None);
        assert_eq!(
            test.look(61.0, seen("One", place(71.0, Some(1)))),
            ["clock"]
        );
        assert!((test.seconds(62.0) - 12.0).abs() < 1e-6);
        assert_eq!(
            test.look(62.0, seen("One", place(12.3, Some(2)))),
            ["clock"]
        );
        assert!((test.seconds(63.0) - 13.3).abs() < 1e-6);
    }

    #[test]
    fn a_place_that_never_moves_is_no_clock() {
        let mut test = Test::new();
        test.look(0.0, seen("One", place(0.0, None)));
        for at in [0.5, 1.0] {
            test.look(at, seen("One", place(0.0, None)));
            assert!(test.clock.is_some(), "{at}");
        }
        assert_eq!(test.look(1.5, seen("One", place(0.0, None))), ["clock"]);
        assert_eq!(test.clock, None);
        assert!(test.look(2.0, seen("One", place(0.0, None))).is_empty());
        assert_eq!(test.look(2.5, seen("One", place(2.5, None))), ["clock"]);
    }

    #[test]
    fn a_player_without_a_place_still_shows_its_song() {
        let mut test = Test::new();
        assert_eq!(test.look(0.0, seen("One", None)), ["song", "playing"]);
        assert_eq!(test.clock, None);
    }

    #[test]
    fn a_picture_is_sent_when_it_changes() {
        let mut state = State::default();
        let look =
            |state: &mut State, title| state.look(seen(title, None), Instant::now(), &mut |_| {});
        assert!(look(&mut state, "One"));
        assert!(state.cover(None).is_none());
        assert!(look(&mut state, "One"));
        assert!(matches!(
            state.cover(Some(vec![1])),
            Some(Update::Cover(None))
        ));
        assert!(state.cover(Some(vec![1])).is_none());
        assert!(look(&mut state, "Two"));
        assert!(state.cover(None).is_none());
        assert!(look(&mut state, "Two"));
        assert!(matches!(state.cover(None), Some(Update::Cover(None))));
        assert!(state.cover(None).is_none());
        for _ in 2..COVER_LOOKS {
            assert!(look(&mut state, "Two"));
        }
        assert!(!look(&mut state, "Two"));
    }
}
