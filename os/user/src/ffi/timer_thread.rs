//! Deliver timer events by starting detached user threads.

use core::{ffi::c_void, mem::{align_of, size_of}, ptr};
use crate::{
    allocator::{allocate, release},
    pthread::Mutex,
    signal::{sigprocmask, SigSet, SigValue, SIG_SETMASK},
    time::{create_thread_timer, nanosleep, timer_delete, timer_gettime, wait_thread_timer, SignalEvent, TimerId, Timespec},
    EAGAIN, EINTR, EINVAL, ENOMEM,
};
use dcpu32_os_abi::TIMER_MAX;
use super::PthreadAttr;

#[derive(Clone, Copy)]
struct Callback {
    function: extern "C" fn(SigValue),
    value: SigValue,
    mask: SigSet,
}

#[derive(Clone, Copy)]
struct Registration {
    id: TimerId,
    callback: Callback,
    attributes: PthreadAttr,
}

struct Registry {
    timers: [Option<Registration>; TIMER_MAX],
    running: bool,
}

impl Registry {
    const EMPTY: Self = Self { timers: [None; TIMER_MAX], running: false };

    fn prune_deleted(&mut self) {
        for timer in &mut self.timers {
            if timer.is_some_and(|entry| timer_gettime(entry.id) == Err(EINVAL)) {
                *timer = None;
            }
        }
    }

    fn available(&mut self) -> Result<usize, u32> {
        self.timers.iter().position(Option::is_none).or_else(|| {
            self.prune_deleted();
            self.timers.iter().position(Option::is_none)
        }).ok_or(EAGAIN)
    }
}

static LOCK: Mutex = Mutex::new();
static mut REGISTRY: Registry = Registry::EMPTY;

fn registry<T>(access: impl FnOnce(&mut Registry) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let result = access(unsafe { &mut *ptr::addr_of_mut!(REGISTRY) });
    LOCK.unlock()?;
    result
}

pub(crate) fn reset_in_child() {
    // The child has neither the parent's timers nor its dispatcher.
    unsafe { ptr::addr_of_mut!(REGISTRY).write(Registry::EMPTY) };
    LOCK.reset_in_child();
}

pub(super) unsafe fn create(clock: i32, event: *const SignalEvent) -> Result<TimerId, u32> {
    let function = unsafe { ptr::addr_of!((*event).sigev_notify_function).read() }.ok_or(EINVAL)?;
    let value = unsafe { ptr::addr_of!((*event).sigev_value).read() };
    let attributes = unsafe { ptr::addr_of!((*event).sigev_notify_attributes).read() }.cast::<PthreadAttr>();
    let attributes = if attributes.is_null() { PthreadAttr::default() } else { unsafe { attributes.read() } }
        .for_notification()?;
    let worker = PthreadAttr::default().for_notification()?;
    let mask = sigprocmask(SIG_SETMASK, Some(u32::MAX))?;
    let created = registry(|registry| {
        let slot = registry.available()?;
        let id = create_thread_timer(clock)?;
        if !registry.running {
            if let Err(error) = unsafe { worker.spawn(dispatch, ptr::null_mut()) } {
                let _ = timer_delete(id);
                return Err(error);
            }
            registry.running = true;
        }
        registry.timers[slot] = Some(Registration {
            id, callback: Callback { function, value, mask }, attributes,
        });
        Ok(id)
    });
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

unsafe extern "C" fn dispatch(_: *mut c_void) -> *mut c_void {
    loop {
        let id = match wait_thread_timer() {
            Ok(id) => id,
            Err(EINTR) => continue,
            Err(EINVAL) => {
                let stopped = registry(|registry| {
                    // A creator may have registered another timer since the
                    // kernel reported that there were no timers left.
                    registry.prune_deleted();
                    let empty = registry.timers.iter().all(Option::is_none);
                    if empty { registry.running = false; }
                    Ok(empty)
                });
                if stopped == Ok(false) { continue; }
                break;
            }
            Err(_) => {
                let _ = registry(|registry| {
                    registry.running = false;
                    Ok(())
                });
                break;
            }
        };
        let registration = registry(|registry| {
            Ok(registry.timers.iter_mut().flatten().find(|entry| entry.id == id).map(|entry| {
                let value = *entry;
                // A fixed stack address may be used for the first delivery.
                // Subsequent callbacks need their own stacks.
                entry.attributes.stack = ptr::null_mut();
                value
            }))
        });
        let Ok(Some(Registration { callback, attributes, .. })) = registration else { continue; };
        loop {
            match start(attributes, run_callback, callback) {
                Ok(()) => break,
                Err(EAGAIN | ENOMEM) => {
                    let _ = nanosleep(Timespec::new(0, 1_000_000), None);
                    if timer_gettime(id).is_err() { break; }
                }
                Err(_) => break,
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
