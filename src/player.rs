//! Own the queue, decoder and PengVIn stream on one worker.
use crate::station::wheel;
use crate::{decode::Song, library::Library, mix::RATE, receiver::State};
use pengvin_mod::{Host, LogLevel};
use std::ops::Bound::{Excluded, Unbounded};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const TICK_TIMEOUT: Duration = Duration::from_millis(350);

pub enum Event {
    Library(Library),
    Warning(String),
    Tick {
        time: Instant,
        state: State,
        volume: i64,
    },
    Next,
    Previous,
    Stop,
}

pub struct PengvinOutput {
    pub host: Host,
    pub covers: std::sync::mpsc::Sender<Option<PathBuf>>,
    pub handle: u32,
}

impl PengvinOutput {
    fn open(&mut self, rate: u32, channels: u16, gain: f32) -> bool {
        self.handle = self
            .host
            .audio()
            .stream_open(rate, channels, gain)
            .unwrap_or(0);
        self.handle != 0
    }
    fn close(&mut self) {
        if self.handle != 0 {
            self.host.audio().stream_flush(self.handle);
            self.host.audio().stream_close(self.handle);
            self.handle = 0;
        }
    }
    fn pause(&self, paused: bool) {
        self.host.audio().stream_set_paused(self.handle, paused);
    }
    fn volume(&self, gain: f32) {
        self.host.audio().stream_set_volume(self.handle, gain);
    }
    fn queued(&self) -> usize {
        self.host.audio().stream_queued(self.handle)
    }
    fn write(&self, samples: &[f32]) -> usize {
        self.host.audio().stream_write(self.handle, samples)
    }
    fn log(&self, level: LogLevel, message: &str) {
        self.host.log(level, message);
    }
    fn announce(&self, title: &str) {
        self.host.toast(&format!("Custom Radio · {title}"), 3000);
    }
}

impl Drop for PengvinOutput {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Default)]
struct Player {
    files: Library,
    failed: Library,
    cursor: PathBuf,
    backwards: bool,
    song: Option<Song>,
    last_selected: Option<Instant>,
    playing: bool,
    preview: Option<(PathBuf, crate::library::Stamp)>,
    previous: Option<State>,
    first_write: bool,
    gain: f32,
    retry: Option<Instant>,
}

impl Player {
    fn finish(&mut self, out: &mut PengvinOutput) {
        if self.song.take().is_some() {
            wheel::set_progress(None);
            out.close();
        }
    }

    fn event(&mut self, event: Event, out: &mut PengvinOutput) {
        match event {
            Event::Library(files) => {
                if files.get(&self.cursor) != self.files.get(&self.cursor) {
                    self.finish(out);
                }
                self.failed.retain(|p, stamp| files.get(p) == Some(stamp));
                self.files = files;
                self.update_art(out);
                out.log(
                    LogLevel::Info,
                    &format!("Music folder contains {} track(s)", self.files.len()),
                );
            }
            Event::Warning(msg) => out.log(LogLevel::Warn, &msg),
            Event::Tick {
                time,
                state,
                volume,
            } => {
                if self.previous != Some(state)
                    && !matches!(
                        (self.previous, state),
                        (Some(State::Speaker(_)), State::Speaker(_))
                    )
                {
                    out.log(
                        LogLevel::Info,
                        &format!("Radio state {state:?}, volume {volume}%"),
                    );
                    self.previous = Some(state);
                }
                self.last_selected = state.selected().then_some(time);
                let gain = volume.clamp(0, 100) as f32 / 100.0 * state.gain();
                if self.gain != gain && self.song.is_some() {
                    out.volume(gain);
                }
                self.gain = gain;
            }
            Event::Next | Event::Previous if self.playing => {
                self.backwards = matches!(event, Event::Previous);
                self.finish(out);
            }
            Event::Next | Event::Previous | Event::Stop => (),
        }
    }

    fn reject(&mut self, out: &mut PengvinOutput, error: impl std::fmt::Display) {
        self.finish(out);
        out.log(
            LogLevel::Warn,
            &format!("Skipping {}: {error}", self.cursor.display()),
        );
        self.failed
            .insert(self.cursor.clone(), self.files[&self.cursor]);
        self.update_art(out);
    }

