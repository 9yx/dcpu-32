//! Runtime ports for the shared guest locale modules on a single console task.
use core::{
    ffi::{c_char, c_int, c_void, CStr},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};
#[path = "../src/ffi/ctype.rs"]
mod ctype;
#[path = "../src/ffi/langinfo.rs"]
mod langinfo;
#[path = "../src/ffi/locale.rs"]
mod locale;
#[path = "../src/ffi/multibyte.rs"]
mod multibyte;
#[path = "../src/ffi/wctype.rs"]
mod wctype;
#[path="../src/ffi/pattern.rs"]
mod pattern;
pub use pattern::FnmatchLocale;
pub use {ctype::*, langinfo::*, locale::*, multibyte::*, wctype::*};

#[path="../src/ffi/gettext.rs"]
mod gettext;
pub use gettext::*;
fn __dcpu_errno_location()->*mut i32 { &raw mut ERRNO }

pub fn wcwidth(value: i32) -> i32 {
    locale::columns()(value as u32)
}

// AArch64 has no DCPU-32 thread control block. Store a naturally aligned
// locale pointer separately, never at the 32-bit errno word offset.
static mut CURRENT: *mut Locale = ptr::null_mut();
static mut ERRNO: i32 = 0;
fn failure(error: c_int) -> isize {
    unsafe { ERRNO = error };
    -1
}
pub const LOCALE_NAME_BYTES: usize = 4096;
fn locale_name_buffer() -> Result<*mut u8, u32> {
    static mut BUFFER: [u8; LOCALE_NAME_BYTES] = [0; LOCALE_NAME_BYTES];
    Ok((&raw mut BUFFER).cast())
}

struct Mutex(AtomicBool);
impl Mutex {
    const fn new() -> Self {
        Self(AtomicBool::new(false))
    }
    fn lock(&self) -> Result<(), u32> {
        if self.0.swap(true, Ordering::Acquire) {
            Err(crate::EBUSY)
        } else {
            Ok(())
        }
    }
    fn unlock(&self) -> Result<(), u32> {
        self.0.store(false, Ordering::Release);
        Ok(())
    }
    fn reset_in_child(&self) {
        self.0.store(false, Ordering::Relaxed)
    }
}

fn malloc(size: usize) -> *mut c_void {
    crate::allocator::allocate(size, crate::allocator::ALIGN).cast()
}
unsafe fn free(p: *mut c_void) {
    unsafe { crate::allocator::release(p.cast()) }
}

const KEYS: [&[u8]; 9] = [
    b"LANG",
    b"LC_CTYPE",
    b"LC_COLLATE",
    b"LC_NUMERIC",
    b"LC_MONETARY",
    b"LC_TIME",
    b"LC_MESSAGES",
    b"LC_ALL",
    b"LOCPATH",
];

// Only PID 1 supplies the environment. The caller owns the pointer vector
// and keeps it alive for all guest calls, including setlocale and getenv.
static mut ENV: *const *const c_char = ptr::null();
pub(crate) fn running_command() -> bool {
    unsafe { !ENV.is_null() }
}

unsafe fn getenv(name: *const c_char) -> *mut c_char {
    let key = unsafe { CStr::from_ptr(name) }.to_bytes();
    let mut entry = unsafe { ENV };
    while !entry.is_null() && !unsafe { *entry }.is_null() {
        let value = unsafe { CStr::from_ptr(*entry) }.to_bytes();
        if value
            .strip_prefix(key)
            .is_some_and(|tail| tail.starts_with(b"="))
        {
            return unsafe { (*entry).add(key.len() + 1).cast_mut() };
        }
        entry = unsafe { entry.add(1) };
    }
    ptr::null_mut()
}

#[derive(Clone)]
#[repr(transparent)]
pub struct Environment([[u8; 97]; KEYS.len()]);

impl Default for Environment {
    fn default() -> Self {
        let mut env = Self([[0; 97]; KEYS.len()]);
        env.0[0][..12].copy_from_slice(b"LANG=C.UTF-8");
        let path = b"LOCPATH=/data/locale";
        env.0[8][..path.len()].copy_from_slice(path);
        env
    }
}

impl Environment {
    pub fn set(&mut self, entry: &[u8]) -> Result<(), u32> {
        let split = entry.iter().position(|&b| b == b'=').ok_or(crate::EINVAL)?;
        let index = KEYS
            .iter()
            .position(|&key| key == &entry[..split])
            .ok_or(crate::EINVAL)?;
        if entry.len() >= self.0[index].len() || entry.contains(&0) {
            return Err(crate::EINVAL);
        }
        let mut candidate = self.clone();
        candidate.0[index].fill(0);
        if entry.len() > split + 1 {
            candidate.0[index][..entry.len()].copy_from_slice(entry);
        }
        candidate.with(|_| ())?;
        *self = candidate;
        Ok(())
    }

    pub fn with<T>(&self, action: impl FnOnce(*const *const c_char) -> T) -> Result<T, u32> {
        if running_command() {
            return Err(crate::EBUSY);
        }
        let mut pointers = [ptr::null(); KEYS.len() + 1];
        for (dst, entry) in pointers.iter_mut().zip(self.0.iter().filter(|v| v[0] != 0)) {
            *dst = entry.as_ptr().cast();
        }
        unsafe { Self::with_vectors(pointers.as_ptr(),action) }
    }
    /// # Safety
    /// The null-terminated vector and its strings must live through action.
    pub unsafe fn with_vectors<T>(pointers:*const *const c_char,action:impl FnOnce(*const *const c_char)->T)->Result<T,u32>{
        if running_command(){return Err(crate::EBUSY);}
        unsafe { ENV = pointers };
        let result = if unsafe { setlocale(LC_ALL, c"".as_ptr()) }.is_null() {
            Err(crate::EINVAL)
        } else {
            Ok(action(pointers))
        };
        unsafe { ENV = ptr::null() };
        result
    }
}

#[path="dlfcn.rs"]
mod dlfcn;
pub use dlfcn::{dlopen,dlsym,dlclose,dlerror};
