use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::Read;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_TYPE, HeaderMap, RETRY_AFTER};
use reqwest::{Url, redirect};
use serde::Deserialize;

use crate::lrc::Lyrics;
use crate::query::{Query, queries};
use crate::watch::Song;

const SEARCH: &str = "https://lrclib.net/api/search";

fn address() -> String {
    std::env::var("MAKO_LYRICS_ADDRESS").unwrap_or_else(|_| SEARCH.to_owned())
}

const USER_AGENT: &str = concat!(
    "Mako Client v",
    env!("MAKO_RELEASE_VERSION"),
    " (https://makoclient.com)"
);
const MAX_ANSWER: u64 = 2 * 1024 * 1024;
const ANSWER_TIME: Duration = Duration::from_secs(20);
const BETWEEN_REQUESTS: Duration = Duration::from_millis(400);

/// A song that is skipped sooner than this is never asked for.
const PATIENCE: Duration = Duration::from_millis(1500);
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LAST_RETRY: Duration = Duration::from_secs(300);
const LONGEST_RETRY: Duration = Duration::from_secs(3600);

const REMEMBERED: usize = 24;
/// Lyrics of a recording that is longer or shorter than the one playing are out of step with it.
const SAME_LENGTH: f64 = 2.5;
const LENGTHS: std::ops::RangeInclusive<f64> = 30.0..=1200.0;

/// The answer for a song: no lyrics when the service has none that fit.
#[derive(Debug, Clone)]
pub struct Found {
    pub song: u64,
    pub lyrics: Option<Arc<Lyrics>>,
}

struct Wanted {
    song: Arc<Song>,
    length: f64,
}

/// Asks lrclib.net for timed lyrics on a thread of its own, one song at a time. The service is told
/// the title and the artist and nothing else.
pub struct Finder {
    wanted: Sender<Wanted>,
    found: Receiver<Found>,
}

impl Finder {
    pub fn start() -> Option<Self> {
        let (wanted, requests) = mpsc::channel();
        let (answers, found) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("lyrics".into())
            .spawn(move || {
                mako_sysmem::background::lower_current_thread();
                work(&requests, &answers, Service::new(), PATIENCE);
            });
        match spawned {
            Ok(_) => Some(Self { wanted, found }),
            Err(error) => {
                log::warn!("cannot start the lyrics thread: {error}");
                None
            }
        }
    }

    /// Only the newest song is looked for.
    pub fn ask(&self, song: Arc<Song>, length: f64) {
        let _ = self.wanted.send(Wanted { song, length });
    }

    pub fn poll(&self) -> Option<Found> {
        self.found.try_recv().ok()
    }
}

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error("the service asks to wait")]
    Busy(Duration),
    #[error("no connection")]
    Offline,
    #[error("status {0}")]
    Status(u16),
    #[error("an answer that is not understood")]
    Answer,
}

trait Ask {
    fn ask(&mut self, query: &Query) -> Result<Vec<Record>, Failure>;
}

