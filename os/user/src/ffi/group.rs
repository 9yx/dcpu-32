//! C group lookup, including the aligned member-pointer table.
use core::{
    ffi::{c_char, c_int},
    mem::{align_of, size_of, MaybeUninit},
    ptr,
};

use crate::{accounts::{self, Cursor, Key}, ERANGE};

use super::account;

#[repr(C)]
pub struct Group {
    pub gr_name: *mut c_char,
    pub gr_passwd: *mut c_char,
    pub gr_gid: u32,
    pub gr_mem: *mut *mut c_char,
}

unsafe fn lookup(key: Key<'_>, buffer: *mut c_char, size: usize) -> Result<Option<Group>, u32> {
    let output = unsafe { account::output(buffer, size) }?;
    let Some((group, tail)) = accounts::lookup_group(key, output)? else {
        return Ok(None);
    };
    pack(group, tail, buffer).map(Some)
}

fn pack(
    group: accounts::Group<'_>, tail: &mut [MaybeUninit<u8>], buffer: *mut c_char,
) -> Result<Group, u32> {
    let name_bytes = group.name.to_bytes_with_nul().len();
    let mut offset = name_bytes + group.password.to_bytes_with_nul().len();
    let padding = tail.as_mut_ptr().align_offset(align_of::<*mut c_char>());
    let table = tail.get_mut(padding..).ok_or(ERANGE)?;
    let members = group.members().count();
    if members >= table.len() / size_of::<*mut c_char>() {
        return Err(ERANGE);
    }
    let table = table.as_mut_ptr().cast::<*mut c_char>();
    // The aligned tail is disjoint from the member strings and has room for
    // every pointer and the NULL terminator.
    unsafe {
        for (index, member) in group.members().enumerate() {
            table.add(index).write(buffer.wrapping_add(offset));
            offset += member.to_bytes_with_nul().len();
        }
        table.add(members).write(ptr::null_mut());
    }
    Ok(Group {
        gr_name: buffer,
        gr_passwd: buffer.wrapping_add(name_bytes),
        gr_gid: group.gid,
        gr_mem: table,
    })
}

/// # Safety
/// The name must be readable through its NUL. The other pointers must designate
/// disjoint writable regions for one record, size bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getgrnam_r(
    name: *const c_char, group: *mut Group, buffer: *mut c_char, size: usize, result: *mut *mut Group,
) -> c_int {
    unsafe { account::lookup_r(group, result, || lookup(account::name_key(name)?, buffer, size)) }
}

/// # Safety
/// The pointers must designate disjoint writable regions for one record, size
/// bytes and one result pointer.
#[no_mangle]
pub unsafe extern "C" fn getgrgid_r(
    gid: u32, group: *mut Group, buffer: *mut c_char, size: usize, result: *mut *mut Group,
) -> c_int {
    unsafe { account::lookup_r(group, result, || lookup(Key::Id(gid), buffer, size)) }
}

// Each guest address space has one thread, and these entry points are non-reentrant.
static mut CURSOR: Cursor = Cursor::new(accounts::GROUP);
static mut RECORD: MaybeUninit<Group> = MaybeUninit::uninit();
static mut BUFFER: *mut u8 = ptr::null_mut();

unsafe fn group_pointer(key: Result<Key<'_>, u32>) -> *mut Group {
    unsafe {
        account::lookup_owned(key, ptr::addr_of_mut!(RECORD), ptr::addr_of_mut!(BUFFER), |key, buffer, size| {
            lookup(key, buffer, size)
        })
    }
}

/// # Safety
/// The name must be readable through its NUL. The caller must serialize calls
/// to both non-reentrant group lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getgrnam(name: *const c_char) -> *mut Group {
    unsafe { group_pointer(account::name_key(name)) }
}

/// # Safety
/// The caller must serialize calls to both non-reentrant group lookup functions.
#[no_mangle]
pub unsafe extern "C" fn getgrgid(gid: u32) -> *mut Group {
    unsafe { group_pointer(Ok(Key::Id(gid))) }
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn getgrent() -> *mut Group {
    unsafe {
        account::next_owned(&mut *ptr::addr_of_mut!(CURSOR), ptr::addr_of_mut!(RECORD),
            ptr::addr_of_mut!(BUFFER), |fd, offset, buffer, size| {
                let output = account::output(buffer, size)?;
                let Some((group, tail, consumed)) = accounts::group_at(fd, offset, output)? else {
                    return Ok(None);
                };
                Ok(Some((pack(group, tail, buffer)?, consumed)))
            })
    }
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn setgrent() {
    super::status_result(unsafe { (&mut *ptr::addr_of_mut!(CURSOR)).rewind() });
}

/// # Safety
/// The caller must serialize access to the non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn endgrent() {
    super::status_result(unsafe { (&mut *ptr::addr_of_mut!(CURSOR)).end() });
}
