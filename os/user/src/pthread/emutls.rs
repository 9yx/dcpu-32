//! Process-wide LLVM emulated TLS runtime.

use core::{
    alloc::Layout,
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicPtr, AtomicUsize, Ordering::*},
};

use crate::{
    allocator::{allocate, release},
    signal::{sigfillset, sigprocmask, SIG_BLOCK, SIG_SETMASK},
};

#[repr(C)]
struct Control {
    size: usize,
    alignment: usize,
    index: AtomicUsize,
    template: *const u8,
}

pub(super) struct Entry {
    next: *mut Entry,
    index: usize,
    data: *mut u8,
}

static NEXT_INDEX: AtomicUsize = AtomicUsize::new(1);

fn index(control: &Control) -> usize {
    let current = control.index.load(Acquire);
    if current != 0 {
        return current;
    }
    let fresh = NEXT_INDEX
        .fetch_update(Relaxed, Relaxed, |index| index.checked_add(1))
        .unwrap_or_else(|_| crate::ffi::abort());
    control.index.compare_exchange(0, fresh, AcqRel, Acquire).err().unwrap_or(fresh)
}

fn lookup(head: &AtomicPtr<Entry>, index: usize) -> Option<*mut u8> {
    let mut node = head.load(Acquire);
    while let Some(entry) = unsafe { node.as_ref() } {
        if entry.index == index {
            return Some(entry.data);
        }
        node = entry.next;
    }
    None
}

fn initialize(head: &AtomicPtr<Entry>, index: usize, control: &Control) -> Option<*mut u8> {
    let value = Layout::from_size_align(control.size, control.alignment).ok()?;
    let (layout, offset) = Layout::new::<Entry>().extend(value).ok()?;
    let entry = allocate(layout.size(), layout.align()).cast::<Entry>();
    if entry.is_null() {
        return None;
    }
    unsafe {
        let data = entry.cast::<u8>().add(offset);
        if control.template.is_null() {
            data.write_bytes(0, control.size);
        } else {
            ptr::copy_nonoverlapping(control.template, data, control.size);
        }
        entry.write(Entry { next: head.load(Relaxed), index, data });
        head.store(entry, Release);
        Some(data)
    }
}

/// # Safety
/// The descriptor and its initializer must be live objects emitted by LLVM.
#[no_mangle]
pub(crate) unsafe extern "C" fn __emutls_get_address(control: *const c_void) -> *mut u8 {
    let control = unsafe { &*control.cast::<Control>() };
    let index = index(control);
    if let Ok(Some(head)) = super::keys::emutls_head(false) {
        if let Some(data) = lookup(head, index) {
            return data;
        }
    }

    // A handler can have initialized this variable between lookup and masking.
    let mask = sigprocmask(SIG_BLOCK, Some(sigfillset())).unwrap_or_else(|_| crate::ffi::abort());
    let data = super::keys::emutls_head(true)
        .ok()
        .flatten()
        .and_then(|head| lookup(head, index).or_else(|| initialize(head, index, control)));
    sigprocmask(SIG_SETMASK, Some(mask)).unwrap_or_else(|_| crate::ffi::abort());
    data.unwrap_or_else(|| crate::ffi::abort())
}

pub(super) unsafe fn destroy(head: &AtomicPtr<Entry>) {
    let mut entry = head.swap(ptr::null_mut(), AcqRel);
    while !entry.is_null() {
        let next = unsafe { (*entry).next };
        unsafe { release(entry.cast()) };
        entry = next;
    }
}
