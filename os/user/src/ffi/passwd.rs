//! C bindings for lookup in the guest user database.
use core::{
    ffi::{c_char, c_int, CStr},
    mem::MaybeUninit,
    ptr, slice,
};

use crate::{
    accounts::{self, Key},
    allocator::release,
    EINVAL, ENOMEM, ERANGE,
};

#[repr(C)]
pub struct Passwd {
    pub pw_name: *mut c_char,
    pub pw_passwd: *mut c_char,
    pub pw_uid: u32,
    pub pw_gid: u32,
    pub pw_gecos: *mut c_char,
    pub pw_dir: *mut c_char,
    pub pw_shell: *mut c_char,
}

impl Passwd {
    fn new(entry: accounts::Passwd<'_>, buffer: *mut c_char) -> Self {
        let mut offset = 0;
        let mut field = |value: &CStr| {
            let address = buffer.wrapping_add(offset);
            offset += value.to_bytes_with_nul().len();
            address
        };
        Self {
            pw_name: field(entry.name),
            pw_passwd: field(entry.password),
            pw_uid: entry.uid,
            pw_gid: entry.gid,
            pw_gecos: field(entry.gecos),
            pw_dir: field(entry.home),
            pw_shell: field(entry.shell),
        }
    }
}

unsafe fn lookup(key: Key<'_>, buffer: *mut c_char, size: usize) -> Result<Option<Passwd>, u32> {
    let bytes = if size == 0 {
        &mut []
    } else {
        if buffer.is_null() || size > isize::MAX as usize {
            return Err(EINVAL);
        }
        unsafe { slice::from_raw_parts_mut(buffer.cast::<MaybeUninit<u8>>(), size) }
    };
    Ok(accounts::passwd(key, bytes)?.map(|entry| Passwd::new(entry, buffer)))
}

unsafe fn lookup_r(
    key: Key<'_>, pwd: *mut Passwd, buffer: *mut c_char, size: usize, result: *mut *mut Passwd,
) -> c_int {
    match unsafe { lookup(key, buffer, size) } {
        Ok(Some(entry)) => {
            unsafe {
                pwd.write(entry);
                result.write(pwd);
            }
            0
        }
        Ok(None) => 0,
        Err(error) => error as c_int,
    }
}

/// # Safety
/// The name must be readable through its NUL. The other pointers must designate
/// disjoint writable regions for one record, size bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getpwnam_r(
    name: *const c_char, pwd: *mut Passwd, buffer: *mut c_char, size: usize, result: *mut *mut Passwd,
) -> c_int {
    if result.is_null() {
        return EINVAL as c_int;
    }
    unsafe { result.write(ptr::null_mut()) };
    if name.is_null() || pwd.is_null() {
        return EINVAL as c_int;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    unsafe { lookup_r(Key::Login(name), pwd, buffer, size, result) }
}

/// # Safety
/// The pointers must designate disjoint writable regions for one record, size
/// bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getpwuid_r(
    uid: u32, pwd: *mut Passwd, buffer: *mut c_char, size: usize, result: *mut *mut Passwd,
) -> c_int {
    if result.is_null() {
        return EINVAL as c_int;
    }
    unsafe { result.write(ptr::null_mut()) };
    if pwd.is_null() {
        return EINVAL as c_int;
    }
    unsafe { lookup_r(Key::Id(uid), pwd, buffer, size, result) }
}

// Each guest address space has one thread. These two entry points are
// non-reentrant and share the lifetime of the last successful lookup.
static mut RECORD: MaybeUninit<Passwd> = MaybeUninit::uninit();
static mut BUFFER: *mut u8 = ptr::null_mut();

fn lookup_static(key: Key<'_>) -> Result<Option<*mut Passwd>, u32> {
    // The name can point into the previous result. Keep its storage live until
    // the lookup has finished and replace it only when a new record is found.
    let mut buffer = ptr::null_mut();
    let mut needed = 128;
    let found = loop {
        let (grown, size) = match unsafe { super::allocation::grow_buffer(buffer, needed) } {
            Ok(value) => value,
            Err(error) => break Err(error),
        };
        buffer = grown;
        match unsafe { lookup(key, buffer.cast(), size) } {
            Err(ERANGE) if size < isize::MAX as usize => needed = size + 1,
            Err(ERANGE) => break Err(ENOMEM),
            result => break result,
        }
    };
    match found {
        Ok(Some(entry)) => {
            let record = ptr::addr_of_mut!(RECORD).cast::<Passwd>();
            unsafe {
                release(BUFFER);
                BUFFER = buffer;
                record.write(entry);
            }
            Ok(Some(record))
        }
        result => {
            unsafe { release(buffer) };
            result.map(|_| None)
        }
    }
}

fn account_pointer(key: Key<'_>) -> *mut Passwd {
    match lookup_static(key) {
        Ok(record) => record.unwrap_or(ptr::null_mut()),
        Err(error) => {
            super::failure(error as c_int);
            ptr::null_mut()
        }
    }
}

/// # Safety
/// The name must be readable through its terminating NUL. The caller must
/// serialize calls to both non-reentrant lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getpwnam(name: *const c_char) -> *mut Passwd {
    if name.is_null() {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    account_pointer(Key::Login(unsafe { CStr::from_ptr(name) }.to_bytes()))
}

/// # Safety
/// The caller must serialize calls to both non-reentrant lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getpwuid(uid: u32) -> *mut Passwd {
    account_pointer(Key::Id(uid))
}
