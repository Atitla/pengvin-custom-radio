//! The playback worker owns the playlist, decoder and PengVIn stream.
mod playlist;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use pengvin_mod::{Host, LogLevel};
use symphonia::core::errors::Error;

use crate::decode::Song;
use crate::library::{Library, Stamp};
use crate::{mix::RATE, receiver::State, station::wheel};
use playlist::Playlist;

pub const TICK_TIMEOUT: Duration = Duration::from_millis(350);

// PengVIn's HUD atlas substitutes '?' for missing glyphs. Fold common Latin
// accents once per track so the toast and the measured wheel text agree.
fn hud_title(stem: &str) -> String {
    let mut title = String::with_capacity(stem.len());
    for ch in stem.chars() {
        let fallback = match ch {
            'À'..='Å' => 'A',
            'à'..='å' => 'a',
            'Ç' => 'C',
            'ç' => 'c',
            'È'..='Ë' => 'E',
            'è'..='ë' => 'e',
            'Ì'..='Ï' => 'I',
            'ì'..='ï' => 'i',
            'Ñ' => 'N',
            'ñ' => 'n',
            'Ò'..='Ö' | 'Ø' => 'O',
            'ò'..='ö' | 'ø' => 'o',
            'Ù'..='Ü' => 'U',
            'ù'..='ü' => 'u',
            'Ý' | 'Ÿ' => 'Y',
            'ý' | 'ÿ' => 'y',
            '‘' | '’' | 'ʼ' => '\'',
            // Some filesystems store accents separately from their base letter.
            '\u{0300}'..='\u{036f}' if title.ends_with(|c: char| c.is_ascii_alphabetic()) => {
                continue;
            }
            _ => ch,
        };
        title.push(fallback);
    }
    title
}

#[test]
fn hud_title_handles_precomposed_and_decomposed_accents() {
    assert_eq!(hud_title("L’été à Liège"), "L'ete a Liege");
    assert_eq!(hud_title("L'e\u{301}te\u{301} à Liège"), "L'ete a Liege");
    assert_eq!(hud_title("ÉÈ · Don't – 山"), "EE · Don't – 山");
}

#[derive(Clone, Copy)]
pub struct Tick {
    pub time: Instant,
    pub state: State,
    pub speed: f64,
    pub volume: i64,
    pub shuffle: bool,
    pub notifications: bool,
}

impl Tick {
    fn gain(&self) -> f32 {
        let speed_gain = if self.speed == 1.0 { 1.0 } else { 0.15 };
        self.volume.clamp(0, 100) as f32 / 100.0 * self.state.gain() * speed_gain
    }

    fn should_play(&self, now: Instant) -> bool {
        // Some pause screens suspend ticks entirely.
        self.state.is_custom_station() && now.duration_since(self.time) < TICK_TIMEOUT
    }
}

pub enum Event {
    Library(Library),
    Warning(String),
    Tick(Tick),
    Next,
    Previous,
    Stop,
}

// A decoder and its stream have the same lifetime. Dropping this pair also
// clears the progress bar on skips, errors and shutdown.
struct Playback {
    host: Host,
    handle: u32,
    song: Song,
    title: Arc<str>,
    first_write: bool,
}

impl Drop for Playback {
    fn drop(&mut self) {
        wheel::set_progress(None);
        let audio = self.host.audio();
        audio.stream_flush(self.handle);
        audio.stream_close(self.handle);
    }
}

// A malformed file can panic inside a codec. Discard its decoder on either error path.
fn try_decode<T>(operation: impl FnOnce() -> Result<T, Error>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(operation))
        .map_err(|_| "decoder panic".to_owned())?
        .map_err(|e| e.to_string())
}

impl Playback {
    /// Returns true only after both the decoder and the host queue have drained.
    fn fill_queue(&mut self, speed: f64) -> Result<bool, String> {
        const TARGET_FRAMES: usize = RATE as usize / 12;
        const MAX_WRITES: usize = 32;

        let audio = self.host.audio();
        if self.song.speed() != speed {
            let queued_frames = audio.stream_queued(self.handle);
            audio.stream_flush(self.handle);
            self.song.change_speed(speed, queued_frames);
        }
        for i in 0..MAX_WRITES {
            let queued_frames = audio.stream_queued(self.handle);
            if i == 0 {
                let progress = self.song.progress(queued_frames);
                wheel::set_progress(Some((progress, Arc::clone(&self.title))));
            }
            if queued_frames >= TARGET_FRAMES {
                break;
            }
            if !try_decode(|| self.song.refill())? {
                // Hold at the beginning until rewind is released.
                return Ok(speed > 0.0 && queued_frames == 0);
            }
            // The queue counts frames, but writes accept individual interleaved samples.
            let written = audio.stream_write(self.handle, self.song.samples());
            if self.first_write {
                self.host.log(
                    LogLevel::Info,
                    &format!("First stream write accepted {written} samples"),
                );
                self.first_write = false;
            }
            if written == 0 {
                break;
            }
            self.song.advance(written);
        }
        Ok(false)
    }
}

struct Player {
    host: Host,
    covers: Sender<Option<PathBuf>>,
    playlist: Playlist,
    playback: Option<Playback>,
    cover_track: Option<(PathBuf, Stamp)>,
    last_tick: Option<Tick>,
    playing: bool,
    retry_at: Option<Instant>,
}

impl Player {
    fn replace_library(&mut self, files: Library) {
        let count = files.len();
        if self.playlist.replace(files) {
            self.playback = None;
        }
        self.request_cover();
        self.host.log(
            LogLevel::Info,
            &format!("Music folder contains {count} track(s)"),
        );
    }

