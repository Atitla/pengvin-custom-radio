//! Local music for the PengVIn vehicle radio.
mod artwork;
mod decode;
mod library;
mod mix;
mod player;
mod station;
mod vehicle;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use pengvin_mod::actions::{ActionId, KeyChord, PadChord};
use pengvin_mod::config::ConfigId;
use pengvin_mod::input::{MOD_CTRL, PAD_B, PAD_DPAD_LEFT, PAD_X, Pad, VK_LEFT, VK_RIGHT};
use pengvin_mod::{Host, LogLevel, NativeMod, declare_mod};
use player::{Event, PengvinOutput};
use vehicle::Vehicle;

struct Settings {
    enabled: ConfigId,
    volume: ConfigId,
    shortcuts: ConfigId,
    hotkeys: Mutex<[Hotkey; 2]>,
}

struct Hotkey {
    id: ActionId,
    label: &'static str,
    binding: Option<(KeyChord, PadChord)>,
}

impl Hotkey {
    fn new(host: Host, id: ActionId, label: &'static str) -> Self {
        Self {
            id,
            label,
            binding: host.actions_ext().get_binding(id),
        }
    }

    fn notify_change(&mut self, host: Host) {
        let actions = host.actions_ext();
        let Some(current) = actions.get_binding(self.id) else {
            return;
        };
        if self
            .binding
            .replace(current)
            .is_some_and(|last| last != current)
            && let Some(display) = actions.format_binding(self.id)
        {
            host.toast(&format!("Custom Radio · {} — {display}", self.label), 2200);
        }
    }
}

#[derive(Default)]
struct Controls {
    active: Option<Instant>,
    pads: [Buttons; 8], // PengVIn MAX_PAD_SLOTS
}

#[derive(Default)]
struct Buttons {
    last: u32,
    consumed: u32,
}

impl Buttons {
    // PengVIn sorts PadChord buttons face-first. Require Left on the prior sample instead.
    fn sample(&mut self, down: u32, active: bool) -> Option<Event> {
        let last = std::mem::replace(&mut self.last, down);
        self.consumed &= down;
        if !active || down & last & PAD_DPAD_LEFT == 0 {
            return None;
        }
        let pressed = down & !last & (PAD_X | PAD_B);
        self.consumed |= pressed;
        match pressed {
            PAD_X => Some(Event::Previous),
            PAD_B => Some(Event::Next),
            _ => None,
        }
    }
}

struct Radio {
    host: Host,
    station: station::Station,
    vehicle: Vehicle,
    settings: OnceLock<Settings>,
    controls: Mutex<Controls>,
    events: mpsc::Sender<Event>,
    stop_scan: mpsc::Sender<()>,
    workers: Vec<JoinHandle<()>>,
}

// Keep songs outside the replaceable package, visible beside it in the Mods folder.
fn music_folder(package: &Path) -> Result<PathBuf, String> {
    let choice = package.join("music-folder.txt");
    match std::fs::read_to_string(&choice) {
        Ok(value) => {
            let folder = PathBuf::from(value.trim());
            if !folder.is_absolute() || !folder.is_dir() {
                return Err(format!(
                    "Expected an existing absolute directory in {}",
                    choice.display()
                ));
            }
            Ok(folder)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let folder = package
                .parent()
                .ok_or("Missing mod folder")?
                .join("Custom Radio Music");
            std::fs::create_dir_all(&folder)
                .map_err(|e| format!("Cannot create {}: {e}", folder.display()))?;
            Ok(folder)
        }
        Err(e) => Err(format!("Cannot read {}: {e}", choice.display())),
    }
}

impl NativeMod for Radio {
    const HAS_GAMEPAD_LISTENER: bool = true;
    const HAS_OVERLAY: bool = true;
    fn init(host: Host) -> Result<Self, String> {
        if host.title_timestamp() != 1794606036 || host.title_image_size() != 0x0b06d000 {
            return Err("Custom Radio requires title build 1.0.2.1".into());
        }
        let vehicle = Vehicle::resolve(host.natives())?;
        let root = music_folder(Path::new(host.mod_dir()))?;
        host.log(
            LogLevel::Info,
            &format!(
                "Custom Radio {} watching {}",
                env!("CARGO_PKG_VERSION"),
                root.display()
            ),
        );
        let (events, rx) = mpsc::channel();
        let (stop_scan, stop) = mpsc::channel();
        let mut radio = Self {
            host,
            station: station::Station::new(host)?,
            vehicle,
            settings: OnceLock::new(),
            controls: Mutex::default(),
            events,
            stop_scan,
            workers: vec![],
        };
        let tx = radio.events.clone();
        let (covers, requests) = mpsc::channel();

        radio.workers.push(
            thread::Builder::new()
                .name("music-folder".into())
                .spawn(move || library::watch(root, tx, stop))
                .map_err(|e| e.to_string())?,
        );
        radio.workers.push(
            thread::Builder::new()
                .name("custom-radio".into())
                .spawn(move || {
                    player::run(
                        PengvinOutput {
                            host,
                            handle: 0,
                            covers,
                        },
                        rx,
                    )
                })
                .map_err(|e| e.to_string())?,
        );
        radio.workers.push(
            thread::Builder::new()
                .name("radio-cover".into())
                .spawn(move || artwork::run(host, requests))
                .map_err(|e| e.to_string())?,
        );
        Ok(radio)
    }

