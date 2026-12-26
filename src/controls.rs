//! PengVIn settings, track actions and ordered controller shortcuts.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pengvin_mod::Host;
use pengvin_mod::actions::{ActionId, KeyChord, PadChord};
use pengvin_mod::config::{Config, ConfigId};
use pengvin_mod::input::{
    MOD_CTRL, PAD_B, PAD_DPAD_DOWN, PAD_DPAD_LEFT, PAD_DPAD_UP, PAD_MENU, PAD_X, Pad, VK_LEFT,
    VK_RIGHT,
};

use crate::{
    Radio,
    player::{Event, TICK_TIMEOUT},
};

const VOLUME_STEP: i64 = 5;

pub struct Settings {
    pub enabled: ConfigId,
    pub volume: ConfigId,
    pub shuffle: ConfigId,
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
                VOLUME_STEP,
                None,
                0,
            )
            .ok_or("Could not register volume")?;
        let shuffle = config
            .register_bool(
                "shuffle",
                "Shuffle",
                "Play songs in random order without interrupting the current song.",
                false,
                None,
                0,
            )
            .ok_or("Could not register shuffle")?;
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
                "Hold RT to fast-forward or LT to rewind (2–10×). ",
                "On the radio wheel, use Up/Down for volume or Menu for shuffle."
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
            shuffle,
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

// The host persists settings synchronously. Coalesce input here and write
// from the script tick after releasing the controller lock.
#[derive(Default)]
pub struct Adjustments {
    volume_steps: i64,
    toggle_shuffle: bool,
}

impl Adjustments {
    pub fn apply(self, config: Config, settings: &Settings) {
        if self.volume_steps != 0 {
            let volume = config.get_int(settings.volume);
            let target = (volume + self.volume_steps * VOLUME_STEP).clamp(0, 100);
            if volume != target {
                config.set_int(settings.volume, target);
            }
        }
        if self.toggle_shuffle {
            config.set_bool(settings.shuffle, !config.get_bool(settings.shuffle));
        }
    }
}

#[derive(Default)]
pub struct Controls {
    last_enabled: Option<Instant>,
    wheel_open: Option<Instant>,
    pending: Adjustments,
    pads: [PadState; 8], // PengVIn MAX_PAD_SLOTS
}

#[derive(Default)]
struct PadState {
    previous_buttons: u32,
    consumed: u32,
    repeat: Option<(u32, Instant)>,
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
    fn wheel(&mut self, down: u32, pressed: u32, now: Instant, pending: &mut Adjustments) {
        if pressed & PAD_MENU != 0 {
            self.consumed |= PAD_MENU;
            pending.toggle_shuffle ^= true;
        }

        let direction = down & (PAD_DPAD_UP | PAD_DPAD_DOWN);
        self.consumed |= direction & pressed;
        let step = match direction {
            PAD_DPAD_UP => 1,
            PAD_DPAD_DOWN => -1,
            _ => {
                self.repeat = None;
                return;
            }
        };
        let delay = if pressed & direction != 0 {
            Duration::from_millis(400)
        } else if self
            .repeat
            .is_some_and(|(key, due)| key == direction && now >= due)
        {
            Duration::from_millis(120)
        } else {
            return;
        };
        pending.volume_steps += step;
        self.repeat = Some((direction, now + delay));
    }

    // PengVIn sorts PadChord buttons face-first. Require Left on the prior sample instead.
    fn sample(
        &mut self,
        pad: &mut Pad,
        transport: bool,
        wheel: bool,
        now: Instant,
        pending: &mut Adjustments,
    ) -> Option<Event> {
        let down = pad.buttons;
        let previous = std::mem::replace(&mut self.previous_buttons, down);
        let held = down & previous & PAD_DPAD_LEFT != 0;
        let pressed = down & !previous;
        // Continue masking a captured button until release, even if Left
        // is released first. Otherwise Menu would open the pause screen.
        self.consumed &= down;
        if held && wheel {
            self.wheel(down, pressed, now, pending);
        } else {
            self.repeat = None;
        }
        let armed = held && transport;
        let left = self.left.sample(&mut pad.left_trigger, armed);
        let right = self.right.sample(&mut pad.right_trigger, armed);
        self.speed = match (left, right) {
            (Some(rate), None) => Some((now, -rate)),
            (None, Some(rate)) => Some((now, rate)),
            _ => None,
        };

        if !armed {
            return None;
        }
        let pressed = pressed & (PAD_X | PAD_B);
        self.consumed |= pressed;
        match pressed {
            PAD_X => Some(Event::Previous),
            PAD_B => Some(Event::Next),
            _ => None,
        }
    }
}

