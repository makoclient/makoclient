#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod none;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::Player;
#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) use none::Player;
#[cfg(windows)]
pub(crate) use windows::Player;

const MAX_TEXT: usize = 200;
const LONGEST: f64 = 24.0 * 3600.0;

/// What a player says about its song right now.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub title: String,
    pub artist: String,
    pub place: Option<Place>,
}

/// How far a song is, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub seconds: f64,
    pub length: f64,
    pub rate: f64,
    /// Which report of the player this comes from. Without one the player was asked just now.
    pub report: Option<(i64, i64)>,
}

impl Seen {
    pub fn new(title: &str, artist: &str, place: Option<Place>) -> Option<Self> {
        let title = clean(title, MAX_TEXT);
        let artist = clean(artist, MAX_TEXT);
        let artist = artist
            .strip_suffix(" - Topic")
            .unwrap_or(&artist)
            .to_owned();
        (!title.is_empty()).then_some(Self {
            title,
            artist,
            place: place.and_then(Place::checked),
        })
    }
}

impl Place {
    fn checked(self) -> Option<Self> {
        let sane = self.length > 0.0 && self.length <= LONGEST && self.seconds.is_finite();
        sane.then(|| Self {
            seconds: self.seconds.clamp(0.0, self.length),
            rate: if (0.1..=8.0).contains(&self.rate) {
                self.rate
            } else {
                1.0
            },
            ..self
        })
    }
}

/// One line of at most `max` characters, without what the game would read as a colour code.
pub(crate) fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut codes = text.chars();
    let mut count = 0;
    while let Some(c) = codes.next() {
        if c == '§' {
            codes.next();
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
                count += 1;
            }
        } else if !hidden(c) {
            out.push(c);
            count += 1;
        }
        if count >= max {
            break;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_one_clean_line() {
        assert_eq!(clean("  A\tsong \n name ", 50), "A song name");
        assert_eq!(clean("§4Red§l text", 50), "Red text");
        assert_eq!(clean("a\u{200b}b\u{202e}c\u{feff}", 50), "abc");
        assert_eq!(clean("abcdef", 3), "abc");
        assert_eq!(clean("ab cdef", 3), "ab");
        assert_eq!(clean("žluťoučký", 4), "žluť");
        assert_eq!(clean("\u{0}\u{7}§", 50), "");
    }

    #[test]
    fn a_song_needs_a_title() {
        assert_eq!(Seen::new("  ", "Someone", None), None);
        let seen = Seen::new("Name", "Someone - Topic", None).unwrap();
        assert_eq!((&*seen.title, &*seen.artist), ("Name", "Someone"));
    }

    #[test]
    fn places_outside_a_song_are_put_right_or_dropped() {
        let place = |seconds, length, rate| Place {
            seconds,
            length,
            rate,
            report: None,
        };
        assert_eq!(
            place(-3.0, 100.0, 1.0).checked(),
            Some(place(0.0, 100.0, 1.0))
        );
        assert_eq!(
            place(300.0, 100.0, 0.0).checked(),
            Some(place(100.0, 100.0, 1.0))
        );
        assert_eq!(
            place(5.0, 100.0, f64::NAN).checked(),
            Some(place(5.0, 100.0, 1.0))
        );
        for bad in [
            place(5.0, 0.0, 1.0),
            place(5.0, -1.0, 1.0),
            place(5.0, f64::NAN, 1.0),
            place(5.0, f64::INFINITY, 1.0),
            place(f64::NAN, 100.0, 1.0),
        ] {
            assert_eq!(bad.checked(), None, "{bad:?}");
        }
    }
}
