//! POSIX user accounting over the guest file namespace.

use core::ptr;

use crate::{
    lock::{fcntl_lock, Flock, F_OFD_SETLKW, F_RDLCK, F_WRLCK},
    pthread::Mutex,
    stat::{S_IFDIR, S_IFMT, S_IFREG},
    utmpx::{login_record, process_record, Utmpx, BOOT_TIME, EMPTY, NEW_TIME, OLD_TIME, RECORD_BYTES},
    EACCES, EEXIST, EFBIG, EILSEQ, EINTR, EINVAL, EIO, ENOENT, EPERM, O_CLOEXEC,
    O_CLOFORK, O_CREAT, O_DIRECTORY, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_RDWR, SEEK_SET,
};

const DIRECTORY: &[u8] = b"/tmp/.dcpu32-accounting";
const FILE: &[u8] = b"utmpx";
const SAFE_OPEN: u32 = O_CLOEXEC | O_CLOFORK | O_NOFOLLOW | O_NONBLOCK;
// Each slot has a one-byte selector followed by two versions of the record.
// A short overwrite leaves the previous version selected.
const SLOT_BYTES: usize = 1 + 2 * RECORD_BYTES;
const SLOT: i64 = SLOT_BYTES as i64;

#[derive(Clone, Copy)]
struct Cursor {
    next: i64,
    previous: Option<i64>,
}

impl Cursor {
    const START: Self = Self { next: 0, previous: None };

    fn found(&mut self, offset: i64) {
        self.next = offset + SLOT;
        self.previous = Some(offset);
    }
}

static LOCK: Mutex = Mutex::new();
static mut CURSOR: Cursor = Cursor::START;
static mut ENTRY: Utmpx = Utmpx::EMPTY;

pub(crate) fn reset_lock_in_child() {
    LOCK.reset_in_child();
    unsafe { ptr::addr_of_mut!(CURSOR).write(Cursor::START) };
}

fn with_cursor<T>(operation: impl FnOnce(&mut Cursor) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let result = operation(unsafe { &mut *ptr::addr_of_mut!(CURSOR) });
    let _ = LOCK.unlock();
    result
}

struct Descriptor(i32);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let _ = crate::close(self.0);
    }
}

struct Database {
    fd: Descriptor,
    size: i64,
}