    fn next(&self) -> Option<(&PathBuf, &crate::library::Stamp)> {
        if self.backwards {
            return self
                .files
                .range::<PathBuf, _>(..&self.cursor)
                .rev()
                .chain(self.files.iter().rev())
                .find(|(path, _)| !self.failed.contains_key(*path));
        }
        self.files
            .range::<PathBuf, _>((Excluded(&self.cursor), Unbounded))
            .chain(&self.files)
            .find(|(path, _)| !self.failed.contains_key(*path))
    }

    fn update_art(&mut self, out: &PengvinOutput) {
        let track = if self.song.is_some() {
            self.files.get_key_value(&self.cursor)
        } else {
            self.next()
        };
        if track == self.preview.as_ref().map(|(p, s)| (p, s)) {
            return;
        }
        let current = track.map(|(p, s)| (p.clone(), *s));
        let _ = out.covers.send(current.as_ref().map(|(p, _)| p.clone()));
        self.preview = current;
    }

    fn start(&mut self, out: &mut PengvinOutput) {
        if self.files.len() == self.failed.len() || self.retry.is_some_and(|t| t > Instant::now()) {
            return;
        }
        // Keep the current position when the folder changes, then wrap at the end.
        let Some((path, _)) = self.next() else { return };
        self.cursor = path.clone();
        let song = match std::panic::catch_unwind(|| Song::open(&self.cursor)) {
            Ok(Ok(song)) => song,
            Ok(Err(error)) => return self.reject(out, error),
            Err(_) => return self.reject(out, "decoder panic"),
        };
        if !out.open(RATE, 2, self.gain) {
            out.log(
                LogLevel::Warn,
                "Cannot open PengVIn audio stream, retrying in 5s",
            );
            self.retry = Some(Instant::now() + Duration::from_secs(5));
            return;
        }
        out.log(
            LogLevel::Info,
            &format!(
                "Stream opened, {} Hz / {} channel(s) to {RATE} Hz stereo, gain {:.2}",
                song.spec.rate,
                song.spec.channels.count(),
                self.gain
            ),
        );
        // Keep searching backwards through bad files, then resume normal play.
        self.backwards = false;
        self.first_write = true;
        self.song = Some(song);
        self.update_art(out);
        if let Some(name) = self.cursor.file_stem() {
            out.announce(&name.to_string_lossy());
        }
    }

    fn pump(&mut self, out: &mut PengvinOutput) {
        // Some pause screens suspend ticks entirely. Never play indefinitely on a stale tick.
        let play = self
            .last_selected
            .is_some_and(|t| t.elapsed() < TICK_TIMEOUT);
        if self.playing != play {
            self.playing = play;
            out.log(
                LogLevel::Info,
                if play {
                    "Playback requested"
                } else {
                    "Playback paused"
                },
            );
            if self.song.is_some() {
                out.pause(!play);
                if !play {
                    wheel::set_progress(None);
                }
            }
            if play && self.files.is_empty() {
                out.announce("Music folder is empty");
            }
        }
        if !play {
            return;
        }
        if self.song.is_none() {
            self.start(out);
        }
        let Some(song) = &mut self.song else { return };
        // queued() counts frames. write() returns individual interleaved samples.
        for i in 0..32 {
            let queued = out.queued();
            if i == 0 {
                wheel::set_progress(Some(song.progress(queued)));
            }
            if queued >= RATE as usize / 12 {
                break;
            }
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| song.refill())) {
                Ok(Ok(true)) => {
                    let written = out.write(song.samples());
                    if self.first_write {
                        out.log(
                            LogLevel::Info,
                            &format!("First stream write accepted {written} samples"),
                        );
                        self.first_write = false;
                    }
                    if written == 0 {
                        break;
                    }
                    song.advance(written);
                }
                Ok(Ok(false)) => {
                    if queued == 0 {
                        self.finish(out);
                    }
                    break;
                }
                Err(_) => {
                    self.reject(out, "decoder panic");
                    break;
                }
                Ok(Err(error)) => {
                    self.reject(out, error);
                    break;
                }
            }
        }
    }
}

pub fn run(mut out: PengvinOutput, events: Receiver<Event>) {
    let mut player = Player::default();
    loop {
        let delay = if player.playing { 5 } else { 100 };
        match events.recv_timeout(Duration::from_millis(delay)) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(event) => player.event(event, &mut out),
            Err(RecvTimeoutError::Timeout) => (),
        }
        player.pump(&mut out);
    }
    player.finish(&mut out);
}
