//! Private Rust ABI shared with the single-threaded guest sysroot.
use dcpu32_user as os;
use std::alloc::{GlobalAlloc, Layout};
use std::io::SeekFrom;

#[cfg(target_arch = "dcpu32")]
static HEAP: os::allocator::Allocator = os::allocator::Allocator;
// The test application alone allocates, on one core without preemption.
#[cfg(target_arch = "aarch64")]
static HEAP: os::allocator::tablet::TabletAllocator =
    unsafe { os::allocator::tablet::TabletAllocator::new() };

#[no_mangle]
unsafe fn guest_alloc(layout: Layout) -> *mut u8 {
    unsafe { HEAP.alloc(layout) }
}

#[no_mangle]
unsafe fn guest_dealloc(ptr: *mut u8, layout: Layout) {
    unsafe { HEAP.dealloc(ptr, layout) }
}

#[no_mangle]
fn guest_open(path: &[u8], options: [bool; 6]) -> Result<i32, u32> {
    let [read, write, append, truncate, create, exclusive] = options;
    let mut flags = match (read, write || append) {
        (true, true) => os::O_RDWR,
        (false, true) => os::O_WRONLY,
        (true, false) if !(create || truncate || exclusive) => os::O_RDONLY,
        _ => return Err(os::EINVAL),
    };
    if path.contains(&0) || (append && truncate && !exclusive) {
        return Err(os::EINVAL);
    }
    if append {
        flags |= os::O_APPEND;
    }
    if exclusive {
        flags |= os::O_CREAT | os::O_EXCL;
    } else {
        if create {
            flags |= os::O_CREAT;
        }
        if truncate {
            flags |= os::O_TRUNC;
        }
    }
    os::open(path, flags)
}

#[no_mangle]
fn guest_read(fd: i32, buf: &mut [u8]) -> Result<usize, u32> {
    os::read(fd, buf)
}

#[no_mangle]
fn guest_write(fd: i32, buf: &[u8]) -> Result<usize, u32> {
    os::write(fd, buf)
}

#[no_mangle]
fn guest_close(fd: i32) {
    let _ = os::close(fd);
}

#[no_mangle]
fn guest_dup(fd: i32) -> Result<i32, u32> {
    os::dup(fd)
}

#[no_mangle]
fn guest_unlink(path: &[u8]) -> Result<(), u32> {
    if path.contains(&0) {
        return Err(os::EINVAL);
    }
    os::unlink(path)
}

#[no_mangle]
fn guest_seek(fd: i32, pos: SeekFrom) -> Result<u64, u32> {
    let (offset, origin) = match pos {
        SeekFrom::Start(n) => (i64::try_from(n).map_err(|_| os::EINVAL)?, os::SEEK_SET),
        SeekFrom::Current(n) => (n, os::SEEK_CUR),
        SeekFrom::End(n) => (n, os::SEEK_END),
    };
    os::lseek(fd, offset, origin).map(|p| p as u64)
}