impl Database {
    fn open(writing: bool) -> Result<Self, u32> {
        if writing && crate::geteuid()? != 0 {
            return Err(EPERM);
        }
        let directory_flags = O_RDONLY | O_DIRECTORY | SAFE_OPEN;
        let directory = Descriptor(match crate::open(DIRECTORY, directory_flags) {
            Err(ENOENT) if writing => {
                match crate::mkdir(DIRECTORY, 0o755) {
                    Ok(()) | Err(EEXIST) => {}
                    Err(errno) => return Err(errno),
                }
                crate::open(DIRECTORY, directory_flags)?
            }
            result => result?,
        });
        let stat = crate::fstat(directory.0)?;
        if stat.st_uid != 0 || stat.st_mode & S_IFMT != S_IFDIR || stat.st_mode & 0o022 != 0 {
            return Err(EACCES);
        }
        let access = if writing { O_RDWR | O_CREAT } else { O_RDONLY };
        let fd = Descriptor(crate::openat(directory.0, FILE, access | SAFE_OPEN, 0o644)?);
        let mut lock = Flock {
            l_type: if writing { F_WRLCK } else { F_RDLCK },
            l_whence: SEEK_SET as i16,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        let stat = crate::fstat(fd.0)?;
        if stat.st_uid != 0 || stat.st_mode & S_IFMT != S_IFREG
            || stat.st_mode & 0o022 != 0 || stat.st_nlink != 1
        {
            return Err(EACCES);
        }
        fcntl_lock(fd.0, F_OFD_SETLKW, &mut lock)?;
        let length = crate::fstat(fd.0)?.st_size;
        if length < 0 {
            return Err(EILSEQ);
        }
        let size = length - length % SLOT;
        if writing && size < length {
            crate::ftruncate(fd.0, size)?;
        }
        Ok(Self { fd, size })
    }

    fn read_exact(&self, mut offset: i64, mut output: &mut [u8]) -> Result<(), u32> {
        while !output.is_empty() {
            match crate::pread(self.fd.0, output, offset) {
                Ok(0) => return Err(EIO),
                Ok(count) => {
                    output = &mut output[count..];
                    offset += count as i64;
                }
                Err(EINTR) => continue,
                Err(errno) => return Err(errno),
            }
        }
        Ok(())
    }

    fn read(&self, offset: i64) -> Result<Utmpx, u32> {
        let mut slot = [0; SLOT_BYTES];
        self.read_exact(offset, &mut slot)?;
        let bank = bank_offset(slot[0])?;
        Utmpx::decode(slot[bank..bank + RECORD_BYTES].try_into().unwrap()).ok_or(EILSEQ)
    }

    fn find(&self, start: i64, matches: impl Fn(Utmpx) -> bool) -> Result<Option<(i64, Utmpx)>, u32> {
        let mut offset = start;
        while offset < self.size {
            let record = self.read(offset)?;
            if matches(record) {
                return Ok(Some((offset, record)));
            }
            offset += SLOT;
        }
        Ok(None)
    }

    fn write_exact(&self, mut offset: i64, mut input: &[u8]) -> Result<(), u32> {
        while !input.is_empty() {
            match crate::pwrite(self.fd.0, input, offset) {
                Ok(0) => return Err(EIO),
                Ok(count) => {
                    input = &input[count..];
                    offset += count as i64;
                }
                Err(EINTR) => continue,
                Err(errno) => return Err(errno),
            }
        }
        Ok(())
    }

    fn write(&self, offset: i64, record: Utmpx) -> Result<(), u32> {
        let bytes = record.encode();
        if offset == self.size {
            offset.checked_add(SLOT).ok_or(EFBIG)?;
            let mut slot = [0; SLOT_BYTES];
            slot[1..1 + RECORD_BYTES].copy_from_slice(&bytes);
            let result = self.write_exact(offset, &slot);
            if result.is_err() {
                let _ = crate::ftruncate(self.fd.0, self.size);
            }
            return result;
        }

        let mut selector = [0];
        self.read_exact(offset, &mut selector)?;
        selector[0] ^= 1;
        let bank = bank_offset(selector[0])? as i64;
        self.write_exact(offset + bank, &bytes)?;
        self.write_exact(offset, &selector)
    }
}

fn bank_offset(selector: u8) -> Result<usize, u32> {
    match selector {
        0 => Ok(1),
        1 => Ok(1 + RECORD_BYTES),
        _ => Err(EILSEQ),
    }
}

fn publish(record: Utmpx) -> *mut Utmpx {
    let output = ptr::addr_of_mut!(ENTRY);
    unsafe { output.write(record) };
    output
}

fn result_pointer(result: Result<*mut Utmpx, u32>) -> *mut Utmpx {
    result.unwrap_or_else(|errno| {
        super::failure(errno as i32);
        ptr::null_mut()
    })
}

fn search(matches: impl Fn(Utmpx) -> bool) -> *mut Utmpx {
    result_pointer(with_cursor(|cursor| {
        let db = match Database::open(false) {
            Ok(db) => db,
            Err(ENOENT) => return Ok(ptr::null_mut()),
            Err(errno) => return Err(errno),
        };
        if let Some((offset, record)) = db.find(cursor.next, matches)? {
            cursor.found(offset);
            Ok(publish(record))
        } else {
            *cursor = Cursor { next: db.size, previous: None };
            Ok(ptr::null_mut())
        }
    }))
}

// A C string field can fill its array, or end at a NUL with unspecified
// bytes after it. Read only the meaningful prefix of the caller's object.
unsafe fn field<const N: usize>(source: *const [u8; N]) -> [u8; N] {
    let mut field = [0; N];
    for (index, output) in field.iter_mut().enumerate() {
        let byte = unsafe { source.cast::<u8>().add(index).read() };
        if byte == 0 {
            break;
        }
        *output = byte;
    }
    field
}

#[no_mangle]
pub extern "C" fn setutxent() {
    let _ = with_cursor(|cursor| {
        *cursor = Cursor::START;
        Ok(())
    });
}

#[no_mangle]
pub extern "C" fn endutxent() {
    // Each operation releases its descriptor and record lock before returning.
    setutxent();
}

#[no_mangle]
pub extern "C" fn getutxent() -> *mut Utmpx {
    search(|_| true)
}

/// # Safety
/// id must be aligned with ut_type and, for a process type, ut_id initialized.
#[no_mangle]
pub unsafe extern "C" fn getutxid(id: *const Utmpx) -> *mut Utmpx {
    if id.is_null() {
        return result_pointer(Err(super::EFAULT as u32));
    }
    let kind = unsafe { ptr::addr_of!((*id).ut_type).read() };
    let key = if process_record(kind) {
        unsafe { field(ptr::addr_of!((*id).ut_id)) }
    } else {
        [0; 4]
    };
    search(|record| record.matches_id(kind, key))
}

/// # Safety
/// line must be aligned with ut_line initialized.
#[no_mangle]
pub unsafe extern "C" fn getutxline(line: *const Utmpx) -> *mut Utmpx {
    if line.is_null() {
        return result_pointer(Err(super::EFAULT as u32));
    }
    let line = unsafe { field(ptr::addr_of!((*line).ut_line)) };
    search(|record| record.matches_line(line))
}

unsafe fn copy_record(source: *const Utmpx) -> Result<Utmpx, u32> {
    if source.is_null() {
        return Err(super::EFAULT as u32);
    }
    let kind = unsafe { ptr::addr_of!((*source).ut_type).read() };
    let mut record = Utmpx { ut_type: kind, ..Utmpx::EMPTY };
    if process_record(kind) {
        record.ut_id = unsafe { field(ptr::addr_of!((*source).ut_id)) };
        record.ut_pid = unsafe { ptr::addr_of!((*source).ut_pid).read() };
        if login_record(kind) {
            record.ut_user = unsafe { field(ptr::addr_of!((*source).ut_user)) };
            record.ut_line = unsafe { field(ptr::addr_of!((*source).ut_line)) };
        }
    } else if !matches!(kind, EMPTY | BOOT_TIME | NEW_TIME | OLD_TIME) {
        return Err(EINVAL);
    }
    if kind != EMPTY {
        record.ut_tv = unsafe { ptr::addr_of!((*source).ut_tv).read() };
    }
    Ok(record)
}

/// # Safety
/// source must be aligned and the members meaningful for its ut_type initialized.
#[no_mangle]
pub unsafe extern "C" fn pututxline(source: *const Utmpx) -> *mut Utmpx {
    result_pointer(with_cursor(|cursor| {
        let record = unsafe { copy_record(source) }?;
        let db = Database::open(true)?;
        let matches = |entry: Utmpx| entry.matches_id(record.ut_type, record.ut_id);
        let offset = match cursor.previous.filter(|&offset| offset < db.size) {
            Some(offset) if matches(db.read(offset)?) => offset,
            _ => db.find(cursor.next, matches)?.map_or(db.size, |(offset, _)| offset),
        };
        db.write(offset, record)?;
        cursor.found(offset);
        Ok(publish(record))
    }))
}
