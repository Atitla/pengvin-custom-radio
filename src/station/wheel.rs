// SPDX-License-Identifier: GPL-3.0-or-later
//! Widget traversal adapted from PengVIn mods/spotify-radio/src/wheel.rs.
//! Draw the custom tile and playback progress on the visible carousel.
use super::{HOOK_GATE, LIVE, Ordering, Services};
use crate::decode::Progress;
use pengvin_mod::{hooks::Regs, overlay::Overlay};
use std::{
    cell::RefCell,
    sync::{Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};
const SCREEN: u32 = 0x2c790e9c;
const TEXT: usize = 0x61a2c90;
const IMAGE: usize = 0x619dba0;
const LIST: usize = 0x631b060;
const NAMES: [u32; 3] = [0xf73ec61a, 0x9809dd82, 0x9cd9cb41];
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl Rect {
    fn read(s: &Services, widget: usize) -> Option<Self> {
        let mut bytes = [0; 16];
        s.bytes(widget + 0x118, &mut bytes)?;
        let f: [f32; 4] = std::array::from_fn(|i| {
            f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
        });
        f.iter()
            .all(|v| v.is_finite() && v.abs() < 100000.)
            .then_some(Self {
                x: f[2],
                y: f[3],
                w: f[0],
                h: f[1],
            })
    }
    fn normalized(self, root: Self) -> Option<Self> {
        (root.w > 0. && root.h > 0. && self.w > 0. && self.h > 0.).then_some(Self {
            x: self.x / root.w,
            y: self.y / root.h,
            w: self.w / root.w,
            h: self.h / root.h,
        })
    }
}
struct Registry {
    context: usize,
    slots: usize,
    count: usize,
    fields: [Option<usize>; 3],
    list: usize,
    images: Vec<usize>,
}
thread_local! { static REGISTRY:RefCell<Option<Registry>>=const {RefCell::new(None)}; }
fn widget(s: &Services, r: &Registry, index: usize, class: usize, name: u32) -> Option<usize> {
    if index >= r.count {
        return None;
    }
    let w = s.ptr(r.slots + index * 8)?;
    (s.ptr(w)? == s.base + class
        && s.u32(w + 0x80)? == SCREEN
        && s.u32(w + 0x130)? == index as u32
        && s.u32(w + 0x134)? == name)
        .then_some(w)
}
fn fields(s: &Services, context: usize, slots: usize, count: usize) -> Option<[Option<usize>; 3]> {
    // Ignore other screens before scanning. The active radio registry grows as
    // the vehicle carousel is created (over 2,200 entries on this title build).
    if s.u32(s.ptr(slots)? + 0x80)? != SCREEN {
        return None;
    }
    REGISTRY.with(|cache| {
        let mut cache = cache.try_borrow_mut().ok()?;
        if let Some(r) = cache.as_ref()
            && (r.context, r.slots, r.count) == (context, slots, count)
            && NAMES.iter().enumerate().all(|(i, n)| {
                r.fields[i].is_some_and(|index| widget(s, r, index, TEXT, *n).is_some())
            })
        {
            return Some(r.fields);
        }
        let mut r = Registry {
            context,
            slots,
            count,
            fields: [None; 3],
            list: 0,
            images: Vec::new(),
        };
        for i in 0..count {
            let Some(w) = s.ptr(slots + i * 8) else {
                continue;
            };
            if s.u32(w + 0x80) != Some(SCREEN) || s.u32(w + 0x130) != Some(i as u32) {
                continue;
            }
            let class = s.ptr(w)?;
            let name = s.u32(w + 0x134)?;
            if class == s.base + TEXT {
                if let Some(f) = NAMES.iter().position(|n| *n == name)
                    && r.fields[f].replace(i).is_some()
                {
                    return None;
                }
            } else if class == s.base + LIST && name == 0x01d5b133 {
                r.list = i;
            } else if class == s.base + IMAGE && name == 0xfdfa48e7 {
                r.images.push(i);
            }
        }
        r.fields[0]?;
        let fields = r.fields;
        *cache = Some(r);
        Some(fields)
    })
}
#[derive(Clone, Copy)]
struct Tile {
    rect: Rect,
    clip: Rect,
    at: Instant,
}
fn visible(s: &Services, mut w: usize, root: usize) -> bool {
    // The native UI forwards +0x155 to its render object's visibility setter
    // (0x591980 / 0x5915b0). Layout and app activation alone do not imply
    // visibility: the radio carousel remains allocated behind the weapon menu.
    for _ in 0..64 {
        if s.u8(w + 0x155) != Some(1) {
            return false;
        }
        if w == root {
            return true;
        }
        let Some(parent) = s.ptr(w + 0x70) else {
            return false;
        };
        w = parent;
    }
    false
}
// The 1.0.2.1 carousel has a 1224-unit viewport, 216-unit icons and
// 248-unit spacing. Work in cell offsets relative to the center of the wheel.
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

// Only consider icon bindings inside the actual scrolling viewport. Near
// station 0 the native list can have a second copy beyond the opposite edge.
fn sample(s: &Services, r: &Registry) -> Option<Sample> {
    let list = widget(s, r, r.list, LIST, 0x01d5b133)?;
    let root = r.context + 0x18;
    if s.u32(list + 0x1c4)? != 25 || !visible(s, list, root) {
        return None;
    }
    let viewport = s.ptr(list + 0x70)?;
    if s.ptr(viewport)? != s.base + 0x6311690 {
        return None;
    }
    let clip = Rect::read(s, viewport)?;
    let scroll = Rect::read(s, list)?;
    let root_rect = Rect::read(s, root)?;
    let now = Instant::now();
    let mut empty = None;
    let mut occupied = 0u8;
    let mut reference = None;
    let mut bound_count = 0;
    for &index in &r.images {
        let w = widget(s, r, index, IMAGE, 0xfdfa48e7)?;
        let Some(content) = s.ptr(w + 0x70) else {
            continue;
        };
        let Some(cell) = s.ptr(content + 0x70) else {
            continue;
        };
        if s.ptr(cell + 0x70) != Some(list) {
            continue;
        }
        let mut rect = Rect::read(s, content)?;
        if rect.w <= 0. || rect.h <= 0. {
            continue;
        }
        rect.x += scroll.x - clip.x;
        rect.y += scroll.y - clip.y;
        let t = Tile {
            rect: rect.normalized(root_rect)?,
            clip: clip.normalized(root_rect)?,
            at: now,
        };
        if !t.intersects() {
            continue;
        }
        let bound = s.u64(w + 0x178)? != 0;
        if !visible(s, w, root) {
            continue;
        }
        let offset = t.offset();
        let slot = offset.round();
        if bound {
            bound_count += 1;
            // Record the stock slots only when aligned. During scrolling
            // there can be a partially clipped sixth image.
            if (slot - offset).abs() < 0.025 && slot.abs() <= 2. {
                occupied |= 1 << (slot as i32 + 2);
                reference = Some(t);
            }
        } else if empty.replace(t).is_some() {
            return Some(Sample::Rebinding);
        }
    }
    if occupied == 0b11111 {
        return Some(Sample::Hidden);
    }
    if let Some(t) = empty {
        return Some(Sample::Found(t));
    }
    // At the seam the title may omit the custom sprite entirely. Reconstruct
    // only a missing *outer* cell, with four aligned, visible neighbors.
    if bound_count == 4
        && let Some(t) = reference
    {
        let outer = match occupied {
            0b11110 => Some(-2.),
            0b01111 => Some(2.),
            _ => None,
        };
        if let Some(offset) = outer {
            EDGE_REBUILT.store(true, Ordering::Release);
            return Some(Sample::Found(t.at_offset(offset)));
        }
    }
    Some(Sample::Rebinding)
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
        self.destination = self
            .destination
            .filter(|t| now.saturating_duration_since(t.at) < HANDOFF);
        match sample {
            Sample::Hidden => *self = Self::default(),
            Sample::Rebinding => self.last = self.destination,
            Sample::Found(t) => {
                if let Some(prev) = self.last
                    && prev.clip == t.clip
                    && prev.rect.w == t.rect.w
                    && now.saturating_duration_since(prev.at) < HANDOFF
                {
                    let delta = t.offset() - prev.offset();
                    if delta.abs() > 0.65
                        && let Some(target) = self.destination
                        && (t.offset() - target.offset()).abs() > 0.5
                    {
                        self.last = Some(target);
                        return;
                    }
                    if delta.abs() > 0.005 && delta.abs() <= 0.65 {
                        let next = if delta > 0. {
                            (t.offset() - 0.02).ceil()
                        } else {
                            (t.offset() + 0.02).floor()
                        };
                        self.destination = Some(t.at_offset(next));
                    } else if delta.abs() <= 0.005
                        && let Some(target) = self.destination.as_mut()
                    {
                        // The same real position may last several presents.
                        // Count the grace interval from the last valid layout.
                        target.at = t.at;
                    }
                } else {
                    self.destination = None;
                }
                self.last = Some(t);
            }
        }
    }
}

