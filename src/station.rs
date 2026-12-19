// SPDX-License-Identifier: GPL-3.0-or-later
//! Adapted from PengVIn mods/spotify-radio/src/title.rs for the Rust 1.4 SDK.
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

use registry::Registry;

static HOOK_GATE: AtomicU64 = AtomicU64::new(0);
static LIVE: RwLock<Option<Services>> = RwLock::new(None);
const WKTT_KEY: u32 = 0x8aa15692;
pub const STATION_KEY: u32 = 0x4d4f4446; // MODF
pub const STOCK_UNLOCKED: usize = 22;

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
    services: Services,
    registry: Mutex<Registry>,
}

impl Station {
    pub fn new(host: Host) -> Result<Self, String> {
        Ok(Self {
            services: Services {
                host,
                base: host.title_base(),
            },
            registry: Mutex::new(Registry::new(host)?),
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
        let Ok(mut registry) = self.registry.lock() else {
            return false;
        };
        if registry.stopped {
            return false;
        }
        match registry.register(s) {
            Ok(ready) => ready,
            Err(e) => {
                HOOK_GATE.store(0, Ordering::Release);
                registry.stopped = true;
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
