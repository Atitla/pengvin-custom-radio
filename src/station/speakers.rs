//! Observe AUDIO::_PUSH_ENTITY_RADIO_OVERRIDE on 1.0.2.1. Only capture
//! handles here. The script tick checks object type, power and tuning.
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use pengvin_mod::hooks::Regs;

use super::{LIVE, Services, checksum};

const OVERRIDE: usize = 0x4bf73e0;
const LIMIT: usize = 32;
static GATE: AtomicU64 = AtomicU64::new(0);
static OBJECTS: Mutex<Vec<[u64; 2]>> = Mutex::new(Vec::new());

pub(super) fn stage(s: &Services) -> bool {
    let mut head = [0; 9];
    if OVERRIDE + head.len() > s.host.title_image_size() as usize
        || s.bytes(s.base + OVERRIDE, &mut head).is_none()
        || checksum(&head) != 0xefedce5452a577ac
    {
        return false;
    }
    // SAFETY: the first five verified bytes are push rsi and sub rsp, 0x40.
    // Listen before the first gameplay tick so we also see radios at load.
    let staged = unsafe {
        s.host.hooks().stage_entry(
            s.base + OVERRIDE,
            &head[..5],
            Some(observe),
            None,
            0,
            Some(&GATE),
        )
    };
    GATE.store(staged as u64, Ordering::Release);
    staged
}

pub(super) fn stop() {
    GATE.store(0, Ordering::Release);
    OBJECTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

unsafe extern "C" fn observe(_: usize, regs: *mut Regs) {
    let _ = std::panic::catch_unwind(|| {
        let live = LIVE.try_read().ok()?;
        let s = live.as_ref()?;
        // Win64 RCX points to the native context. Its first field points
        // to argument cells, and the count is a 32-bit field at +0x10.
        let context = unsafe { (*regs).rcx } as usize;
        if s.u32(context.checked_add(0x10)?)? < 2 {
            return None;
        }
        let args = s.ptr(context)?;
        let entity = [s.u64(args)?, s.u64(args.checked_add(8)?)?];
        if entity != [0; 2] {
            let mut list = OBJECTS.lock().ok()?;
            list.retain(|h| *h != entity);
            if list.len() == LIMIT {
                list.remove(0);
            }
            list.push(entity);
        }
        Some(())
    });
}

// Snapshot at most LIMIT handles. Release the hook's mutex before calling any natives.
pub(crate) fn handles() -> Vec<[u64; 2]> {
    OBJECTS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
