//! C entry points and backing adapters for C streams.
//!
//! A caller must keep stream arguments and C data ranges valid for the call.
mod line;
mod memory;
mod memstream;
mod print;
mod process;
mod scan;
pub use scan::*;
mod wide;
pub use line::{getdelim, getline};
pub use memory::fmemopen;
pub use memstream::{open_memstream, open_wmemstream};
pub use print::*;
pub(crate) use super::allocation::grow_buffer;
pub(super) use print::render_syslog;
pub use process::{pclose, popen};
pub use wide::*;

use core::{
    ffi::{c_char, c_int, c_long, c_void, CStr},
    mem::MaybeUninit,
    ptr,
    slice,
    sync::atomic::{AtomicU32, Ordering},
};
use crate::protocol::IO_CANCELED;

use crate::{
    config::STREAM_MAX,
    pthread::cancellation::{checkpoint_io, io_cancellation, pthread_testcancel, test_pending},
    stdio::{Descriptor, Stream},
    EBADF, EINVAL, EMFILE, EOVERFLOW, FD_CLOEXEC, F_GETFD, F_GETFL, F_SETFD, F_SETFL,
    O_ACCMODE, O_APPEND, O_CLOEXEC, O_CREAT,
    O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, SEEK_SET,
};

const EOF: c_int = -1;
const BUFSIZ: usize = 1024;
const READ: u8 = 1;
const WRITE: u8 = 2;

