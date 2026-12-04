//! POSIX user accounting over the guest file namespace.

use core::ptr;

use crate::{
    pthread::Mutex,
    utmpx::{database::{Database, SLOT}, login_record, process_record, Utmpx, BOOT_TIME, EMPTY, NEW_TIME, OLD_TIME},
    EINVAL, ENOENT,
};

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
        let mut db = Database::open(true)?;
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
