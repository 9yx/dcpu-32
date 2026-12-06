//! The native AAB register bank uses one POSIX key for each thread's storage.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::{AcqRel, Acquire, Relaxed}};

use dcpu32_user::{ffi::{calloc, free}, pthread::{keys, Once}};

const FROZEN: u32 = 1 << 31;
static BANK: AtomicU32 = AtomicU32::new(0);
static INITIALIZE_KEY: Once = Once::new();
static KEY: AtomicU32 = AtomicU32::new(0);
static KEY_READY: AtomicBool = AtomicBool::new(false);

pub(super) extern "C" fn allocate(count: u16) -> u16 {
    if count == 0 { return 0; }
    BANK.fetch_update(AcqRel, Acquire, |used| {
        let needed = used + u32::from(count);
        (needed <= u32::from(u16::MAX)).then_some(needed)
    }).ok().map_or(0, |used| used as u16 + 1)
}

fn key() -> Option<u32> {
    INITIALIZE_KEY.call(|| {
        if let Ok(key) = unsafe { keys::create(Some(free)) } {
            KEY.store(key, Relaxed);
            KEY_READY.store(true, Relaxed);
        }
    }).ok()?;
    KEY_READY.load(Relaxed).then(|| KEY.load(Relaxed))
}

fn register(index: u16) -> Option<(usize, usize)> {
    let count = (BANK.fetch_or(FROZEN, AcqRel) & !FROZEN) as usize;
    let offset = usize::from(index.checked_sub(1)?);
    (offset < count).then_some((offset, count))
}

pub(super) extern "C" fn get(index: u16) -> u32 {
    let Some((offset, _)) = register(index) else { return 0; };
    let Some(key) = key() else { return 0; };
    let data = keys::get(key).cast::<u32>();
    if data.is_null() { return 0; }
    unsafe { data.add(offset).read() }
}

pub(super) extern "C" fn set(index: u16, value: u32) -> u32 {
    let Some((offset, count)) = register(index) else { return 0; };
    let Some(key) = key() else { return 0; };
    let mut data = keys::get(key);
    if data.is_null() {
        if value == 0 { return 0; }
        data = calloc(count, core::mem::size_of::<u32>());
        if data.is_null() { return 0; }
        if unsafe { keys::set(key, data.cast::<c_void>()) }.is_err() {
            unsafe { free(data) };
            return 0;
        }
    }

    let slot = unsafe { data.cast::<u32>().add(offset) };
    unsafe { slot.replace(value) }
}
