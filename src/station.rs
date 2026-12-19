// SPDX-License-Identifier: GPL-3.0-or-later
//! Adapted from PengVIn mods/spotify-radio/src/title.rs for the Rust 1.4 SDK.
//! The title owns the receiver and station. We only supply the local audio.
mod label;
pub(crate) mod speakers;
pub mod wheel;
use pengvin_mod::{Host, LogLevel};
use std::sync::{
    Mutex, RwLock,
    atomic::{AtomicU64, Ordering},
};

static HOOK_GATE: AtomicU64 = AtomicU64::new(0);
static LIVE: RwLock<Option<Services>> = RwLock::new(None);
const WKTT_KEY: u32 = 0x8aa15692;
pub const STATION_KEY: u32 = 0x4d4f4446; // MODF
const STOCK_COUNT: usize = 141;
pub const STOCK_UNLOCKED: usize = 22;
const TABLE_BYTES: usize = (STOCK_COUNT + 1) * 8;
const MANAGER: usize = 0xab5cdf8;

// Build 1.0.2.1 only. FNV-1a checks of the SDK example's contract sites.
// Recompute with tests/contracts.py. Instruction bytes come from the running title.
const SITES: &[(usize, usize, u64)] = &[
    (0x4b40, 16, 0x84b4a8f4d8dcb2fc),
    (0x4d9dab0, 16, 0xcd8ed4f1e2d504f9),
    (0x4f97130, 10, 0x7907b1ecf2ee4c83),
    (0x1984410, 22, 0xff844a7e1bd6f1e8),
    (0x242ecb0, 24, 0x2a3a68bb1d1c4a5b),
    (0x4c08390, 14, 0x59b08988cfdbea83),
    (0x5335960, 19, 0x668672ff043af7af),
    (0x19843c9, 21, 0x36e1e0a2ba535cdb),
    (0x12ac20, 26, 0xe81de2710d748083),
    (0x530d3f2, 8, 0x5420dcbb6055a6a2),
    (0x530d61d, 11, 0x5717be8dbe61567d),
    (0x530d5e0, 8, 0x8cf4d7d89571d65b),
    (0x4ffe10, 14, 0x17bd2e99a5abc620),
];
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

#[derive(Clone, Copy)]
struct Services {
    host: Host,
    base: usize,
}
impl Services {
    pub fn bytes(&self, address: usize, out: &mut [u8]) -> Option<()> {
        self.host.memory().read(address, out).then_some(())
    }
    pub fn u8(&self, a: usize) -> Option<u8> {
        let mut b = [0; 1];
        self.bytes(a, &mut b)?;
        Some(b[0])
    }
    pub fn u16(&self, a: usize) -> Option<u16> {
        let mut b = [0; 2];
        self.bytes(a, &mut b)?;
        Some(u16::from_le_bytes(b))
    }
    pub fn u32(&self, a: usize) -> Option<u32> {
        let mut b = [0; 4];
        self.bytes(a, &mut b)?;
        Some(u32::from_le_bytes(b))
    }
    pub fn u64(&self, a: usize) -> Option<u64> {
        let mut b = [0; 8];
        self.bytes(a, &mut b)?;
        Some(u64::from_le_bytes(b))
    }
    pub fn ptr(&self, a: usize) -> Option<usize> {
        self.u64(a).map(|v| v as usize).filter(|v| *v != 0)
    }

    // Private callers below use only the verified build's function signatures,
    // from a script tick or the host's shutdown callback (registry restoration).
    fn call(&self, rva: usize, args: &[u64]) -> Option<u64> {
        unsafe { self.host.memory().call_win64(self.base + rva, args) }.ok()
    }
    // Only the station pointer table and its two counts, under RadioLock.
    fn write(&self, address: usize, bytes: &[u8]) -> Option<()> {
        unsafe { self.host.memory().write(address, bytes) }.then_some(())
    }
    fn lock(&self) -> Option<RadioLock<'_>> {
        self.call(0x4b40, &[(self.base + 0xaad44e0) as u64])?;
        Some(RadioLock(self))
    }
}
struct RadioLock<'a>(&'a Services);
impl Drop for RadioLock<'_> {
    fn drop(&mut self) {
        if self
            .0
            .call(0x4d9dab0, &[(self.0.base + 0xaad44e0) as u64])
            .is_none()
        {
            self.0
                .host
                .log(LogLevel::Error, "Title lock release failed");
        }
    }
}

