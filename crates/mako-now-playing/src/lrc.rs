use crate::system::clean;

pub(crate) const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 2000;
const MAX_LINE: usize = 160;

/// A line of a song and when it starts, in seconds. An empty one is a pause in the singing.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub start: f64,
    pub text: String,
}

/// The lines of a song in the order they are sung, at least one of them with a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    lines: Vec<Line>,
}

impl Lyrics {
    /// Reads the LRC format: `[01:02.50]text`, also with several times before one text.
    pub fn parse(lrc: &str) -> Option<Self> {
        if lrc.len() > MAX_TEXT_BYTES {
            return None;
        }
        let mut lines = Vec::new();
        let mut earlier = 0.0;
        let mut times = Vec::new();
        for row in lrc.lines() {
            let mut rest = row.trim_start_matches('\u{feff}').trim();
            times.clear();
            while let Some((inside, after)) = tag(rest, '[', ']') {
                if let Some(time) = seconds(inside) {
                    times.push(time);
                } else if let Some(moved) = offset(inside) {
                    earlier = moved;
                } else {
                    break;
                }
                rest = after.trim_start();
            }
            if times.is_empty() {
                continue;
            }
            let text = clean(&without_word_times(rest), MAX_LINE);
            for &start in &times {
                lines.push(Line {
                    start,
                    text: text.clone(),
                });
            }
            if lines.len() > MAX_LINES {
                return None;
            }
        }
        for line in &mut lines {
            line.start = (line.start - earlier).max(0.0);
        }
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines.dedup_by(|later, first| {
            let same = later.start == first.start;
            if same && first.text.is_empty() {
                std::mem::swap(later, first);
            }
            same
        });
        lines
            .iter()
            .any(|line| !line.text.is_empty())
            .then_some(Self { lines })
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The line that is sung at `seconds`, `None` before the first one.
    pub fn at(&self, seconds: f64) -> Option<usize> {
        self.lines
            .partition_point(|line| line.start <= seconds)
            .checked_sub(1)
    }
}

/// The inside of the brackets `text` starts with, and what comes after them.
fn tag(text: &str, open: char, close: char) -> Option<(&str, &str)> {
    text.strip_prefix(open)?.split_once(close)
}

/// `mm:ss`, with a fraction after a dot or a second colon.
fn seconds(tag: &str) -> Option<f64> {
    let (minutes, rest) = tag.split_once(':')?;
    let (whole, fraction) = rest.split_once(['.', ':']).unwrap_or((rest, ""));
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(minutes) || !digits(whole) || !digits(fraction) || fraction.len() > 6 {
        return None;
    }
    let minutes: u16 = minutes.parse().ok()?;
    let whole: u8 = whole.parse().ok()?;
    let parts = if fraction.is_empty() {
        0.0
    } else {
        f64::from(fraction.parse::<u32>().ok()?) / 10f64.powi(fraction.len() as i32)
    };
    (minutes < 600 && whole < 60).then(|| f64::from(minutes) * 60.0 + f64::from(whole) + parts)
}

/// How much earlier than written all lines are; the tag has milliseconds.
fn offset(tag: &str) -> Option<f64> {
    let (name, value) = tag.split_once(':')?;
    let milliseconds: i32 = value.trim().parse().ok()?;
    (name.trim().eq_ignore_ascii_case("offset") && (-60_000..=60_000).contains(&milliseconds))
        .then(|| f64::from(milliseconds) / 1000.0)
}

/// Some files also time each word: `<01:02.50>word`.
fn without_word_times(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        match tag(from, '<', '>') {
            Some((inside, after)) if seconds(inside).is_some() => rest = after,
            _ => {
                out.push('<');
                rest = &from[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lrc: &str) -> Vec<(f64, String)> {
        let lyrics = Lyrics::parse(lrc).unwrap();
        let line = |line: &Line| (line.start, line.text.clone());
        lyrics.lines().iter().map(line).collect()
    }

    fn line(start: f64, text: &str) -> (f64, String) {
        (start, text.to_owned())
    }

    #[test]
    fn a_file_with_tags_times_and_pauses_is_read() {
        let lrc = "\u{feff}[ar:Nobody]\r\n[ti: Blue kite]\r\n\r\n[00:10.50] the kite is blue\r\n\
                   [00:14.25]\r\n[01:02.5]and the wind [is] up\r\nno time here\r\n[Chorus]";
        let expected = [
            line(10.5, "the kite is blue"),
            line(14.25, ""),
            line(62.5, "and the wind [is] up"),
        ];
        assert_eq!(lines(lrc), expected);
    }

    #[test]
    fn repeated_lines_are_put_in_their_places() {
        let lrc = "[00:30.00][00:10.00]round we go\n[00:20]and back\n[00:20.00]";
        let expected = [
            line(10.0, "round we go"),
            line(20.0, "and back"),
            line(30.0, "round we go"),
        ];
        assert_eq!(lines(lrc), expected);
    }

    #[test]
    fn an_offset_moves_every_line_earlier() {
        let lrc = "[00:10.00]one\n[offset:+500]\n[00:00.20]two\n[length:03:10]";
        assert_eq!(lines(lrc), [line(0.0, "two"), line(9.5, "one")]);
    }

    #[test]
    fn word_times_are_left_out_of_the_text() {
        let lrc = "[00:01.00]<00:01.00>small <00:01.40>boats <3 <\n";
        assert_eq!(lines(lrc), [line(1.0, "small boats <3 <")]);
    }

    #[test]
    fn times_that_make_no_sense_are_no_times() {
        for tag in [
            "", "1", "a:b", "-1:00", "00:60", "600:00", "00:", ":10", "00:1e1", "00:nan", "1:2:3:4",
        ] {
            assert_eq!(seconds(tag), None, "{tag}");
        }
        assert_eq!(seconds("03:07:25"), Some(187.25));
        assert_eq!(seconds("3:7"), Some(187.0));
        assert_eq!(seconds("00:00.123"), Some(0.123));
    }

    #[test]
    fn a_file_without_any_timed_text_has_no_lyrics() {
        for lrc in ["", "only words", "[ar:Nobody]", "[00:01.00]\n[00:05.00]  "] {
            assert_eq!(Lyrics::parse(lrc), None, "{lrc}");
        }
    }

    #[test]
    fn files_that_are_too_large_are_refused() {
        let many = "[00:01.00]la\n".repeat(MAX_LINES + 1);
        assert_eq!(Lyrics::parse(&many), None);
        let times = "[00:01.00]".repeat(MAX_LINES + 1) + "la";
        assert_eq!(Lyrics::parse(&times), None);
        let long = format!("[00:01.00]{}", "la".repeat(MAX_TEXT_BYTES));
        assert_eq!(Lyrics::parse(&long), None);
        let row = format!("[00:01.00]{}", "la".repeat(MAX_LINE));
        assert_eq!(lines(&row)[0].1.len(), MAX_LINE);
    }

    #[test]
    fn the_sung_line_is_found_by_time() {
        let lyrics = Lyrics::parse("[00:10.00]one\n[00:20.00]two\n[00:30.00]three").unwrap();
        for (at, line) in [
            (0.0, None),
            (9.99, None),
            (10.0, Some(0)),
            (19.9, Some(0)),
            (20.0, Some(1)),
            (500.0, Some(2)),
        ] {
            assert_eq!(lyrics.at(at), line, "{at}");
        }
    }
}
