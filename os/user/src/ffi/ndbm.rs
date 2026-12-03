//! POSIX ndbm handles backed by positioned I/O through the guest POSIX client.

use core::{
    ffi::{c_char, c_int, c_uint, c_void, CStr},
    mem::{align_of, size_of},
    ptr, slice,
};

use crate::{
    allocator::{allocate, release, Buffer},
    ndbm::{Record, HEADER, MAGIC, MAX_PAIR},
    protocol::PATH_MAX,
    stat::{S_IFMT, S_IFREG},
    EBADF, EBUSY, EFBIG, EILSEQ, EINTR, EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOMEM,
    O_ACCMODE, O_CLOEXEC, O_CREAT, O_DSYNC, O_EXCL, O_NONBLOCK, O_RDONLY, O_RDWR, O_RSYNC, O_SYNC,
    O_TRUNC, O_WRONLY,
};

const DBM_INSERT: c_int = 0;
const DBM_REPLACE: c_int = 1;

#[repr(C)]
pub struct Datum {
    dptr: *mut c_void,
    dsize: usize,
}

impl Datum {
    const MISSING: Self = Self { dptr: ptr::null_mut(), dsize: 0 };

    // The ABI caller supplies readable storage for dsize bytes.
    unsafe fn bytes(&self) -> Result<&[u8], u32> {
        if self.dsize > MAX_PAIR {
            Err(EFBIG)
        } else if self.dsize == 0 {
            Ok(&[])
        } else if self.dptr.is_null() {
            Err(super::EFAULT as u32)
        } else {
            Ok(unsafe { slice::from_raw_parts(self.dptr.cast(), self.dsize) })
        }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    start: usize,
    key: usize,
    offset: i64,
    value: usize,
}

impl Entry {
    fn key(self, keys: &[u8]) -> &[u8] {
        if self.key == 0 { &[] } else { &keys[self.start..self.start + self.key] }
    }
}

pub struct Db {
    fd: i32,
    access: u32,
    length: i64,
    entries: Buffer<Entry>,
    keys: Buffer<u8>,
    result: Buffer<u8>,
    next: usize,
    error: bool,
}

impl Drop for Db {
    fn drop(&mut self) {
        let _ = crate::close(self.fd);
    }
}

impl Db {
    fn load(fd: i32, access: u32) -> Result<Self, u32> {
        let mut db = Self {
            fd, access, length: 0, entries: Buffer::new(), keys: Buffer::new(),
            result: Buffer::new(), next: 0, error: false,
        };
        let stat = crate::fstat(fd)?;
        if stat.st_mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        let mut key = [0; MAX_PAIR];
        while db.length < stat.st_size {
            let remaining = stat.st_size - db.length;
            let mut header = [0; HEADER];
            let count = remaining.min(HEADER as i64) as usize;
            read_exact(fd, &mut header[..count], db.length)?;
            if count < HEADER {
                let magic = count.min(MAGIC.len());
                if header[..magic] != MAGIC[..magic] {
                    return Err(EILSEQ);
                }
                break;
            }
            let record = Record::decode(header)?;
            if record.len() as i64 > remaining {
                break;
            }
            read_exact(fd, &mut key[..record.key], db.length + HEADER as i64)?;
            let found = db.find(&key[..record.key]);
            if let Some(value) = record.value {
                let offset = db.length + (HEADER + record.key) as i64;
                db.put(found, &key[..record.key], offset, value, |_, _| Ok(()))?;
            } else if let Ok(index) = found {
                db.remove(index);
            }
            db.length += record.len() as i64;
        }
        if db.length < stat.st_size && access != O_RDONLY {
            if crate::fstat(fd)?.st_size != stat.st_size {
                return Err(EBUSY);
            }
            crate::ftruncate(fd, db.length)?;
        }
        Ok(db)
    }

    fn fail(&mut self, errno: u32) -> c_int {
        self.error = true;
        super::failure(errno as c_int);
        -1
    }

    fn find(&self, key: &[u8]) -> Result<usize, usize> {
        self.entries.binary_search_by(|entry| entry.key(&self.keys).cmp(key))
    }

    fn remove(&mut self, index: usize) {
        let removed = self.entries[index];
        let end = self.entries.len() - 1;
        self.entries.copy_within(index + 1.., index);
        self.entries.truncate(end);
        if removed.key != 0 {
            self.keys.copy_within(removed.start + removed.key.., removed.start);
            let remaining = self.keys.len() - removed.key;
            self.keys.truncate(remaining);
            for entry in self.entries.iter_mut() {
                if entry.start >= removed.start + removed.key {
                    entry.start -= removed.key;
                }
            }
        }
        self.next = 0;
    }

