// SPDX-License-Identifier: GPL-3.0-or-later
//! Track the custom tile across scrolls and hand its last visible position to the overlay.
mod layout;
mod render;

use std::cell::RefCell;
use std::sync::{
    Mutex, Once,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use pengvin_mod::{Host, LogLevel, hooks::Regs, overlay::Overlay};

use super::{HOOK_GATE, LIVE};
pub(super) use layout::set_visible_stations;
pub use render::{Hints, publish, set_progress};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy)]
struct Tile {
    rect: Rect,
    clip: Rect,
    at: Instant,
}

// The 1.0.2.1 carousel has a 1224-unit viewport, 216-unit icons and
// 248-unit spacing. Work in cell offsets relative to the center of the wheel.
const SLOT_TOLERANCE: f32 = 0.025;
const SPACING: f32 = 248. / 216.;

impl Tile {
    fn offset(self) -> f32 {
        (self.rect.x + (self.rect.w - self.clip.w) * 0.5 - self.clip.x) / (self.rect.w * SPACING)
    }

    fn at_offset(mut self, offset: f32) -> Self {
        self.rect.x =
            self.clip.x + (self.clip.w - self.rect.w) * 0.5 + offset * self.rect.w * SPACING;
        self
    }

    fn intersects(self) -> bool {
        let (r, c) = (self.rect, self.clip);
        r.x + r.w > c.x && r.x < c.x + c.w && r.y + r.h > c.y && r.y < c.y + c.h
    }
}

enum Sample {
    Found(Tile),
    Rebinding,
    Hidden,
}

// A scroll can finish one layout pass before the title rebinds its image
// widgets. During that handoff, the raw icon briefly jumps one extra cell.
// Keep the intended destination for at most a few frames. Never extend the
// deadline on a missing sample or keep drawing behind another menu.
const HANDOFF: Duration = Duration::from_millis(85);
#[derive(Default)]
struct Tracking {
    last: Option<Tile>,
    destination: Option<Tile>,
}

impl Tracking {
    fn update(&mut self, sample: Sample, now: Instant) {
        let recent = |tile: &Tile| now.saturating_duration_since(tile.at) < HANDOFF;
        self.destination = self.destination.filter(recent);
        self.last = match sample {
            Sample::Hidden => {
                self.destination = None;
                None
            }
            Sample::Rebinding => self.destination,
            Sample::Found(tile) => Some(self.track_scroll(tile, self.last.filter(recent))),
        };
    }

    fn track_scroll(&mut self, tile: Tile, previous: Option<Tile>) -> Tile {
        let Some(previous) = previous.filter(|p| p.clip == tile.clip && p.rect.w == tile.rect.w)
        else {
            self.destination = None;
            return tile;
        };
        let offset = tile.offset();
        let delta = offset - previous.offset();
        if delta.abs() > 0.65 {
            // A one-cell jump during rebinding can overshoot the intended slot.
            if let Some(target) = self.destination
                && (offset - target.offset()).abs() > 0.5
            {
                return target;
            }
        } else if delta.abs() > 0.005 {
            let next_slot = if delta > 0. {
                (offset - 0.02).ceil()
            } else {
                (offset + 0.02).floor()
            };
            self.destination = Some(tile.at_offset(next_slot));
        } else if let Some(target) = &mut self.destination {
            // Repeated layouts at the same position refresh the grace interval.
            target.at = tile.at;
        }
        tile
    }
}

static EDGE_REBUILT: AtomicBool = AtomicBool::new(false);
static COVER_DRAWN: AtomicBool = AtomicBool::new(false);
static LOGO_DRAWN: AtomicBool = AtomicBool::new(false);

// Report each observation once from the script thread, outside the draw callbacks.
pub fn report(host: Host) {
    static EDGE: Once = Once::new();
    static COVER: Once = Once::new();
    static LOGO: Once = Once::new();

    for (observed, reported, message) in [
        (
            &EDGE_REBUILT,
            &EDGE,
            "Located outer Custom Radio tile using four visible neighbors",
        ),
        (
            &COVER_DRAWN,
            &COVER,
            "Drew embedded cover on Custom Radio tile",
        ),
        (&LOGO_DRAWN, &LOGO, "Drew MOD logo on Custom Radio tile"),
    ] {
        if observed.load(Ordering::Acquire) {
            reported.call_once(|| host.log(LogLevel::Info, message));
        }
    }
}

static OPEN: AtomicBool = AtomicBool::new(false);
static TRACKING: Mutex<Tracking> = Mutex::new(Tracking {
    last: None,
    destination: None,
});

pub fn set_open(open: bool) {
    if OPEN.swap(open, Ordering::AcqRel)
        && !open
        && let Ok(mut state) = TRACKING.lock()
    {
        *state = Tracking::default();
    }
}