fn work(
    requests: &Receiver<Wanted>,
    answers: &Sender<Found>,
    mut service: impl Ask,
    patience: Duration,
) {
    let mut known = Known::default();
    let mut waiting: Option<Wanted> = None;
    let mut not_before = Instant::now();
    let mut retry = FIRST_RETRY;
    loop {
        let wanted = match waiting.take() {
            Some(wanted) => wanted,
            None => match requests.recv() {
                Ok(wanted) => wanted,
                Err(_) => return,
            },
        };
        let questions = if LENGTHS.contains(&wanted.length) {
            queries(&wanted.song.title, &wanted.song.artist)
        } else {
            Vec::new()
        };
        let lyrics = if questions.is_empty() {
            None
        } else if let Some(lyrics) = known.get(&wanted) {
            lyrics
        } else {
            let pause = not_before.saturating_duration_since(Instant::now());
            match requests.recv_timeout(pause.max(patience)) {
                Ok(newer) => {
                    waiting = Some(newer);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            match find(&mut service, &questions, wanted.length) {
                Ok(lyrics) => {
                    retry = FIRST_RETRY;
                    known.keep(&wanted, lyrics.clone());
                    lyrics
                }
                Err(failure) => {
                    log::warn!("cannot get lyrics: {failure}");
                    let pause = match failure {
                        Failure::Busy(pause) => pause.min(LONGEST_RETRY),
                        _ => retry,
                    };
                    not_before = Instant::now() + with_jitter(pause, random_part());
                    retry = (retry * 2).min(LAST_RETRY);
                    waiting = Some(wanted);
                    continue;
                }
            }
        };
        let answer = Found {
            song: wanted.song.id,
            lyrics,
        };
        if answers.send(answer).is_err() {
            return;
        }
    }
}

fn find(
    service: &mut impl Ask,
    questions: &[Query],
    length: f64,
) -> Result<Option<Arc<Lyrics>>, Failure> {
    for question in questions {
        let lyrics = fitting(service.ask(question)?, length);
        if lyrics.is_some() {
            return Ok(lyrics.map(Arc::new));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Record {
    duration: Option<f64>,
    instrumental: bool,
    synced_lyrics: Option<String>,
}

/// The lyrics of the recording whose length is nearest.
fn fitting(records: Vec<Record>, length: f64) -> Option<Lyrics> {
    let mut near: Vec<(f64, String)> = records
        .into_iter()
        .filter(|record| !record.instrumental)
        .filter_map(|record| Some(((record.duration? - length).abs(), record.synced_lyrics?)))
        .filter(|(off, _)| *off <= SAME_LENGTH)
        .collect();
    near.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    near.iter().find_map(|(_, lrc)| Lyrics::parse(lrc))
}

/// The last songs, so that one that comes again is not asked for again.
#[derive(Default)]
struct Known(VecDeque<(Arc<Song>, i64, Option<Arc<Lyrics>>)>);

impl Known {
    fn get(&self, wanted: &Wanted) -> Option<Option<Arc<Lyrics>>> {
        let same =
            |song: &Song| song.title == wanted.song.title && song.artist == wanted.song.artist;
        self.0
            .iter()
            .find(|(song, length, _)| same(song) && *length == seconds(wanted))
            .map(|(.., lyrics)| lyrics.clone())
    }

    fn keep(&mut self, wanted: &Wanted, lyrics: Option<Arc<Lyrics>>) {
        if self.0.len() == REMEMBERED {
            self.0.pop_front();
        }
        self.0
            .push_back((wanted.song.clone(), seconds(wanted), lyrics));
    }
}

fn seconds(wanted: &Wanted) -> i64 {
    wanted.length.round() as i64
}

struct Service {
    client: Option<Client>,
    last: Option<Instant>,
}

impl Service {
    fn new() -> Self {
        let client = Client::builder()
            .https_only(address() == SEARCH)
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(ANSWER_TIME)
            .redirect(redirect::Policy::none())
            .build();
        Self {
            client: client.ok(),
            last: None,
        }
    }
}

impl Ask for Service {
    fn ask(&mut self, query: &Query) -> Result<Vec<Record>, Failure> {
        if let Some(last) = self.last {
            std::thread::sleep(BETWEEN_REQUESTS.saturating_sub(last.elapsed()));
        }
        let client = self.client.as_ref().ok_or(Failure::Offline)?;
        let url = search_url(query).ok_or(Failure::Answer)?;
        let response = client.get(url).send().map_err(|_| Failure::Offline);
        self.last = Some(Instant::now());
        read(response?)
    }
}

fn search_url(query: &Query) -> Option<Url> {
    let parts = [("track_name", &query.title), ("artist_name", &query.artist)];
    Url::parse_with_params(&address(), parts).ok()
}

fn read(response: Response) -> Result<Vec<Record>, Failure> {
    match response.status().as_u16() {
        200 => {}
        404 => return Ok(Vec::new()),
        429 | 503 => return Err(Failure::Busy(wanted_pause(response.headers()))),
        status => return Err(Failure::Status(status)),
    }
    let kind = response.headers().get(CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    if !kind.trim_start().starts_with("application/json") {
        return Err(Failure::Answer);
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_ANSWER + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Offline)?;
    records(&bytes)
}

fn records(bytes: &[u8]) -> Result<Vec<Record>, Failure> {
    if bytes.len() as u64 > MAX_ANSWER {
        return Err(Failure::Answer);
    }
    serde_json::from_slice(bytes).map_err(|_| Failure::Answer)
}

fn wanted_pause(headers: &HeaderMap) -> Duration {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse().ok())
        .map_or(FIRST_RETRY * 2, Duration::from_secs)
}

/// Up to 30 % longer, so that clients that were sent away together do not come back together.
fn with_jitter(pause: Duration, part: f64) -> Duration {
    pause.mul_f64(1.0 + 0.3 * part.clamp(0.0, 1.0))
}

fn random_part() -> f64 {
    let random = RandomState::new().build_hasher().finish();
    (random >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn the_real_service_answers() {
        let mut service = Service::new();
        let mut ask = |title: &str, artist: &str, length: f64| {
            let asked = Instant::now();
            let records = service
                .ask(&Query {
                    title: title.to_owned(),
                    artist: artist.to_owned(),
                })
                .unwrap();
            println!("{} recordings after {:?}", records.len(), asked.elapsed());
            let lyrics = fitting(records, length);
            println!(
                "lines that fit: {:?}",
                lyrics.as_ref().map(|lyrics| lyrics.lines().len())
            );
            lyrics.is_some()
        };
        assert!(ask("Auld Lang Syne", "Traditional", 171.0));
        assert!(!ask("Auld Lang Syne", "Traditional", 1.0));
        assert!(!ask("zq xv no song has this name", "qz vx nobody", 171.0));
    }

    const SONG: &str = "[00:01.00]paper boats\n[00:05.00]on a small lake";

    fn song(id: u64, title: &str) -> Arc<Song> {
        Arc::new(Song {
            id,
            title: title.to_owned(),
            artist: "Ann".to_owned(),
        })
    }

    fn record(duration: f64, lyrics: Option<&str>) -> Record {
        Record {
            duration: Some(duration),
            instrumental: false,
            synced_lyrics: lyrics.map(str::to_owned),
        }
    }

    struct Fake<'a> {
        asked: &'a mut Vec<String>,
        failures: usize,
    }

    impl Ask for Fake<'_> {
        fn ask(&mut self, query: &Query) -> Result<Vec<Record>, Failure> {
            self.asked.push(query.title.clone());
            if self.failures > 0 {
                self.failures -= 1;
                return Err(Failure::Busy(Duration::from_millis(5)));
            }
            Ok(match query.title.as_str() {
                "Nothing" => Vec::new(),
                _ => vec![record(100.0, Some(SONG))],
            })
        }
    }

    fn answers(wanted: &[(Arc<Song>, f64)], failures: usize) -> (Vec<String>, Vec<(u64, bool)>) {
        let mut asked = Vec::new();
        let mut given = Vec::new();
        let service = Fake {
            asked: &mut asked,
            failures,
        };
        let (wanting, requests) = mpsc::channel();
        let (sender, found) = mpsc::channel();
        std::thread::scope(|threads| {
            threads.spawn(move || work(&requests, &sender, service, Duration::from_millis(1)));
            for (song, length) in wanted {
                let (song, length) = (song.clone(), *length);
                wanting.send(Wanted { song, length }).unwrap();
                let answer = found.recv().unwrap();
                given.push((answer.song, answer.lyrics.is_some()));
            }
            drop(wanting);
        });
        (asked, given)
    }

    #[test]
    fn a_song_that_comes_again_is_not_asked_for_again() {
        let wanted = [
            (song(1, "Blue Kite"), 100.0),
            (song(2, "Nothing"), 100.0),
            (song(3, "Blue Kite"), 100.2),
            (song(4, "Nothing"), 100.0),
        ];
        let (asked, given) = answers(&wanted, 0);
        assert_eq!(asked, ["Blue Kite", "Nothing"]);
        assert_eq!(given, [(1, true), (2, false), (3, true), (4, false)]);
    }

    #[test]
    fn songs_of_an_odd_length_are_not_asked_for() {
        let wanted = [
            (song(1, "Blue Kite"), 12.0),
            (song(2, "Blue Kite"), 5000.0),
            (song(3, "Blue Kite"), f64::NAN),
        ];
        let (asked, given) = answers(&wanted, 0);
        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!(given, [(1, false), (2, false), (3, false)]);
    }

    #[test]
    fn a_busy_service_is_asked_again_later() {
        let (asked, given) = answers(&[(song(1, "Blue Kite"), 100.0)], 2);
        assert_eq!(asked.len(), 3);
        assert_eq!(given, [(1, true)]);
    }

    #[test]
    fn only_the_newest_song_is_looked_for() {
        let mut asked = Vec::new();
        let service = Fake {
            asked: &mut asked,
            failures: 0,
        };
        let (wanting, requests) = mpsc::channel();
        let (sender, found) = mpsc::channel();
        for (id, title) in [(1, "One"), (2, "Two"), (3, "Three")] {
            let song = song(id, title);
            let length = 100.0;
            wanting.send(Wanted { song, length }).unwrap();
        }
        std::thread::scope(|threads| {
            threads.spawn(move || work(&requests, &sender, service, Duration::from_millis(1)));
            assert_eq!(found.recv().unwrap().song, 3);
            drop(wanting);
        });
        assert_eq!(asked, ["Three"]);
    }

    #[test]
    fn the_recording_of_the_same_length_is_taken() {
        let other = "[00:01.00]another recording";
        let records = vec![
            record(104.0, Some(other)),
            record(99.0, Some(other)),
            record(100.3, Some(SONG)),
            record(100.0, None),
            record(100.1, Some("no times")),
            Record {
                instrumental: true,
                ..record(100.0, Some(other))
            },
        ];
        assert_eq!(fitting(records.clone(), 100.0), Lyrics::parse(SONG));
        assert_eq!(fitting(records, 200.0), None);
        assert_eq!(fitting(Vec::new(), 100.0), None);
    }

    #[test]
    fn answers_are_read_and_checked() {
        let json = br#"[{"id":1,"trackName":"Blue Kite","duration":181.0,"instrumental":false,
            "plainLyrics":null,"syncedLyrics":"[00:01.00]la"},{"id":2,"syncedLyrics":null}]"#;
        let read = records(json).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].duration, Some(181.0));
        assert_eq!(read[0].synced_lyrics.as_deref(), Some("[00:01.00]la"));
        assert_eq!(read[1].duration, None);
        assert!(records(b"<html>").is_err());
        assert!(records(&vec![b' '; MAX_ANSWER as usize + 1]).is_err());
    }

    #[test]
    fn the_title_and_the_artist_are_all_that_is_sent() {
        let query = Query {
            title: "Kite & Co #1".to_owned(),
            artist: "Ann Bee".to_owned(),
        };
        let url = search_url(&query).unwrap();
        assert_eq!(
            url.as_str(),
            "https://lrclib.net/api/search?track_name=Kite+%26+Co+%231&artist_name=Ann+Bee"
        );
    }

    #[test]
    fn the_service_says_how_long_to_wait() {
        let mut headers = HeaderMap::new();
        assert_eq!(wanted_pause(&headers), Duration::from_secs(60));
        headers.insert(RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(wanted_pause(&headers), Duration::from_secs(7));
        headers.insert(RETRY_AFTER, "soon".parse().unwrap());
        assert_eq!(wanted_pause(&headers), Duration::from_secs(60));
        let pause = Duration::from_secs(10);
        assert_eq!(with_jitter(pause, 0.0), pause);
        assert_eq!(with_jitter(pause, 1.0), Duration::from_secs(13));
        assert!((0.0..1.0).contains(&random_part()));
    }
}
