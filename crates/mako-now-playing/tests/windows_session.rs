#![cfg(windows)]

use std::time::{Duration, Instant};

use mako_now_playing::{Update, Watcher};
use windows::Foundation::TimeSpan;
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{
    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
};
use windows::core::{HSTRING, Result};

const PICTURE: &[u8] = include_bytes!("../../../brand/icons/now-playing-256.png");

fn place(controls: &SystemMediaTransportControls, position: i64, length: i64) -> Result<()> {
    let span = |seconds: i64| TimeSpan {
        Duration: seconds * 10_000_000,
    };
    let times = SystemMediaTransportControlsTimelineProperties::new()?;
    times.SetStartTime(span(0))?;
    times.SetMinSeekTime(span(0))?;
    times.SetPosition(span(position))?;
    times.SetMaxSeekTime(span(length))?;
    times.SetEndTime(span(length))?;
    controls.UpdateTimelineProperties(&times)
}

fn song(
    controls: &SystemMediaTransportControls,
    title: &str,
    artist: &str,
    picture: Option<&[u8]>,
) -> Result<()> {
    let display = controls.DisplayUpdater()?;
    display.ClearAll()?;
    display.SetType(MediaPlaybackType::Music)?;
    let music = display.MusicProperties()?;
    music.SetTitle(&HSTRING::from(title))?;
    music.SetArtist(&HSTRING::from(artist))?;
    if let Some(picture) = picture {
        let writer = DataWriter::new()?;
        writer.WriteBytes(picture)?;
        let stream = InMemoryRandomAccessStream::new()?;
        stream.WriteAsync(&writer.DetachBuffer()?)?.join()?;
        stream.Seek(0)?;
        display.SetThumbnail(&RandomAccessStreamReference::CreateFromStream(&stream)?)?;
    }
    display.Update()
}

fn watch(watcher: &Watcher, start: Instant, seconds: u64) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        while let Some(update) = watcher.poll() {
            let now = Instant::now();
            print!("{:6.2} ", (now - start).as_secs_f64());
            match update {
                Update::Song(song) => {
                    println!("song {} {:?} by {:?}", song.id, song.title, song.artist)
                }
                Update::Clock(Some(clock)) => {
                    println!("clock {:.2} of {:.2}", clock.seconds(now), clock.length)
                }
                Update::Clock(None) => println!("no clock"),
                Update::Cover(Some(cover)) => {
                    println!(
                        "cover {} bytes, accent {:06x}",
                        cover.rgba.len(),
                        cover.accent
                    )
                }
                Update::Cover(None) => println!("no cover"),
                Update::Playing(on) => println!("playing {on}"),
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore]
fn a_song_of_this_computer_is_seen() -> Result<()> {
    let player = MediaPlayer::new()?;
    player.CommandManager()?.SetIsEnabled(false)?;
    let controls = player.SystemMediaTransportControls()?;
    controls.SetIsEnabled(true)?;
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    let start = Instant::now();
    let step = |text: &str| println!("{:6.2} -- {text}", start.elapsed().as_secs_f64());

    step("the watcher starts, nothing plays");
    let watcher = Watcher::start().expect("a thread");
    watch(&watcher, start, 3);
    step("a song with a picture at 42 of 200 s");
    song(&controls, "Paper Lanterns", "Night Ferry", Some(PICTURE))?;
    controls.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
    place(&controls, 42, 200)?;
    watch(&watcher, start, 6);
    step("the player jumps to 120 s");
    place(&controls, 120, 200)?;
    watch(&watcher, start, 4);
    step("paused");
    controls.SetPlaybackStatus(MediaPlaybackStatus::Paused)?;
    watch(&watcher, start, 4);
    step("plays again at 121 s");
    controls.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
    place(&controls, 121, 200)?;
    watch(&watcher, start, 4);
    step("another song without a picture");
    song(&controls, "Quiet Engine", "Somebody", None)?;
    place(&controls, 0, 180)?;
    watch(&watcher, start, 6);
    step("the player is closed");
    controls.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
    controls.SetIsEnabled(false)?;
    player.Close()?;
    watch(&watcher, start, 4);
    Ok(())
}
