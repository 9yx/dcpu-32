//! C bindings for lookup in the guest user database.
use core::{
    ffi::{c_char, c_int, CStr},
    mem::MaybeUninit,
    ptr,
};

use crate::accounts::{self, Cursor, Key};

use super::account;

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
    let bytes = unsafe { account::output(buffer, size) }?;
    Ok(accounts::passwd(key, bytes)?.map(|entry| Passwd::new(entry, buffer)))
}

/// # Safety
/// The name must be readable through its NUL. The other pointers must designate
/// disjoint writable regions for one record, size bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getpwnam_r(
    name: *const c_char, pwd: *mut Passwd, buffer: *mut c_char, size: usize, result: *mut *mut Passwd,
) -> c_int {
    unsafe { account::lookup_r(pwd, result, || lookup(account::name_key(name)?, buffer, size)) }
}

/// # Safety
/// The pointers must designate disjoint writable regions for one record, size
/// bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getpwuid_r(
    uid: u32, pwd: *mut Passwd, buffer: *mut c_char, size: usize, result: *mut *mut Passwd,
) -> c_int {
    unsafe { account::lookup_r(pwd, result, || lookup(Key::Id(uid), buffer, size)) }
}

// Each guest address space has one thread. These two entry points are
// non-reentrant and share the lifetime of the last successful lookup.
static mut CURSOR: Cursor = Cursor::new(accounts::PASSWD);
static mut RECORD: MaybeUninit<Passwd> = MaybeUninit::uninit();
static mut BUFFER: *mut u8 = ptr::null_mut();

unsafe fn account_pointer(key: Result<Key<'_>, u32>) -> *mut Passwd {
    unsafe {
        account::lookup_owned(key, ptr::addr_of_mut!(RECORD), ptr::addr_of_mut!(BUFFER), |key, buffer, size| {
            lookup(key, buffer, size)
        })
    }
}

/// # Safety
/// The name must be readable through its terminating NUL. The caller must
/// serialize calls to both non-reentrant lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getpwnam(name: *const c_char) -> *mut Passwd {
    unsafe { account_pointer(account::name_key(name)) }
}

/// # Safety
/// The caller must serialize calls to both non-reentrant lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getpwuid(uid: u32) -> *mut Passwd {
    unsafe { account_pointer(Ok(Key::Id(uid))) }
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn getpwent() -> *mut Passwd {
    unsafe {
        account::next_owned(&mut *ptr::addr_of_mut!(CURSOR), ptr::addr_of_mut!(RECORD),
            ptr::addr_of_mut!(BUFFER), |fd, offset, buffer, size| {
                let output = account::output(buffer, size)?;
                Ok(accounts::passwd_at(fd, offset, output)?
                    .map(|(entry, consumed)| (Passwd::new(entry, buffer), consumed)))
            })
    }
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn setpwent() {
    super::status_result(unsafe { (&mut *ptr::addr_of_mut!(CURSOR)).rewind() });
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn endpwent() {
    super::status_result(unsafe { (&mut *ptr::addr_of_mut!(CURSOR)).end() });
}
