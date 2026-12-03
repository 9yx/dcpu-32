//! POSIX console logging through the system service.

use core::{
    ffi::{c_char, c_int, CStr, VaList},
    sync::atomic::{AtomicI32, Ordering::Relaxed},
};

use crate::{
    logging::{Record, TAG_MAX},
    pthread::Mutex,
};

const LOG_PID: c_int = 1;
const PRIORITY_BITS: c_int = 7;
const FACILITY_BITS: c_int = 0x03f8;

#[derive(Clone, Copy)]
struct Settings {
    tag: [u8; TAG_MAX],
    length: usize,
    options: c_int,
    facility: c_int,
}

impl Settings {
    const DEFAULT: Self = Self {
        tag: [0; TAG_MAX],
        length: 0,
        options: 0,
        facility: 8,
    };
}

static MASK: AtomicI32 = AtomicI32::new(0xff);
static LOCK: Mutex = Mutex::new();
static mut SETTINGS: Settings = Settings::DEFAULT;

pub(crate) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

fn settings<R>(apply: impl FnOnce(&mut Settings) -> R) -> Option<R> {
    LOCK.lock().ok()?;
    let result = apply(unsafe { &mut *(&raw mut SETTINGS) });
    let _ = LOCK.unlock();
    Some(result)
}

/// # Safety
/// A non-null identifier must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn openlog(ident: *const c_char, options: c_int, facility: c_int) {
    let name = if ident.is_null() {
        b"".as_slice()
    } else {
        unsafe { CStr::from_ptr(ident) }.to_bytes()
    };
    let length = name.len().min(TAG_MAX);
    let _ = settings(|state| {
        state.tag[..length].copy_from_slice(&name[..length]);
        state.length = length;
        state.options = options;
        if facility & !FACILITY_BITS == 0 {
            state.facility = facility;
        }
    });
}

#[no_mangle]
pub extern "C" fn closelog() {
    let _ = settings(|state| *state = Settings::DEFAULT);
}

#[no_mangle]
pub extern "C" fn setlogmask(mask: c_int) -> c_int {
    if mask == 0 {
        MASK.load(Relaxed)
    } else {
        MASK.swap(mask, Relaxed)
    }
}

unsafe fn emit(priority: c_int, format: *const c_char, args: &mut VaList<'_>, error: c_int) {
    if priority & !(FACILITY_BITS | PRIORITY_BITS) != 0
        || MASK.load(Relaxed) & (1 << (priority & PRIORITY_BITS)) == 0
    {
        return;
    }
    let Some(state) = settings(|state| *state) else {
        return;
    };
    let facility = if priority & FACILITY_BITS == 0 {
        state.facility
    } else {
        priority & FACILITY_BITS
    };
    let name = if state.length == 0 { b"guest" } else { &state.tag[..state.length] };
    let pid = (state.options & LOG_PID != 0).then(crate::getpid).and_then(Result::ok);
    let mut record = Record::new((facility | (priority & PRIORITY_BITS)) as u16, name, pid);
    let error = unsafe { CStr::from_ptr(super::strerror(error)) }.to_bytes();
    if unsafe { super::stdio::render_syslog(format, args, error, &mut record) }.is_ok() {
        let _ = record.send();
    }
}

/// # Safety
/// The format string and variadic arguments must satisfy the printf contract.
#[no_mangle]
pub unsafe extern "C" fn syslog(priority: c_int, format: *const c_char, mut args: ...) {
    let errno = super::__dcpu_errno_location();
    let saved = unsafe { errno.read() };
    unsafe {
        emit(priority, format, &mut args, saved);
        errno.write(saved);
    }
}