    fn register(&self, host: Host) -> Result<(), String> {
        let cfg = host.config();
        let enabled = cfg
            .register_bool(
                "enabled",
                "Play local music",
                "Play when tuned to Custom Radio in a vehicle.",
                true,
                None,
                0,
            )
            .ok_or("Could not register playback setting")?;
        let volume = cfg
            .register_int(
                "volume",
                "Music volume",
                "Local music volume in percent.",
                60,
                0,
                100,
                5,
                None,
                0,
            )
            .ok_or("Could not register volume")?;
        let shortcuts = cfg.register_bool(
            "dpad_shortcuts", "D-pad Left shortcuts",
            "Hold D-pad Left and tap X for previous or B for next. Disable to use custom bindings only.",
            true, None, 0,
        ).ok_or("Could not register controller setting")?;
        let next = host
            .actions()
            .action("next_track", "Next song")
            .default_key(KeyChord::new(VK_RIGHT, MOD_CTRL))
            .default_pad(PadChord::UNBOUND)
            .on_trigger(next_song, std::ptr::from_ref(self) as usize)
            .ok_or("Could not register next song")?;
        let previous = host
            .actions()
            .action("previous_track", "Previous song")
            .default_key(KeyChord::new(VK_LEFT, MOD_CTRL))
            .default_pad(PadChord::UNBOUND)
            .on_trigger(previous_song, std::ptr::from_ref(self) as usize)
            .ok_or("Could not register previous song")?;
        self.settings
            .set(Settings {
                enabled,
                volume,
                shortcuts,
                hotkeys: Mutex::new([
                    Hotkey::new(host, next, "Next song"),
                    Hotkey::new(host, previous, "Previous song"),
                ]),
            })
            .map_err(|_| "Already registered")?;
        self.station.stage()
    }

    fn on_gamepad(&self, slot: u32, connected: bool, pad: &mut Pad) -> u32 {
        let mut controls = self.controls.lock().unwrap();
        let active = controls
            .active
            .is_some_and(|t| t.elapsed() < player::TICK_TIMEOUT);
        let Some(buttons) = controls.pads.get_mut(slot as usize) else {
            return 0;
        };
        let down = if connected { pad.buttons } else { 0 };
        if let Some(event) = buttons.sample(down, active) {
            let _ = self.events.send(event);
        }
        buttons.consumed
    }

    fn overlay(&self, surface: &pengvin_mod::overlay::Overlay) {
        // The host draws notifications after overlays, even when gameplay ticks stop.
        if let Some(settings) = self.settings.get()
            && let Ok(mut hotkeys) = settings.hotkeys.try_lock()
        {
            for hotkey in hotkeys.iter_mut() {
                hotkey.notify_change(self.host);
            }
        }
        station::wheel::draw(surface);
    }

    fn tick(&self, _: u32, _: f64, ready: bool) {
        let Some(settings) = self.settings.get() else {
            return;
        };
        let config = self.host.config();
        let active = ready && self.station.active();
        let state = if !config.get_bool(settings.enabled) {
            vehicle::State::Disabled
        } else if !active {
            vehicle::State::WaitingForPlayer
        } else {
            self.vehicle.sample()
        };
        station::wheel::report(self.host);
        station::wheel::set_open(
            active && matches!(state, vehicle::State::Car { .. }) && self.station.wheel_open(),
        );
        let time = Instant::now();
        self.controls.lock().unwrap().active =
            (state.selected() && config.get_bool(settings.shortcuts)).then_some(time);
        let _ = self.events.send(Event::Tick {
            time,
            state,
            volume: config.get_int(settings.volume),
        });
    }
}

unsafe extern "C" fn next_song(user: usize, _: ActionId) {
    unsafe { change_song(user, Event::Next) }
}

unsafe extern "C" fn previous_song(user: usize, _: ActionId) {
    unsafe { change_song(user, Event::Previous) }
}

unsafe fn change_song(user: usize, event: Event) {
    // SAFETY: PengVIn keeps the registered Radio at a stable address through shutdown.
    let radio = unsafe { &*(user as *const Radio) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = radio.events.send(event);
    }));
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

#[test]
fn existing_folder_override_does_not_create_or_modify_music() {
    let root = std::env::temp_dir().join(format!("custom-radio-path-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let package = root.join("custom-radio");
    std::fs::create_dir(&package).unwrap();
    let choice = package.join("music-folder.txt");
    std::fs::write(&choice, "relative").unwrap();
    assert!(music_folder(&package).is_err());
    let existing = root.join("My Albums");
    std::fs::create_dir(&existing).unwrap();
    std::fs::write(&choice, format!("{}\n", existing.display())).unwrap();
    assert_eq!(music_folder(&package).unwrap(), existing);
    assert!(!root.join("Custom Radio Music").exists());
    std::fs::remove_dir_all(root).unwrap();
}
