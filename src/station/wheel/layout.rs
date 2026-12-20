// SPDX-License-Identifier: GPL-3.0-or-later
//! Widget traversal adapted from PengVIn mods/spotify-radio/src/wheel.rs.
//! Measure the carousel after layout, excluding clipped duplicates and hidden menus.
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use super::{EDGE_REBUILT, Rect, SLOT_TOLERANCE, Sample, Tile};
use crate::station::Game;

// The carousel repeats one cell at each end for scrolling across the seam.
// A newly unlocked station can grow the list even when our index stays put.
static EXPECTED_CELLS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_visible_stations(visible: usize) {
    EXPECTED_CELLS.store(visible as u32 + 2, Ordering::Relaxed);
}

const SCREEN: u32 = 0x2c790e9c;
const TEXT: usize = 0x61a2c90;
const IMAGE: usize = 0x619dba0;
const LIST: usize = 0x631b060;
const CAROUSEL_NAME: u32 = 0x01d5b133;
const ICON_NAME: u32 = 0xfdfa48e7;
const TEXT_NAMES: [u32; 3] = [0xf73ec61a, 0x9809dd82, 0x9cd9cb41];

impl Rect {
    fn read(game: &Game, widget: usize) -> Option<Self> {
        let bytes = game.read::<16>(widget + 0x118)?;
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

#[derive(Default)]
struct WheelWidgets {
    context: usize,
    slots: usize,
    count: usize,
    fields: [Option<usize>; 3],
    list: usize,
    images: Vec<usize>,
}

thread_local! {
    static WIDGETS: RefCell<Option<WheelWidgets>> = const { RefCell::new(None) };
}

// Ignore unrelated layouts. Once the radio screen is identified, unreadable
// geometry hides the tile immediately.
pub(super) fn measure(game: &Game, context: usize) -> Option<Sample> {
    let count = game.u32(context + 0x12e4)? as usize;
    if !(1..=4096).contains(&count) {
        return None;
    }
    let slots = game.ptr(context + 0x12e8)?;
    // The title builds a registry of over 2,200 widgets. Skip unrelated screens.
    if game.u32(game.ptr(slots)? + 0x80)? != SCREEN {
        return None;
    }
    WIDGETS.with(|cache| {
        let mut cache = cache.try_borrow_mut().ok()?;
        let valid = cache.as_ref().is_some_and(|widgets| {
            (widgets.context, widgets.slots, widgets.count) == (context, slots, count)
                && widgets.text_fields_match(game)
        });
        if !valid {
            *cache = Some(WheelWidgets::scan(game, context, slots, count)?);
        }
        Some(sample(game, cache.as_ref()?).unwrap_or(Sample::Hidden))
    })
}

impl WheelWidgets {
    fn screen_widget(&self, game: &Game, index: usize) -> Option<usize> {
        if index >= self.count {
            return None;
        }
        let address = game.ptr(self.slots + index * 8)?;
        (game.u32(address + 0x80)? == SCREEN && game.u32(address + 0x130)? == index as u32)
            .then_some(address)
    }

    fn named_widget(&self, game: &Game, index: usize, class: usize, name: u32) -> Option<usize> {
        let address = self.screen_widget(game, index)?;
        (game.ptr(address)? == game.base + class && game.u32(address + 0x134)? == name)
            .then_some(address)
    }

    fn text_fields_match(&self, game: &Game) -> bool {
        self.fields
            .into_iter()
            .zip(TEXT_NAMES)
            .all(|(field, name)| {
                field.is_some_and(|index| self.named_widget(game, index, TEXT, name).is_some())
            })
    }

    fn scan(game: &Game, context: usize, slots: usize, count: usize) -> Option<Self> {
        let mut widgets = Self {
            context,
            slots,
            count,
            ..Self::default()
        };
        for index in 0..count {
            let Some(address) = widgets.screen_widget(game, index) else {
                continue;
            };
            let class = game.ptr(address)?;
            let name = game.u32(address + 0x134)?;
            if class == game.base + TEXT {
                if let Some(field) = TEXT_NAMES.iter().position(|&id| id == name)
                    && widgets.fields[field].replace(index).is_some()
                {
                    return None;
                }
            } else if class == game.base + LIST && name == CAROUSEL_NAME {
                widgets.list = index;
            } else if class == game.base + IMAGE && name == ICON_NAME {
                widgets.images.push(index);
            }
        }
        widgets.fields[0]?;
        Some(widgets)
    }
}

fn visible(game: &Game, mut widget: usize, root: usize) -> bool {
    // The native UI forwards +0x155 to its render object's visibility setter
    // (0x591980 / 0x5915b0). Layout and app activation alone do not imply
    // visibility: the radio carousel remains allocated behind the weapon menu.
    for _ in 0..64 {
        if game.u8(widget + 0x155) != Some(1) {
            return false;
        }
        if widget == root {
            return true;
        }
        let Some(parent) = game.ptr(widget + 0x70) else {
            return false;
        };
        widget = parent;
    }
    false
}

// Only consider icon bindings inside the actual scrolling viewport. Near
// station 0 the native list can have a second copy beyond the opposite edge.
fn sample(game: &Game, widgets: &WheelWidgets) -> Option<Sample> {
    let list = widgets.named_widget(game, widgets.list, LIST, CAROUSEL_NAME)?;
    let root = widgets.context + 0x18;
    if game.u32(list + 0x1c4)? != EXPECTED_CELLS.load(Ordering::Relaxed)
        || !visible(game, list, root)
    {
        return None;
    }
    let viewport = game.ptr(list + 0x70)?;
    if game.ptr(viewport)? != game.base + 0x6311690 {
        return None;
    }
    let clip = Rect::read(game, viewport)?;
    let scroll = Rect::read(game, list)?;
    let root_rect = Rect::read(game, root)?;
    let now = Instant::now();
    let mut custom_tile = None;
    let mut occupied = 0u8; // Bits 0 through 4 correspond to slots -2 through +2.
    let mut aligned_tile = None;
    let mut stock_count = 0;
    for &index in &widgets.images {
        let icon = widgets.named_widget(game, index, IMAGE, ICON_NAME)?;
        let Some(content) = game.ptr(icon + 0x70) else {
            continue;
        };
        let Some(cell) = game.ptr(content + 0x70) else {
            continue;
        };
        if game.ptr(cell + 0x70) != Some(list) {
            continue;
        }
        let mut rect = Rect::read(game, content)?;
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
        let has_image = game.u64(icon + 0x178)? != 0;
        if !visible(game, icon, root) {
            continue;
        }
        // The custom station is the only visible tile without a stock texture.
        if !has_image {
            if custom_tile.replace(tile).is_some() {
                return Some(Sample::Rebinding);
            }
            continue;
        }
        stock_count += 1;
        // A partially clipped sixth image can appear during a scroll.
        let offset = tile.offset();
        let slot = offset.round();
        if (slot - offset).abs() < SLOT_TOLERANCE && slot.abs() <= 2. {
            occupied |= 1 << (slot as i32 + 2);
            aligned_tile = Some(tile);
        }
    }
    if occupied == 0b11111 {
        return Some(Sample::Hidden);
    }
    if let Some(tile) = custom_tile {
        return Some(Sample::Found(tile));
    }
    // At the seam the title may omit the custom sprite entirely. Reconstruct
    // only a missing *outer* cell, with four aligned, visible neighbors.
    let (tile, offset) = match (stock_count, occupied, aligned_tile) {
        (4, 0b11110, Some(tile)) => (tile, -2.),
        (4, 0b01111, Some(tile)) => (tile, 2.),
        _ => return Some(Sample::Rebinding),
    };
    EDGE_REBUILT.store(true, Ordering::Release);
    Some(Sample::Found(tile.at_offset(offset)))
}