/// # Safety
/// A non-null `buffer` must point to at least `L_CTERMID` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn ctermid(buffer: *mut c_char) -> *mut c_char {
    let path = crate::ctermid().unwrap_or(c"");
    if buffer.is_null() {
        return path.as_ptr().cast_mut();
    }
    unsafe { buffer.copy_from_nonoverlapping(path.as_ptr(), path.to_bytes_with_nul().len()) };
    buffer
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Buffering {
    Full,
    Line,
    None,
    Terminal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Orientation {
    Byte = -1,
    Unoriented = 0,
    Wide = 1,
}

enum Backing {
    Closed,
    Descriptor(c_int),
    Memory(memory::Memory),
    Memstream(memstream::Memstream<u8>),
    WideMemstream(memstream::Memstream<super::multibyte::Wchar>),
}

/// Opaque C FILE, stored in its owning address space.
pub struct File {
    backing: Backing,
    child: c_int,
    access: u8,
    mode: Buffering,
    orientation: Orientation,
    wide_charmap: crate::encoding::Charmap,
    used: bool,
    supplied: *mut u8,
    capacity: usize,
    storage: [u8; BUFSIZ],
    state: Stream,
}

impl File {
    const fn new(fd: c_int, access: u8, mode: Buffering) -> Self {
        Self::with_backing(Backing::Descriptor(fd), access, mode)
    }

    const fn with_backing(backing: Backing, access: u8, mode: Buffering) -> Self {
        Self {
            backing, child: 0, access, mode, orientation: Orientation::Unoriented,
            wide_charmap: crate::encoding::Charmap::Latin1, used: false, supplied: ptr::null_mut(), capacity: BUFSIZ,
            storage: [0; BUFSIZ], state: Stream::new(),
        }
    }

    fn flush(&mut self, index: usize, cancel_output: bool) -> Result<(), u32> {
        self.with_io(index, cancel_output, |state, io, buffer, _| state.flush(io, buffer))?;
        match &self.backing {
            Backing::Memstream(memory) => memory.publish(),
            Backing::WideMemstream(memory) => memory.publish(),
            _ => {}
        }
        Ok(())
    }

    fn with_io<T>(
        &mut self, index: usize, cancel_output: bool,
        action: impl FnOnce(&mut Stream, &mut Io<'_>, &mut [u8], bool) -> T,
    ) -> T {
        self.used = true;
        if self.mode == Buffering::Terminal {
            self.mode = if matches!(self.backing, Backing::Descriptor(fd) if crate::tcgetattr(fd).is_ok()) {
                Buffering::Line
            } else {
                Buffering::Full
            };
        }
        let buffer = if self.mode == Buffering::None {
            &mut []
        } else if self.supplied.is_null() {
            &mut self.storage[..self.capacity]
        } else {
            // setvbuf initializes the supplied range and the caller keeps it live.
            unsafe { slice::from_raw_parts_mut(self.supplied, self.capacity) }
        };
        let mut io = Io { backing: &mut self.backing, index, cancel_output, flush_lines: self.mode != Buffering::Full };
        action(&mut self.state, &mut io, buffer, self.mode == Buffering::Line)
    }
}

static mut FILES: [File; STREAM_MAX] = {
    let mut files = [const { File::with_backing(Backing::Closed, 0, Buffering::Full) }; STREAM_MAX];
    files[0] = File::new(0, READ, Buffering::Terminal);
    files[1] = File::new(1, WRITE, Buffering::Terminal);
    files[2] = File::new(2, WRITE, Buffering::None);
    files
};

#[no_mangle]
pub static mut stdin: *mut File = ptr::addr_of_mut!(FILES).cast::<File>();
#[no_mangle]
pub static mut stdout: *mut File = unsafe { ptr::addr_of_mut!(FILES).cast::<File>().add(1) };
#[no_mangle]
pub static mut stderr: *mut File = unsafe { ptr::addr_of_mut!(FILES).cast::<File>().add(2) };

fn slot(index: usize) -> *mut File {
    ptr::addr_of_mut!(FILES).cast::<File>().wrapping_add(index)
}

// Keep ownership separate from File: a creator can block in IPC before it
// has a backing, and close can block after removing the backing.
const OPEN: u32 = 2;
static CLAIMED: [AtomicU32; STREAM_MAX] = {
    let mut states = [const { AtomicU32::new(0) }; STREAM_MAX];
    states[0] = AtomicU32::new(OPEN);
    states[1] = AtomicU32::new(OPEN);
    states[2] = AtomicU32::new(OPEN);
    states
};

static LOCKS: [crate::pthread::Mutex; STREAM_MAX] = [const { crate::pthread::Mutex::recursive() }; STREAM_MAX];

pub(crate) fn reset_stream_locks_in_child() {
    process::reset_pipe_lock_in_child();
    for lock in &LOCKS { lock.reset_in_child(); }
    for state in &CLAIMED {
        let _ = state.compare_exchange(1, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

fn published(index: usize) -> bool {
    CLAIMED[index].load(Ordering::Acquire) == OPEN
}

struct StreamGuard(usize);

impl Drop for StreamGuard {
    fn drop(&mut self) {
        let _ = LOCKS[self.0].unlock();
    }
}

struct Reservation(usize);

impl Reservation {
    fn install(self, file: File) -> *mut File {
        let address = slot(self.0);
        unsafe { address.write(file) };
        CLAIMED[self.0].store(OPEN, Ordering::Release);
        core::mem::forget(self); // The open stream now owns the slot.
        address
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        CLAIMED[self.0].store(0, Ordering::Release);
    }
}

fn free_slot() -> Result<Reservation, u32> {
    CLAIMED.iter().position(|state| {
        state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }).map(Reservation).ok_or(EMFILE)
}

fn with_file<T>(file: *mut File, action: impl FnOnce(&mut File, usize) -> Result<T, u32>) -> Result<T, u32> {
    with_locked_file(file, false, action)
}

fn with_locked_file<T>(
    file: *mut File, cancellable: bool, action: impl FnOnce(&mut File, usize) -> Result<T, u32>,
) -> Result<T, u32> {
    let index = stream_index(file)?;
    lock_file(index, cancellable)?;
    let _guard = StreamGuard(index);
    unsafe { with_unlocked(index, action) }
}

fn lock_file(index: usize, cancellable: bool) -> Result<(), u32> {
    if cancellable { LOCKS[index].lock_stream().map_err(io_cancellation) } else { LOCKS[index].lock() }
}

fn stream_index(file: *mut File) -> Result<usize, u32> {
    (0..STREAM_MAX).find(|&index| slot(index) == file).ok_or(EINVAL)
}

// The caller owns the stream lock or has exclusive access by contract.
unsafe fn with_unlocked<T>(index: usize, action: impl FnOnce(&mut File, usize) -> Result<T, u32>) -> Result<T, u32> {
    if !published(index) { return Err(EBADF); }
    let file = unsafe { &mut *slot(index) };
    if matches!(file.backing, Backing::Closed) {
        return Err(EBADF);
    }
    action(file, index)
}

fn with_oriented_file<T>(
    stream: *mut File,
    orientation: Orientation,
    action: impl FnOnce(&mut File, usize) -> Result<T, u32>,
) -> Result<T, u32> {
    with_file(stream, |file, index| {
        orient(file, orientation)?;
        action(file, index)
    })
}

fn with_cancellable_file<T>(
    stream: *mut File,
    orientation: Orientation,
    action: impl FnOnce(&mut File, usize) -> Result<T, u32>,
) -> Result<T, u32> {
    pthread_testcancel();
    let result = with_locked_file(stream, true, |file, index| {
        orient(file, orientation)?;
        action(file, index)
    });
    // Drop the internal acquisition and all borrows before application cleanup.
    checkpoint_io(result)
}

fn orient(file: &mut File, orientation: Orientation) -> Result<(), u32> {
    if file.orientation == Orientation::Unoriented {
        file.orientation = orientation;
        if orientation == Orientation::Wide {
            file.wide_charmap = super::locale::charmap();
        }
    } else if file.orientation != orientation {
        file.state.error = true;
        return Err(EINVAL);
    }
    Ok(())
}

struct Io<'a> {
    backing: &'a mut Backing,
    index: usize,
    cancel_output: bool,
    flush_lines: bool,
}

impl Descriptor for Io<'_> {
    fn read(&mut self, bytes: &mut [MaybeUninit<u8>]) -> Result<usize, u32> {
        match self.backing {
            Backing::Descriptor(fd) => {
                if self.flush_lines {
                    if flush_streams(true, Some(self.index), self.cancel_output) == Err(IO_CANCELED) {
                        return Err(IO_CANCELED);
                    }
                }
                unsafe { crate::client::read_into(
                    *fd, bytes.as_mut_ptr().cast(), bytes.len(), crate::protocol::CANCELLABLE_IO,
                ) }
            }
            Backing::Memory(buffer) => buffer.read(bytes),
            Backing::Memstream(_) | Backing::WideMemstream(_) | Backing::Closed => Err(EBADF),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, u32> {
        match self.backing {
            Backing::Descriptor(fd) => {
                let flag = if self.cancel_output {
                    // A blocked write that already sent a prefix returns that prefix
                    // and leaves cancellation pending for the next drain attempt.
                    test_pending()?;
                    crate::protocol::CANCELLABLE_IO
                } else {
                    0
                };
                crate::client::write_with_cancellation(*fd, bytes, flag)
            }
            Backing::Memory(buffer) => buffer.write(bytes),
            Backing::Memstream(buffer) => buffer.write(bytes),
            Backing::WideMemstream(_) | Backing::Closed => Err(EBADF),
        }
    }

    fn seek(&mut self, offset: i64, whence: u32) -> Result<i64, u32> {
        match self.backing {
            Backing::Descriptor(fd) => crate::lseek(*fd, offset, whence),
            Backing::Memory(buffer) => buffer.seek(offset, whence),
            Backing::Memstream(buffer) => buffer.seek(offset, whence),
            Backing::WideMemstream(buffer) => buffer.seek(offset, whence),
            Backing::Closed => Err(EBADF),
        }
    }

    fn size(&mut self) -> Result<i64, u32> {
        match self.backing {
            Backing::Descriptor(fd) => crate::fstat(*fd).map(|info| info.st_size),
            Backing::Memory(buffer) => buffer.size(),
            Backing::Memstream(buffer) => Ok(buffer.length() as i64),
            Backing::WideMemstream(buffer) => Ok(buffer.length() as i64),
            Backing::Closed => Err(EBADF),
        }
    }
}

fn flush_streams(lines_only: bool, except: Option<usize>, cancellable: bool) -> Result<(), u32> {
    let mut status = Ok(());
    for index in 0..STREAM_MAX {
        if except == Some(index) || !published(index) {
            continue;
        }
        // A terminal read already holds its input lock. Avoid a cycle with
        // another reader performing the same implicit line-buffer flush.
        if lines_only {
            match LOCKS[index].try_lock() {
                Ok(()) => (),
                Err(crate::EBUSY) => continue,
                Err(error) => return Err(error),
            }
        } else {
            lock_file(index, cancellable)?;
        }
        let _guard = StreamGuard(index);
        if !published(index) { continue; }
        let file = unsafe { &mut *slot(index) };
        if matches!(file.backing, Backing::Closed) {
            continue;
        }
        let flushed = if lines_only {
            if !file.used || file.mode != Buffering::Line { continue; }
            file.with_io(index, cancellable, |state, io, buffer, _| state.flush_output(io, buffer))
        } else if file.used || matches!(file.backing, Backing::Memstream(_) | Backing::WideMemstream(_)) {
            file.flush(index, cancellable)
        } else {
            continue;
        };
        if flushed == Err(IO_CANCELED) {
            return flushed;
        }
        status = status.and(flushed);
    }
    status
}

pub(super) fn flush_at_exit() {
    let _ = flush_streams(false, None, false);
}

fn report<T>(result: Result<T, u32>, failure: T) -> T {
    result.unwrap_or_else(|error| {
        super::failure(error as c_int);
        failure
    })
}

#[derive(Clone, Copy)]
struct OpenMode {
    access: u8,
    flags: u32,
}

impl OpenMode {
    fn open_file(self, path: &[u8]) -> Result<c_int, u32> {
        let flags = if self.flags & O_CREAT == 0 { self.flags & !O_EXCL } else { self.flags };
        crate::client::open_mode_request(path, flags, 0o666, crate::protocol::CANCELLABLE_IO)
    }

    fn descriptor_flags(self, fd: c_int, mismatch: u32) -> Result<u32, u32> {
        let flags = crate::fcntl(fd, F_GETFL, 0)? as u32;
        let access = match flags & O_ACCMODE {
            O_RDONLY => READ,
            O_WRONLY => WRITE,
            O_RDWR => READ | WRITE,
            _ => 0,
        };
        if self.access & !access != 0 { Err(mismatch) } else { Ok(flags) }
    }

    fn set_close_on_exec(self, fd: c_int) -> Result<(), u32> {
        if self.flags & O_CLOEXEC != 0 {
            let descriptor_flags = crate::fcntl(fd, F_GETFD, 0)? as u32;
            crate::fcntl(fd, F_SETFD, descriptor_flags | FD_CLOEXEC)?;
        }
        Ok(())
    }

    fn reopen_descriptor(self, fd: c_int) -> Result<(), u32> {
        let flags = self.descriptor_flags(fd, EBADF)?;
        if self.flags & (O_CREAT | O_EXCL) == (O_CREAT | O_EXCL) {
            return Err(crate::EEXIST);
        }
        if self.flags & O_TRUNC != 0
            && crate::fstat(fd)?.st_mode & crate::stat::S_IFMT == crate::stat::S_IFREG
        {
            crate::ftruncate(fd, 0)?;
        }
        match crate::lseek(fd, 0, SEEK_SET) {
            Ok(_) | Err(crate::ESPIPE) => (),
            Err(error) => return Err(error),
        }
        let new_flags = (flags & !O_APPEND) | (self.flags & O_APPEND);
        if new_flags != flags {
            crate::fcntl(fd, F_SETFL, new_flags)?;
        }
        self.set_close_on_exec(fd)
    }
}

unsafe fn c_string<'a>(text: *const c_char) -> Result<&'a [u8], u32> {
    if text.is_null() {
        return Err(EINVAL);
    }
    Ok(unsafe { CStr::from_ptr(text) }.to_bytes())
}

fn open_mode(mode: &[u8]) -> Result<OpenMode, u32> {
    let (mut access, mut flags) = match mode.first() {
        Some(b'r') => (READ, 0),
        Some(b'w') => (WRITE, O_CREAT | O_TRUNC),
        Some(b'a') => (WRITE, O_CREAT | O_APPEND),
        _ => return Err(EINVAL),
    };
    let mut binary = false;
    for ch in &mode[1..] {
        match ch {
            b'b' if !binary => binary = true,
            b'+' if access != READ | WRITE => access = READ | WRITE,
            b'e' if flags & O_CLOEXEC == 0 => flags |= O_CLOEXEC,
            b'x' if flags & O_EXCL == 0 => flags |= O_EXCL,
            _ => return Err(EINVAL),
        }
    }
    flags |= match access {
        READ => O_RDONLY,
        WRITE => O_WRONLY,
        _ => O_RDWR,
    };
    Ok(OpenMode { access, flags })
}

#[no_mangle]
pub unsafe extern "C" fn fopen(path: *const c_char, mode: *const c_char) -> *mut File {
    pthread_testcancel();
    let result = (|| {
        let path = unsafe { c_string(path) }?;
        let mode = open_mode(unsafe { c_string(mode) }?)?;
        let reservation = free_slot()?;
        let fd = mode.open_file(path)?;
        Ok(reservation.install(File::new(fd, mode.access, Buffering::Terminal)))
    })();
    // On cancellation the reservation is dropped before application cleanup runs.
    report(checkpoint_io(result), ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn tmpfile() -> *mut File {
    report((|| {
        let reservation = free_slot()?;
        let fd = crate::temporary::unnamed_file()?;
        Ok(reservation.install(File::new(fd, READ | WRITE, Buffering::Terminal)))
    })(), ptr::null_mut())
}

/// # Safety
/// The pathname points to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn remove(path: *const c_char) -> c_int {
    let result = unsafe { super::bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(crate::remove);
    report(result.map(|()| 0), -1)
}

#[no_mangle]
pub unsafe extern "C" fn fdopen(fd: c_int, mode: *const c_char) -> *mut File {
    report((|| {
        let mode = open_mode(unsafe { c_string(mode) }?)?;
        let reservation = free_slot()?;
        let flags = mode.descriptor_flags(fd, EINVAL)?;
        if mode.flags & O_APPEND != 0 && flags & O_APPEND == 0 {
            crate::fcntl(fd, F_SETFL, flags | O_APPEND)?;
        }
        mode.set_close_on_exec(fd)?;
        Ok(reservation.install(File::new(fd, mode.access, Buffering::Terminal)))
    })(), ptr::null_mut())
}

fn finish(file: &mut File, index: usize, cancellable: bool) -> Result<c_int, u32> {
    let flushed = file.flush(index, cancellable);
    finish_after_flush(file, index, flushed)
}

fn finish_after_flush(file: &mut File, index: usize, flushed: Result<(), u32>) -> Result<c_int, u32> {
    let closed = match core::mem::replace(&mut file.backing, Backing::Closed) {
        Backing::Descriptor(fd) if file.child != 0 => process::close_pipe(index, fd),
        Backing::Descriptor(fd) => crate::close(fd),
        Backing::Memory(buffer) => {
            buffer.close();
            Ok(())
        }
        Backing::Memstream(buffer) => {
            if flushed.is_err() {
                buffer.discard();
            }
            Ok(())
        }
        Backing::WideMemstream(buffer) => {
            if flushed.is_err() {
                buffer.discard();
            }
            Ok(())
        }
        Backing::Closed => Err(EBADF),
    };
    let child = core::mem::take(&mut file.child);
    if flushed == Err(IO_CANCELED) {
        if child != 0 {
            super::command::terminate_owned_shell(child);
        }
        return Err(IO_CANCELED);
    }
    let status = if child == 0 { 0 } else { super::command::wait_for_owned_shell(child).map_err(io_cancellation)? };
    flushed.and(closed).map(|()| status)
}

// Release only after the operation has stopped borrowing the old File,
// including when freopen closes the original stream and fails to reopen.
fn with_closing_file<T>(
    stream: *mut File, cancellable: bool, action: impl FnOnce(&mut File, usize) -> Result<T, u32>,
) -> Result<T, u32> {
    if cancellable { pthread_testcancel(); }
    let result = with_locked_file(stream, cancellable, |file, index| {
        let result = action(file, index);
        if matches!(file.backing, Backing::Closed) {
            LOCKS[index].keep_one_acquisition();
            CLAIMED[index].store(0, Ordering::Release);
        }
        result
    });
    checkpoint_io(result)
}

#[no_mangle]
pub unsafe extern "C" fn freopen(path: *const c_char, mode: *const c_char, stream: *mut File) -> *mut File {
    let result = with_closing_file(stream, true, |file, index| {
        let buffering = if index == 2 { Buffering::None } else { Buffering::Terminal };
        if path.is_null() {
            let flushed = file.flush(index, true);
            if flushed == Err(IO_CANCELED) {
                return finish_after_flush(file, index, flushed).map(|_| stream);
            }
            let reopened = (|| {
                let Backing::Descriptor(fd) = file.backing else { return Err(EBADF); };
                if file.child != 0 {
                    return Err(EINVAL);
                }
                let mode = open_mode(unsafe { c_string(mode) }?)?;
                mode.reopen_descriptor(fd)?;
                *file = File::new(fd, mode.access, buffering);
                Ok(())
            })();
            if let Err(error) = reopened {
                if let Err(canceled @ IO_CANCELED) = finish_after_flush(file, index, flushed) {
                    return Err(canceled);
                }
                return Err(error);
            }
        } else {
            if let Err(canceled @ IO_CANCELED) = finish(file, index, true) {
                return Err(canceled);
            }
            let path = unsafe { c_string(path) }?;
            let mode = open_mode(unsafe { c_string(mode) }?)?;
            let fd = mode.open_file(path)?;
            *file = File::new(fd, mode.access, buffering);
        }
        Ok(stream)
    });
    report(result, ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn fclose(stream: *mut File) -> c_int {
    report(with_closing_file(stream, true, |file, index| finish(file, index, true)).map(|_| 0), EOF)
}

/// # Safety
/// The stream must be open.
#[no_mangle]
pub unsafe extern "C" fn flockfile(stream: *mut File) {
    let _ = stream_index(stream).and_then(|index| LOCKS[index].lock());
}

/// # Safety
/// The stream must be open.
#[no_mangle]
pub unsafe extern "C" fn ftrylockfile(stream: *mut File) -> c_int {
    c_int::from(stream_index(stream).and_then(|index| LOCKS[index].try_lock()).is_err())
}

/// # Safety
/// The stream must be open and owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn funlockfile(stream: *mut File) {
    let _ = stream_index(stream).and_then(|index| LOCKS[index].unlock());
}

#[no_mangle]
pub unsafe extern "C" fn fflush(stream: *mut File) -> c_int {
    pthread_testcancel();
    let result = if stream.is_null() {
        flush_streams(false, None, true)
    } else {
        with_locked_file(stream, true, |file, index| file.flush(index, true))
    };
    report(checkpoint_io(result).map(|()| 0), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn setvbuf(stream: *mut File, buffer: *mut c_char, mode: c_int, size: usize) -> c_int {
    report(with_file(stream, |file, _| {
        if file.used || matches!(file.backing, Backing::WideMemstream(_)) || size > isize::MAX as usize {
            return Err(EINVAL);
        }
        file.mode = match mode {
            0 => Buffering::Full,
            1 => Buffering::Line,
            2 => Buffering::None,
            _ => return Err(EINVAL),
        };
        if file.mode != Buffering::None && !buffer.is_null() && size != 0 {
            unsafe { buffer.write_bytes(0, size) };
            file.supplied = buffer.cast();
            file.capacity = size;
        } else {
            file.supplied = ptr::null_mut();
            file.capacity = if size == 0 { BUFSIZ } else { size.min(BUFSIZ) };
        }
        Ok(0)
    }), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn setbuf(stream: *mut File, buffer: *mut c_char) {
    let _ = unsafe { setvbuf(stream, buffer, if buffer.is_null() { 2 } else { 0 }, BUFSIZ) };
}

fn transfer_size(pointer: *const c_void, size: usize, count: usize) -> Result<usize, u32> {
    let length = size.checked_mul(count).filter(|&n| n <= isize::MAX as usize).ok_or(EOVERFLOW)?;
    if length != 0 && pointer.is_null() {
        return Err(EINVAL);
    }
    Ok(length)
}

fn read_bytes(file: &mut File, index: usize, output: &mut [MaybeUninit<u8>]) -> Result<usize, (usize, u32)> {
    if file.access & READ == 0 {
        file.state.error = true;
        return Err((0, EBADF));
    }
    file.with_io(index, true, |state, io, buffer, _| state.read(io, buffer, output))
}

fn write_bytes(file: &mut File, index: usize, input: &[u8], cancellable: bool) -> Result<usize, (usize, u32)> {
    if file.access & WRITE == 0 {
        file.state.error = true;
        return Err((0, EBADF));
    }
    file.with_io(index, cancellable, |state, io, buffer, line| state.write(io, buffer, input, line))
}

/// Diagnostic output uses the stream's backing without choosing its orientation.
pub(super) fn write_diagnostic(parts: &[&[u8]]) -> Result<(), u32> {
    with_file(unsafe { stderr }, |file, index| {
        if matches!(file.backing, Backing::WideMemstream(_)) {
            let mut wide = [0; 128];
            let capacity = wide.len();
            for chunk in parts.iter().flat_map(|part| part.chunks(capacity)) {
                for (dest, &byte) in wide.iter_mut().zip(chunk) {
                    *dest = i32::from(byte);
                }
                wide::write_wide(file, index, &wide[..chunk.len()], false)?;
            }
        } else {
            for part in parts.iter().copied().filter(|part| !part.is_empty()) {
                write_bytes(file, index, part, false).map_err(|(_, error)| error)?;
            }
        }
        Ok(())
    })
}

fn count(result: Result<usize, (usize, u32)>) -> Result<usize, u32> {
    match result {
        Ok(done) => Ok(done),
        Err((_, IO_CANCELED)) => Err(IO_CANCELED),
        Err((done, error)) => {
            super::failure(error as c_int);
            Ok(done)
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fread(output: *mut c_void, size: usize, elements: usize, stream: *mut File) -> usize {
    report((|| {
        let length = transfer_size(output, size, elements)?;
        if length == 0 {
            pthread_testcancel();
            return Ok(0);
        }
        let output = unsafe { slice::from_raw_parts_mut(output.cast(), length) };
        with_cancellable_file(stream, Orientation::Byte, |file, index| {
            Ok(count(read_bytes(file, index, output))? / size)
        })
    })(), 0)
}

#[no_mangle]
pub unsafe extern "C" fn fwrite(input: *const c_void, size: usize, elements: usize, stream: *mut File) -> usize {
    report((|| {
        let length = transfer_size(input, size, elements)?;
        if length == 0 {
            pthread_testcancel();
            return Ok(0);
        }
        let input = unsafe { slice::from_raw_parts(input.cast(), length) };
        with_cancellable_file(stream, Orientation::Byte, |file, index| {
            Ok(count(write_bytes(file, index, input, true))? / size)
        })
    })(), 0)
}

fn get_byte(file: &mut File, index: usize) -> Result<Option<u8>, u32> {
    let mut byte = [MaybeUninit::uninit()];
    match read_bytes(file, index, &mut byte) {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(unsafe { byte[0].assume_init() })),
        Err((_, error)) => Err(error),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fgetc(stream: *mut File) -> c_int {
    report(with_cancellable_file(stream, Orientation::Byte, get_byte).map(|byte| byte.map_or(EOF, c_int::from)), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn getc(stream: *mut File) -> c_int {
    unsafe { fgetc(stream) }
}

#[no_mangle]
pub unsafe extern "C" fn getchar() -> c_int {
    unsafe { fgetc(stdin) }
}

#[no_mangle]
pub unsafe extern "C" fn getc_unlocked(stream: *mut File) -> c_int {
    pthread_testcancel();
    let result = stream_index(stream).and_then(|index| unsafe { with_unlocked(index, |file, index| {
        orient(file, Orientation::Byte)?;
        Ok(get_byte(file, index)?.map_or(EOF, c_int::from))
    }) });
    report(checkpoint_io(result), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn getchar_unlocked() -> c_int {
    unsafe { getc_unlocked(stdin) }
}

#[no_mangle]
pub unsafe extern "C" fn ungetc(c: c_int, stream: *mut File) -> c_int {
    if c == EOF {
        return EOF;
    }
    report(with_oriented_file(stream, Orientation::Byte, |file, _| {
        if file.access & READ == 0 {
            return Err(EBADF);
        }
        file.used = true;
        let byte = c as u8;
        Ok(if file.state.push_back(byte) { c_int::from(byte) } else { EOF })
    }), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn fgets(output: *mut c_char, size: c_int, stream: *mut File) -> *mut c_char {
    report(with_cancellable_file(stream, Orientation::Byte, |file, index| {
        if size <= 0 || output.is_null() {
            return Err(EINVAL);
        }
        let capacity = size as usize - 1;
        let written = if capacity == 0 {
            0
        } else {
            if file.access & READ == 0 {
                file.state.error = true;
                return Err(EBADF);
            }
            let bytes = unsafe { slice::from_raw_parts_mut(output.cast::<MaybeUninit<u8>>(), capacity) };
            let count = file.with_io(index, true, |state, io, buffer, _| {
                state.read_until(io, buffer, bytes, Some(b'\n'))
            }).map_err(|(_, error)| error)?;
            if count == 0 { return Ok(ptr::null_mut()); }
            count
        };
        unsafe { output.add(written).write(0) };
        Ok(output)
    }), ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn fputc(c: c_int, stream: *mut File) -> c_int {
    report(with_cancellable_file(stream, Orientation::Byte, |file, index| {
        write_bytes(file, index, &[c as u8], true).map_err(|(_, error)| error)?;
        Ok(c_int::from(c as u8))
    }), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn putc(c: c_int, stream: *mut File) -> c_int {
    unsafe { fputc(c, stream) }
}

#[no_mangle]
pub unsafe extern "C" fn putchar(c: c_int) -> c_int {
    unsafe { fputc(c, stdout) }
}

#[no_mangle]
pub unsafe extern "C" fn putc_unlocked(c: c_int, stream: *mut File) -> c_int {
    pthread_testcancel();
    let result = stream_index(stream).and_then(|index| unsafe { with_unlocked(index, |file, index| {
        orient(file, Orientation::Byte)?;
        write_bytes(file, index, &[c as u8], true).map_err(|(_, error)| error)?;
        Ok(c_int::from(c as u8))
    }) });
    report(checkpoint_io(result), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn putchar_unlocked(c: c_int) -> c_int {
    unsafe { putc_unlocked(c, stdout) }
}

#[no_mangle]
pub unsafe extern "C" fn fputs(input: *const c_char, stream: *mut File) -> c_int {
    report((|| {
        let bytes = unsafe { c_string(input) }?;
        with_cancellable_file(stream, Orientation::Byte, |file, index| {
            write_bytes(file, index, bytes, true).map_err(|(_, error)| error)
        })?;
        Ok(0)
    })(), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn puts(input: *const c_char) -> c_int {
    report(with_cancellable_file(unsafe { stdout }, Orientation::Byte, |file, index| {
        let bytes = unsafe { c_string(input) }?;
        write_bytes(file, index, bytes, true).map_err(|(_, error)| error)?;
        write_bytes(file, index, b"\n", true).map_err(|(_, error)| error)?;
        Ok(c_int::from(b'\n'))
    }), EOF)
}

fn seek(stream: *mut File, offset: i64, whence: c_int) -> Result<(), u32> {
    with_file(stream, |file, index| {
        file.with_io(index, false, |state, io, buffer, _| state.seek(io, buffer, offset, whence as u32))
    })
}

fn tell(stream: *mut File) -> Result<i64, u32> {
    with_file(stream, |file, index| {
        let append = match &file.backing {
            Backing::Descriptor(fd) => crate::fcntl(*fd, F_GETFL, 0)? as u32 & O_APPEND != 0,
            Backing::Memory(buffer) => buffer.append,
            Backing::Memstream(_) | Backing::WideMemstream(_) => false,
            Backing::Closed => return Err(EBADF),
        };
        let mut io = Io { backing: &mut file.backing, index, cancel_output: false, flush_lines: false };
        file.state.position(&mut io, append)
    })
}

#[no_mangle]
pub unsafe extern "C" fn fseek(stream: *mut File, offset: c_long, whence: c_int) -> c_int {
    report(seek(stream, offset as i64, whence).map(|()| 0), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn fseeko(stream: *mut File, offset: i64, whence: c_int) -> c_int {
    report(seek(stream, offset, whence).map(|()| 0), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn ftell(stream: *mut File) -> c_long {
    report(tell(stream).and_then(|offset| c_long::try_from(offset).map_err(|_| EOVERFLOW)), -1)
}

#[no_mangle]
pub unsafe extern "C" fn ftello(stream: *mut File) -> i64 {
    report(tell(stream), -1)
}

#[no_mangle]
pub unsafe extern "C" fn fgetpos(stream: *mut File, position: *mut i64) -> c_int {
    report((|| {
        if position.is_null() {
            return Err(EINVAL);
        }
        unsafe { position.write(tell(stream)?) };
        Ok(0)
    })(), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn fsetpos(stream: *mut File, position: *const i64) -> c_int {
    if position.is_null() {
        return report(Err(EINVAL), EOF);
    }
    unsafe { fseeko(stream, position.read(), SEEK_SET as c_int) }
}

#[no_mangle]
pub unsafe extern "C" fn rewind(stream: *mut File) {
    report(with_file(stream, |file, index| {
        let result = file.with_io(index, false, |state, io, buffer, _| state.seek(io, buffer, 0, SEEK_SET));
        file.state.eof = false;
        file.state.error = false;
        result
    }), ());
}

#[no_mangle]
pub unsafe extern "C" fn clearerr(stream: *mut File) {
    let _ = report(with_file(stream, |file, _| {
        file.state.eof = false;
        file.state.error = false;
        Ok(())
    }), ());
}

#[no_mangle]
pub unsafe extern "C" fn feof(stream: *mut File) -> c_int {
    report(with_file(stream, |file, _| Ok(c_int::from(file.state.eof))), 0)
}

#[no_mangle]
pub unsafe extern "C" fn ferror(stream: *mut File) -> c_int {
    report(with_file(stream, |file, _| Ok(c_int::from(file.state.error))), 0)
}

#[no_mangle]
pub unsafe extern "C" fn fileno(stream: *mut File) -> c_int {
    report(with_file(stream, |file, _| match file.backing {
        Backing::Descriptor(fd) => Ok(fd),
        _ => Err(EBADF),
    }), EOF)
}
