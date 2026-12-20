//! PengVIn settings, track actions and ordered controller shortcuts.
use std::sync::Mutex;
use std::time::Instant;

use pengvin_mod::Host;
use pengvin_mod::actions::{ActionId, KeyChord, PadChord};
use pengvin_mod::config::ConfigId;
use pengvin_mod::input::{MOD_CTRL, PAD_B, PAD_DPAD_LEFT, PAD_X, Pad, VK_LEFT, VK_RIGHT};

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
        let config = host.config();
        let toggle = |key, label, description| {
            config
                .register_bool(key, label, description, true, None, 0)
                .ok_or_else(|| format!("Could not register {key}"))
        };
        let enabled = toggle(
            "enabled",
            "Play local music",
            "Play when tuned to Custom Radio.",
        )?;
        let volume = config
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
        let notifications = toggle(
            "gameplay_notifications",
            "Gameplay notifications",
            "Show song and empty-folder notifications. Settings confirmations always appear.",
        )?;
        let shortcuts = toggle(
            "dpad_shortcuts",
            "D-pad Left shortcuts",
            concat!(
                "Hold D-pad Left and tap X for previous or B for next. ",
                "Hold RT to fast-forward or LT to rewind (2–10×)."
            ),
        )?;

        // The SDK pins Radio before calling register, so the callbacks can
        // borrow its sender until shutdown.
        let user = std::ptr::from_ref(radio) as usize;
        let hotkey = |name, label, key, callback| -> Result<Hotkey, String> {
            let id = host
                .actions()
                .action(name, label)
                .default_key(KeyChord::new(key, MOD_CTRL))
                .on_trigger(callback, user)
                .ok_or_else(|| format!("Could not register {name}"))?;
            Ok(Hotkey {
                id,
                label,
                binding: host.actions_ext().get_binding(id),
            })
        };
        Ok(Self {
            enabled,
            volume,
            notifications,
            shortcuts,
            hotkeys: Mutex::new([
                hotkey("next_track", "Next song", VK_RIGHT, next_song)?,
                hotkey("previous_track", "Previous song", VK_LEFT, previous_song)?,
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
    pads: [PadState; 8], // PengVIn MAX_PAD_SLOTS
}

#[derive(Default)]
struct PadState {
    previous_buttons: u32,
    consumed: u32,
    left: Trigger,
    right: Trigger,
    speed: Option<(Instant, f64)>,
}

#[derive(Default)]
struct Trigger {
    down: bool,
    captured: bool,
}

impl Trigger {
    fn sample(&mut self, pressure: &mut f32, armed: bool) -> Option<f64> {
        const DEAD_ZONE: f32 = 0.05;
        let pressed = *pressure >= DEAD_ZONE;
        // Don't steal throttle or brake if it was already down when Left was pressed.
        self.captured = armed && pressed && (!self.down || self.captured);
        self.down = pressed;
        if !self.captured {
            return None;
        }
        let depth = (pressure.min(1.0) - DEAD_ZONE) / (1.0 - DEAD_ZONE);
        *pressure = 0.0;
        Some(2.0 + 8.0 * f64::from(depth))
    }
}

impl PadState {
    // PengVIn sorts PadChord buttons face-first. Require Left on the prior sample instead.
    fn sample(&mut self, pad: &mut Pad, active: bool) -> Option<Event> {
        let down = pad.buttons;
        let previous = std::mem::replace(&mut self.previous_buttons, down);
        let armed = active && down & previous & PAD_DPAD_LEFT != 0;
        let left = self.left.sample(&mut pad.left_trigger, armed);
        let right = self.right.sample(&mut pad.right_trigger, armed);
        self.speed = match (left, right) {
            (Some(rate), None) => Some((Instant::now(), -rate)),
            (None, Some(rate)) => Some((Instant::now(), rate)),
            _ => None,
        };

        self.consumed &= down;
        if !armed {
            return None;
        }
        let pressed = down & !previous & (PAD_X | PAD_B);
        self.consumed |= pressed;
        match pressed {
            PAD_X => Some(Event::Previous),
            PAD_B => Some(Event::Next),
            _ => None,
        }
    }
}

impl Controls {
    pub fn tick(&mut self, enabled: bool, time: Instant) -> f64 {
        self.last_enabled = enabled.then_some(time);
        let mut speed = None;
        for pad in &mut self.pads {
            if !enabled
                || pad
                    .speed
                    .is_some_and(|(t, _)| time.duration_since(t) >= TICK_TIMEOUT)
            {
                pad.speed = None;
                pad.left.captured = false;
                pad.right.captured = false;
            }
            speed = speed.or(pad.speed);
        }
        speed.map_or(1.0, |(_, rate)| rate)
    }

    pub fn sample(&mut self, slot: u32, pad: &mut Pad) -> (u32, Option<Event>) {
        let active = self
            .last_enabled
            .is_some_and(|t| t.elapsed() < TICK_TIMEOUT);
        let Some(state) = self.pads.get_mut(slot as usize) else {
            return (0, None);
        };
        let event = state.sample(pad, active);
        (state.consumed, event)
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

    fn pad_with(buttons: u32) -> Pad {
        Pad {
            buttons,
            ..Pad::default()
        }
    }

    #[test]
    fn shortcut_requires_left_first_and_fires_once_per_tap() {
        let mut state = PadState::default();
        let mut chord = pad_with(PAD_DPAD_LEFT | PAD_X);
        let mut left = pad_with(PAD_DPAD_LEFT);
        assert!(state.sample(&mut chord, true).is_none());
        assert_eq!(state.consumed, 0);
        state.sample(&mut left, true);
        assert!(matches!(
            state.sample(&mut chord, true),
            Some(Event::Previous)
        ));
        assert!(state.sample(&mut chord, true).is_none());
        assert_eq!(state.consumed, PAD_X);
        state.sample(&mut left, true);
        assert_eq!(state.consumed, 0);
        chord.buttons = PAD_DPAD_LEFT | PAD_B;
        assert!(matches!(state.sample(&mut chord, true), Some(Event::Next)));
    }

    #[test]
    fn pads_are_independent_and_stale_ticks_disable_shortcuts() {
        let mut controls = Controls::default();
        controls.tick(true, Instant::now());
        let mut pad = pad_with(PAD_DPAD_LEFT);
        controls.sample(0, &mut pad);
        pad.buttons |= PAD_B;
        assert!(controls.sample(1, &mut pad).1.is_none());
        assert!(controls.sample(8, &mut pad).1.is_none());
        controls.tick(true, Instant::now() - TICK_TIMEOUT);
        assert!(controls.sample(0, &mut pad).1.is_none());
        assert_eq!(controls.sample(0, &mut Pad::default()).0, 0);
    }

    fn pull(controls: &mut Controls, buttons: u32, lt: f32, rt: f32) -> (f64, f32, f32) {
        let mut pad = Pad {
            buttons,
            left_trigger: lt,
            right_trigger: rt,
            ..Pad::default()
        };
        controls.sample(0, &mut pad);
        let speed = controls.tick(true, Instant::now());
        (speed, pad.left_trigger, pad.right_trigger)
    }

    #[test]
    fn trigger_pressure_controls_direction_and_release() {
        let mut controls = Controls::default();
        let left = PAD_DPAD_LEFT;
        pull(&mut controls, left, 0., 0.);
        assert_eq!(pull(&mut controls, left, 0., 0.02), (1., 0., 0.02));
        assert_eq!(pull(&mut controls, left, 0., 0.05), (2., 0., 0.));
        assert!((pull(&mut controls, left, 0., 0.525).0 - 6.).abs() < 0.001);
        assert_eq!(pull(&mut controls, left, 0., 1.), (10., 0., 0.));
        assert_eq!(pull(&mut controls, left, 1., 1.), (1., 0., 0.));
        assert_eq!(pull(&mut controls, left, 1., 0.), (-10., 0., 0.));
        assert_eq!(pull(&mut controls, left, 0.05, 0.), (-2., 0., 0.));
        assert_eq!(pull(&mut controls, left, 0., 0.), (1., 0., 0.));
        assert_eq!(pull(&mut controls, left, 0., 1.).0, 10.);
        assert_eq!(pull(&mut controls, 0, 0., 1.), (1., 0., 1.));
    }

    #[test]
    fn driving_inputs_pass_through_and_stale_or_disabled_shortcuts_reset_speed() {
        let mut controls = Controls::default();
        let left = PAD_DPAD_LEFT;
        pull(&mut controls, 0, 0., 1.);
        for _ in 0..2 {
            assert_eq!(pull(&mut controls, left, 0., 1.), (1., 0., 1.));
        }
        pull(&mut controls, left, 0., 0.);
        assert_eq!(pull(&mut controls, left, 0., 1.).0, 10.);
        assert_eq!(controls.tick(true, Instant::now() + TICK_TIMEOUT), 1.);
        pull(&mut controls, left, 0., 0.);
        assert_eq!(pull(&mut controls, left, 1., 0.).0, -10.);
        assert_eq!(controls.tick(false, Instant::now()), 1.);
        assert_eq!(pull(&mut controls, left, 1., 0.), (1., 1., 0.));
    }
}
