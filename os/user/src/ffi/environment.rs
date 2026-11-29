//! Access to the C process's current environment vector.
use core::{ffi::{c_char, c_int, CStr}, mem::size_of, ptr};

use crate::{allocator::{allocate, release, ALIGN}, EINVAL, ENOMEM};

use super::{allocation::grow_buffer, status_result};

/// The C startup entry initializes this from the startup block.
#[allow(non_upper_case_globals)]
#[no_mangle]
pub static mut environ: *mut *mut c_char = ptr::null_mut();

// Each address space has one thread. Environment mutation and access are
// not reentrant from signal handlers.
static mut STATE: Environment = Environment {
    storage: ptr::null_mut(),
    capacity: 0,
    observed: ptr::null_mut(),
    owned: ptr::null_mut(),
};

struct Environment {
    storage: *mut *mut c_char,
    capacity: usize,
    observed: *mut *mut c_char,
    owned: *mut OwnedString,
}

struct OwnedString {
    next: *mut OwnedString,
    length: usize,
}

impl OwnedString {
    unsafe fn text(owner: *mut Self) -> *mut c_char {
        unsafe { owner.add(1).cast() }
    }

    unsafe fn contains(owner: *mut Self, text: *const c_char) -> bool {
        let start = unsafe { Self::text(owner) }.addr();
        text.addr().wrapping_sub(start) < unsafe { (*owner).length }
    }
}

struct Replacement {
    text: *mut c_char,
    owner: *mut OwnedString,
}

impl Replacement {
    fn copy(name: &[u8], value: &[u8]) -> Result<Self, u32> {
        let length = name.len().checked_add(value.len())
            .and_then(|len| len.checked_add(2)).ok_or(ENOMEM)?;
        let size = size_of::<OwnedString>().checked_add(length).ok_or(ENOMEM)?;
        let owner = allocate(size, ALIGN).cast::<OwnedString>();
        if owner.is_null() {
            return Err(ENOMEM);
        }
        unsafe {
            owner.write(OwnedString { next: ptr::null_mut(), length });
            let text = OwnedString::text(owner);
            let bytes = text.cast::<u8>();
            ptr::copy_nonoverlapping(name.as_ptr(), bytes, name.len());
            bytes.add(name.len()).write(b'=');
            ptr::copy_nonoverlapping(value.as_ptr(), bytes.add(name.len() + 1), value.len());
            bytes.add(length - 1).write(0);
            Ok(Self { text, owner })
        }
    }
}

enum Removed {
    None,
    One(*mut c_char),
    Several,
}

impl Environment {
    /// Grow the owned pointer vector or adopt a caller-supplied vector by copy.
    /// The caller's current environment remains intact on failure.
    unsafe fn reserve(&mut self, current: *mut *mut c_char, count: usize) -> Result<*mut *mut c_char, u32> {
        let required = count.checked_add(2)
            .and_then(|len| len.checked_mul(size_of::<*mut c_char>())).ok_or(ENOMEM)?;
        if self.capacity >= required {
            if current != self.storage && count != 0 {
                // The caller may point environ into the owned vector.
                unsafe { ptr::copy(current, self.storage, count) };
            }
            return Ok(self.storage);
        }
        let old = if current == self.storage { current } else { ptr::null_mut() };
        let (storage, capacity) = unsafe { grow_buffer(old.cast(), required) }?;
        let storage = storage.cast();
        if current != self.storage {
            if count != 0 {
                unsafe { ptr::copy_nonoverlapping(current, storage, count) };
            }
            unsafe { release(self.storage.cast()) };
        }
        self.storage = storage;
        self.capacity = capacity;
        Ok(storage)
    }

    unsafe fn changed(&mut self, previous: *mut *mut c_char, removed: Removed) {
        let reassigned = previous != self.observed;
        self.observed = unsafe { environ };
        match if reassigned { Removed::Several } else { removed } {
            Removed::None => (),
            Removed::One(text) => unsafe { self.collect(Some(text)) },
            Removed::Several => unsafe { self.collect(None) },
        }
    }

    unsafe fn collect(&mut self, only: Option<*mut c_char>) {
        let mut position = &raw mut self.owned;
        while !unsafe { position.read() }.is_null() {
            let owner = unsafe { position.read() };
            if only.is_none_or(|text| unsafe { OwnedString::contains(owner, text) }) {
                // A caller can assign environ or use putenv with an alias into
                // an existing string. Keep the allocation while any slot uses it.
                let mut entry = unsafe { inherited_environment() };
                while !unsafe { entry.read() }.is_null()
                    && !unsafe { OwnedString::contains(owner, entry.read()) }
                {
                    entry = unsafe { entry.add(1) };
                }
                if unsafe { entry.read() }.is_null() {
                    unsafe {
                        position.write((*owner).next);
                        release(owner.cast());
                    }
                    if only.is_some() {
                        return;
                    }
                    continue;
                }
                if only.is_some() {
                    return;
                }
            }
            position = unsafe { &raw mut (*owner).next };
        }
    }
}

pub(super) unsafe fn inherited_environment() -> *const *const c_char {
    const EMPTY_ENV: &[*const c_char] = &[ptr::null()];
    let current = unsafe { environ };
    if current.is_null() {
        EMPTY_ENV.as_ptr()
    } else {
        current.cast()
    }
}

unsafe fn value<'a>(name: &[u8]) -> Option<&'a [u8]> {
    let mut entries = unsafe { inherited_environment() };
    loop {
        let entry = unsafe { entries.read() };
        if entry.is_null() {
            return None;
        }
        if let Some(found) = unsafe { entry_value(entry, name) } {
            return Some(found);
        }
        entries = unsafe { entries.add(1) };
    }
}

