//! POSIX console logging through the system service.

use core::{
    ffi::{c_char, c_int, CStr, VaList},
    fmt::{self, Write},
    sync::atomic::{AtomicI32, Ordering::Relaxed},
};

use crate::{
    calendar::CivilTime,
    format::Output,
    protocol::{LOG_RECORD_MAX, SYSLOG_WRITE},
    pthread::Mutex,
};

const LOG_PID: c_int = 1;
const PRIORITY_BITS: c_int = 7;
const FACILITY_BITS: c_int = 0x03f8;
const TAG_MAX: usize = 63;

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

struct Record {
    bytes: [u8; LOG_RECORD_MAX],
    length: usize,
    truncated: bool,
}

impl Record {
    fn append(&mut self, data: &[u8]) {
        if self.truncated {
            return;
        }
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in data {
            let escape = [
                b'\\',
                b'x',
                HEX[(byte >> 4) as usize],
                HEX[(byte & 15) as usize],
            ];
            let data = if (b' '..=b'~').contains(&byte) {
                core::slice::from_ref(&byte)
            } else {
                &escape
            };
            if self.length + data.len() >= self.bytes.len() {
                // Leave room for the line ending and never split an escape.
                self.truncated = true;
                break;
            }
            self.bytes[self.length..self.length + data.len()].copy_from_slice(data);
            self.length += data.len();
        }
    }
}

impl fmt::Write for Record {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.append(text.as_bytes());
        Ok(())
    }
}

impl Output for Record {
    type Error = u32;

    fn bytes(&mut self, data: &[u8]) -> Result<(), u32> {
        self.append(data);
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        let count = count.min(LOG_RECORD_MAX - 1 - self.length);
        for _ in 0..count {
            self.append(core::slice::from_ref(&byte));
        }
        Ok(())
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
    let mut record = Record {
        bytes: [0; LOG_RECORD_MAX],
        length: 0,
        truncated: false,
    };
    let time =
        CivilTime::from_epoch((crate::time::realtime_micros().unwrap_or(0) / 1_000_000) as i64);
    let _ = write!(
        &mut record,
        "<{}>{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z ",
        facility | (priority & PRIORITY_BITS),
        time.year,
        time.month,
        time.day,
        time.hour,
        time.minute,
        time.second,
    );
    let name = if state.length == 0 {
        b"guest".as_slice()
    } else {
        &state.tag[..state.length]
    };
    record.append(name);
    if state.options & LOG_PID != 0 {
        if let Ok(pid) = crate::getpid() {
            let _ = write!(&mut record, "[{pid}]");
        }
    }
    record.append(b": ");
    let error = unsafe { CStr::from_ptr(super::strerror(error)) }.to_bytes();
    if unsafe { super::stdio::render_syslog(format, args, error, &mut record) }.is_ok() {
        record.bytes[record.length] = b'\n';
        let _ =
            crate::transport::call_read_buffer(SYSLOG_WRITE, 0, &record.bytes[..=record.length]);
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
