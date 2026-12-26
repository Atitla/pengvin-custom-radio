// SPDX-License-Identifier: GPL-3.0-or-later
//! Station registration adapted from PengVIn mods/spotify-radio/src/title.rs.
//! Unlock handling informed by Cornelius Nubston’s Nubston Radio Manager (53bb4e6).
//! Publish under the title lock and restore only a table we still own.
use pengvin_mod::LogLevel;

use crate::receiver::Receiver;

use super::{Game, HOOK_GATE, Ordering, STATION_KEY, STOCK_UNLOCKED, WKTT_KEY};

const STOCK_COUNT: usize = 141;
const MAX_ALLOCATIONS: u8 = 8;
const TABLE_BYTES: usize = (STOCK_COUNT + 1) * 8;
const MANAGER: usize = 0xab5cdf8;
const TABLE: usize = 0x40;
const TOTAL: usize = 0x840;
const UNLOCKED: usize = 0x964;
const SILENT_KEY: u32 = 0xc774fde1;
const RADIO_LOCK: usize = 0xaad44e0;

#[derive(Default)]
pub(super) struct Registry {
    pub(super) stopped: bool,
    installed: Option<Installation>,
    allocations: u8,
}

struct Installation {
    manager: usize,
    station: usize,
    original_unlocked: usize,
    index: usize,
    waiting: bool,
    original: [u8; TABLE_BYTES],
    published: [u8; TABLE_BYTES],
}

impl Registry {
    pub(super) fn register(
        &mut self,
        game: &Game,
        receiver: &Receiver,
    ) -> Result<Option<u32>, &'static str> {
        let Some(manager) = game.ptr(game.base + MANAGER) else {
            return Ok(None);
        };
        // A save can reorder, clear or rebuild the registry between ticks.
        // Check membership and counts together, even on the steady-state path.
        let lock = RadioLock::acquire(game, manager).ok_or("radio lock unavailable")?;
        if game.ptr(game.base + MANAGER) != Some(manager) {
            return Ok(None);
        }
        let (Some(total), Some(unlocked)) =
            (game.u32(manager + TOTAL), game.u32(manager + UNLOCKED))
        else {
            return Ok(None);
        };
        let unlocked = unlocked as usize;
        if total == 0 || unlocked < STOCK_UNLOCKED {
            return Ok(None);
        }
        if let Some(installed) = &mut self.installed
            && total as usize != STOCK_COUNT
        {
            return Ok(installed.current_index(&lock, total as usize, unlocked));
        }
        if unlocked > STOCK_COUNT || total as usize != STOCK_COUNT {
            game.host.log(
                LogLevel::Error,
                &format!("Radio registry has {total} stations, {unlocked} unlocked"),
            );
            return Err("unsupported registry counts");
        }
        HOOK_GATE.store(0, Ordering::Release);
        // Avoid calling script natives while holding the title lock. Verify
        // the manager and both counts again before allocating anything.
        drop(lock);
        if receiver.unlocked_count()? as usize != unlocked {
            return Ok(None);
        }
        // Existing broadcast indices stay unchanged. Wait only for a hidden
        // receiver, whose index will shift, rather than requiring radio OFF.
        let index = receiver.station_index()?;
        if index >= unlocked as u32 && index != 255 {
            return Ok(None);
        }
        // The title retains station descriptors. Bound allocations even if it
        // repeatedly rebuilds a valid stock table during the same session.
        if self.allocations >= MAX_ALLOCATIONS {
            return Err("station allocation limit reached");
        }
        let lock = RadioLock::acquire(game, manager).ok_or("radio lock unavailable")?;
        if !lock.stock_counts(unlocked) {
            return Ok(None);
        }
        if let Some(old) = &self.installed
            && lock.slot(old.station)?.is_some()
        {
            return Ok(None);
        }
        self.installed = Some(lock.install(unlocked)?);
        self.allocations += 1;
        super::wheel::set_visible_stations(unlocked + 1);
        game.host.log(
            LogLevel::Info,
            &format!(
                "Added Custom Radio at index {unlocked}, retained all {unlocked} unlocked stations"
            ),
        );
        Ok(Some(unlocked as u32))
    }

    pub(super) fn restore(&self, game: &Game) {
        let Some(installed) = &self.installed else {
            return;
        };
        let manager = installed.manager;
        let Some(lock) = RadioLock::acquire(game, manager) else {
            return;
        };
        let unlocked = installed.original_unlocked;
        if game.ptr(game.base + MANAGER) != Some(manager)
            || game.u32(manager + TOTAL) != Some((STOCK_COUNT + 1) as u32)
            || game.u32(manager + UNLOCKED) != Some(unlocked as u32 + 1)
            || lock.table().as_ref() != Ok(&installed.published)
        {
            return;
        }
        if !lock.publish(&installed.original, STOCK_COUNT, unlocked) {
            let restored = lock.publish(&installed.published, STOCK_COUNT + 1, unlocked + 1);
            game.host.log(
                LogLevel::Error,
                if restored {
                    "Station removal failed, restored published table"
                } else {
                    "Station removal and rollback failed"
                },
            );
        }
        // The title may still hold references to the station and its descriptor.
    }
}