static EDGE_REBUILT: AtomicBool = AtomicBool::new(false);
static COVER_DRAWN: AtomicBool = AtomicBool::new(false);
static LOGO_DRAWN: AtomicBool = AtomicBool::new(false);
pub fn report(host: pengvin_mod::Host) {
    if EDGE_REBUILT.load(Ordering::Acquire) {
        static REPORTED: std::sync::Once = std::sync::Once::new();
        REPORTED.call_once(|| {
            host.log(
                pengvin_mod::LogLevel::Info,
                "Located outer Custom Radio tile using four visible neighbors",
            )
        });
    }
    if COVER_DRAWN.load(Ordering::Acquire) {
        static REPORTED: std::sync::Once = std::sync::Once::new();
        REPORTED.call_once(|| {
            host.log(
                pengvin_mod::LogLevel::Info,
                "Drew embedded cover on Custom Radio tile",
            )
        });
    }
    if LOGO_DRAWN.load(Ordering::Acquire) {
        static REPORTED: std::sync::Once = std::sync::Once::new();
        REPORTED.call_once(|| {
            host.log(
                pengvin_mod::LogLevel::Info,
                "Drew MOD logo on Custom Radio tile",
            )
        });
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
thread_local! {static CONTEXTS:RefCell<Vec<usize>>=const{RefCell::new(Vec::new())};}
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
        let s = live.as_ref()?;
        let count = s.u32(context + 0x12e4)? as usize;
        if !(1..=4096).contains(&count) {
            return None;
        }
        let slots = s.ptr(context + 0x12e8)?;
        fields(s, context, slots, count)?;
        let found = REGISTRY.with(|cache| sample(s, cache.try_borrow().ok()?.as_ref()?));
        let mut tracking = TRACKING.lock().ok()?;
        if OPEN.load(Ordering::Acquire) {
            tracking.update(found.unwrap_or(Sample::Hidden), Instant::now());
        }
        Some(())
    });
}

