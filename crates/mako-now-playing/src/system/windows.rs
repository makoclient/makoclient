use std::time::{SystemTime, UNIX_EPOCH};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::core::Result;

use super::{Place, Seen};
use crate::cover::MAX_BYTES;

const TICKS: f64 = 10_000_000.0;
/// Windows counts from 1601, in ticks of 100 ns.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const OLDEST_REPORT: f64 = 12.0 * 3600.0;

pub struct Player {
    manager: Manager,
    properties: Option<Properties>,
}

impl Player {
    pub fn open() -> Result<Self> {
        Ok(Self {
            manager: Manager::RequestAsync()?.join()?,
            properties: None,
        })
    }

    pub fn read(&mut self) -> Option<Seen> {
        let session = self.session()?;
        let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let title = properties.Title().ok()?;
        let mut artist = properties.Artist().unwrap_or_default();
        if artist.is_empty() {
            artist = properties.AlbumArtist().unwrap_or_default();
        }
        let seen = Seen::new(
            &title.to_string_lossy(),
            &artist.to_string_lossy(),
            place(&session).ok(),
        );
        self.properties = Some(properties);
        seen
    }

    pub fn cover(&mut self) -> Option<Vec<u8>> {
        let picture = self.properties.as_ref()?.Thumbnail().ok()?;
        let stream = picture.OpenReadAsync().ok()?.join().ok()?;
        let size = usize::try_from(stream.Size().ok()?).ok()?;
        if size == 0 || size > MAX_BYTES {
            return None;
        }
        let size = u32::try_from(size).ok()?;
        let buffer = Buffer::Create(size).ok()?;
        let read = stream
            .ReadAsync(&buffer, size, InputStreamOptions::None)
            .ok()?
            .join()
            .ok()?;
        let mut bytes = vec![0; usize::try_from(read.Length().ok()?).ok()?];
        DataReader::FromBuffer(&read)
            .ok()?
            .ReadBytes(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    /// The player the media keys go to, or else any other one that plays.
    fn session(&self) -> Option<Session> {
        if let Some(current) = self.manager.GetCurrentSession().ok().filter(plays) {
            return Some(current);
        }
        let all = self.manager.GetSessions().ok()?;
        (0..all.Size().ok()?)
            .filter_map(|index| all.GetAt(index).ok())
            .find(plays)
    }
}

fn plays(session: &Session) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|status| status == Status::Playing)
}

fn place(session: &Session) -> Result<Place> {
    let times = session.GetTimelineProperties()?;
    let rate = session
        .GetPlaybackInfo()?
        .PlaybackRate()
        .and_then(|rate| rate.Value())
        .unwrap_or(1.0);
    let start = times.StartTime()?.Duration;
    let position = times.Position()?.Duration;
    let updated = times.LastUpdatedTime()?.UniversalTime;
    let since = |from: i64, to: i64| to.saturating_sub(from) as f64 / TICKS;
    Ok(Place {
        seconds: since(start, position) + report_age(updated, now()) * rate,
        length: since(start, times.EndTime()?.Duration),
        rate,
        report: Some((position, updated)),
    })
}

fn now() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_TICKS.saturating_add(i64::try_from(since.as_nanos() / 100).unwrap_or(i64::MAX))
}

/// Seconds since a report. Some players never say when it was.
fn report_age(updated: i64, now: i64) -> f64 {
    let age = now.saturating_sub(updated) as f64 / TICKS;
    if (0.0..=OLDEST_REPORT).contains(&age) {
        age
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_without_a_time_has_no_age() {
        let now = UNIX_EPOCH_TICKS + 18_000_000_000_000_000;
        assert_eq!(report_age(now - 25_000_000, now), 2.5);
        assert_eq!(report_age(0, now), 0.0);
        assert_eq!(report_age(now + 30_000_000, now), 0.0);
        assert_eq!(report_age(i64::MIN, i64::MAX), 0.0);
    }

    #[test]
    fn the_clock_counts_from_1601() {
        let year_2026 = UNIX_EPOCH_TICKS + 1_767_225_600 * 10_000_000;
        assert!(now() > year_2026);
    }
}