impl Installation {
    fn current_index(&mut self, lock: &RadioLock<'_>, total: usize, visible: usize) -> Option<u32> {
        let game = lock.game;
        let slot = if total == STOCK_COUNT + 1 && (STOCK_UNLOCKED + 1..=total).contains(&visible) {
            lock.slot(self.station)
                .ok()
                .flatten()
                .filter(|&i| i < visible)
        } else {
            None
        };
        let Some(index) = slot else {
            if !self.waiting {
                self.waiting = true;
                game.host.log(
                    LogLevel::Warn,
                    "radio registry changed, waiting for Custom Radio",
                );
            }
            return None;
        };
        super::wheel::set_visible_stations(visible);
        if self.waiting || self.index != index {
            game.host.log(
                LogLevel::Info,
                &format!("Located Custom Radio at index {index}, {visible} visible stations"),
            );
            self.index = index;
            self.waiting = false;
        }
        Some(index as u32)
    }
}

struct RadioLock<'a> {
    game: &'a Game,
    manager: usize,
}

impl Drop for RadioLock<'_> {
    fn drop(&mut self) {
        let game = self.game;
        if game
            .call(0x4d9dab0, &[(game.base + RADIO_LOCK) as u64])
            .is_none()
        {
            game.host.log(LogLevel::Error, "Title lock release failed");
        }
    }
}

impl<'a> RadioLock<'a> {
    fn acquire(game: &'a Game, manager: usize) -> Option<Self> {
        game.call(0x4b40, &[(game.base + RADIO_LOCK) as u64])?;
        Some(Self { game, manager })
    }

    fn stock_counts(&self, unlocked: usize) -> bool {
        let game = self.game;
        game.ptr(game.base + MANAGER) == Some(self.manager)
            && game.u32(self.manager + TOTAL) == Some(STOCK_COUNT as u32)
            && game.u32(self.manager + UNLOCKED) == Some(unlocked as u32)
    }

