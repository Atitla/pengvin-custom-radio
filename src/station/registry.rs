// SPDX-License-Identifier: GPL-3.0-or-later
//! Station registration adapted from PengVIn mods/spotify-radio/src/title.rs.
//! Publish under the title lock and restore only a table we still own.
use pengvin_mod::LogLevel;

use crate::receiver::Receiver;

use super::{Game, HOOK_GATE, Ordering, STATION_KEY, STOCK_UNLOCKED, WKTT_KEY};

const STOCK_COUNT: usize = 141;
const TABLE_BYTES: usize = (STOCK_COUNT + 1) * 8;
const MANAGER: usize = 0xab5cdf8;
const TABLE: usize = 0x40;
const TOTAL: usize = 0x840;
const UNLOCKED: usize = 0x964;
const CUSTOM_SLOT: usize = STOCK_UNLOCKED * 8;
const SILENT_KEY: u32 = 0xc774fde1;
const RADIO_LOCK: usize = 0xaad44e0;

#[derive(Default)]
pub(super) struct Registry {
    pub(super) stopped: bool,
    installed: Option<Installation>,
}

struct Installation {
    manager: usize,
    station: usize,
    original: Vec<u8>,
    published: Vec<u8>,
}

impl Registry {
    pub(super) fn register(
        &mut self,
        game: &Game,
        receiver: &Receiver,
    ) -> Result<bool, &'static str> {
        let Some(manager) = game.ptr(game.base + MANAGER) else {
            return Ok(false);
        };
        if let Some(installed) = &self.installed {
            if installed.manager != manager
                || game.ptr(manager + TABLE + CUSTOM_SLOT) != Some(installed.station)
                || !has_published_counts(game, manager)
            {
                return Err("radio registry changed");
            }
            return Ok(true);
        }

        let unlocked = receiver.unlocked_count()?;
        if unlocked > STOCK_UNLOCKED as u32 {
            return Err("Extra radio slot already in use");
        }
        if unlocked != STOCK_UNLOCKED as u32 {
            return Ok(false);
        }
        // Existing broadcast indices stay unchanged. Wait only for a hidden
        // receiver, whose index will shift, rather than requiring radio OFF.
        let index = receiver.station_index()?;
        if index >= STOCK_UNLOCKED as u32 && index != 255 {
            return Ok(false);
        }
        let lock = RadioLock::acquire(game, manager).ok_or("radio lock unavailable")?;
        self.installed = Some(lock.install()?);
        HOOK_GATE.store(1, Ordering::Release);
        game.host.log(
            LogLevel::Info,
            "Added Custom Radio at index 22, retained all 22 original stations",
        );
        Ok(true)
    }

    pub(super) fn restore(&self, game: &Game) {
        let Some(installed) = &self.installed else {
            return;
        };
        let manager = installed.manager;
        if let Some(lock) = RadioLock::acquire(game, manager)
            && game.ptr(game.base + MANAGER) == Some(manager)
            && has_published_counts(game, manager)
            && lock
                .table()
                .is_ok_and(|current| current == installed.published)
        {
            lock.restore_stock(&installed.original);
        }
        // The title may still hold references to the station and its descriptor.
    }
}

fn has_published_counts(game: &Game, manager: usize) -> bool {
    game.u32(manager + TOTAL) == Some((STOCK_COUNT + 1) as u32)
        && game.u32(manager + UNLOCKED) == Some((STOCK_UNLOCKED + 1) as u32)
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

    fn stock_counts(&self) -> bool {
        let game = self.game;
        game.ptr(game.base + MANAGER) == Some(self.manager)
            && game.u32(self.manager + TOTAL) == Some(STOCK_COUNT as u32)
            && game.u32(self.manager + UNLOCKED) == Some(STOCK_UNLOCKED as u32)
    }

    fn table(&self) -> Result<Vec<u8>, &'static str> {
        let mut bytes = vec![0; TABLE_BYTES];
        self.game
            .bytes(self.manager + TABLE, &mut bytes)
            .ok_or("unreadable station table")?;
        Ok(bytes)
    }

    fn write(&self, offset: usize, bytes: &[u8]) -> bool {
        // SAFETY: Only the validated pointer table and its two counts are written
        // while this guard holds the title's radio lock.
        unsafe { self.game.host.memory().write(self.manager + offset, bytes) }
    }

    fn restore_stock(&self, original: &[u8]) {
        // Try all three writes even if one fails. Include the unused tail slot.
        self.write(TABLE, original);
        self.write(TOTAL, &(STOCK_COUNT as u32).to_le_bytes());
        self.write(UNLOCKED, &(STOCK_UNLOCKED as u32).to_le_bytes());
    }

    fn install(&self) -> Result<Installation, &'static str> {
        if !self.stock_counts() {
            return Err("unsupported registry counts");
        }
        let original = self.table()?;
        let station = self.construct(self.station_descriptor()?)?;
        let mut published = self.table()?;
        if published != original || !self.stock_counts() {
            return Err("station changed during construction");
        }

        // Insert just after the visible stations. Only hidden indices move.
        published.copy_within(CUSTOM_SLOT..STOCK_COUNT * 8, CUSTOM_SLOT + 8);
        published[CUSTOM_SLOT..CUSTOM_SLOT + 8].copy_from_slice(&(station as u64).to_le_bytes());
        if !self.write(TABLE, &published)
            || !self.write(TOTAL, &((STOCK_COUNT + 1) as u32).to_le_bytes())
            || !self.write(UNLOCKED, &((STOCK_UNLOCKED + 1) as u32).to_le_bytes())
        {
            self.restore_stock(&original);
            return Err("station publication failed, attempted rollback");
        }
        Ok(Installation {
            station,
            original,
            published,
            manager: self.manager,
        })
    }

    fn station_descriptor(&self) -> Result<Box<[u8; 80]>, &'static str> {
        let game = self.game;
        let manager = self.manager;
        let mut descriptor = None;
        let mut highest_order = 0;
        for i in 0..STOCK_COUNT {
            let station = game
                .ptr(manager + TABLE + i * 8)
                .ok_or("unreadable station")?;
            let data = game.ptr(station + 0x360).ok_or("unreadable descriptor")?;
            let key = game.u32(data + 8).ok_or("unreadable station key")?;
            let flags = game.u32(data + 1).ok_or("unreadable flags")?;
            if game.u8(data) != Some(0x10)
                || (key == WKTT_KEY) != (i == 20)
                || key == STATION_KEY
                || (i < STOCK_UNLOCKED && flags & 0x3c != 0)
            {
                return Err("unsupported registry identity");
            }
            if i < STOCK_UNLOCKED {
                let order = game.u32(data + 12).ok_or("unreadable station order")?;
                if i == 20 && order != 22000 {
                    return Err("unsupported station order");
                }
                highest_order = highest_order.max(order);
            }
            if key == SILENT_KEY && flags & 0x3c == 0x10 && game.u32(data + 0x3c) == Some(0) {
                let mut template = Box::new([0; 80]);
                game.bytes(data, &mut *template)
                    .ok_or("unreadable template")?;
                template[1..5].copy_from_slice(&(flags & !0x3c).to_le_bytes());
                template[8..12].copy_from_slice(&STATION_KEY.to_le_bytes());
                descriptor = Some(template);
            }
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
