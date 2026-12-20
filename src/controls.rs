//! PengVIn settings, track actions and ordered controller shortcuts.
use std::sync::Mutex;
use std::time::Instant;

use pengvin_mod::Host;
use pengvin_mod::actions::{ActionId, KeyChord, PadChord};
use pengvin_mod::config::ConfigId;
use pengvin_mod::input::{MOD_CTRL, PAD_B, PAD_DPAD_LEFT, PAD_X, VK_LEFT, VK_RIGHT};

use crate::{
    Radio,
    player::{Event, TICK_TIMEOUT},
};

pub struct Settings {
    pub enabled: ConfigId,
    pub volume: ConfigId,
    pub notifications: ConfigId,
    pub shortcuts: ConfigId,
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

impl Settings {
    pub fn register(host: Host, radio: &Radio) -> Result<Self, String> {
        let cfg = host.config();
        let enabled = cfg
            .register_bool(
                "enabled",
                "Play local music",
                "Play when tuned to Custom Radio.",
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
        let notifications = cfg
            .register_bool(
                "gameplay_notifications",
                "Gameplay notifications",
                "Show song and empty-folder notifications. Settings confirmations always appear.",
                true,
                None,
                0,
            )
            .ok_or("Could not register gameplay notifications")?;
        let shortcuts = cfg
            .register_bool(
                "dpad_shortcuts",
                "D-pad Left shortcuts",
                concat!(
                    "Hold D-pad Left and tap X for previous or B for next. ",
                    "Disable to use custom bindings only."
                ),
                true,
                None,
                0,
            )
            .ok_or("Could not register controller setting")?;

        // The SDK pins Radio before calling register, so the callbacks can
        // borrow its sender until shutdown.
        let user = std::ptr::from_ref(radio) as usize;
        let next = host
            .actions()
            .action("next_track", "Next song")
            .default_key(KeyChord::new(VK_RIGHT, MOD_CTRL))
            .default_pad(PadChord::UNBOUND)
            .on_trigger(next_song, user)
            .ok_or("Could not register next song")?;
        let previous = host
            .actions()
            .action("previous_track", "Previous song")
            .default_key(KeyChord::new(VK_LEFT, MOD_CTRL))
            .default_pad(PadChord::UNBOUND)
            .on_trigger(previous_song, user)
            .ok_or("Could not register previous song")?;
        Ok(Self {
            enabled,
            volume,
            notifications,
            shortcuts,
            hotkeys: Mutex::new([
                Hotkey::new(host, next, "Next song"),
                Hotkey::new(host, previous, "Previous song"),
            ]),
        })
    }

    pub fn notify_changes(&self, host: Host) {
        if let Ok(mut hotkeys) = self.hotkeys.try_lock() {
            for hotkey in hotkeys.iter_mut() {
                hotkey.notify_change(host);
            }
        }
    }
}

#[derive(Default)]
pub struct Controls {
    last_enabled: Option<Instant>,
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

impl Controls {
    pub fn set_enabled(&mut self, enabled: bool, time: Instant) {
        self.last_enabled = enabled.then_some(time);
    }

    pub fn sample(&mut self, slot: u32, down: u32) -> (u32, Option<Event>) {
        let active = self
            .last_enabled
            .is_some_and(|t| t.elapsed() < TICK_TIMEOUT);
        let Some(buttons) = self.pads.get_mut(slot as usize) else {
            return (0, None);
        };
        let event = buttons.sample(down, active);
        (buttons.consumed, event)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_requires_left_first_and_fires_once_per_tap() {
        let mut buttons = Buttons::default();
        let chord = PAD_DPAD_LEFT | PAD_X;
        assert!(buttons.sample(chord, true).is_none());
        assert_eq!(buttons.consumed, 0);
        buttons.sample(PAD_DPAD_LEFT, true);
        assert!(matches!(buttons.sample(chord, true), Some(Event::Previous)));
        assert!(buttons.sample(chord, true).is_none());
        assert_eq!(buttons.consumed, PAD_X);
        buttons.sample(PAD_DPAD_LEFT, true);
        assert_eq!(buttons.consumed, 0);
        assert!(matches!(
            buttons.sample(PAD_DPAD_LEFT | PAD_B, true),
            Some(Event::Next)
        ));
    }

    #[test]
    fn pads_are_independent_and_stale_ticks_disable_shortcuts() {
        let mut controls = Controls::default();
        controls.set_enabled(true, Instant::now());
        controls.sample(0, PAD_DPAD_LEFT);
        let chord = PAD_DPAD_LEFT | PAD_B;
        assert!(controls.sample(1, chord).1.is_none());
        assert!(controls.sample(8, chord).1.is_none());
        controls.set_enabled(true, Instant::now() - TICK_TIMEOUT);
        assert!(controls.sample(0, chord).1.is_none());
        assert_eq!(controls.sample(0, 0).0, 0);
    }
}
