// SPDX-License-Identifier: GPL-3.0-or-later
//! Adapted from PengVIn mods/spotify-radio/src/title.rs for the Rust SDK.
//! The title owns the receiver and station. We only supply the local audio.
mod label;
mod registry;
pub(crate) mod speakers;
pub mod wheel;

use std::sync::{
    Mutex, RwLock,
    atomic::{AtomicU64, Ordering},
};

use pengvin_mod::{Host, LogLevel};

use crate::receiver::Receiver;
use registry::Registry;

static HOOK_GATE: AtomicU64 = AtomicU64::new(0);
static LIVE: RwLock<Option<Game>> = RwLock::new(None);
const WKTT_KEY: u32 = 0x8aa15692;
pub const STATION_KEY: u32 = 0x4d4f4446; // MODF
pub const STOCK_UNLOCKED: usize = 22;

// Build 1.0.2.1 only. FNV-1a checks of the SDK example's contract sites.
// Recompute with tests/contracts.py. Instruction bytes come from the running title.
const LABEL_LOOKUP: usize = 0x4ffe10;
const WHEEL_LAYOUT: usize = 0x530d5e0;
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
];

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

#[derive(Clone, Copy)]
struct Game {
    host: Host,
    base: usize,
}

impl Game {
    fn verified_code(&self, rva: usize, len: usize, expected: u64) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; len];
        if rva + len > self.host.title_image_size() as usize
            || self.bytes(self.base + rva, &mut bytes).is_none()
            || checksum(&bytes) != expected
        {
            return Err(format!("Unsupported radio code at {rva:#x}"));
        }
        Ok(bytes)
    }

    fn bytes(&self, address: usize, out: &mut [u8]) -> Option<()> {
        self.host.memory().read(address, out).then_some(())
    }

    fn read<const N: usize>(&self, address: usize) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.bytes(address, &mut bytes)?;
        Some(bytes)
    }

    fn u8(&self, address: usize) -> Option<u8> {
        self.read(address).map(u8::from_le_bytes)
    }

    fn u16(&self, address: usize) -> Option<u16> {
        self.read(address).map(u16::from_le_bytes)
    }

    fn u32(&self, address: usize) -> Option<u32> {
        self.read(address).map(u32::from_le_bytes)
    }

    fn u64(&self, address: usize) -> Option<u64> {
        self.read(address).map(u64::from_le_bytes)
    }

    fn ptr(&self, address: usize) -> Option<usize> {
        self.read(address)
            .map(usize::from_le_bytes)
            .filter(|v| *v != 0)
    }

    // Private callers below use only the verified build's function signatures,
    // from a script tick or the host's shutdown callback (registry restoration).
    fn call(&self, rva: usize, args: &[u64]) -> Option<u64> {
        unsafe { self.host.memory().call_win64(self.base + rva, args) }.ok()
    }
}

pub struct Station {
    game: Game,
    registry: Mutex<Registry>,
}

impl Station {
    pub fn new(host: Host) -> Self {
        Self {
            game: Game {
                host,
                base: host.title_base(),
            },
            registry: Mutex::default(),
        }
    }

    pub fn stage(&self) -> Result<(), String> {
        let game = &self.game;
        let image_size = game.host.title_image_size() as usize;
        if game.base == 0 || game.base.checked_add(image_size).is_none() {
            return Err("Missing title image".into());
        }
        for &(rva, len, expected) in SITES {
            game.verified_code(rva, len, expected)?;
        }
        let layout = game.verified_code(WHEEL_LAYOUT, 8, 0x8cf4d7d89571d65b)?;
        let lookup = game.verified_code(LABEL_LOOKUP, 14, 0x17bd2e99a5abc620)?;

        // SAFETY: Both verified prefixes cover whole position-independent instructions.
        // Callbacks and the gate are static. LIVE synchronizes them with shutdown.
        let hooks = game.host.hooks();
        let stage = |rva, prefix: &[u8], before, after| unsafe {
            hooks.stage_entry(
                game.base + rva,
                prefix,
                Some(before),
                Some(after),
                0,
                Some(&HOOK_GATE),
            )
        };
        if !stage(LABEL_LOOKUP, &lookup[..5], label::before, label::after)
            || !stage(
                WHEEL_LAYOUT,
                &layout[..7],
                wheel::before_layout,
                wheel::after_layout,
            )
        {
            return Err("Could not stage station label and layout callbacks".into());
        }
        *LIVE.write().map_err(|_| "Station callbacks unavailable")? = Some(*game);
        if !speakers::stage(game) {
            game.host
                .log(LogLevel::Warn, "World radio detection unavailable");
        }
        Ok(())
    }

    pub fn ensure_registered(&self, receiver: &Receiver) -> Option<u32> {
        let game = &self.game;
        if !game.host.natives().on_script_thread() {
            return None;
        }
        let Ok(mut registry) = self.registry.lock() else {
            return None;
        };
        if registry.stopped {
            return None;
        }
        match registry.register(game, receiver) {
            Ok(index) => {
                HOOK_GATE.store(u64::from(index.is_some()), Ordering::Release);
                index
            }
            Err(e) => {
                HOOK_GATE.store(0, Ordering::Release);
                registry.stopped = true;
                game.host.log(LogLevel::Error, e);
                None
            }
        }
    }

    pub fn wheel_open(&self) -> bool {
        self.game.call(0x12ac20, &[]).is_some_and(|v| v as u8 != 0)
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        HOOK_GATE.store(0, Ordering::Release);
        *LIVE.write().unwrap_or_else(|e| e.into_inner()) = None;
        wheel::set_open(false);
        speakers::stop();
        self.registry
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .restore(&self.game);
    }
}
