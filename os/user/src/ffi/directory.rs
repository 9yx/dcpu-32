//! C directory streams over the existing POSIX descriptor client.
mod scan;
pub use scan::{alphasort, scandir};

use core::{
    cell::UnsafeCell,
    ffi::{c_char, c_int, c_long},
    mem::{offset_of, size_of, MaybeUninit},
    ptr,
};

use crate::{
    allocator::{allocate, release, ALIGN},
    client::directory_position,
    dirent::{DirEntry, DIRENT_BYTES},
    pthread::Mutex,
    stat::{S_IFDIR, S_IFMT},
    EBADF, EINVAL, EIO, ENAMETOOLONG, ENOMEM, ENOTDIR, EOVERFLOW, F_GETFL,
    O_ACCMODE, O_CLOEXEC, O_DIRECTORY, O_RDONLY, O_RDWR,
};

use super::{allocation::grow_buffer, bounded_string, failure};

const ENTRIES: usize = dcpu32_os_abi::IO_BUFFER_MAX / DIRENT_BYTES;

#[derive(Clone, Copy)]
struct Position {
    offset: u64,
    skip: usize,
}

/// Opaque C DIR. The position of its next entry may be inside the last batch.
pub struct Directory {
    lock: Mutex,
    state: UnsafeCell<DirectoryState>,
}

struct DirectoryState {
    fd: c_int,
    entries: [MaybeUninit<DirEntry>; ENTRIES],
    count: usize,
    next: usize,
    batch_offset: Option<u64>,
    bookmarks: *mut Position,
    saved: usize,
    bookmark_bytes: usize,
    current_bookmark: Option<c_long>,
}

impl Directory {
    fn new(fd: c_int) -> Result<*mut Self, u32> {
        let dir = allocate(size_of::<Self>(), ALIGN).cast::<Self>();
        if dir.is_null() {
            return Err(ENOMEM);
        }
        // SAFETY: the heap reserved aligned storage for one Directory.
        unsafe {
            dir.write(Self {
                lock: Mutex::new(),
                state: UnsafeCell::new(DirectoryState {
                    fd,
                    entries: [MaybeUninit::uninit(); ENTRIES],
                    count: 0,
                    next: 0,
                    batch_offset: None,
                    bookmarks: ptr::null_mut(),
                    saved: 0,
                    bookmark_bytes: 0,
                    current_bookmark: None,
                }),
            });
        }
        Ok(dir)
    }

    unsafe fn open(path: *const c_char) -> Result<*mut Self, u32> {
        let path = unsafe { bounded_string(path, crate::PATH_MAX, ENAMETOOLONG) }?;
        let fd = crate::client::open_internal(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)?;
        Self::new(fd).inspect_err(|_| {
            let _ = crate::close(fd);
        })
    }

    unsafe fn close(dir: *mut Self) -> Result<(), u32> {
        let state = unsafe { dir.as_mut() }.ok_or(EBADF)?.state.get_mut();
        let result = crate::close(state.fd);
        unsafe {
            release(state.bookmarks.cast());
            release(dir.cast());
        }
        result
    }

    fn with_state<T>(&self, action: impl FnOnce(&mut DirectoryState) -> Result<T, u32>) -> Result<T, u32> {
        self.lock.lock()?;
        // The mutex serializes both access to the batch and movement of its offset.
        let result = action(unsafe { &mut *self.state.get() });
        let unlocked = self.lock.unlock();
        result.and_then(|value| unlocked.map(|()| value))
    }

    fn read(&self) -> Result<Option<*mut DirEntry>, u32> {
        self.with_state(DirectoryState::read)
    }
}

impl DirectoryState {
    fn fill(&mut self, limit: usize) -> Result<usize, u32> {
        // getdents validates the reply size and initializes exactly the returned records.
        let bytes = unsafe {
            crate::client::getdents_into(
                self.fd,
                self.entries.as_mut_ptr().cast(),
                limit * DIRENT_BYTES,
                0,
            )
        }?;
        Ok(bytes / DIRENT_BYTES)
    }

    fn read(&mut self) -> Result<Option<*mut DirEntry>, u32> {
        if self.next == self.count {
            let offset = directory_position(self.fd, None)?;
            let count = self.fill(ENTRIES)?;
            if count == 0 {
                return Ok(None);
            }
            self.batch_offset = Some(offset);
            self.count = count;
            self.next = 0;
        }
        let entry = self.entries[self.next].as_mut_ptr();
        self.next += 1;
        self.current_bookmark = None;
        Ok(Some(entry))
    }

