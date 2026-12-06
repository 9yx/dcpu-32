//! Process-local cache of the parsed zone selected by TZ.

use core::{ffi::CStr, ptr, slice, sync::atomic::{AtomicPtr, Ordering}};
use crate::{
    allocator::{allocate, release, ALIGN},
    calendar::{load_named_zone, TimeZone},
    pthread::Mutex,
    PATH_MAX,
};

const ZONE_FILE_LIMIT: usize = 64 * 1024;

struct CachedZone {
    zone: TimeZone<'static>,
    name: [u8; PATH_MAX],
    name_len: usize,
    bytes: [u8; ZONE_FILE_LIMIT],
}

static LOCK: Mutex = Mutex::new();
static ACTIVE: AtomicPtr<CachedZone> = AtomicPtr::new(ptr::null_mut());

pub(super) fn reset_lock_in_child() {
    // The published allocation is complete even if another thread had
    // started loading a replacement when the process forked.
    LOCK.reset_in_child();
}

pub(super) fn with_caller_zone<R>(f: impl FnOnce(&TimeZone<'_>) -> R) -> R {
    let input = unsafe { super::super::getenv(c"TZ".as_ptr()) };
    if input.is_null() {
        return f(&TimeZone::UTC);
    }
    let bytes = unsafe { CStr::from_ptr(input) }.to_bytes();
    if let Some(zone) = TimeZone::parse(bytes) {
        return f(&zone);
    }
    let name = bytes.strip_prefix(b":").unwrap_or(bytes);
    LOCK.lock().expect("private timezone cache mutex");
    let mut active = ACTIVE.load(Ordering::Relaxed);
    let uncached = unsafe { active.as_ref() }.is_none_or(|old| &old.name[..old.name_len] != name);
    if uncached {
        active = load(name);
        if !active.is_null() {
            let previous = ACTIVE.swap(active, Ordering::Relaxed);
            if !previous.is_null() {
                // A different TZ invalidates the abbreviations of the old file.
                unsafe { release(previous.cast()) };
            }
        }
    }
    let result = f(unsafe { active.as_ref() }.map_or(&TimeZone::UTC, |entry| &entry.zone));
    LOCK.unlock().expect("private timezone cache mutex");
    result
}

fn load(name: &[u8]) -> *mut CachedZone {
    if name.len() > PATH_MAX {
        return ptr::null_mut();
    }
    let entry = allocate(core::mem::size_of::<CachedZone>(), ALIGN).cast::<CachedZone>();
    if entry.is_null() {
        return entry;
    }
    unsafe {
        // Initialize in place so the loader does not need a large thread stack.
        let bytes = ptr::addr_of_mut!((*entry).bytes).cast::<u8>();
        bytes.write_bytes(0, ZONE_FILE_LIMIT);
        let buffer = slice::from_raw_parts_mut(bytes, ZONE_FILE_LIMIT);
        let Ok(zone) = load_named_zone(name, buffer) else {
            release(entry.cast());
            return ptr::null_mut();
        };
        let key = ptr::addr_of_mut!((*entry).name).cast::<u8>();
        key.write_bytes(0, PATH_MAX);
        key.copy_from_nonoverlapping(name.as_ptr(), name.len());
        ptr::addr_of_mut!((*entry).name_len).write(name.len());
        ptr::addr_of_mut!((*entry).zone).write(zone);
    }
    entry
}
