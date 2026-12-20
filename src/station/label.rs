// SPDX-License-Identifier: GPL-3.0-or-later
//! Adapted from PengVIn mods/spotify-radio/src/station_label.rs.
//! Borrow a localized label's vtable and encoding only for our own lookup.
use std::{cell::RefCell, sync::OnceLock};

use pengvin_mod::hooks::Regs;

use super::{Game, LIVE, STATION_KEY, WKTT_KEY, checksum};

// Pair nested lookups on each caller thread. Only the matching return gets our label.
thread_local! {
    static REQUESTS: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

#[repr(C)]
struct Text {
    vtable: usize,
    text: usize,
}

static LABEL: OnceLock<Text> = OnceLock::new();
static UTF8: &[u8] = b"Custom Radio\0";
static UTF16: [u16; 13] = [67, 117, 115, 116, 111, 109, 32, 82, 97, 100, 105, 111, 0];

pub(super) unsafe extern "C" fn before(_: usize, regs: *mut Regs) {
    let _ = std::panic::catch_unwind(|| {
        let regs = unsafe { &mut *regs };
        let ours = regs.rdx as u32 == STATION_KEY;
        if REQUESTS.try_with(|q| q.borrow_mut().push(ours)).is_ok() && ours {
            regs.rdx = u64::from(WKTT_KEY);
        }
    });
}

pub(super) unsafe extern "C" fn after(_: usize, regs: *mut Regs) {
    let _ = std::panic::catch_unwind(|| {
        if !matches!(REQUESTS.try_with(|q| q.borrow_mut().pop()), Ok(Some(true))) {
            return;
        }
        let Ok(live) = LIVE.try_read() else { return };
        let Some(game) = live.as_ref() else { return };
        let regs = unsafe { &mut *regs };
        if let Some(label) = label(game, regs.rax as usize) {
            regs.rax = label as *const Text as u64;
        }
    });
}

fn label(game: &Game, object: usize) -> Option<&'static Text> {
    if let Some(label) = LABEL.get() {
        return Some(label);
    }
    let value = make_label(game, object)?;
    Some(LABEL.get_or_init(|| value))
}

// Limit both encodings to 128 code units and stop at the first NUL.
fn read_name<T: Copy + Into<u16>>(read_unit: impl Fn(usize) -> Option<T>) -> Option<Vec<T>> {
    let mut name = Vec::new();
    for index in 0..128 {
        let unit = read_unit(index)?;
        if unit.into() == 0 {
            break;
        }
        name.push(unit);
    }
    Some(name)
}

fn make_label(game: &Game, object: usize) -> Option<Text> {
    let vtable = game.ptr(object)?;
    let end = game
        .base
        .checked_add(game.host.title_image_size() as usize)?;
    if !(game.base..end.checked_sub(16)?).contains(&vtable) {
        return None;
    }
    let getter = game.ptr(vtable + 8)?;
    if !(game.base..end).contains(&getter) {
        return None;
    }
    let text = game.ptr(object + 8)?;

    // Check full localized name fingerprints. The second byte alone is
    // ambiguous for CJK text. Don't package localized strings from the title.
    const NAMES: &[u64] = &[
        0xd1dbee02e7b9d767,
        0x5e974dc5ac3a3d18,
        0xbed75ced7d80b63f,
        0x37efa8b30e9491be,
        0x241321bbfc78bc1b,
        0x670dfc8e28b73087,
    ];
    let utf8 = read_name(|i| game.u8(text + i))?;
    let text = if NAMES.contains(&checksum(&utf8)) {
        UTF8.as_ptr() as usize
    } else {
        let utf16 = read_name(|i| game.u16(text + i * 2))?;
        let decoded = String::from_utf16(&utf16).ok()?;
        if !NAMES.contains(&checksum(decoded.as_bytes())) {
            return None;
        }
        UTF16.as_ptr() as usize
    };
    Some(Text { vtable, text })
}
