//! Deliver timer events by starting detached user threads.

use core::{ffi::c_void, mem::{align_of, size_of}, ptr};
use crate::{
    allocator::{allocate, release},
    signal::{sigprocmask, SigSet, SigValue, SIG_SETMASK},
    time::{create_thread_timer, nanosleep, timer_delete, timer_gettime, wait_thread_timer, SignalEvent, TimerId, Timespec},
    EAGAIN, EINTR, EINVAL, ENOMEM,
};
use super::PthreadAttr;

#[derive(Clone, Copy)]
struct Callback {
    function: extern "C" fn(SigValue),
    value: SigValue,
    mask: SigSet,
}

struct Dispatcher {
    id: TimerId,
    callback: Callback,
    attributes: PthreadAttr,
}

pub(super) unsafe fn create(clock: i32, event: *const SignalEvent) -> Result<TimerId, u32> {
    let function = unsafe { ptr::addr_of!((*event).sigev_notify_function).read() }.ok_or(EINVAL)?;
    let value = unsafe { ptr::addr_of!((*event).sigev_value).read() };
    let attributes = unsafe { ptr::addr_of!((*event).sigev_notify_attributes).read() }.cast::<PthreadAttr>();
    let attributes = if attributes.is_null() { PthreadAttr::default() } else { unsafe { attributes.read() } }
        .for_notification()?;
    let worker = PthreadAttr::default().for_notification()?;
    let mask = sigprocmask(SIG_SETMASK, Some(u32::MAX))?;
    let created = (|| {
        let id = create_thread_timer(clock)?;
        let dispatcher = Dispatcher { id, callback: Callback { function, value, mask }, attributes };
        if let Err(error) = start(worker, dispatch, dispatcher) {
            let _ = timer_delete(id);
            return Err(error);
        }
        Ok(id)
    })();
    sigprocmask(SIG_SETMASK, Some(mask))?;
    created
}

fn start<T>(
    attributes: PthreadAttr, run: unsafe extern "C" fn(*mut c_void) -> *mut c_void, argument: T,
) -> Result<(), u32> {
    let stored = allocate(size_of::<T>(), align_of::<T>()).cast::<T>();
    if stored.is_null() { return Err(ENOMEM); }
    unsafe { stored.write(argument) };
    let result = unsafe { attributes.spawn(run, stored.cast()) };
    if result.is_err() {
        unsafe {
            stored.drop_in_place();
            release(stored.cast());
        }
    }
    result.map(|_| ())
}

unsafe fn take<T>(argument: *mut c_void) -> T {
    let value = unsafe { argument.cast::<T>().read() };
    unsafe { release(argument.cast()) };
    value
}

unsafe extern "C" fn dispatch(argument: *mut c_void) -> *mut c_void {
    let Dispatcher { id, callback, mut attributes } = unsafe { take(argument) };
    loop {
        match wait_thread_timer(id) {
            Err(EINTR) => continue,
            Err(_) => break,
            Ok(()) => (),
        }
        loop {
            match start(attributes, run_callback, callback) {
                Ok(()) => {
                    // A fixed stack address may be used for the first delivery.
                    // Subsequent callbacks need their own stacks.
                    attributes.stack = ptr::null_mut();
                    break;
                }
                Err(EAGAIN | ENOMEM) => {
                    let _ = nanosleep(Timespec::new(0, 1_000_000), None);
                    if timer_gettime(id).is_err() { return ptr::null_mut(); }
                }
                Err(_) => return ptr::null_mut(),
            }
        }
    }
    ptr::null_mut()
}

unsafe extern "C" fn run_callback(argument: *mut c_void) -> *mut c_void {
    let callback: Callback = unsafe { take(argument) };
    if sigprocmask(SIG_SETMASK, Some(callback.mask)).is_ok() {
        (callback.function)(callback.value);
    }
    ptr::null_mut()
}
