//! Built by the normal tablet compiler. No Rust layout crosses into libstd.
#![no_std]
extern crate alloc;
mod open;
#[cfg(guest_std_probe)]
mod tablet;

#[cfg(guest_std_probe)]
fn main() {
    // The QEMU-only probe starts directly, without a command or environment.
    let empty = core::ptr::NonNull::<Span>::dangling().as_ptr();
    unsafe { std_start(empty, 0, empty, 0) };
}
use alloc::{
    alloc::{alloc, dealloc, Layout},
    vec::Vec,
};
use core::slice;
#[cfg(not(guest_std_probe))]
use dcpu32_programs::startup::Startup;
use dcpu32_user as os;

#[cfg(not(guest_std_probe))]
dcpu32_programs::entry!(run; allocator);

// Only user_entry may occupy the start of the QEMU image.
#[cfg(guest_std_probe)]
#[global_allocator]
static HEAP: os::allocator::tablet::TabletAllocator =
    unsafe { os::allocator::tablet::TabletAllocator::new() };

#[cfg(guest_std_probe)]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { core::arch::asm!("svc #2", options(noreturn)) }
}

mod span;
use span::Span;
extern "C" {
    fn std_start(args: *const Span, argc: usize, env: *const Span, envc: usize) -> i32;
}

#[cfg(not(guest_std_probe))]
fn run(start: &Startup<'_>) -> i32 {
    let args: Vec<_> = start
        .name()
        .into_iter()
        .chain(start.operands())
        .map(Span::new)
        .collect();
    let env: Vec<_> = start.environment().map(Span::new).collect();
    unsafe { std_start(args.as_ptr(), args.len(), env.as_ptr(), env.len()) }
}

// These symbols are private to the linked app. Buffer lifetimes end on return.
// Negative results carry the POSIX errno. Successful offsets are nonnegative.
fn result(r: Result<i64, u32>) -> i64 {
    r.unwrap_or_else(|e| -i64::from(e))
}

#[no_mangle]
unsafe extern "C" fn app_alloc(size: usize, align: usize) -> *mut u8 {
    alloc(Layout::from_size_align_unchecked(size, align))
}
#[no_mangle]
unsafe extern "C" fn app_free(p: *mut u8, size: usize, align: usize) {
    dealloc(p, Layout::from_size_align_unchecked(size, align))
}
#[no_mangle]
unsafe extern "C" fn app_open(path: Span, bits: u8) -> i64 {
    result(open::open(path.bytes(), core::array::from_fn(|i| bits & (1 << i) != 0)).map(i64::from))
}
#[no_mangle]
unsafe extern "C" fn app_read(fd: i32, p: *mut u8, n: usize) -> i64 {
    result(os::read(fd, slice::from_raw_parts_mut(p, n)).map(|n| n as i64))
}
#[no_mangle]
unsafe extern "C" fn app_write(fd: i32, b: Span) -> i64 {
    result(os::write(fd, b.bytes()).map(|n| n as i64))
}
#[no_mangle]
extern "C" fn app_close(fd: i32) {
    let _ = os::close(fd);
}
#[no_mangle]
extern "C" fn app_dup(fd: i32) -> i64 {
    result(os::dup(fd).map(i64::from))
}
#[no_mangle]
extern "C" fn app_seek(fd: i32, offset: i64, origin: u32) -> i64 {
    result(os::lseek(
        fd,
        offset,
        match origin {
            0 => os::SEEK_SET,
            1 => os::SEEK_CUR,
            _ => os::SEEK_END,
        },
    ))
}
#[no_mangle]
unsafe extern "C" fn app_unlink(p: Span) -> i64 {
    if p.bytes().contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(os::unlink(p.bytes()).map(|_| 0))
}
#[no_mangle]
unsafe extern "C" fn app_mkdir(p: Span) -> i64 {
    if p.bytes().contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(os::mkdir(p.bytes(), 0o777).map(|_| 0))
}
#[no_mangle]
unsafe extern "C" fn app_rmdir(p: Span) -> i64 {
    if p.bytes().contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(os::rmdir(p.bytes()).map(|_| 0))
}
#[no_mangle]
unsafe extern "C" fn app_rename(p: Span, q: Span) -> i64 {
    if p.bytes().contains(&0) || q.bytes().contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(os::rename(p.bytes(), q.bytes()).map(|_| 0))
}
#[no_mangle]
extern "C" fn app_now(real: bool) -> i64 {
    use os::time::*;
    result(
        clock_gettime(if real {
            CLOCK_REALTIME
        } else {
            CLOCK_MONOTONIC
        })
        .map(|t| t.tv_sec * 1_000_000_000 + i64::from(t.tv_nsec)),
    )
}
#[no_mangle]
extern "C" fn app_sleep(seconds: i64, nanos: i32) -> i64 {
    let mut remaining = os::time::Timespec::new(seconds, nanos);
    loop {
        match os::time::nanosleep(remaining, Some(&mut remaining)) {
            Err(os::EINTR) => continue,
            r => return result(r.map(|_| 0)),
        }
    }
}
#[no_mangle]
extern "C" fn app_pid() -> i64 {
    result(os::getpid().map(i64::from))
}
#[no_mangle]
extern "C" fn app_exit(code: i32) -> ! {
    os::exit(code)
}
#[no_mangle]
unsafe extern "C" fn app_spawn(
    args: *const Span,
    argc: usize,
    env: *const Span,
    envc: usize,
) -> i64 {
    let argv: Vec<_> = slice::from_raw_parts(args, argc)
        .iter()
        .map(|s| s.bytes())
        .collect();
    let env: Vec<_> = slice::from_raw_parts(env, envc)
        .iter()
        .map(|s| s.bytes())
        .collect();
    if argv.is_empty() || argv.iter().chain(&env).any(|s| s.contains(&0)) {
        return -i64::from(os::EINVAL);
    }
    let path = env.iter().find_map(|s| s.strip_prefix(b"PATH="));
    result(os::spawn::posix_spawnp(argv[0], path, None, None, &argv, &env).map(i64::from))
}
#[no_mangle]
extern "C" fn app_wait(pid: i32, poll: bool) -> i64 {
    loop {
        match os::waitpid(pid, if poll { os::WNOHANG } else { 0 }) {
            Err(os::EINTR) => continue,
            Ok((0, _)) => return 0,
            Ok((_, status)) => return i64::from(status) + 1,
            Err(e) => return -i64::from(e),
        }
    }
}
#[no_mangle]
extern "C" fn app_kill(pid: i32) -> i64 {
    result(os::signal::kill(pid, os::signal::SIGKILL).map(|_| 0))
}

