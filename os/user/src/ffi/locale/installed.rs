//! File adapter for compiled locale categories.

use core::{ffi::CStr, mem::size_of, ptr, slice};

use crate::{
    locale_data::{DIRECTORY, MESSAGE_CATEGORY, MESSAGE_RECORD_MAX, Messages},
    pthread::Mutex,
    stat::{S_IFMT, S_IFREG},
    EFBIG, EINTR, EINVAL, ENAMETOOLONG, ENOENT, ENOMEM, ENOTDIR, O_NONBLOCK, O_RDONLY,
    PATH_MAX, close, fstat, open, read,
};

struct Record {
    next: *mut Record,
    length: usize,
}

static LOCK: Mutex = Mutex::new();
static mut RECORDS: *mut Record = ptr::null_mut();

pub(super) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

pub(super) fn messages(name: &[u8]) -> Result<Messages<'static>, u32> {
    if name == b"C" {
        return Ok(Messages::POSIX);
    }

    let variable = unsafe { super::super::getenv(c"LOCPATH".as_ptr()) };
    let search = if !variable.is_null() && crate::client::startup_ids_match() == Ok(true) {
        unsafe { CStr::from_ptr(variable) }.to_bytes()
    } else {
        b""
    };
    for root in search.split(|&byte| byte == b':').filter(|root| !root.is_empty())
        .chain(core::iter::once(DIRECTORY))
    {
        match load(root, name) {
            Ok(data) => return Ok(data),
            Err(ENOENT | ENOTDIR) => (),
            Err(error) => return Err(error),
        }
    }
    // A name can still select a gettext catalog without an LC_MESSAGES record.
    Ok(Messages::POSIX)
}

fn load(root: &[u8], name: &[u8]) -> Result<Messages<'static>, u32> {
    let mut path = [0; PATH_MAX];
    let mut length = 0usize;
    for field in [root, b"/", name, b"/", MESSAGE_CATEGORY] {
        let end = length.checked_add(field.len()).ok_or(ENAMETOOLONG)?;
        path.get_mut(length..end).ok_or(ENAMETOOLONG)?.copy_from_slice(field);
        length = end;
    }
    let fd = open(&path[..length], O_RDONLY | O_NONBLOCK)?;
    let mut record = [0; MESSAGE_RECORD_MAX + 1];
    let result = read_record(fd, &mut record);
    let closed = close(fd);
    let length = result?;
    closed?;

    let bytes = &record[..length];
    Messages::from_record(bytes).ok_or(EINVAL)?;
    LOCK.lock()?;
    let stored = unsafe { intern(bytes) };
    let unlocked = LOCK.unlock();
    let stored = stored?;
    unlocked?;
    Messages::from_record(stored).ok_or(EINVAL)
}

fn read_record(fd: i32, output: &mut [u8]) -> Result<usize, u32> {
    if fstat(fd)?.st_mode & S_IFMT != S_IFREG {
        return Err(EINVAL);
    }
    let mut length = 0;
    while length < output.len() {
        match read(fd, &mut output[length..]) {
            Ok(0) => return Ok(length),
            Ok(count) => length += count,
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
    Err(EFBIG)
}

// Keep immutable data for the lifetime of the process. Multiple locale
// objects, and C pointers returned by nl_langinfo, can share one record.
// Caller holds LOCK.
unsafe fn intern(bytes: &[u8]) -> Result<&'static [u8], u32> {
    unsafe {
        let mut current = RECORDS;
        while !current.is_null() {
            let existing = slice::from_raw_parts(current.add(1).cast(), (*current).length);
            if existing == bytes {
                return Ok(existing);
            }
            current = (*current).next;
        }

        let node = super::super::malloc(size_of::<Record>() + bytes.len()).cast::<Record>();
        if node.is_null() {
            return Err(ENOMEM);
        }
        node.write(Record { next: RECORDS, length: bytes.len() });
        let payload = node.add(1).cast::<u8>();
        ptr::copy_nonoverlapping(bytes.as_ptr(), payload, bytes.len());
        RECORDS = node;
        Ok(slice::from_raw_parts(payload, bytes.len()))
    }
}
