//! Process-local callbacks around the POSIX fork operation.

use core::{mem::size_of, ptr};

use crate::{allocator::{allocate, with_heap_lock, ALIGN}, fork_without_handlers, ENOMEM};

pub(crate) type Handler = unsafe extern "C" fn();

struct Registration {
    prepare: Option<Handler>,
    parent: Option<Handler>,
    child: Option<Handler>,
    previous: *mut Registration,
    next: *mut Registration,
}

// Registrations are appended under the heap lock and live until exec or exit.
static mut FIRST: *mut Registration = ptr::null_mut();
static mut LAST: *mut Registration = ptr::null_mut();

/// # Safety
/// Non-null callbacks must remain callable until process exit or exec.
pub(crate) unsafe fn register(
    prepare: Option<Handler>,
    parent: Option<Handler>,
    child: Option<Handler>,
) -> Result<(), u32> {
    if prepare.is_none() && parent.is_none() && child.is_none() {
        return Ok(());
    }
    let node = allocate(size_of::<Registration>(), ALIGN).cast::<Registration>();
    if node.is_null() {
        return Err(ENOMEM);
    }
    with_heap_lock(|| unsafe {
        let previous = LAST;
        node.write(Registration {
            prepare,
            parent,
            child,
            previous,
            next: ptr::null_mut(),
        });
        if previous.is_null() {
            FIRST = node;
        } else {
            (*previous).next = node;
        }
        LAST = node;
    });
    Ok(())
}

/// Duplicate the calling process, running any registered fork callbacks.
pub fn fork() -> Result<i32, u32> {
    let last = with_heap_lock(|| unsafe { LAST });
    if last.is_null() {
        return with_heap_lock(fork_without_handlers);
    }

    // Both branches use the same registration boundary. A callback can
    // register another handler for a future fork.
    let mut node = last;
    unsafe {
        while !node.is_null() {
            if let Some(handler) = (*node).prepare {
                handler();
            }
            node = (*node).previous;
        }
    }

    let result = with_heap_lock(fork_without_handlers);
    unsafe {
        let mut node = FIRST;
        loop {
            let handler = if result == Ok(0) { (*node).child } else { (*node).parent };
            if let Some(handler) = handler {
                handler();
            }
            if node == last {
                break;
            }
            node = (*node).next;
        }
    }
    result
}
