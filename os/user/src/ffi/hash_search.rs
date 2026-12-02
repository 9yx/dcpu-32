//! Process-local POSIX hash table with stable entry addresses.

use core::{
    alloc::Layout,
    ffi::{c_char, c_int, c_void, CStr},
    mem::size_of,
    ptr,
};

use crate::{EEXIST, EINVAL, ENOMEM};

use super::{calloc, failure, free, strcmp};

const FIND: c_int = 0;
const ENTER: c_int = 1;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct HashEntry {
    pub key: *mut c_char,
    pub data: *mut c_void,
}

struct Table {
    slots: *mut HashEntry,
    mask: usize,
    remaining: usize,
}

// Each guest address space has one thread. These calls are not async-signal-safe.
static mut TABLE: Option<Table> = None;

#[no_mangle]
pub extern "C" fn hcreate(count: usize) -> c_int {
    let table = unsafe { &mut *ptr::addr_of_mut!(TABLE) };
    if table.is_some() {
        failure(EEXIST as c_int);
        return 0;
    }

    // Keep at least half the slots empty and avoid moving an occupied entry.
    let count = count.max(1);
    let Some(slots) = count
        .checked_mul(2)
        .and_then(usize::checked_next_power_of_two)
        .filter(|&slots| Layout::array::<HashEntry>(slots).is_ok())
    else {
        failure(ENOMEM as c_int);
        return 0;
    };
    let storage = calloc(slots, size_of::<HashEntry>()).cast::<HashEntry>();
    if storage.is_null() {
        return 0;
    }
    *table = Some(Table {
        slots: storage,
        mask: slots - 1,
        remaining: count,
    });
    1
}

#[no_mangle]
pub extern "C" fn hdestroy() {
    let table = unsafe { (&mut *ptr::addr_of_mut!(TABLE)).take() };
    if let Some(table) = table {
        unsafe { free(table.slots.cast()) };
    }
}

/// # Safety
/// The key must point to a readable NUL-terminated string. On insertion,
/// the caller must keep the key bytes valid and unchanged until destruction.
/// The returned entry is borrowed from the table. The caller may change its
/// data field, and must preserve its key and must not free the entry itself.
#[no_mangle]
pub unsafe extern "C" fn hsearch(item: HashEntry, action: c_int) -> *mut HashEntry {
    if !matches!(action, FIND | ENTER) {
        failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    let table = unsafe { &mut *ptr::addr_of_mut!(TABLE) };
    let Some(table) = table.as_mut() else { return ptr::null_mut() };
    let key = unsafe { CStr::from_ptr(item.key) };
    let hash = key.to_bytes().iter().fold(2_166_136_261_u32, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    let mut index = hash as usize & table.mask;
    loop {
        let slot = unsafe { table.slots.add(index) };
        let key = unsafe { (*slot).key };
        if key.is_null() {
            if action == FIND {
                return ptr::null_mut();
            }
            if table.remaining == 0 {
                failure(ENOMEM as c_int);
                return ptr::null_mut();
            }
            unsafe { slot.write(item) };
            table.remaining -= 1;
            return slot;
        }
        if unsafe { strcmp(item.key, key) } == 0 {
            return slot;
        }
        index = (index + 1) & table.mask;
    }
}