const KEY: u64 = 0x4d4f4446434f5652;
#[derive(Default)]
struct Art {
    pending: Option<Vec<u8>>,
    uploaded: bool,
}
static ART: Mutex<Art> = Mutex::new(Art {
    pending: None,
    uploaded: false,
});

pub fn publish(bytes: Vec<u8>) {
    if let Ok(mut art) = ART.lock() {
        art.pending = Some(bytes)
    }
}

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

pub fn set_progress(progress: Option<Progress>) {
    if let Ok(mut current) = PROGRESS.lock() {
        *current = progress;
    }
}

pub fn draw(o: &Overlay) {
    if HOOK_GATE.load(Ordering::Acquire) == 0 || !OPEN.load(Ordering::Acquire) {
        return;
    }
    let Some(t) = TRACKING.lock().ok().and_then(|t| t.last) else {
        return;
    };
    if !t.intersects() || t.at.elapsed() > Duration::from_millis(200) {
        return;
    }
    let (r, c) = (t.rect, t.clip);
    if t.offset().abs() < 0.025 {
        let current = PROGRESS.lock().ok().and_then(|p| *p);
        if let Some(progress) = current {
            playback_bar(o, c, progress);
        }
    }
    let Ok(mut art) = ART.try_lock() else { return };
    if let Some(bytes) = art.pending.take() {
        if art.uploaded {
            o.image_release_memory(KEY);
        }
        art.uploaded = !bytes.is_empty() && o.image_load_memory(KEY, &bytes).is_some();
    }
    let (x, y, w, h) = (r.x * o.width, r.y * o.height, r.w * o.width, r.h * o.height);
    o.push_clip(c.x * o.width, c.y * o.height, c.w * o.width, c.h * o.height);
    if !art.uploaded || !o.image_draw_memory(KEY, x, y, w, h, [1.; 4], false) {
        logo(o, x, y, w, h);
        LOGO_DRAWN.store(true, Ordering::Release);
    } else {
        COVER_DRAWN.store(true, Ordering::Release);
    }
    o.pop_clip();
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn time_label(progress: Progress) -> String {
    let elapsed = clock(progress.elapsed as u64);
    let total = progress
        .duration
        .map_or_else(|| "--:--".to_owned(), |d| clock(d.round() as u64));
    format!("{elapsed} / {total}")
}

#[test]
fn time_without_duration() {
    assert_eq!(
        time_label(Progress {
            elapsed: 125.7,
            duration: None
        }),
        "2:05 / --:--"
    );
}

fn playback_bar(o: &Overlay, clip: Rect, progress: Progress) {
    let label = time_label(progress);
    let scale = clip.w * o.width / 612.;
    let (text_w, text_h) = o.measure(&label, scale);
    let width = 300. * scale;
    let height = text_h + 10. * scale;
    let x = (clip.x + clip.w * 0.5) * o.width - width * 0.5;
    // Leave room for the native radio controls below the carousel.
    let y = (clip.y + clip.h) * o.height + 58. * scale;
    let pad = 12. * scale;
    let track = width - 3. * pad - text_w;
    if track <= 0. || y + height > o.height {
        return;
    }
    let bar_y = y + height * 0.5 - 2. * scale;
    o.rect(x, y, width, height, [0.04, 0.03, 0.09, 0.82], height * 0.5);
    o.rect(
        x + pad,
        bar_y,
        track,
        4. * scale,
        [1., 1., 1., 0.32],
        2. * scale,
    );
    if let Some(duration) = progress.duration {
        let fill = (progress.elapsed / duration).min(1.) as f32 * track;
        if fill > 0. {
            o.rect(
                x + pad,
                bar_y,
                fill,
                4. * scale,
                [1., 0.78, 0.29, 1.],
                2. * scale,
            );
        }
    }
    o.text(x + width - pad, y + 5. * scale, &label, scale, [1.; 4], 2);
}

// Original pixel lettering and sunset stripes, scalable even without textures.
fn logo(o: &Overlay, x: f32, y: f32, w: f32, h: f32) {
    let ink = [0.06, 0.04, 0.16, 1.];
    let gold = [1., 0.78, 0.29, 1.];
    let pink = [1., 0.17, 0.5, 1.];
    o.rect(x, y, w, h, ink, w * 0.12);
    let unit = w / 21.;
    for (i, len) in [7., 13., 17., 17., 13., 7.].into_iter().enumerate() {
        let top = [2., 3.5, 5., 15., 16.5, 18.][i];
        o.rect(
            x + (21. - len) * unit * 0.5,
            y + h * top / 21.,
            len * unit,
            h / 22.,
            if i < 3 { gold } else { pink },
            unit / 2.,
        );
    }
    let letters = [
        [17, 27, 31, 21, 17, 17, 17], // M
        [14, 17, 17, 17, 17, 17, 14], // O
        [30, 17, 17, 17, 17, 17, 30], // D
    ];
    for (letter, rows) in letters.iter().enumerate() {
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (16 >> col) != 0 {
                    o.rect(
                        x + (2 + letter * 6 + col) as f32 * unit,
                        y + (7 + row) as f32 * h / 21.,
                        unit + 0.25,
                        h / 21. + 0.25,
                        [1., 0.98, 0.91, 1.],
                        0.,
                    );
                }
            }
        }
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
