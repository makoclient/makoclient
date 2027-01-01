/// What the lyrics service is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Query {
    pub title: String,
    pub artist: String,
}

/// Words that say what a video or a file is, not what the song is called.
const NOISE: [&str; 22] = [
    "audio",
    "bonus",
    "clip",
    "explicit",
    "feat",
    "featuring",
    "ft",
    "hd",
    "hq",
    "lyric",
    "lyrics",
    "mono",
    "mv",
    "official",
    "prod",
    "remaster",
    "remastered",
    "stereo",
    "version",
    "video",
    "visualiser",
    "visualizer",
];
const GUESTS: [&str; 5] = [" feat.", " feat ", " featuring ", " ft.", " ft "];
const BETWEEN_ARTISTS: [&str; 5] = [",", ";", " & ", " x ", " vs. "];

/// The questions for a song, the best one first. Without an artist there is none, because the first
/// song of that name would often be another one.
pub(crate) fn queries(title: &str, artist: &str) -> Vec<Query> {
    let mut queries = Vec::new();
    let named = Query::new(title, artist);
    let split = title
        .split_once(" - ")
        .and_then(|(left, right)| Query::new(right, left));
    let uploader = normal(artist);
    let uploader = uploader.strip_suffix("vevo").unwrap_or(&uploader);
    if let Some(split) = &split
        && normal(&split.artist) == uploader
    {
        queries.push(split.clone());
        return queries;
    }
    queries.extend(named);
    queries.extend(split);
    queries.dedup();
    queries
}

impl Query {
    fn new(title: &str, artist: &str) -> Option<Self> {
        let title = plain_title(title);
        let artist = first_artist(artist);
        (!title.is_empty() && !artist.is_empty()).then_some(Self { title, artist })
    }
}

/// Lower case letters and digits alone.
fn normal(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_noise(part: &str) -> bool {
    part.split(|c: char| !c.is_alphanumeric())
        .any(|word| NOISE.iter().any(|noise| word.eq_ignore_ascii_case(noise)))
}

fn plain_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[', '【']) {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = from.find([')', ']', '】']) else {
            rest = from;
            break;
        };
        let end = close + from[close..].chars().next().map_or(0, char::len_utf8);
        let (group, after) = from.split_at(end);
        if !is_noise(group) {
            out.push_str(group);
        }
        rest = after;
    }
    out.push_str(rest);
    if let Some((song, note)) = out.rsplit_once(" - ")
        && is_noise(note)
    {
        out.truncate(song.len());
    }
    words(before_any(&out, &GUESTS))
}

fn first_artist(artist: &str) -> String {
    words(before_any(before_any(artist, &GUESTS), &BETWEEN_ARTISTS))
}

/// The part before the first of `marks`, unless nothing is left then.
fn before_any<'a>(text: &'a str, marks: &[&str]) -> &'a str {
    let lower = text.to_ascii_lowercase();
    let cut = marks.iter().filter_map(|mark| lower.find(mark)).min();
    match cut {
        Some(at) if !text[..at].trim().is_empty() => &text[..at],
        _ => text,
    }
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(title: &str, artist: &str) -> Vec<(String, String)> {
        queries(title, artist)
            .into_iter()
            .map(|query| (query.title, query.artist))
            .collect()
    }

    fn pair(title: &str, artist: &str) -> (String, String) {
        (title.to_owned(), artist.to_owned())
    }

    #[test]
    fn notes_about_the_recording_are_left_out() {
        for (title, plain) in [
            ("Blue Kite", "Blue Kite"),
            ("Blue Kite (Official Video)", "Blue Kite"),
            ("Blue Kite [Official Audio] (HD)", "Blue Kite"),
            ("Blue Kite - Remastered 2011", "Blue Kite"),
            ("Blue Kite - 2009 Remaster", "Blue Kite"),
            ("Blue Kite (feat. Bob)", "Blue Kite"),
            ("Blue Kite ft. Bob", "Blue Kite"),
            ("Light Feather", "Light Feather"),
            ("Blue Kite (Live)", "Blue Kite (Live)"),
            ("(I Want) A Blue Kite", "(I Want) A Blue Kite"),
            ("Kite【Official】", "Kite"),
            ("Kite (broken", "Kite (broken"),
            ("Video", "Video"),
            ("  Blue   Kite ", "Blue Kite"),
        ] {
            assert_eq!(plain_title(title), plain, "{title}");
        }
    }

    #[test]
    fn the_first_artist_stands_for_all() {
        for (artist, first) in [
            ("Ann", "Ann"),
            ("Ann, Bob", "Ann"),
            ("Ann & Bob", "Ann"),
            ("Ann Feat. Bob", "Ann"),
            ("Maxx Box", "Maxx Box"),
            (", Ann", ", Ann"),
        ] {
            assert_eq!(first_artist(artist), first, "{artist}");
        }
    }

    #[test]
    fn a_song_is_asked_for_once() {
        assert_eq!(asked("Blue Kite", "Ann"), [pair("Blue Kite", "Ann")]);
        assert_eq!(
            asked("Ann Bee - Blue Kite (Official Video)", "AnnBeeVEVO"),
            [pair("Blue Kite", "Ann Bee")]
        );
    }

    #[test]
    fn a_video_of_someone_else_is_also_asked_for_by_its_title() {
        assert_eq!(
            asked("Ann - Blue Kite (Lyrics)", "Nice Songs"),
            [
                pair("Ann - Blue Kite", "Nice Songs"),
                pair("Blue Kite", "Ann")
            ]
        );
    }

    #[test]
    fn a_title_alone_is_not_sent() {
        assert!(asked("Blue Kite", "").is_empty());
        assert!(asked("", "Ann").is_empty());
        assert!(asked("(Official Video)", "Ann").is_empty());
        assert_eq!(asked("Ann - Blue Kite", ""), [pair("Blue Kite", "Ann")]);
    }
}