unsafe fn entry_value<'a>(entry: *const c_char, name: &[u8]) -> Option<&'a [u8]> {
    unsafe { CStr::from_ptr(entry) }.to_bytes().strip_prefix(name)?.strip_prefix(b"=")
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'=')
}

unsafe fn replace(
    name: &[u8], overwrite: bool, replacement: impl FnOnce() -> Result<Replacement, u32>,
) -> Result<(), u32> {
    let previous = unsafe { environ };
    let entries = unsafe { inherited_environment() };
    let mut index = 0;
    let old = loop {
        let entry = unsafe { entries.add(index).read() };
        if entry.is_null() || unsafe { entry_value(entry, name) }.is_some() {
            break entry.cast_mut();
        }
        index += 1;
    };
    if !overwrite && !old.is_null() {
        return Ok(());
    }
    let Replacement { text, owner } = replacement()?;
    let state = unsafe { &mut *(&raw mut STATE) };
    let removed = if old.is_null() {
        let vector = match unsafe { state.reserve(previous, index) } {
            Ok(vector) => vector,
            Err(error) => {
                unsafe { release(owner.cast()) };
                return Err(error);
            }
        };
        unsafe {
            vector.add(index).write(text);
            vector.add(index + 1).write(ptr::null_mut());
            environ = vector;
        }
        Removed::None
    } else {
        unsafe { previous.add(index).write(text) };
        Removed::One(old)
    };
    if !owner.is_null() {
        unsafe { (*owner).next = state.owned };
        state.owned = owner;
    }
    unsafe { state.changed(previous, removed) };
    Ok(())
}

unsafe fn remove(name: &[u8]) {
    let vector = unsafe { environ };
    if vector.is_null() {
        return;
    }
    let mut removed = Removed::None;
    let mut input = vector;
    let mut output = vector;
    loop {
        let entry = unsafe { input.read() };
        if entry.is_null() {
            if input != output {
                unsafe { output.write(ptr::null_mut()) };
            }
            break;
        }
        if unsafe { entry_value(entry, name) }.is_some() {
            removed = match removed {
                Removed::None => Removed::One(entry),
                _ => Removed::Several,
            };
        } else {
            if input != output {
                unsafe { output.write(entry) };
            }
            output = unsafe { output.add(1) };
        }
        input = unsafe { input.add(1) };
    }
    if !matches!(removed, Removed::None) {
        unsafe { (&mut *(&raw mut STATE)).changed(vector, removed) };
    }
}

pub(crate) unsafe fn caller_path<'a>() -> Option<&'a [u8]> {
    unsafe { value(b"PATH") }
}

/// # Safety
/// The name and the current environment contain readable C strings. The
/// result borrows the environment and the caller must not modify its bytes.
#[no_mangle]
pub unsafe extern "C" fn getenv(name: *const c_char) -> *mut c_char {
    if name.is_null() {
        return ptr::null_mut();
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !valid_name(name) {
        return ptr::null_mut();
    }
    unsafe { value(name) }.map_or(ptr::null_mut(), |found| found.as_ptr().cast_mut().cast())
}

// This value is immutable for the life of the image, including across fork.
static mut STARTUP_IDS_MATCH: Option<bool> = None;

/// # Safety
/// The name and environment must satisfy the same requirements as getenv.
#[no_mangle]
pub unsafe extern "C" fn secure_getenv(name: *const c_char) -> *mut c_char {
    let matches = match unsafe { STARTUP_IDS_MATCH } {
        Some(matches) => matches,
        None => match crate::client::startup_ids_match() {
            Ok(matches) => {
                unsafe { STARTUP_IDS_MATCH = Some(matches) };
                matches
            }
            Err(_) => return ptr::null_mut(),
        },
    };
    if matches { unsafe { getenv(name) } } else { ptr::null_mut() }
}

/// # Safety
/// Both arguments must be readable C strings. A non-null environ must
/// point to a writable, null-terminated vector of readable C strings.
#[no_mangle]
pub unsafe extern "C" fn setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int {
    status_result((|| {
        if name.is_null() || value.is_null() {
            return Err(EINVAL);
        }
        let name = unsafe { CStr::from_ptr(name) }.to_bytes();
        if !valid_name(name) {
            return Err(EINVAL);
        }
        unsafe {
            replace(name, overwrite != 0, || {
                Replacement::copy(name, CStr::from_ptr(value).to_bytes())
            })
        }
    })())
}

/// # Safety
/// The name is a C string and the current environment vector is writable.
#[no_mangle]
pub unsafe extern "C" fn unsetenv(name: *const c_char) -> c_int {
    status_result((|| {
        if name.is_null() {
            return Err(EINVAL);
        }
        let name = unsafe { CStr::from_ptr(name) }.to_bytes();
        if !valid_name(name) {
            return Err(EINVAL);
        }
        unsafe { remove(name) };
        Ok(())
    })())
}

/// # Safety
/// The string is NUL-terminated and remains alive while in the environment.
/// The current environment vector is writable.
#[no_mangle]
pub unsafe extern "C" fn putenv(string: *mut c_char) -> c_int {
    status_result((|| {
        if string.is_null() {
            return Err(EINVAL);
        }
        let text = unsafe { CStr::from_ptr(string) }.to_bytes();
        let separator = text.iter().position(|&byte| byte == b'=');
        let name = &text[..separator.unwrap_or(text.len())];
        if name.is_empty() {
            return Err(EINVAL);
        }
        if separator.is_some() {
            unsafe { replace(name, true, || Ok(Replacement { text: string, owner: ptr::null_mut() })) }
        } else {
            unsafe { remove(name) };
            Ok(())
        }
    })())
}