    fn apply_tick(&mut self, tick: Tick) {
        let previous = self.last_tick.replace(tick);
        if previous.is_some_and(|last| last.shuffle) != tick.shuffle {
            self.playlist.set_shuffle(tick.shuffle);
            self.request_cover();
        }
        let last_state = previous.map(|tick| tick.state);
        // Walking past a speaker changes its gain almost every tick.
        let still_on_speaker = matches!(
            (last_state, tick.state),
            (Some(State::Speaker(_)), State::Speaker(_))
        );
        if last_state != Some(tick.state) && !still_on_speaker {
            self.host.log(
                LogLevel::Info,
                &format!("Radio state {:?}, volume {}%", tick.state, tick.volume),
            );
        }
        let gain = tick.gain();
        if let Some(track) = &self.playback
            && previous.as_ref().map(Tick::gain) != Some(gain)
        {
            self.host.audio().stream_set_volume(track.handle, gain);
        }
    }

    fn reject(&mut self, error: &str) {
        self.playback = None;
        let path = self.playlist.reject_current();
        self.host.log(
            LogLevel::Warn,
            &format!("Skipping {}: {error}", path.display()),
        );
        self.request_cover();
    }

    fn request_cover(&mut self) {
        let track = if self.playback.is_some() {
            self.playlist.current()
        } else {
            self.playlist.next()
        };
        let requested = self.cover_track.as_ref().map(|(path, stamp)| (path, stamp));
        if track == requested {
            return;
        }
        self.cover_track = track.map(|(path, stamp)| (path.clone(), *stamp));
        let _ = self.covers.send(track.map(|(path, _)| path.clone()));
    }

    fn announce(&self, title: &str) {
        if self.last_tick.is_some_and(|tick| tick.notifications) {
            self.host.toast(&format!("Custom Radio · {title}"), 3000);
        }
    }

    fn start_track(&mut self, gain: f32) {
        if self.retry_at.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let Some(path) = self.playlist.advance() else {
            return;
        };
        let song = match try_decode(|| Song::open(path)) {
            Ok(song) => song,
            Err(error) => return self.reject(&error),
        };
        let Some(handle) = self.host.audio().stream_open(RATE, 2, gain) else {
            self.host.log(
                LogLevel::Warn,
                "Cannot open PengVIn audio stream, retrying in 5s",
            );
            self.retry_at = Some(Instant::now() + Duration::from_secs(5));
            return;
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let title: Arc<str> = hud_title(&stem).into();
        let spec = song.spec;
        self.playback = Some(Playback {
            host: self.host,
            handle,
            song,
            title: Arc::clone(&title),
            first_write: true,
        });
        self.retry_at = None;
        self.host.log(
            LogLevel::Info,
            &format!(
                "Stream opened, {} Hz / {} channel(s) to {RATE} Hz stereo, gain {gain:.2}",
                spec.rate,
                spec.channels.count()
            ),
        );
        // Keep searching backwards through bad files, then resume normal play.
        self.playlist.backwards = false;
        self.request_cover();
        self.announce(&title);
    }

    fn set_playing(&mut self, play: bool) {
        if self.playing == play {
            return;
        }
        self.playing = play;
        let message = if play {
            "Playback requested"
        } else {
            "Playback paused"
        };
        self.host.log(LogLevel::Info, message);
        if let Some(track) = &self.playback {
            self.host.audio().stream_set_paused(track.handle, !play);
            if !play {
                wheel::set_progress(None);
            }
        }
        if play && self.playlist.is_empty() {
            self.announce("Music folder is empty");
        }
    }

    fn update_playback(&mut self) {
        let Some(tick) = self.last_tick else { return };
        self.set_playing(tick.should_play(Instant::now()));
        if !self.playing {
            return;
        }
        if self.playback.is_none() {
            self.start_track(tick.gain());
        }
        let Some(track) = &mut self.playback else {
            return;
        };
        match track.fill_queue(tick.speed) {
            Ok(true) => self.playback = None,
            Ok(false) => (),
            Err(error) => self.reject(&error),
        }
    }
}

pub fn run(host: Host, events: Receiver<Event>, covers: Sender<Option<PathBuf>>) {
    let mut player = Player {
        host,
        covers,
        playlist: Playlist::default(),
        playback: None,
        cover_track: None,
        last_tick: None,
        playing: false,
        retry_at: None,
    };
    loop {
        let delay = if player.playing { 5 } else { 100 };
        match events.recv_timeout(Duration::from_millis(delay)) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Event::Library(files)) => player.replace_library(files),
            Ok(Event::Warning(message)) => host.log(LogLevel::Warn, &message),
            Ok(Event::Tick(tick)) => player.apply_tick(tick),
            Ok(event @ (Event::Next | Event::Previous)) => {
                if player.playing {
                    player.playlist.backwards = matches!(event, Event::Previous);
                    player.playback = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
        player.update_playback();
    }
}

#[test]
fn playback_requires_a_fresh_tick_and_scales_speaker_volume() {
    let time = Instant::now();
    let mut tick = Tick {
        time,
        state: State::Speaker(50),
        speed: 1.0,
        volume: 60,
        shuffle: false,
        notifications: false,
    };
    assert!(tick.should_play(time));
    assert!(!tick.should_play(time + TICK_TIMEOUT));
    assert_eq!(tick.gain(), 0.3);
    tick.speed = -2.0;
    assert_eq!(tick.gain(), 0.3 * 0.15);
    tick.state = State::Paused;
    assert!(!tick.should_play(time));
}
