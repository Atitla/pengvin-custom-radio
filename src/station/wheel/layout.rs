// SPDX-License-Identifier: GPL-3.0-or-later
//! Widget traversal adapted from PengVIn mods/spotify-radio/src/wheel.rs.
//! Measure the carousel after layout, excluding clipped duplicates and hidden menus.
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::{EDGE_REBUILT, Rect, Sample, Tile};
use crate::station::Services;

const SCREEN: u32 = 0x2c790e9c;
const TEXT: usize = 0x61a2c90;
const IMAGE: usize = 0x619dba0;
const LIST: usize = 0x631b060;
const CAROUSEL_NAME: u32 = 0x01d5b133;
const ICON_NAME: u32 = 0xfdfa48e7;
const NAMES: [u32; 3] = [0xf73ec61a, 0x9809dd82, 0x9cd9cb41];

impl Rect {
    fn read(s: &Services, widget: usize) -> Option<Self> {
        let bytes = s.read::<16>(widget + 0x118)?;
        let mut values = [0.; 4];
        for (value, raw) in values.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *value = f32::from_le_bytes(*raw);
            if !value.is_finite() || value.abs() >= 100_000. {
                return None;
            }
        }
        let [w, h, x, y] = values;
        Some(Self { x, y, w, h })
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

thread_local! {
    static REGISTRY: RefCell<Option<Registry>> = const { RefCell::new(None) };
}

// Ignore unrelated layouts. Once the radio screen is identified, unreadable
// geometry hides the tile immediately.
pub(super) fn measure(s: &Services, context: usize) -> Option<Sample> {
    let count = s.u32(context + 0x12e4)? as usize;
    if !(1..=4096).contains(&count) {
        return None;
    }
    let slots = s.ptr(context + 0x12e8)?;
    refresh_registry(s, context, slots, count)?;
    let found = REGISTRY.with(|cache| sample(s, cache.try_borrow().ok()?.as_ref()?));
    Some(found.unwrap_or(Sample::Hidden))
}

fn widget(
    s: &Services,
    registry: &Registry,
    index: usize,
    class: usize,
    name: u32,
) -> Option<usize> {
    if index >= registry.count {
        return None;
    }
    let w = s.ptr(registry.slots + index * 8)?;
    (s.ptr(w)? == s.base + class
        && s.u32(w + 0x80)? == SCREEN
        && s.u32(w + 0x130)? == index as u32
        && s.u32(w + 0x134)? == name)
        .then_some(w)
}

fn refresh_registry(s: &Services, context: usize, slots: usize, count: usize) -> Option<()> {
    // Ignore other screens before scanning. The active radio registry grows as
    // the vehicle carousel is created (over 2,200 entries on this title build).
    if s.u32(s.ptr(slots)? + 0x80)? != SCREEN {
        return None;
    }
    REGISTRY.with(|cache| {
        let mut cache = cache.try_borrow_mut().ok()?;
        if let Some(registry) = cache.as_ref()
            && (registry.context, registry.slots, registry.count) == (context, slots, count)
            && NAMES.iter().enumerate().all(|(i, n)| {
                registry.fields[i]
                    .is_some_and(|index| widget(s, registry, index, TEXT, *n).is_some())
            })
        {
            return Some(());
        }
        let mut registry = Registry {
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
                    && registry.fields[f].replace(i).is_some()
                {
                    return None;
                }
            } else if class == s.base + LIST && name == CAROUSEL_NAME {
                registry.list = i;
            } else if class == s.base + IMAGE && name == ICON_NAME {
                registry.images.push(i);
            }
        }
        registry.fields[0]?;
        *cache = Some(registry);
        Some(())
    })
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

// Only consider icon bindings inside the actual scrolling viewport. Near
// station 0 the native list can have a second copy beyond the opposite edge.
fn sample(s: &Services, registry: &Registry) -> Option<Sample> {
    let list = widget(s, registry, registry.list, LIST, CAROUSEL_NAME)?;
    let root = registry.context + 0x18;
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
    let mut unbound = None;
    let mut occupied = 0u8; // Bits 0 through 4 correspond to slots -2 through +2.
    let mut reference = None;
    let mut bound_count = 0;
    for &index in &registry.images {
        let w = widget(s, registry, index, IMAGE, ICON_NAME)?;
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
        let tile = Tile {
            rect: rect.normalized(root_rect)?,
            clip: clip.normalized(root_rect)?,
            at: now,
        };
        if !tile.intersects() {
            continue;
        }
        let bound = s.u64(w + 0x178)? != 0;
        if !visible(s, w, root) {
            continue;
        }
        let offset = tile.offset();
        let slot = offset.round();
        if bound {
            bound_count += 1;
            // Record the stock slots only when aligned. During scrolling
            // there can be a partially clipped sixth image.
            if (slot - offset).abs() < 0.025 && slot.abs() <= 2. {
                occupied |= 1 << (slot as i32 + 2);
                reference = Some(tile);
            }
        } else if unbound.replace(tile).is_some() {
            return Some(Sample::Rebinding);
        }
    }
    if occupied == 0b11111 {
        return Some(Sample::Hidden);
    }
    if let Some(tile) = unbound {
        return Some(Sample::Found(tile));
    }
    // At the seam the title may omit the custom sprite entirely. Reconstruct
    // only a missing *outer* cell, with four aligned, visible neighbors.
    if bound_count == 4
        && let Some(tile) = reference
    {
        let outer = match occupied {
            0b11110 => Some(-2.),
            0b01111 => Some(2.),
            _ => None,
        };
        if let Some(offset) = outer {
            EDGE_REBUILT.store(true, Ordering::Release);
            return Some(Sample::Found(tile.at_offset(offset)));
        }
    }
    Some(Sample::Rebinding)
}