impl Controls {
    pub fn tick(&mut self, enabled: bool, wheel_open: bool, time: Instant) -> (f64, Adjustments) {
        let reset_wheel = !wheel_open
            || self
                .wheel_open
                .is_none_or(|t| time.duration_since(t) >= TICK_TIMEOUT);
        let mut pending = std::mem::take(&mut self.pending);
        if reset_wheel {
            pending = Adjustments::default();
        }
        self.wheel_open = wheel_open.then_some(time);
        self.last_enabled = enabled.then_some(time);
        let mut speed = None;
        for pad in &mut self.pads {
            if reset_wheel {
                pad.repeat = None;
            }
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
        (speed.map_or(1.0, |(_, rate)| rate), pending)
    }

    pub fn sample(&mut self, slot: u32, pad: &mut Pad) -> (u32, Option<Event>) {
        let active = self
            .last_enabled
            .is_some_and(|t| t.elapsed() < TICK_TIMEOUT);
        let Some(state) = self.pads.get_mut(slot as usize) else {
            return (0, None);
        };
        let wheel = pad.buttons & PAD_DPAD_LEFT != 0
            && self.wheel_open.is_some_and(|t| t.elapsed() < TICK_TIMEOUT)
            && crate::station::wheel::centered();
        let event = state.sample(pad, active, wheel, Instant::now(), &mut self.pending);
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
        let sample = |state: &mut PadState, pad: &mut Pad| {
            state.sample(
                pad,
                true,
                false,
                Instant::now(),
                &mut Adjustments::default(),
            )
        };
        let mut chord = pad_with(PAD_DPAD_LEFT | PAD_X);
        let mut left = pad_with(PAD_DPAD_LEFT);
        assert!(sample(&mut state, &mut chord).is_none());
        assert_eq!(state.consumed, 0);
        sample(&mut state, &mut left);
        assert!(matches!(
            sample(&mut state, &mut chord),
            Some(Event::Previous)
        ));
        assert!(sample(&mut state, &mut chord).is_none());
        assert_eq!(state.consumed, PAD_X);
        sample(&mut state, &mut left);
        assert_eq!(state.consumed, 0);
        chord.buttons = PAD_DPAD_LEFT | PAD_B;
        assert!(matches!(sample(&mut state, &mut chord), Some(Event::Next)));
    }

    #[test]
    fn volume_repeats_only_after_delay_and_menu_needs_a_new_press() {
        let mut pad = PadState::default();
        let start = Instant::now();
        let mut sample = |buttons, ms| {
            let mut changes = Adjustments::default();
            pad.sample(
                &mut pad_with(buttons),
                false,
                true,
                start + Duration::from_millis(ms),
                &mut changes,
            );
            (pad.consumed, changes.volume_steps, changes.toggle_shuffle)
        };
        let left = PAD_DPAD_LEFT;
        let chord = left | PAD_DPAD_UP | PAD_MENU;
        let mask = PAD_DPAD_UP | PAD_MENU;
        assert_eq!(sample(chord, 0), (0, 0, false));
        assert_eq!(sample(left, 1), (0, 0, false));
        assert_eq!(sample(chord, 2), (mask, 1, true));
        assert_eq!(sample(chord, 401), (mask, 0, false));
        assert_eq!(sample(chord, 402), (mask, 1, false));
        assert_eq!(sample(chord, 521), (mask, 0, false));
        assert_eq!(sample(chord, 522), (mask, 1, false));
        assert_eq!(sample(mask, 530), (mask, 0, false));
        assert_eq!(sample(chord, 1000), (mask, 0, false));
        assert_eq!(
            sample(left | PAD_DPAD_DOWN, 1010),
            (PAD_DPAD_DOWN, -1, false)
        );
        assert_eq!(sample(0, 1020), (0, 0, false));
    }

    #[test]
    fn pads_are_independent_and_stale_ticks_disable_shortcuts() {
        let mut controls = Controls::default();
        controls.tick(true, false, Instant::now());
        let mut pad = pad_with(PAD_DPAD_LEFT);
        controls.sample(0, &mut pad);
        pad.buttons |= PAD_B;
        assert!(controls.sample(1, &mut pad).1.is_none());
        assert!(controls.sample(8, &mut pad).1.is_none());
        controls.tick(true, false, Instant::now() - TICK_TIMEOUT);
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
        let (speed, _) = controls.tick(true, false, Instant::now());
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
        assert_eq!(
            controls.tick(true, false, Instant::now() + TICK_TIMEOUT).0,
            1.
        );
        pull(&mut controls, left, 0., 0.);
        assert_eq!(pull(&mut controls, left, 1., 0.).0, -10.);
        assert_eq!(controls.tick(false, false, Instant::now()).0, 1.);
        assert_eq!(pull(&mut controls, left, 1., 0.), (1., 1., 0.));
    }
}