    fn put(
        &mut self,
        found: Result<usize, usize>,
        key: &[u8],
        offset: i64,
        value: usize,
        persist: impl FnOnce(&mut Self, &[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        match found {
            Ok(index) => {
                persist(self, key)?;
                let entry = &mut self.entries[index];
                entry.offset = offset;
                entry.value = value;
            }
            Err(index) => {
                let used = self.keys.len();
                let end = self.entries.len();
                let entry = Entry { start: used, key: key.len(), offset, value };
                self.keys.extend(key)?;
                if let Err(errno) = self.entries.extend(&[entry]).and_then(|()| persist(self, key)) {
                    self.keys.truncate(used);
                    self.entries.truncate(end);
                    return Err(errno);
                }
                self.entries.copy_within(index..end, index + 1);
                self.entries[index] = entry;
            }
        }
        self.next = 0;
        Ok(())
    }

    fn append(&mut self, record: Record, key: &[u8], value: &[u8]) -> Result<(), u32> {
        if crate::fstat(self.fd)?.st_size != self.length {
            return Err(EBUSY);
        }
        let end = self.length.checked_add(record.len() as i64).ok_or(EFBIG)?;
        let mut frame = [0; HEADER + MAX_PAIR];
        frame[..HEADER].copy_from_slice(&record.encode());
        frame[HEADER..HEADER + key.len()].copy_from_slice(key);
        frame[HEADER + key.len()..record.len()].copy_from_slice(value);
        let mut written = 0;
        while written < record.len() {
            let result = crate::pwrite(self.fd, &frame[written..record.len()], self.length + written as i64);
            let errno = match result {
                Ok(0) => EIO,
                Ok(count) => {
                    written += count;
                    continue;
                }
                Err(EINTR) => continue,
                Err(errno) => errno,
            };
            // Synchronized I/O can report a sync error after extending the file.
            let _ = crate::ftruncate(self.fd, self.length);
            return Err(errno);
        }
        self.length = end;
        Ok(())
    }

    fn copy_key(&mut self) -> Result<Datum, u32> {
        if self.access == O_WRONLY {
            return Err(EBADF);
        }
        let Some(entry) = self.entries.get(self.next).copied() else {
            return Ok(Datum::MISSING);
        };
        let key = entry.key(&self.keys);
        self.result.truncate(0);
        self.result.extend(key)?;
        self.next += 1;
        self.datum(key.len())
    }

    fn datum(&mut self, len: usize) -> Result<Datum, u32> {
        // A matched empty datum is distinct from a missing key.
        if len == 0 {
            self.result.extend(&[0])?;
        }
        Ok(Datum { dptr: self.result.as_mut_ptr().cast(), dsize: len })
    }

    fn fetch(&mut self, key: &[u8]) -> Result<Datum, u32> {
        if self.access == O_WRONLY {
            return Err(EBADF);
        }
        let Ok(index) = self.find(key) else {
            return Ok(Datum::MISSING);
        };
        let entry = self.entries[index];
        self.result.truncate(0);
        self.result.extend(&[0; MAX_PAIR][..entry.value])?;
        read_exact(self.fd, &mut self.result, entry.offset)?;
        self.datum(entry.value)
    }
}

fn read_exact(fd: i32, mut bytes: &mut [u8], mut position: i64) -> Result<(), u32> {
    while !bytes.is_empty() {
        let count = match crate::pread(fd, bytes, position) {
            Err(EINTR) => continue,
            result => result?,
        };
        if count == 0 {
            return Err(EIO);
        }
        bytes = &mut bytes[count..];
        position += count as i64;
    }
    Ok(())
}

fn open(path: &[u8], flags: u32, mode: u32) -> Result<*mut Db, u32> {
    let access = flags & O_ACCMODE;
    let allowed = O_ACCMODE | O_CLOEXEC | O_CREAT | O_DSYNC | O_EXCL | O_RSYNC | O_SYNC | O_TRUNC;
    if flags & !allowed != 0 || !matches!(access, O_RDONLY | O_WRONLY | O_RDWR)
        || (access == O_RDONLY && flags & O_TRUNC != 0)
    {
        return Err(EINVAL);
    }
    if path.is_empty() {
        return Err(ENOENT);
    }
    let mut name = [0; PATH_MAX];
    if path.len() > name.len() - 4 {
        return Err(ENAMETOOLONG);
    }
    name[..path.len()].copy_from_slice(path);
    name[path.len()..path.len() + 3].copy_from_slice(b".db");
    let file_access = if access == O_WRONLY { O_RDWR } else { access };
    let fd = crate::client::open_mode_internal(&name[..path.len() + 3], (flags & !O_ACCMODE) | file_access | O_NONBLOCK, mode)?;
    let db = Db::load(fd, access)?;
    let handle = allocate(size_of::<Db>(), align_of::<Db>()).cast::<Db>();
    if handle.is_null() {
        return Err(ENOMEM);
    }
    unsafe { handle.write(db) };
    Ok(handle)
}

/// # Safety
/// file must be a readable C string.
#[no_mangle]
pub unsafe extern "C" fn dbm_open(file: *const c_char, flags: c_int, mode: c_uint) -> *mut Db {
    let result = if file.is_null() {
        Err(super::EFAULT as u32)
    } else {
        open(unsafe { CStr::from_ptr(file) }.to_bytes(), flags as u32, mode)
    };
    result.unwrap_or_else(|errno| {
        super::failure(errno as c_int);
        ptr::null_mut()
    })
}

/// # Safety
/// db must be a live handle. All other calls require exclusive access to it
/// and data supplied by the caller must remain readable for each call.
#[no_mangle]
pub unsafe extern "C" fn dbm_close(db: *mut Db) {
    unsafe {
        db.drop_in_place();
        release(db.cast());
    }
}

#[no_mangle]
pub unsafe extern "C" fn dbm_error(db: *mut Db) -> c_int {
    unsafe { c_int::from((*db).error) }
}

#[no_mangle]
pub unsafe extern "C" fn dbm_clearerr(db: *mut Db) -> c_int {
    unsafe { (*db).error = false };
    0
}

fn datum_or_error(db: &mut Db, result: Result<Datum, u32>) -> Datum {
    result.unwrap_or_else(|errno| {
        db.fail(errno);
        Datum::MISSING
    })
}

#[no_mangle]
pub unsafe extern "C" fn dbm_fetch(db: *mut Db, key: Datum) -> Datum {
    let db = unsafe { &mut *db };
    let result = unsafe { key.bytes() }.and_then(|key| db.fetch(key));
    datum_or_error(db, result)
}

#[no_mangle]
pub unsafe extern "C" fn dbm_firstkey(db: *mut Db) -> Datum {
    unsafe {
        (*db).next = 0;
        dbm_nextkey(db)
    }
}

#[no_mangle]
pub unsafe extern "C" fn dbm_nextkey(db: *mut Db) -> Datum {
    let db = unsafe { &mut *db };
    let result = db.copy_key();
    datum_or_error(db, result)
}

#[no_mangle]
pub unsafe extern "C" fn dbm_store(db: *mut Db, key: Datum, value: Datum, mode: c_int) -> c_int {
    let db = unsafe { &mut *db };
    let result = (|| {
        if db.access == O_RDONLY {
            return Err(EBADF);
        }
        if !matches!(mode, DBM_INSERT | DBM_REPLACE) {
            return Err(EINVAL);
        }
        let key = unsafe { key.bytes()? };
        let found = db.find(key);
        if found.is_ok() && mode == DBM_INSERT {
            return Ok(1);
        }
        let value = unsafe { value.bytes()? };
        let record = Record::new(key.len(), Some(value.len()))?;
        let offset = db.length.checked_add((HEADER + key.len()) as i64).ok_or(EFBIG)?;
        db.put(found, key, offset, value.len(), |db, key| db.append(record, key, value))?;
        Ok(0)
    })();
    result.unwrap_or_else(|errno| db.fail(errno))
}

#[no_mangle]
pub unsafe extern "C" fn dbm_delete(db: *mut Db, key: Datum) -> c_int {
    let db = unsafe { &mut *db };
    let result = (|| {
        if db.access == O_RDONLY {
            return Err(EBADF);
        }
        let key = unsafe { key.bytes()? };
        let Ok(index) = db.find(key) else {
            return Ok(-1);
        };
        db.append(Record::new(key.len(), None)?, key, &[])?;
        db.remove(index);
        Ok(0)
    })();
    result.unwrap_or_else(|errno| db.fail(errno))
}