    fn tell(&mut self) -> Result<c_long, u32> {
        if let Some(location) = self.current_bookmark {
            return Ok(location);
        }
        let offset = match self.batch_offset {
            Some(offset) => offset,
            None => directory_position(self.fd, None)?,
        };
        let location = c_long::try_from(self.saved).map_err(|_| EOVERFLOW)?;
        let bytes = (self.saved + 1)
            .checked_mul(size_of::<Position>())
            .ok_or(EOVERFLOW)?;
        if bytes > self.bookmark_bytes {
            let (memory, capacity) = unsafe { grow_buffer(self.bookmarks.cast(), bytes) }?;
            self.bookmarks = memory.cast();
            self.bookmark_bytes = capacity;
        }
        unsafe { self.bookmarks.add(self.saved).write(Position { offset, skip: self.next }) };
        self.saved += 1;
        self.current_bookmark = Some(location);
        Ok(location)
    }

    fn seek(&mut self, location: c_long) -> Result<(), u32> {
        let index = usize::try_from(location).map_err(|_| EINVAL)?;
        if index >= self.saved {
            return Err(EINVAL);
        }
        let Position { offset, skip } = unsafe { self.bookmarks.add(index).read() };
        self.reset(offset)?;
        if skip != 0 && self.fill(skip)? != skip {
            return Err(EIO);
        }
        self.batch_offset = Some(offset);
        self.next = skip;
        self.count = skip;
        self.current_bookmark = Some(location);
        Ok(())
    }

    fn reset(&mut self, offset: u64) -> Result<(), u32> {
        directory_position(self.fd, Some(offset))?;
        self.next = 0;
        self.count = 0;
        self.batch_offset = None;
        self.current_bookmark = None;
        Ok(())
    }
}

fn directory_result(result: Result<*mut Directory, u32>) -> *mut Directory {
    result.unwrap_or_else(|error| {
        failure(error as c_int);
        ptr::null_mut()
    })
}

#[no_mangle]
pub unsafe extern "C" fn opendir(path: *const c_char) -> *mut Directory {
    directory_result(unsafe { Directory::open(path) })
}

#[no_mangle]
pub extern "C" fn fdopendir(fd: c_int) -> *mut Directory {
    directory_result((|| {
        let flags = crate::fcntl(fd, F_GETFL, 0)? as u32;
        if !matches!(flags & O_ACCMODE, O_RDONLY | O_RDWR) {
            return Err(EBADF);
        }
        if crate::fstat(fd)?.st_mode & S_IFMT != S_IFDIR {
            return Err(ENOTDIR);
        }
        Directory::new(fd)
    })())
}

#[no_mangle]
pub unsafe extern "C" fn dirfd(dir: *mut Directory) -> c_int {
    unsafe { dir.as_ref() }
        .ok_or(EBADF)
        .and_then(|dir| dir.with_state(|state| Ok(state.fd)))
        .unwrap_or_else(|error| failure(error as c_int) as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn readdir(dir: *mut Directory) -> *mut DirEntry {
    match unsafe { dir.as_ref() }.ok_or(EBADF).and_then(Directory::read) {
        Ok(entry) => entry.unwrap_or(ptr::null_mut()),
        Err(error) => {
            failure(error as c_int);
            ptr::null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn readdir_r(
    dir: *mut Directory, entry: *mut DirEntry, result: *mut *mut DirEntry,
) -> c_int {
    if entry.is_null() || result.is_null() {
        return EINVAL as c_int;
    }
    unsafe { result.write(ptr::null_mut()) };
    let result_status = unsafe { dir.as_ref() }.ok_or(EBADF).and_then(|dir| dir.with_state(|state| {
        if let Some(from) = state.read()? {
            // The caller's storage need only hold the entry and its actual name.
            let bytes = offset_of!(DirEntry, d_name) + unsafe { (*from).name().len() } + 1;
            unsafe {
                ptr::copy_nonoverlapping(from.cast::<u8>(), entry.cast(), bytes);
                result.write(entry);
            }
        }
        Ok(())
    }));
    result_status.map_or_else(|error| error as c_int, |()| 0)
}

#[no_mangle]
pub unsafe extern "C" fn rewinddir(dir: *mut Directory) {
    let result = unsafe { dir.as_ref() }.ok_or(EBADF).and_then(|dir| dir.with_state(|state| {
        state.reset(0)?;
        state.saved = 0;
        Ok(())
    }));
    super::status_result(result);
}

#[no_mangle]
pub unsafe extern "C" fn telldir(dir: *mut Directory) -> c_long {
    unsafe { dir.as_ref() }
        .ok_or(EBADF)
        .and_then(|dir| dir.with_state(DirectoryState::tell))
        .unwrap_or_else(|error| failure(error as c_int) as c_long)
}

#[no_mangle]
pub unsafe extern "C" fn seekdir(dir: *mut Directory, location: c_long) {
    super::status_result(unsafe { dir.as_ref() }.ok_or(EBADF)
        .and_then(|dir| dir.with_state(|state| state.seek(location))));
}

#[no_mangle]
pub unsafe extern "C" fn closedir(dir: *mut Directory) -> c_int {
    super::status_result(unsafe { Directory::close(dir) })
}