    fn table(&self) -> Result<[u8; TABLE_BYTES], &'static str> {
        let mut bytes = [0; TABLE_BYTES];
        self.game
            .bytes(self.manager + TABLE, &mut bytes)
            .ok_or("unreadable station table")?;
        Ok(bytes)
    }

    fn slot(&self, station: usize) -> Result<Option<usize>, &'static str> {
        let table = self.table()?;
        let mut slots = table
            .as_chunks::<8>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, bytes)| (*bytes == station.to_le_bytes()).then_some(i));
        let first = slots.next();
        if slots.next().is_some() {
            return Err("duplicate custom station");
        }
        Ok(first)
    }

    fn write(&self, offset: usize, bytes: &[u8]) -> bool {
        // SAFETY: Only the validated pointer table and its two counts are written
        // while this guard holds the title's radio lock.
        unsafe { self.game.host.memory().write(self.manager + offset, bytes) }
    }

    fn publish(&self, table: &[u8], total: usize, unlocked: usize) -> bool {
        self.write(TABLE, table)
            && self.write(TOTAL, &(total as u32).to_le_bytes())
            && self.write(UNLOCKED, &(unlocked as u32).to_le_bytes())
    }

    fn install(&self, unlocked: usize) -> Result<Installation, &'static str> {
        let original = self.table()?;
        let station = self.construct(self.station_descriptor(unlocked)?)?;
        let mut published = self.table()?;
        if published != original || !self.stock_counts(unlocked) {
            return Err("station changed during construction");
        }

        // Insert just after the visible stations. Only hidden indices move.
        let slot = unlocked * 8;
        published.copy_within(slot..STOCK_COUNT * 8, slot + 8);
        published[slot..slot + 8].copy_from_slice(&(station as u64).to_le_bytes());
        if !self.publish(&published, STOCK_COUNT + 1, unlocked + 1) {
            return Err(if self.publish(&original, STOCK_COUNT, unlocked) {
                "station publication failed, restored stock registry"
            } else {
                "station publication and rollback failed"
            });
        }
        Ok(Installation {
            station,
            original_unlocked: unlocked,
            index: unlocked,
            waiting: false,
            original,
            published,
            manager: self.manager,
        })
    }

    fn station_descriptor(&self, unlocked: usize) -> Result<Box<[u8; 80]>, &'static str> {
        let game = self.game;
        let manager = self.manager;
        let mut descriptor = None;
        let mut found_wktt = false;
        let mut plain = 0;
        let mut highest_order = 0;
        for i in 0..STOCK_COUNT {
            let station = game
                .ptr(manager + TABLE + i * 8)
                .ok_or("unreadable station")?;
            let data = game.ptr(station + 0x360).ok_or("unreadable descriptor")?;
            let key = game.u32(data + 8).ok_or("unreadable station key")?;
            let flags = game.u32(data + 1).ok_or("unreadable flags")?;
            if game.u8(data) != Some(0x10) || key == STATION_KEY {
                return Err("unsupported registry identity");
            }
            // Newly unlocked stations can sort before WKTT.
            if key == WKTT_KEY {
                if found_wktt || i >= unlocked || game.u32(data + 12) != Some(22000) {
                    return Err("unexpected WKTT position, order or duplicate");
                }
                found_wktt = true;
            }
            if i < unlocked {
                // Secret stations can retain their hidden flags after unlock.
                plain += usize::from(flags & 0x3c == 0);
                let order = game.u32(data + 12).ok_or("unreadable station order")?;
                highest_order = highest_order.max(order);
            }
            if key == SILENT_KEY && game.u32(data + 0x3c) == Some(0) {
                let mut template = Box::new([0; 80]);
                game.bytes(data, &mut *template)
                    .ok_or("unreadable template")?;
                template[1..5].copy_from_slice(&(flags & !0x3c).to_le_bytes());
                template[8..12].copy_from_slice(&STATION_KEY.to_le_bytes());
                descriptor = Some(template);
            }
        }
        if plain < STOCK_UNLOCKED {
            return Err("missing stock stations");
        }
        if !found_wktt {
            return Err("WKTT missing");
        }
        let mut descriptor = descriptor.ok_or("silent station template missing")?;
        let next_order = highest_order
            .checked_add(1000)
            .ok_or("station order overflow")?;
        descriptor[12..16].copy_from_slice(&next_order.to_le_bytes());
        Ok(descriptor)
    }

    fn construct(&self, descriptor: Box<[u8; 80]>) -> Result<usize, &'static str> {
        let game = self.game;
        let station = game
            .call(0x4f97130, &[0x660])
            .filter(|v| *v != 0)
            .ok_or("station allocation failed")? as usize;
        // The title constructor retains the descriptor even on a later fault. Pin it now.
        let descriptor = Box::leak(descriptor);
        game.call(0x1984410, &[station as u64, descriptor.as_ptr() as u64])
            .ok_or("station construction fault")?;
        game.call(0x242ecb0, &[station as u64])
            .ok_or("station initialization fault")?;
        Ok(station)
    }
}