pub struct Station {
    services: Services,
    registry: Mutex<Registry>,
}
#[derive(Default)]
struct Registry {
    station: usize,
    original: Vec<u8>,
    published: Vec<u8>,
    manager: usize,
    stopped: bool,
    count: u64,
    index: u64,
}
impl Station {
    pub fn new(host: Host) -> Result<Self, String> {
        let find = |name| {
            host.natives()
                .resolve(name)
                .filter(|&id| host.natives().exists(id))
                .ok_or_else(|| format!("Missing {name}"))
        };
        let registry = Registry {
            count: find("AUDIO::GET_NUM_UNLOCKED_RADIO_STATIONS")?,
            index: find("AUDIO::GET_PLAYER_RADIO_STATION_INDEX")?,
            ..Default::default()
        };
        Ok(Self {
            services: Services {
                host,
                base: host.title_base(),
            },
            registry: Mutex::new(registry),
        })
    }
    pub fn stage(&self) -> Result<(), String> {
        let s = &self.services;
        if s.base == 0
            || s.base
                .checked_add(s.host.title_image_size() as usize)
                .is_none()
        {
            return Err("Missing title image".into());
        }
        let mut lookup = [0; 5];
        let mut layout = [0; 7];
        for &(rva, len, expected) in SITES {
            let mut bytes = vec![0; len];
            if rva + len > s.host.title_image_size() as usize
                || s.bytes(s.base + rva, &mut bytes).is_none()
                || checksum(&bytes) != expected
            {
                return Err(format!("Unsupported radio code at {rva:#x}"));
            }
            match rva {
                0x4ffe10 => lookup.copy_from_slice(&bytes[..5]),
                0x530d5e0 => layout.copy_from_slice(&bytes[..7]),
                _ => (),
            }
        }
        let hooks = s.host.hooks();
        // Both verified prefixes cover whole position-independent instructions.
        // Callbacks and the gate are static. LIVE synchronizes them with shutdown.
        let staged = unsafe {
            hooks.stage_entry(
                s.base + 0x4ffe10,
                &lookup,
                Some(label::before),
                Some(label::after),
                0,
                Some(&HOOK_GATE),
            ) && hooks.stage_entry(
                s.base + 0x530d5e0,
                &layout,
                Some(wheel::before_layout),
                Some(wheel::after_layout),
                0,
                Some(&HOOK_GATE),
            )
        };
        if !staged {
            return Err("Could not stage station label and layout callbacks".into());
        }
        *LIVE.write().map_err(|_| "Station callbacks unavailable")? = Some(*s);
        if !speakers::stage(s) {
            s.host
                .log(LogLevel::Warn, "World radio detection unavailable");
        }
        Ok(())
    }
    pub fn active(&self) -> bool {
        let s = &self.services;
        if !s.host.natives().on_script_thread() {
            return false;
        }
        let Ok(mut r) = self.registry.lock() else {
            return false;
        };
        if r.stopped {
            return false;
        }
        match r.register(s) {
            Ok(ready) => ready,
            Err(e) => {
                HOOK_GATE.store(0, Ordering::Release);
                r.stopped = true;
                s.host.log(LogLevel::Error, e);
                false
            }
        }
    }
    pub fn wheel_open(&self) -> bool {
        self.services
            .call(0x12ac20, &[])
            .is_some_and(|v| v as u8 != 0)
    }
}
impl Drop for Station {
    fn drop(&mut self) {
        HOOK_GATE.store(0, Ordering::Release);
        *LIVE.write().unwrap_or_else(|e| e.into_inner()) = None;
        speakers::stop();
        self.registry
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .restore(&self.services);
    }
}
impl Registry {
    fn scalar(&self, s: &Services, id: u64) -> Option<u32> {
        // Both named radio queries take no arguments and return an integer.
        unsafe { s.host.natives().call::<1>(id, &[]) }.map(|v| v[0] as u32)
    }
    fn register(&mut self, s: &Services) -> Result<bool, &'static str> {
        let Some(manager) = s.ptr(s.base + MANAGER) else {
            return Ok(false);
        };
        if self.station != 0 {
            return if manager == self.manager
                && s.ptr(manager + 0x40 + STOCK_UNLOCKED * 8) == Some(self.station)
                && s.u32(manager + 0x840) == Some((STOCK_COUNT + 1) as u32)
                && s.u32(manager + 0x964) == Some((STOCK_UNLOCKED + 1) as u32)
            {
                Ok(true)
            } else {
                Err("radio registry changed")
            };
        }
        let unlocked = self
            .scalar(s, self.count)
            .ok_or("Station count unavailable")?;
        if unlocked > STOCK_UNLOCKED as u32 {
            return Err("Extra radio slot already in use");
        }
        if unlocked != STOCK_UNLOCKED as u32 {
            return Ok(false);
        }
        // Existing broadcast indices stay unchanged. Wait only for a hidden
        // receiver, whose index will shift, rather than requiring radio OFF.
        let index = self
            .scalar(s, self.index)
            .ok_or("radio index unavailable")?;
        if index >= STOCK_UNLOCKED as u32 && index != 255 {
            return Ok(false);
        }
        let _lock = s.lock().ok_or("radio lock unavailable")?;
        if s.ptr(s.base + MANAGER) != Some(manager)
            || s.u32(manager + 0x840) != Some(141)
            || s.u32(manager + 0x964) != Some(22)
        {
            return Err("unsupported registry counts");
        }
        let mut descriptor = None;
        let mut original = vec![0; TABLE_BYTES];
        s.bytes(manager + 0x40, &mut original)
            .ok_or("unreadable station table")?;
        let mut order = 0u32;
        for i in 0..141 {
            let station = s.ptr(manager + 0x40 + i * 8).ok_or("unreadable station")?;
            let data = s.ptr(station + 0x360).ok_or("unreadable descriptor")?;
            let key = s.u32(data + 8).ok_or("unreadable station key")?;
            let flags = s.u32(data + 1).ok_or("unreadable flags")?;
            if s.u8(data) != Some(0x10)
                || (key == WKTT_KEY) != (i == 20)
                || key == STATION_KEY
                || (i < 22 && flags & 0x3c != 0)
            {
                return Err("unsupported registry identity");
            }
            if i == 20 && s.u32(data + 12) != Some(22000) {
                return Err("unsupported station order");
            }
            if i < STOCK_UNLOCKED {
                order = order.max(s.u32(data + 12).ok_or("unreadable station order")?);
            }
            if key == 0xc774fde1 && flags & 0x3c == 0x10 && s.u32(data + 0x3c) == Some(0) {
                let mut d = Box::new([0; 80]);
                s.bytes(data, &mut *d).ok_or("unreadable template")?;
                d[1..5].copy_from_slice(&(flags & !0x3c).to_le_bytes());
                d[8..12].copy_from_slice(&STATION_KEY.to_le_bytes());
                descriptor = Some(d);
            }
        }
        let mut d = descriptor.ok_or("silent station template missing")?;
        d[12..16].copy_from_slice(
            &order
                .checked_add(1000)
                .ok_or("station order overflow")?
                .to_le_bytes(),
        );
        let station = s
            .call(0x4f97130, &[0x660])
            .filter(|v| *v != 0)
            .ok_or("station allocation failed")? as usize;
        // The title constructor retains the descriptor even on a later fault. Pin it now.
        let d = Box::leak(d);
        s.call(0x1984410, &[station as u64, d.as_ptr() as u64])
            .ok_or("station construction fault")?;
        s.call(0x242ecb0, &[station as u64])
            .ok_or("station initialization fault")?;
        let mut current = vec![0; TABLE_BYTES];
        s.bytes(manager + 0x40, &mut current)
            .ok_or("unreadable station table")?;
        if current != original
            || s.ptr(s.base + MANAGER) != Some(manager)
            || s.u32(manager + 0x840) != Some(STOCK_COUNT as u32)
            || s.u32(manager + 0x964) != Some(STOCK_UNLOCKED as u32)
        {
            return Err("station changed during construction");
        }
        let mut published = original.clone();
        published.copy_within(
            STOCK_UNLOCKED * 8..STOCK_COUNT * 8,
            (STOCK_UNLOCKED + 1) * 8,
        );
        published[STOCK_UNLOCKED * 8..(STOCK_UNLOCKED + 1) * 8]
            .copy_from_slice(&(station as u64).to_le_bytes());
        if s.write(manager + 0x40, &published).is_none()
            || s.write(manager + 0x840, &((STOCK_COUNT + 1) as u32).to_le_bytes())
                .is_none()
            || s.write(
                manager + 0x964,
                &((STOCK_UNLOCKED + 1) as u32).to_le_bytes(),
            )
            .is_none()
        {
            // Restore the full original table, including its unused tail slot.
            let _ = s.write(manager + 0x40, &original);
            let _ = s.write(manager + 0x840, &(STOCK_COUNT as u32).to_le_bytes());
            let _ = s.write(manager + 0x964, &(STOCK_UNLOCKED as u32).to_le_bytes());
            return Err("station publication failed, attempted rollback");
        }
        self.published = published;
        self.station = station;
        self.original = original;
        self.manager = manager;
        HOOK_GATE.store(1, Ordering::Release);
        s.host.log(
            LogLevel::Info,
            "Added Custom Radio at index 22, retained all 22 original stations",
        );
        Ok(true)
    }
    fn restore(&self, s: &Services) {
        if self.station == 0 {
            return;
        }
        if let Some(_lock) = s.lock()
            && s.ptr(s.base + MANAGER) == Some(self.manager)
            && s.u32(self.manager + 0x840) == Some((STOCK_COUNT + 1) as u32)
            && s.u32(self.manager + 0x964) == Some((STOCK_UNLOCKED + 1) as u32)
        {
            let mut current = vec![0; TABLE_BYTES];
            if s.bytes(self.manager + 0x40, &mut current).is_some() && current == self.published {
                let _ = s.write(self.manager + 0x40, &self.original);
                let _ = s.write(self.manager + 0x840, &(STOCK_COUNT as u32).to_le_bytes());
                let _ = s.write(self.manager + 0x964, &(STOCK_UNLOCKED as u32).to_le_bytes());
            }
        }
        // The title may retain station/descriptor references; title allocations remain title-owned.
    }
}
