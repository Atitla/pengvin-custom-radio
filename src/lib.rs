//! Local music for the PengVIn radio.
//!
//! The script tick checks the station and receiver, then sends playback events.
//! Separate workers scan the library, play audio and decode covers. Only the
//! overlay uploads artwork or draws the wheel.
mod artwork;
mod controls;
mod decode;
mod library;
mod mix;
mod player;
mod receiver;
mod station;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use pengvin_mod::input::Pad;
use pengvin_mod::{Host, LogLevel, NativeMod, declare_mod};

use controls::{Controls, Settings};
use player::{Event, Tick};
use receiver::Receiver;

struct Radio {
    host: Host,
    station: station::Station,
    receiver: Receiver,
    powered: AtomicBool,
    settings: OnceLock<Settings>,
    controls: Mutex<Controls>,
    events: mpsc::Sender<Event>,
    stop_scan: mpsc::Sender<()>,
    workers: Vec<JoinHandle<()>>,
}

impl Radio {
    // Record each worker immediately so Drop joins it even if a later spawn fails.
    fn spawn(&mut self, name: &str, run: impl FnOnce() + Send + 'static) -> Result<(), String> {
        let worker = thread::Builder::new()
            .name(name.into())
            .spawn(run)
            .map_err(|e| format!("Cannot start {name}: {e}"))?;
        self.workers.push(worker);
        Ok(())
    }
}

impl NativeMod for Radio {
    const HAS_GAMEPAD_LISTENER: bool = true;
    const HAS_OVERLAY: bool = true;

    fn init(host: Host) -> Result<Self, String> {
        if host.title_timestamp() != 1794606036 || host.title_image_size() != 0x0b06d000 {
            return Err("Custom Radio requires title build 1.0.2.1".into());
        }
        let receiver = Receiver::resolve(host.natives())?;
        let root = library::music_folder(Path::new(host.mod_dir()))?;
        host.log(
            LogLevel::Info,
            &format!(
                "Custom Radio {} watching {}",
                env!("CARGO_PKG_VERSION"),
                root.display()
            ),
        );
        let (events, inbox) = mpsc::channel();
        let (stop_scan, stop) = mpsc::channel();
        let mut radio = Self {
            host,
            station: station::Station::new(host),
            receiver,
            powered: AtomicBool::new(false),
            settings: OnceLock::new(),
            controls: Mutex::default(),
            events,
            stop_scan,
            workers: vec![],
        };
        let updates = radio.events.clone();
        let (covers, requests) = mpsc::channel();

        radio.spawn("music-folder", move || library::watch(root, updates, stop))?;
        radio.spawn("custom-radio", move || player::run(host, inbox, covers))?;
        radio.spawn("radio-cover", move || artwork::run(host, requests))?;
        Ok(radio)
    }

    fn register(&self, host: Host) -> Result<(), String> {
        self.settings
            .set(Settings::register(host, self)?)
            .map_err(|_| "Already registered")?;
        self.station.stage()
    }

    fn on_gamepad(&self, slot: u32, connected: bool, pad: &mut Pad) -> u32 {
        let Ok(mut controls) = self.controls.lock() else {
            return 0;
        };
        if !connected {
            controls.sample(slot, &mut Pad::default());
            return 0;
        }
        let (consumed, event) = controls.sample(slot, pad);
        if let Some(event) = event {
            let _ = self.events.send(event);
        }
        consumed
    }

    fn overlay(&self, surface: &pengvin_mod::overlay::Overlay) {
        // The host draws notifications after overlays, even when gameplay ticks stop.
        if let Some(settings) = self.settings.get() {
            settings.notify_changes(self.host);
        }
        station::wheel::draw(surface, self.powered.load(Ordering::Relaxed), || {
            let settings = self.settings.get()?;
            let config = self.host.config();
            config
                .get_bool(settings.shortcuts)
                .then(|| station::wheel::Hints {
                    volume: config.get_int(settings.volume),
                    shuffle: config.get_bool(settings.shuffle),
                })
        });
    }

    fn tick(&self, _: u32, _: f64, ready: bool) {
        let Some(settings) = self.settings.get() else {
            return;
        };
        let config = self.host.config();
        let index = if ready {
            self.station.ensure_registered(&self.receiver)
        } else {
            None
        };
        let state = if !config.get_bool(settings.enabled) {
            receiver::State::Disabled
        } else if let Some(index) = index {
            self.receiver.sample(index)
        } else {
            receiver::State::WaitingForPlayer
        };
        station::wheel::report(self.host);
        let wheel_open = state.can_show_wheel() && self.station.wheel_open();
        self.powered.store(state.powered(), Ordering::Relaxed);
        station::wheel::set_open(wheel_open);
        let time = Instant::now();
        let shortcuts = config.get_bool(settings.shortcuts);
        let (speed, pending) = self.controls.lock().map_or_else(
            |_| (1.0, Default::default()),
            |mut controls| {
                controls.tick(
                    state.is_custom_station() && shortcuts,
                    wheel_open && shortcuts,
                    time,
                )
            },
        );
        pending.apply(config, settings);
        let _ = self.events.send(Event::Tick(Tick {
            time,
            state,
            speed,
            volume: config.get_int(settings.volume),
            shuffle: config.get_bool(settings.shuffle),
            notifications: config.get_bool(settings.notifications),
        }));
    }
}

// The SDK drops the instance both on failed registration and during shutdown.
// Join before returning so no thread retains a stale Host.
impl Drop for Radio {
    fn drop(&mut self) {
        let _ = self.stop_scan.send(());
        let _ = self.events.send(Event::Stop);
        for worker in self.workers.drain(..) {
            if worker.join().is_err() {
                self.host.log(LogLevel::Error, "Radio worker failed");
            }
        }
    }
}

declare_mod!(Radio);
