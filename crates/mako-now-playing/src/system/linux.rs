use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedValue, Value};

use super::{Place, Seen};
use crate::cover::MAX_BYTES;

const BUS: &str = "org.freedesktop.DBus";
const PREFIX: &str = "org.mpris.MediaPlayer2.";
/// Passes on what other players say, so each song would be there twice.
const RELAY: &str = "org.mpris.MediaPlayer2.playerctld";
const MICROSECONDS: f64 = 1_000_000.0;
const ANSWER_TIME: Duration = Duration::from_secs(2);

type Properties = HashMap<String, OwnedValue>;

pub struct Player {
    bus: Connection,
    name: Option<String>,
    picture: Option<PathBuf>,
}

impl Player {
    pub fn open() -> zbus::Result<Self> {
        Ok(Self {
            bus: Builder::session()?.method_timeout(ANSWER_TIME).build()?,
            name: None,
            picture: None,
        })
    }

    /// Stays with one player as long as it plays.
    pub fn read(&mut self) -> Option<Seen> {
        let mut names = self.names().ok()?;
        if let Some(last) = &self.name {
            names.sort_by_key(|name| name != last);
        }
        for name in names {
            let Ok(properties) = self.properties(&name) else {
                continue;
            };
            if let Some(seen) = playing(&properties) {
                self.picture = picture(&properties);
                self.name = Some(name);
                return Some(seen);
            }
        }
        None
    }

    /// Only pictures on this computer: a player may also name an address, and that is not opened.
    pub fn cover(&mut self) -> Option<Vec<u8>> {
        let path = self.picture.as_ref()?;
        if !path.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        let limit = MAX_BYTES as u64 + 1;
        File::open(path)
            .ok()?
            .take(limit)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= MAX_BYTES).then_some(bytes)
    }

    fn names(&self) -> zbus::Result<Vec<String>> {
        let reply = self.bus.call_method(
            Some(BUS),
            "/org/freedesktop/DBus",
            Some(BUS),
            "ListNames",
            &(),
        )?;
        let body = reply.body();
        let mut names: Vec<String> = body.deserialize()?;
        names.retain(|name| name.starts_with(PREFIX) && name != RELAY);
        Ok(names)
    }

    fn properties(&self, name: &str) -> zbus::Result<Properties> {
        let reply = self.bus.call_method(
            Some(name),
            "/org/mpris/MediaPlayer2",
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &("org.mpris.MediaPlayer2.Player",),
        )?;
        let body = reply.body();
        let properties: Properties = body.deserialize()?;
        Ok(properties)
    }
}

fn playing(properties: &Properties) -> Option<Seen> {
    if text(properties.get("PlaybackStatus")?)? != "Playing" {
        return None;
    }
    let title = text(detail(properties, "xesam:title")?)?;
    let artist = detail(properties, "xesam:artist").map_or_else(String::new, names);
    Seen::new(title, &artist, place(properties))
}

fn place(properties: &Properties) -> Option<Place> {
    let rate = properties.get("Rate").and_then(|rate| number(rate));
    Some(Place {
        seconds: number(properties.get("Position")?)? / MICROSECONDS,
        length: number(detail(properties, "mpris:length")?)? / MICROSECONDS,
        rate: rate.unwrap_or(1.0),
        report: None,
    })
}

fn picture(properties: &Properties) -> Option<PathBuf> {
    let address = reqwest::Url::parse(text(detail(properties, "mpris:artUrl")?)?).ok()?;
    if address.scheme() != "file" {
        return None;
    }
    address.to_file_path().ok()
}

fn detail<'a>(properties: &'a Properties, key: &str) -> Option<&'a Value<'a>> {
    let Value::Dict(details) = bare(properties.get("Metadata")?) else {
        return None;
    };
    details
        .iter()
        .find(|(name, _)| text(name) == Some(key))
        .map(|(_, value)| value)
}

fn bare<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => bare(inner),
        other => other,
    }
}

fn text<'a>(value: &'a Value<'a>) -> Option<&'a str> {
    <&str>::try_from(bare(value)).ok()
}

/// Players do not agree on the type of a time.
fn number(value: &Value<'_>) -> Option<f64> {
    match bare(value) {
        Value::I64(number) => Some(*number as f64),
        Value::U64(number) => Some(*number as f64),
        Value::I32(number) => Some(f64::from(*number)),
        Value::U32(number) => Some(f64::from(*number)),
        Value::F64(number) => Some(*number),
        _ => None,
    }
}

fn names(value: &Value<'_>) -> String {
    match bare(value) {
        Value::Array(names) => names
            .inner()
            .iter()
            .filter_map(text)
            .collect::<Vec<_>>()
            .join(", "),
        other => text(other).unwrap_or_default().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(status: &str, details: HashMap<&str, Value<'_>>) -> Properties {
        let owned = |value: Value<'_>| value.try_into_owned().unwrap();
        HashMap::from([
            ("PlaybackStatus".to_owned(), owned(Value::from(status))),
            ("Position".to_owned(), owned(Value::from(61_500_000i64))),
            ("Rate".to_owned(), owned(Value::from(1.0f64))),
            ("Metadata".to_owned(), owned(Value::from(details))),
        ])
    }

    fn song() -> HashMap<&'static str, Value<'static>> {
        HashMap::from([
            ("xesam:title", Value::from("Paper Boats")),
            ("xesam:artist", Value::from(vec!["Ann", "Bob"])),
            ("mpris:length", Value::from(180_000_000u64)),
            ("mpris:artUrl", Value::from("file:///tmp/two%20words.png")),
        ])
    }

    #[test]
    fn a_playing_song_is_read_with_its_place() {
        let properties = player("Playing", song());
        let seen = playing(&properties).unwrap();
        assert_eq!((&*seen.title, &*seen.artist), ("Paper Boats", "Ann, Bob"));
        assert_eq!(
            seen.place,
            Some(Place {
                seconds: 61.5,
                length: 180.0,
                rate: 1.0,
                report: None,
            })
        );
        assert_eq!(
            picture(&properties),
            Some(PathBuf::from("/tmp/two words.png"))
        );
    }

    #[test]
    fn a_paused_or_nameless_song_is_not_read() {
        assert_eq!(playing(&player("Paused", song())), None);
        let mut nameless = song();
        nameless.remove("xesam:title");
        assert_eq!(playing(&player("Playing", nameless)), None);
        assert_eq!(playing(&Properties::new()), None);
    }

    #[test]
    fn a_song_without_a_length_has_no_place() {
        let mut stream = song();
        stream.remove("mpris:length");
        assert_eq!(playing(&player("Playing", stream)).unwrap().place, None);
    }

    #[test]
    fn pictures_from_the_internet_are_left_alone() {
        for address in [
            "https://example.com/cover.jpg",
            "data:image/png;base64,AA==",
            "nonsense",
        ] {
            let mut song = song();
            song.insert("mpris:artUrl", Value::from(address));
            assert_eq!(picture(&player("Playing", song)), None, "{address}");
        }
    }
}
