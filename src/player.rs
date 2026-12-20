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

pub enum Event {
    Library(Library),
    Warning(String),
    Tick {
        time: Instant,
        state: State,
        speed: f64,
        volume: i64,
        notifications: bool,
    },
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
fn decode<T>(operation: impl FnOnce() -> Result<T, Error>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(operation))
        .map_err(|_| "decoder panic".to_owned())?
        .map_err(|e| e.to_string())
}

impl Playback {
    /// Returns true only after both the decoder and the host queue have drained.
    fn pump(&mut self, speed: f64) -> Result<bool, String> {
        const TARGET_FRAMES: usize = RATE as usize / 12;
        const MAX_WRITES: usize = 32;

        let audio = self.host.audio();
        if self.song.speed() != speed {
            let queued = audio.stream_queued(self.handle);
            audio.stream_flush(self.handle);
            self.song.change_speed(speed, queued);
        }
        for i in 0..MAX_WRITES {
            let queued = audio.stream_queued(self.handle);
            if i == 0 {
                wheel::set_progress(Some((self.song.progress(queued), Arc::clone(&self.title))));
            }
            if queued >= TARGET_FRAMES {
                break;
            }
            if !decode(|| self.song.refill())? {
                // Hold at the beginning until rewind is released.
                return Ok(speed > 0.0 && queued == 0);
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
    preview: Option<(PathBuf, Stamp)>,
    previous: Option<State>,
    last_selected: Option<Instant>,
    playing: bool,
    speed: f64,
    gain: f32,
    notifications: bool,
    retry: Option<Instant>,
}

impl Player {
    fn event(&mut self, event: Event) {
        match event {
            Event::Library(files) => {
                let count = files.len();
                if self.playlist.replace(files) {
                    self.playback = None;
                }
                self.update_art();
                self.host.log(
                    LogLevel::Info,
                    &format!("Music folder contains {count} track(s)"),
                );
            }
            Event::Warning(msg) => self.host.log(LogLevel::Warn, &msg),
            Event::Tick {
                time,
                state,
                speed,
                volume,
                notifications,
            } => {
                self.speed = speed;
                self.tick(time, state, volume, notifications);
            }
            Event::Next | Event::Previous if self.playing => {
                self.playlist.backwards = matches!(event, Event::Previous);
                self.playback = None;
            }
            Event::Next | Event::Previous | Event::Stop => (),
        }
    }

    fn tick(&mut self, time: Instant, state: State, volume: i64, notifications: bool) {
        self.notifications = notifications;
        // Walking past a speaker changes its gain almost every tick.
        let still_on_speaker = matches!(
            (self.previous, state),
            (Some(State::Speaker(_)), State::Speaker(_))
        );
        if self.previous != Some(state) && !still_on_speaker {
            self.host.log(
                LogLevel::Info,
                &format!("Radio state {state:?}, volume {volume}%"),
            );
        }
        self.previous = Some(state);
        self.last_selected = state.selected().then_some(time);
        let speed_gain = if self.speed == 1.0 { 1.0 } else { 0.15 };
        let gain = volume.clamp(0, 100) as f32 / 100.0 * state.gain() * speed_gain;
        if self.gain != gain
            && let Some(track) = &self.playback
        {
            self.host.audio().stream_set_volume(track.handle, gain);
        }
        self.gain = gain;
    }

    fn reject(&mut self, error: &str) {
        self.playback = None;
        let path = self.playlist.reject_current();
        self.host.log(
            LogLevel::Warn,
            &format!("Skipping {}: {error}", path.display()),
        );
        self.update_art();
    }

    fn update_art(&mut self) {
        let track = if self.playback.is_some() {
            self.playlist.current()
        } else {
            self.playlist.next()
        };
        if track == self.preview.as_ref().map(|(path, stamp)| (path, stamp)) {
            return;
        }
        self.preview = track.map(|(path, stamp)| (path.clone(), *stamp));
        let _ = self.covers.send(track.map(|(path, _)| path.clone()));
    }

    fn announce(&self, title: &str) {
        if self.notifications {
            self.host.toast(&format!("Custom Radio · {title}"), 3000);
        }
    }

    fn start(&mut self) {
        if self.retry.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let Some(path) = self.playlist.advance() else {
            return;
        };
        let song = match decode(|| Song::open(path)) {
            Ok(song) => song,
            Err(error) => return self.reject(&error),
        };
        let Some(handle) = self.host.audio().stream_open(RATE, 2, self.gain) else {
            self.host.log(
                LogLevel::Warn,
                "Cannot open PengVIn audio stream, retrying in 5s",
            );
            self.retry = Some(Instant::now() + Duration::from_secs(5));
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
        self.retry = None;
        self.host.log(
            LogLevel::Info,
            &format!(
                "Stream opened, {} Hz / {} channel(s) to {RATE} Hz stereo, gain {:.2}",
                spec.rate,
                spec.channels.count(),
                self.gain
            ),
        );
        // Keep searching backwards through bad files, then resume normal play.
        self.playlist.backwards = false;
        self.update_art();
        self.announce(&title);
    }

    fn sync_pause(&mut self) {
        // Some pause screens suspend ticks entirely.
        let play = self
            .last_selected
            .is_some_and(|t| t.elapsed() < TICK_TIMEOUT);
        if self.playing == play {
            return;
        }
        self.playing = play;
        self.host.log(
            LogLevel::Info,
            if play {
                "Playback requested"
            } else {
                "Playback paused"
            },
        );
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

    fn pump(&mut self) {
        self.sync_pause();
        if !self.playing {
            return;
        }
        if self.playback.is_none() {
            self.start();
        }
        let Some(track) = &mut self.playback else {
            return;
        };
        match track.pump(self.speed) {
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
        preview: None,
        previous: None,
        last_selected: None,
        playing: false,
        speed: 1.0,
        gain: 0.0,
        notifications: true,
        retry: None,
    };
    loop {
        let delay = if player.playing { 5 } else { 100 };
        match events.recv_timeout(Duration::from_millis(delay)) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(event) => player.event(event),
            Err(RecvTimeoutError::Timeout) => (),
        }
        player.pump();
    }
}
