//! ISO C threads over the same runtime as POSIX pthreads.
use core::ffi::{c_int, c_void};

use super::{nanosleep, pthread_condition, pthread_mutex};
use crate::{
    pthread::{self, keys, Condvar, Mutex, Once},
    time::Timespec,
    EBUSY, ENOMEM, ETIMEDOUT,
};

const SUCCESS: c_int = 0;
const ERROR: c_int = 1;
const NOMEM: c_int = 2;
const BUSY: c_int = 3;
const TIMEDOUT: c_int = 4;
const RECURSIVE: c_int = 1;
const TIMED: c_int = 2;

fn status(result: c_int) -> c_int {
    if result == 0 { SUCCESS } else { ERROR }
}

#[no_mangle]
pub unsafe extern "C" fn thrd_create(
    thread: *mut u32, start: unsafe extern "C" fn(*mut c_void) -> c_int, argument: *mut c_void,
) -> c_int {
    if thread.is_null() {
        return ERROR;
    }
    match unsafe { pthread::create_c11(start, argument) } {
        Ok(id) => {
            unsafe { thread.write(id) };
            SUCCESS
        }
        Err(ENOMEM) => NOMEM,
        Err(_) => ERROR,
    }
}

#[no_mangle]
pub extern "C" fn thrd_current() -> u32 {
    pthread::thread_self()
}

#[no_mangle]
pub extern "C" fn thrd_equal(left: u32, right: u32) -> c_int {
    c_int::from(left == right)
}

#[no_mangle]
pub extern "C" fn thrd_detach(thread: u32) -> c_int {
    status(super::pthread_detach(thread))
}

#[no_mangle]
pub extern "C" fn thrd_exit(result: c_int) -> ! {
    match pthread::exit_worker(result as u32).expect("POSIX service rejected thread exit") {}
}

#[no_mangle]
pub unsafe extern "C" fn thrd_join(thread: u32, result: *mut c_int) -> c_int {
    match pthread::thread_join(thread) {
        Ok(value) => {
            if !result.is_null() {
                unsafe { result.write(value as c_int) };
            }
            SUCCESS
        }
        Err(_) => ERROR,
    }
}

#[no_mangle]
pub unsafe extern "C" fn thrd_sleep(duration: *const Timespec, remaining: *mut Timespec) -> c_int {
    unsafe { nanosleep(duration, remaining) }
}

#[no_mangle]
pub extern "C" fn thrd_yield() {
    let _ = crate::process::sched_yield();
}

#[no_mangle]
pub unsafe extern "C" fn call_once(flag: *const Once, function: unsafe extern "C" fn()) {
    unsafe { &*flag }.call(|| unsafe { function() }).expect("thread once failed");
}

#[no_mangle]
pub unsafe extern "C" fn tss_create(key: *mut u32, destructor: Option<keys::Destructor>) -> c_int {
    if key.is_null() {
        return ERROR;
    }
    status(unsafe { super::pthread_key_create(key, destructor) })
}

#[no_mangle]
pub extern "C" fn tss_delete(key: u32) {
    let _ = keys::delete(key);
}

#[no_mangle]
pub extern "C" fn tss_get(key: u32) -> *mut c_void {
    keys::get(key)
}

#[no_mangle]
pub unsafe extern "C" fn tss_set(key: u32, value: *mut c_void) -> c_int {
    status(unsafe { super::pthread_setspecific(key, value) })
}

#[no_mangle]
pub unsafe extern "C" fn mtx_init(mutex: *mut Mutex, kind: c_int) -> c_int {
    if mutex.is_null() || kind & !(RECURSIVE | TIMED) != 0 {
        return ERROR;
    }
    let initial = if kind & RECURSIVE != 0 { Mutex::recursive() } else { Mutex::new() };
    unsafe { mutex.write(initial) };
    SUCCESS
}

#[no_mangle]
pub unsafe extern "C" fn mtx_destroy(mutex: *mut Mutex) {
    let _ = unsafe { pthread_mutex::pthread_mutex_destroy(mutex) };
}

#[no_mangle]
pub unsafe extern "C" fn mtx_lock(mutex: *mut Mutex) -> c_int {
    status(unsafe { pthread_mutex::pthread_mutex_lock(mutex) })
}

#[no_mangle]
pub unsafe extern "C" fn mtx_trylock(mutex: *mut Mutex) -> c_int {
    match unsafe { pthread_mutex::pthread_mutex_trylock(mutex) } as u32 {
        EBUSY => BUSY,
        result => status(result as c_int),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mtx_timedlock(mutex: *mut Mutex, deadline: *const Timespec) -> c_int {
    timed_status(unsafe { pthread_mutex::pthread_mutex_timedlock(mutex, deadline) })
}

#[no_mangle]
pub unsafe extern "C" fn mtx_unlock(mutex: *mut Mutex) -> c_int {
    status(unsafe { pthread_mutex::pthread_mutex_unlock(mutex) })
}

#[no_mangle]
pub unsafe extern "C" fn cnd_init(cond: *mut Condvar) -> c_int {
    status(unsafe { pthread_condition::pthread_cond_init(cond, core::ptr::null()) })
}

#[no_mangle]
pub unsafe extern "C" fn cnd_destroy(cond: *mut Condvar) {
    let _ = unsafe { pthread_condition::pthread_cond_destroy(cond) };
}

#[no_mangle]
pub unsafe extern "C" fn cnd_signal(cond: *mut Condvar) -> c_int {
    status(unsafe { pthread_condition::pthread_cond_signal(cond) })
}

#[no_mangle]
pub unsafe extern "C" fn cnd_broadcast(cond: *mut Condvar) -> c_int {
    status(unsafe { pthread_condition::pthread_cond_broadcast(cond) })
}

#[no_mangle]
pub unsafe extern "C" fn cnd_wait(cond: *mut Condvar, mutex: *mut Mutex) -> c_int {
    status(unsafe { pthread_condition::pthread_cond_wait(cond, mutex) })
}

#[no_mangle]
pub unsafe extern "C" fn cnd_timedwait(cond: *mut Condvar, mutex: *mut Mutex, deadline: *const Timespec) -> c_int {
    timed_status(unsafe { pthread_condition::pthread_cond_timedwait(cond, mutex, deadline) })
}

fn timed_status(result: c_int) -> c_int {
    if result as u32 == ETIMEDOUT { TIMEDOUT } else { status(result) }
}