// Save the argument across the original call. Win64 does not preserve RCX.
// A stack pairs nested layout calls without mixing unrelated UI contexts.
thread_local! {
    static CONTEXTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

pub(super) unsafe extern "C" fn before_layout(_: usize, regs: *mut Regs) {
    let _ = std::panic::catch_unwind(|| {
        let context = unsafe { (*regs).rcx as usize };
        CONTEXTS.with(|stack| stack.borrow_mut().push(context));
    });
}

pub(super) unsafe extern "C" fn after_layout(_: usize, _: *mut Regs) {
    let _ = std::panic::catch_unwind(|| {
        let context = CONTEXTS.with(|stack| stack.borrow_mut().pop())?;
        if !OPEN.load(Ordering::Acquire) {
            return None;
        }
        let live = LIVE.try_read().ok()?;
        let game = live.as_ref()?;
        let found = layout::measure(game, context)?;
        let mut tracking = TRACKING.lock().ok()?;
        if OPEN.load(Ordering::Acquire) {
            tracking.update(found, Instant::now());
        }
        Some(())
    });
}

fn visible_tile() -> Option<Tile> {
    if HOOK_GATE.load(Ordering::Acquire) == 0 || !OPEN.load(Ordering::Acquire) {
        return None;
    }
    let tile = TRACKING.lock().ok()?.last?;
    (tile.intersects() && tile.at.elapsed() <= Duration::from_millis(200)).then_some(tile)
}

pub fn centered() -> bool {
    visible_tile().is_some_and(|tile| tile.offset().abs() < SLOT_TOLERANCE)
}

pub fn draw(overlay: &Overlay, powered: bool, hints: impl FnOnce() -> Option<Hints>) {
    if let Some(tile) = visible_tile() {
        render::draw(overlay, tile, powered, hints);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tile(at: Instant, offset: f32) -> Tile {
        Tile {
            rect: Rect {
                x: 0.,
                y: 8.,
                w: 216.,
                h: 216.,
            },
            clip: Rect {
                x: 0.,
                y: 0.,
                w: 1224.,
                h: 232.,
            },
            at,
        }
        .at_offset(offset)
    }

    #[test]
    fn replay_scroll_in_both_directions() {
        // Centers from a half-size 840px crop of the 60 Hz recording.
        // Zero means no art was drawn. The last measurement is the settled cell.
        for (start, jump, centers, settled) in [
            (194, 3, &[127, 154, 184, 292, 292, 0, 210][..], 0.),
            (299, 4, &[292, 273, 260, 244, 127, 0, 0, 0, 210][..], 0.),
            (325, 4, &[210, 184, 164, 152, 44, 0, 127][..], -1.),
            (
                1022,
                6,
                &[210, 197, 197, 173, 154, 154, 44, 0, 0, 127][..],
                -1.,
            ),
            (1197, 5, &[127, 141, 141, 158, 173, 292, 0, 0, 210][..], 0.),
            (
                1348,
                5,
                &[210, 225, 250, 250, 250, 375, 0, 0, 0, 292][..],
                1.,
            ),
            (1461, 5, &[292, 266, 266, 253, 238, 127, 0, 0, 210][..], 0.),
        ] {
            let mut state = Tracking::default();
            let origin = Instant::now();
            for (i, &center) in centers.iter().enumerate() {
                let at = origin + Duration::from_secs_f64(i as f64 / 60.);
                let sample = if center == 0 {
                    Sample::Rebinding
                } else {
                    Sample::Found(tile(at, (center as f32 - 210.) / (248. / 3.)))
                };
                state.update(sample, at);
                let actual = state
                    .last
                    .unwrap_or_else(|| panic!("unexpected blank at {start} sample {i}"))
                    .offset();
                if i >= jump {
                    assert!(
                        (actual - settled).abs() < 0.03,
                        "transition at frame {start}, sample {i} offset {actual}"
                    );
                }
            }
        }
    }

    #[test]
    fn missing_binding_expires_and_menu_close_clears_immediately() {
        let mut state = Tracking::default();
        let now = Instant::now();
        for offset in [1., 1.4, 1.8] {
            state.update(Sample::Found(tile(now, offset)), now);
        }
        state.update(Sample::Rebinding, now + Duration::from_millis(40));
        assert_eq!(state.last.unwrap().offset(), 2.);
        state.update(Sample::Rebinding, now + HANDOFF);
        assert!(state.last.is_none());
        for offset in [-1., -1.3, -1.7] {
            state.update(Sample::Found(tile(now, offset)), now);
        }
        state.update(Sample::Hidden, now);
        state.update(Sample::Rebinding, now);
        assert!(state.last.is_none());
    }
}