// fd == -1 selects a path relative to cwd. A real fd with no name
// addresses the open file itself, otherwise resolve relative to the directory.
#[no_mangle]
unsafe extern "C" fn app_stat(fd: i32, path: Span, follow: bool, out: *mut [i64; 6]) -> i64 {
    let path = path.bytes();
    if path.contains(&0) {
        return -i64::from(os::EINVAL);
    }
    let stat = if fd >= 0 && path.is_empty() {
        os::fstat(fd)
    } else {
        os::fstatat(
            if fd < 0 { os::AT_FDCWD } else { fd },
            path,
            if follow { 0 } else { os::AT_SYMLINK_NOFOLLOW },
        )
    };
    result(stat.map(|s| {
        out.write([
            i64::from(s.st_mode),
            s.st_size,
            s.st_atim.tv_sec,
            i64::from(s.st_atim.tv_nsec),
            s.st_mtim.tv_sec,
            i64::from(s.st_mtim.tv_nsec),
        ]);
        0
    }))
}
#[no_mangle]
unsafe extern "C" fn app_chmod(fd: i32, path: Span, mode: u32) -> i64 {
    let path = path.bytes();
    if path.contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(
        if fd < 0 {
            os::chmod(path, mode)
        } else {
            os::fchmod(fd, mode)
        }
        .map(|_| 0),
    )
}
#[no_mangle]
extern "C" fn app_sync(fd: i32, _data: bool) -> i64 {
    // ARM64 exposes full fsync for both data and metadata.
    result(os::fsync(fd).map(|_| 0))
}
#[no_mangle]
extern "C" fn app_truncate(fd: i32, size: i64) -> i64 {
    result(os::ftruncate(fd, size).map(|_| 0))
}
#[no_mangle]
unsafe extern "C" fn app_opendir(path: Span) -> i64 {
    if path.bytes().contains(&0) {
        return -i64::from(os::EINVAL);
    }
    result(os::open(path.bytes(), os::O_RDONLY | os::O_DIRECTORY | os::O_CLOEXEC).map(i64::from))
}
#[no_mangle]
unsafe extern "C" fn app_next(fd: i32, out: *mut u8, len: usize) -> i64 {
    let mut entry = os::dirent::DirEntry::EMPTY;
    loop {
        match os::read_dir(fd, slice::from_mut(&mut entry), 0) {
            Ok(0) => return 0,
            Ok(1) => {}
            Ok(_) => return -i64::from(os::EIO),
            Err(e) => return -i64::from(e),
        }
        let name = entry.name();
        if name == b"." || name == b".." {
            continue;
        }
        if name.is_empty() || name.len() > len || name.contains(&b'/') || name.contains(&0) {
            return -i64::from(os::EIO);
        }
        core::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
        return name.len() as i64;
    }
}
