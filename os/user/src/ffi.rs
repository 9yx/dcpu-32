//! DCPU32 ILP32 C ABI. Rust clients can use the slice-based safe wrappers.

mod account;
mod allocation;
mod aio;
mod array;
mod atomic;
mod calendar;
pub(crate) use calendar::reset_zone_lock_in_child;
mod catgets;
pub use catgets::{catclose, catgets, catopen};
pub(crate) use catgets::reset_lock_in_child as reset_catalog_lock_in_child;
mod command;
mod crypt;
pub(crate) use crypt::reset_lock_in_child as reset_crypt_lock_in_child;
mod ctype;
mod devctl;
mod directory;
mod entropy;
mod environment;
mod exec;
mod fenv;
mod glob;
mod dlfcn;
pub use dlfcn::*;
mod gettext;
pub use gettext::*;
pub(crate) use gettext::reset_lock_in_child as reset_gettext_lock_in_child;
mod float_parse;
mod fmtmsg;
pub use float_parse::{atof, strtod, strtof, strtold, wcstod, wcstof, wcstold};
mod group;
mod hash_search;
mod iconv;
pub(crate) use iconv::reset_lock_in_child as reset_iconv_lock_in_child;
mod integer;
mod linux_process;
mod prctl;
pub use prctl::{ioctl, prctl, seccomp};
mod bpf;
mod syscall;
pub use syscall::syscall;
mod capability;
pub use capability::{capget, capset};
mod langinfo;
mod message_queue;
mod named_message_queue;
mod network_order;
mod inet;
mod interfaces;
pub use inet::{inet_ntop, inet_pton};
pub use network_order::{htonl, htons, ntohl, ntohs};
mod libgen;
mod linux_file;
pub use linux_file::{close_range, memfd_create, sendfile, splice, statx};
pub use libgen::{basename, dirname};
mod locale;
pub(crate) use locale::reset_lock_in_child as reset_locale_lock_in_child;
mod math;
mod monetary;
mod ndbm;
mod multibyte;
mod options;
mod pattern;
mod passwd;
mod netdb;
mod nameinfo;
mod addrinfo;
mod resolver;
mod host_db;
mod network_db;
mod protocol_db;
mod service_db;
mod queue;
mod random;
pub(crate) use random::reset_random_lock_in_child;
mod regex;
pub use regex::*;
mod semaphore;
mod pthread_mutex;
mod pthread_rwlock;
mod threads;
mod pthread_condition;
mod pthread_barrier;
mod pthread_spin;
mod scheduling;
pub(crate) mod pthread_cleanup;
mod socket_message;
mod sysv_semaphore;
mod sysv_shared_memory;
mod statvfs;
mod stdio;
mod strings;
mod temporary;
mod pseudo_terminal;
mod termination;
mod syslog;
pub(crate) use syslog::reset_lock_in_child as reset_syslog_lock_in_child;
mod termios_speeds;
mod utmpx;
pub(crate) use utmpx::reset_lock_in_child as reset_utmpx_lock_in_child;
mod tree_search;
mod vm;
mod walk;
mod wctype;
mod wide_strings;
mod wordexp;
pub use wordexp::expand_single_word;
pub use allocation::{aligned_alloc, calloc, free, malloc, posix_memalign, realloc, reallocarray};
pub use array::{bsearch, lfind, lsearch, qsort, qsort_r};
pub use calendar::{
    asctime, asctime_r, ctime, ctime_r, getdate, gmtime, gmtime_r, localtime, localtime_r, mktime, strftime,
    strftime_l, strptime, tzset, wcsftime, Tm, GETDATE_ERR, TZ_HAS_DAYLIGHT, TZ_NAMES, TZ_STANDARD_WEST,
};
pub use command::system;
pub(crate) use command::reset_system_in_child;
pub use crypt::{crypt, encrypt, setkey};
pub use ctype::*;
pub use directory::*;
pub(crate) use environment::caller_path;
pub use environment::{environ, getenv, putenv, secure_getenv, setenv, unsetenv};
pub use exec::{execl, execle, execlp, execv, execve, execvp, fexecve};
pub use glob::{glob_with_compare, globfree, GlobErrorCallback, GlobResult};
pub use group::{endgrent, getgrent, getgrgid, getgrgid_r, getgrnam, getgrnam_r, setgrent, Group};
pub use hash_search::{hcreate, hdestroy, hsearch, HashEntry};
pub use iconv::{iconv, iconv_close, iconv_open};
pub use integer::{
    a64l, abs, atoi, atol, atoll, div, imaxabs, imaxdiv, l64a, labs, ldiv, llabs, lldiv,
    strtoimax, strtol, strtoll, strtoumax, strtoul, strtoull, wcstoimax, wcstol, wcstoll,
    wcstoumax, wcstoul, wcstoull, Div, ImaxDiv, Ldiv, Lldiv,
};
pub use langinfo::*;
pub use locale::*;
pub use message_queue::{msgctl, msgget, msgrcv, msgsnd};
pub use named_message_queue::{mq_close, mq_getattr, mq_open, mq_receive, mq_send, mq_setattr, mq_unlink};
pub use multibyte::*;
pub use options::{getopt, getsubopt, optarg, opterr, optind, optopt};
pub use passwd::{endpwent, getpwent, getpwnam, getpwnam_r, getpwuid, getpwuid_r, setpwent, Passwd};
pub use pattern::{FnmatchLocale, fnmatch};
pub use queue::{insque, remque};
pub use semaphore::*;
pub use pthread_mutex::*;
pub use pthread_condition::*;
pub use socket_message::{recvmsg, sendmsg, MsgHdr};
pub use sysv_semaphore::{semctl, semget, semop, SemBuf};
pub use sysv_shared_memory::{shmat, shmctl, shmdt, shmget};
pub(crate) use exec::encode_c_arguments;
pub use termination::{__dcpu_assert_fail, abort, at_quick_exit, atexit, exit, quick_exit, _Exit};
pub use termios_speeds::*;
pub use stdio::*;
pub use strings::*;
pub use temporary::{mkdtemp, mkostemp, mkstemp, tmpnam};
pub use tree_search::{tdelete, tfind, tsearch, twalk, Visit};
pub use vm::{mlock, mlockall, mmap, mprotect, munlock, munlockall, munmap, posix_madvise, shm_open, shm_unlink};
pub use vm::{posix_mem_offset, posix_typed_mem_get_info, posix_typed_mem_open, PosixTypedMemInfo};
pub use walk::{ftw, nftw};
pub use wctype::*;
pub use wide_strings::*;

use core::ffi::{c_char, c_int, c_long, c_uint, c_void};
use core::ptr;
use core::slice;

use crate::{getpid as client_getpid, EINVAL};

const EFAULT: c_int = 14;

// Guest launchers outside the OS ABI may enter with TP unset.
#[no_mangle]
static mut __dcpu_errno_legacy: [u32; 4] = [0; 4];

unsafe extern "C" {
    pub safe fn __dcpu_errno_location() -> *mut c_int;
}

fn failure(errno: c_int) -> isize {
    unsafe { __dcpu_errno_location().write(errno) };
    -1
}

/// # Safety
/// A writable pointer must have space for a full `struct utsname`.
#[no_mangle]
pub unsafe extern "C" fn uname(name: *mut crate::utsname::Utsname) -> c_int {
    match unsafe { crate::utsname::read_identity(name) } {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// For nonzero length, a non-null name must point to writable storage of that size.
#[no_mangle]
pub unsafe extern "C" fn gethostname(name: *mut c_char, length: usize) -> c_int {
    if length != 0 && name.is_null() {
        return failure(EFAULT) as c_int;
    }
    match unsafe { crate::utsname::copy_hostname(name.cast(), length) } {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn gethostid() -> core::ffi::c_long {
    crate::utsname::gethostid() as core::ffi::c_long
}

static mut LOGIN_NAME: [u8; crate::config::LOGIN_NAME_MAX] = [0; crate::config::LOGIN_NAME_MAX];

#[no_mangle]
pub extern "C" fn getlogin() -> *mut c_char {
    let output = ptr::addr_of_mut!(LOGIN_NAME).cast::<c_char>();
    let error = unsafe { getlogin_r(output, crate::config::LOGIN_NAME_MAX) };
    if error == 0 {
        output
    } else {
        failure(error);
        ptr::null_mut()
    }
}

/// # Safety
/// A non-null destination must be writable for the supplied capacity.
#[no_mangle]
pub unsafe extern "C" fn getlogin_r(output: *mut c_char, capacity: usize) -> c_int {
    let mut buffer = [0; crate::config::LOGIN_NAME_MAX + 1];
    let name = match crate::login::read_name(&mut buffer) {
        Ok(name) => name,
        Err(error) => return error as c_int,
    };
    if capacity <= name.len() {
        return crate::ERANGE as c_int;
    }
    if output.is_null() {
        return EFAULT;
    }
    unsafe {
        output.cast::<u8>().copy_from_nonoverlapping(name.as_ptr(), name.len());
        output.add(name.len()).write(0);
    }
    0
}

#[no_mangle]
pub extern "C" fn sysconf(name: c_int) -> c_long {
    match crate::config::sysconf(name) {
        Ok(value) => value.unwrap_or(-1) as c_long,
        Err(error) => failure(error as c_int) as c_long,
    }
}

/// # Safety
/// A non-null buffer must be writable for the specified length.
#[no_mangle]
pub unsafe extern "C" fn confstr(name: c_int, buffer: *mut c_char, length: usize) -> usize {
    let value = match crate::config::confstr(name) {
        Ok(Some(value)) => value,
        Ok(None) => return 0,
        Err(error) => {
            failure(error as c_int);
            return 0;
        }
    };
    if length != 0 {
        if buffer.is_null() {
            failure(EFAULT as c_int);
            return 0;
        }
        let copied = value.len().min(length - 1);
        unsafe {
            ptr::copy_nonoverlapping(value.as_ptr(), buffer.cast(), copied);
            buffer.add(copied).write(0);
        }
    }
    value.len() + 1
}

/// # Safety
/// `path` must point to a readable NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn pathconf(path: *const c_char, name: c_int) -> c_long {
    let result = crate::config::validate_path_variable(name).and_then(|()| {
        unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
            .and_then(|path| crate::config::pathconf(path, name))
    });
    match result {
        Ok(value) => value.unwrap_or(-1) as c_long,
        Err(error) => failure(error as c_int) as c_long,
    }
}

#[no_mangle]
pub extern "C" fn fpathconf(fd: c_int, name: c_int) -> c_long {
    match crate::config::fpathconf(fd, name) {
        Ok(value) => value.unwrap_or(-1) as c_long,
        Err(error) => failure(error as c_int) as c_long,
    }
}

/// # Safety
/// For a nonzero length, buf must identify that many readable bytes in a
/// single allocation that remains valid throughout the call. Null is accepted
/// for length zero.
#[no_mangle]
pub unsafe extern "C" fn write(fd: c_int, buf: *const c_void, len: usize) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    let bytes = if len == 0 {
        &[]
    } else if buf.is_null() {
        return failure(EFAULT);
    } else {
        unsafe { slice::from_raw_parts(buf.cast(), len) }
    };
    let result = crate::client::write_with_cancellation(fd, bytes, crate::protocol::CANCELLABLE_IO);
    match crate::pthread::cancellation::checkpoint_io(result) {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// The vector table is readable and each nonempty element is a writable range.
#[no_mangle]
pub unsafe extern "C" fn readv(fd: c_int, vectors: *const crate::uio::IoVec, count: c_int) -> isize {
    unsafe { crate::uio::read_raw(fd, vectors, count) }
        .map_or_else(|errno| failure(errno as c_int), |bytes| bytes as isize)
}

/// # Safety
/// The vector table and every nonempty element are readable for the call.
#[no_mangle]
pub unsafe extern "C" fn writev(fd: c_int, vectors: *const crate::uio::IoVec, count: c_int) -> isize {
    unsafe { crate::uio::write_raw(fd, vectors, count) }
        .map_or_else(|errno| failure(errno as c_int), |bytes| bytes as isize)
}

/// # Safety
/// The vector table is readable and each nonempty element is a writable range.
#[no_mangle]
pub unsafe extern "C" fn preadv(fd: c_int, vectors: *const crate::uio::IoVec, count: c_int, offset: i64) -> isize {
    unsafe { crate::uio::positioned_raw(fd, vectors, count, offset, false) }
        .map_or_else(|errno| failure(errno as c_int), |bytes| bytes as isize)
}

/// # Safety
/// The vector table and every nonempty element are readable for the call.
#[no_mangle]
pub unsafe extern "C" fn pwritev(fd: c_int, vectors: *const crate::uio::IoVec, count: c_int, offset: i64) -> isize {
    unsafe { crate::uio::positioned_raw(fd, vectors, count, offset, true) }
        .map_or_else(|errno| failure(errno as c_int), |bytes| bytes as isize)
}

/// # Safety
/// A nonzero length requires writable storage for the requested bytes.
#[no_mangle]
pub unsafe extern "C" fn read(fd: c_int, buf: *mut c_void, len: usize) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    if len != 0 && buf.is_null() {
        return failure(EFAULT);
    }
    // C permits an uninitialized destination.
    let result = unsafe { crate::client::read_into(fd, buf.cast(), len, crate::protocol::CANCELLABLE_IO) };
    match crate::pthread::cancellation::checkpoint_io(result) {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// A nonzero length requires writable storage for the requested bytes.
#[no_mangle]
pub unsafe extern "C" fn pread(fd: c_int, buf: *mut c_void, len: usize, offset: i64) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    if len != 0 && buf.is_null() {
        return failure(EFAULT);
    }
    match unsafe { crate::client::pread_into(fd, buf.cast(), len, offset) } {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// A nonzero length requires that many readable bytes in one allocation.
#[no_mangle]
pub unsafe extern "C" fn pwrite(fd: c_int, buf: *const c_void, len: usize, offset: i64) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    let bytes = if len == 0 {
        &[]
    } else if buf.is_null() {
        return failure(EFAULT);
    } else {
        unsafe { slice::from_raw_parts(buf.cast(), len) }
    };
    match crate::pwrite(fd, bytes, offset) {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// A nonzero length requires writable storage for the requested bytes.
#[no_mangle]
pub unsafe extern "C" fn posix_getdents(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    if len != 0 && buf.is_null() {
        return failure(EFAULT);
    }
    match unsafe { crate::client::getdents_into(fd, buf.cast(), len, flags as u32) } {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

#[no_mangle]
pub extern "C" fn pthread_self() -> u32 {
    crate::pthread::thread_self()
}

#[no_mangle]
pub extern "C" fn pthread_equal(left: u32, right: u32) -> c_int {
    c_int::from(left == right)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PthreadAttr {
    stack: *mut u8,
    stack_size: usize,
    guard_size: usize,
    flags: u32,
    scheduling: crate::process::SchedParam,
}

const _: () = assert!(core::mem::size_of::<PthreadAttr>() == 64 && core::mem::align_of::<PthreadAttr>() == 8);

impl Default for PthreadAttr {
    fn default() -> Self {
        Self {
            stack: core::ptr::null_mut(),
            stack_size: crate::pthread::DEFAULT_STACK_SIZE,
            guard_size: crate::pthread::DEFAULT_GUARD_SIZE,
            flags: 0,
            scheduling: crate::process::SchedParam::default(),
        }
    }
}

impl PthreadAttr {
    pub(crate) fn for_notification(mut self) -> Result<Self, u32> {
        if self.flags == u32::MAX {
            return Err(EINVAL);
        }
        self.flags |= dcpu32_os_abi::process::START_DETACHED;
        Ok(self)
    }

    // The start routine, argument and any user stack must outlive the thread.
    pub(crate) unsafe fn spawn(
        self, start: unsafe extern "C" fn(*mut c_void) -> *mut c_void, argument: *mut c_void,
    ) -> Result<u32, u32> {
        if self.flags == u32::MAX {
            return Err(EINVAL);
        }
        let options = scheduling::start_options(&self)?;
        if self.stack.is_null() {
            unsafe { crate::pthread::create_with_size(start, argument, options, self.stack_size, self.guard_size) }
        } else {
            unsafe { crate::pthread::create_on_stack_with_options(self.stack, self.stack_size, start, argument, options) }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_init(attr: *mut PthreadAttr) -> c_int {
    unsafe { attr.write(PthreadAttr::default()) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_destroy(attr: *mut PthreadAttr) -> c_int {
    unsafe { (*attr).flags = u32::MAX };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setdetachstate(attr: *mut PthreadAttr, state: c_int) -> c_int {
    if !(0..=1).contains(&state) || unsafe { (*attr).flags } == u32::MAX {
        return EINVAL as c_int;
    }
    unsafe { (*attr).flags = ((*attr).flags & !1) | state as u32 };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getdetachstate(attr: *const PthreadAttr, state: *mut c_int) -> c_int {
    let value = unsafe { (*attr).flags };
    if value == u32::MAX { return EINVAL as c_int; }
    unsafe { state.write((value & 1) as c_int) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstacksize(attr: *const PthreadAttr, size: *mut usize) -> c_int {
    let value = unsafe { attr.read() };
    if value.flags == u32::MAX { return EINVAL as c_int; }
    unsafe { size.write(value.stack_size) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setstacksize(attr: *mut PthreadAttr, size: usize) -> c_int {
    let value = unsafe { &mut *attr };
    if value.flags == u32::MAX || !crate::pthread::valid_stack_size(size)
        || (!value.stack.is_null() && !crate::pthread::valid_stack_range(value.stack, size))
    {
        return EINVAL as c_int;
    }
    value.stack_size = size;
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstack(
    attr: *const PthreadAttr, stack: *mut *mut c_void, size: *mut usize,
) -> c_int {
    let value = unsafe { attr.read() };
    if value.flags == u32::MAX { return EINVAL as c_int; }
    unsafe {
        stack.write(value.stack.cast());
        size.write(value.stack_size);
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setstack(attr: *mut PthreadAttr, stack: *mut c_void, size: usize) -> c_int {
    let value = unsafe { &mut *attr };
    if value.flags == u32::MAX || !crate::pthread::valid_stack_range(stack.cast(), size) {
        return EINVAL as c_int;
    }
    value.stack = stack.cast();
    value.stack_size = size;
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getguardsize(attr: *const PthreadAttr, size: *mut usize) -> c_int {
    let value = unsafe { attr.read() };
    if value.flags == u32::MAX { return EINVAL as c_int; }
    unsafe { size.write(value.guard_size) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setguardsize(attr: *mut PthreadAttr, size: usize) -> c_int {
    let value = unsafe { &mut *attr };
    if value.flags == u32::MAX { return EINVAL as c_int; }
    value.guard_size = size;
    0
}

/// # Safety
/// The thread output and optional attributes must be valid. The callback
/// and its argument must remain valid while the worker is running.
/// An application-provided stack must be exclusively writable until thread exit.
#[no_mangle]
pub unsafe extern "C" fn pthread_create(
    thread: *mut u32, attr: *const PthreadAttr, start: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    argument: *mut c_void,
) -> c_int {
    let attr = if attr.is_null() { PthreadAttr::default() } else { unsafe { attr.read() } };
    match unsafe { attr.spawn(start, argument) } {
        Ok(id) => { unsafe { thread.write(id) }; 0 }
        Err(errno) => errno as c_int,
    }
}

/// The output pointer must be writable and the destructor callable until key deletion.
#[no_mangle]
pub unsafe extern "C" fn pthread_key_create(out: *mut u32, destructor: Option<crate::pthread::keys::Destructor>) -> c_int {
    match unsafe { crate::pthread::keys::create(destructor) } {
        Ok(key) => { unsafe { out.write(key) }; 0 }
        Err(errno) => errno as c_int,
    }
}

#[no_mangle]
pub extern "C" fn pthread_key_delete(key: u32) -> c_int {
    crate::pthread::keys::delete(key).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_setspecific(key: u32, value: *const c_void) -> c_int {
    unsafe { crate::pthread::keys::set(key, value) }.err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn pthread_getspecific(key: u32) -> *mut c_void {
    crate::pthread::keys::get(key)
}

/// The control must have static lifetime and be initialized with PTHREAD_ONCE_INIT.
#[no_mangle]
pub unsafe extern "C" fn pthread_once(control: *const crate::pthread::Once, initialize: unsafe extern "C" fn()) -> c_int {
    unsafe { &*control }.call(|| unsafe { initialize() }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn pthread_exit(value: *mut c_void) -> ! {
    match crate::pthread::exit_worker(value as u32).expect("POSIX service rejected thread exit") {}
}

/// # Safety
/// result must point to writable clock ID storage.
#[no_mangle]
pub unsafe extern "C" fn pthread_getcpuclockid(thread: u32, result: *mut c_int) -> c_int {
    if result.is_null() {
        return EINVAL as c_int;
    }
    match crate::time::pthread_getcpuclockid(thread) {
        Ok(clock) => {
            unsafe { result.write(clock) };
            0
        }
        Err(error) => error as c_int,
    }
}

/// # Safety
/// A non-null result must point to a writable pointer on successful return.
#[no_mangle]
pub unsafe extern "C" fn pthread_join(thread: u32, result: *mut *mut c_void) -> c_int {
    match crate::pthread::thread_join(thread) {
        Ok(value) => {
            if !result.is_null() {
                unsafe { result.write(value as usize as *mut c_void) };
            }
            0
        }
        Err(errno) => errno as c_int,
    }
}

#[no_mangle]
pub extern "C" fn pthread_detach(thread: u32) -> c_int {
    crate::pthread::thread_detach(thread).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn getpid() -> c_int {
    match client_getpid() {
        Ok(pid) => pid as c_int,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

fn pid_result(result: Result<i32, u32>) -> c_int {
    result.unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn getppid() -> c_int {
    pid_result(crate::getppid())
}

#[no_mangle]
pub extern "C" fn getpgid(pid: c_int) -> c_int {
    pid_result(crate::getpgid(pid))
}

#[no_mangle]
pub extern "C" fn getpgrp() -> c_int {
    pid_result(crate::getpgrp())
}

#[no_mangle]
pub extern "C" fn setpgid(pid: c_int, group: c_int) -> c_int {
    status_result(crate::setpgid(pid, group))
}

#[no_mangle]
pub extern "C" fn getsid(pid: c_int) -> c_int {
    pid_result(crate::getsid(pid))
}

#[no_mangle]
pub extern "C" fn setsid() -> c_int {
    pid_result(crate::setsid())
}

#[no_mangle]
pub extern "C" fn getpriority(which: c_int, who: c_uint) -> c_int {
    pid_result(crate::resource::getpriority(which, who))
}

#[no_mangle]
pub extern "C" fn setpriority(which: c_int, who: c_uint, nice: c_int) -> c_int {
    status_result(crate::resource::setpriority(which, who, nice))
}

#[no_mangle]
pub extern "C" fn nice(increment: c_int) -> c_int {
    pid_result(crate::resource::nice(increment))
}

fn id_result(result: Result<u32, u32>) -> u32 {
    result.unwrap_or_else(|errno| failure(errno as c_int) as u32)
}

fn status_result(result: Result<(), u32>) -> c_int {
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn pthread_kill(thread: u32, number: c_int) -> c_int {
    crate::signal::pthread_kill(thread, number).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn kill(pid: c_int, number: c_int) -> c_int {
    status_result(crate::signal::kill(pid, number))
}

#[no_mangle]
pub extern "C" fn killpg(group: c_int, number: c_int) -> c_int {
    status_result(crate::signal::killpg(group, number))
}

#[no_mangle]
pub extern "C" fn sched_yield() -> c_int {
    status_result(crate::process::sched_yield())
}

/// # Safety
/// A positive count requires that many pollfd entries with valid input fields
/// and writable revents fields.
#[no_mangle]
pub unsafe extern "C" fn poll(fds: *mut crate::poll::PollFd, count: c_uint, timeout: c_int) -> c_int {
    unsafe { poll_entries(fds, count, |entries| crate::poll::poll_request(entries, timeout)) }
}

/// # Safety
/// The descriptor array follows poll's contract. Non-null timeout and mask are readable.
#[no_mangle]
pub unsafe extern "C" fn ppoll(
    fds: *mut crate::poll::PollFd, count: c_uint, timeout: *const crate::time::Timespec,
    mask: *const crate::signal::SigSet,
) -> c_int {
    let timeout = (!timeout.is_null()).then(|| unsafe { timeout.read() });
    let mask = (!mask.is_null()).then(|| unsafe { mask.read() });
    unsafe { poll_entries(fds, count, |entries| crate::poll::timespec_wait(entries, timeout, mask, 0)) }
}

unsafe fn poll_entries(
    fds: *mut crate::poll::PollFd, count: c_uint,
    wait: impl FnOnce(&mut [crate::poll::PollFd]) -> Result<usize, u32>,
) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    if count as usize > crate::descriptors::OPEN_MAX {
        return failure(EINVAL as c_int) as c_int;
    }
    if count != 0 && fds.is_null() {
        return failure(EFAULT) as c_int;
    }
    use crate::poll::PollFd;
    let mut entries = [PollFd::new(-1, 0); crate::descriptors::OPEN_MAX];
    let entries = &mut entries[..count as usize];
    for (index, entry) in entries.iter_mut().enumerate() {
        let source = unsafe { fds.add(index) };
        let fd = unsafe { ptr::addr_of!((*source).fd).read() };
        let events = if fd < 0 { 0 } else { unsafe { ptr::addr_of!((*source).events).read() } };
        *entry = PollFd::new(fd, events);
    }
    match wait(entries) {
        Ok(ready) => {
            for (index, entry) in entries.iter().enumerate() {
                unsafe { ptr::addr_of_mut!((*fds.add(index)).revents).write(entry.revents) };
            }
            ready as c_int
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// Every non-null set is readable and writable, and a non-null timeout is readable.
#[no_mangle]
pub unsafe extern "C" fn select(
    nfds: c_int, read: *mut crate::select::FdSet, write: *mut crate::select::FdSet,
    exceptions: *mut crate::select::FdSet, timeout: *mut crate::select::Timeval,
) -> c_int {
    let timeout = (!timeout.is_null()).then(|| unsafe { timeout.read() });
    unsafe {
        select_sets([read, write, exceptions], |read, write, exceptions| {
            crate::select::select(nfds, read, write, exceptions, timeout)
        })
    }
}

/// # Safety
/// Every non-null set is readable and writable. Non-null timeout and mask are readable.
#[no_mangle]
pub unsafe extern "C" fn pselect(
    nfds: c_int, read: *mut crate::select::FdSet, write: *mut crate::select::FdSet,
    exceptions: *mut crate::select::FdSet, timeout: *const crate::time::Timespec,
    mask: *const crate::signal::SigSet,
) -> c_int {
    let timeout = (!timeout.is_null()).then(|| unsafe { timeout.read() });
    let mask = (!mask.is_null()).then(|| unsafe { mask.read() });
    unsafe {
        select_sets([read, write, exceptions], |read, write, exceptions| {
            crate::select::pselect(nfds, read, write, exceptions, timeout, mask)
        })
    }
}

unsafe fn select_sets(
    pointers: [*mut crate::select::FdSet; 3],
    wait: impl FnOnce(
        Option<&mut crate::select::FdSet>,
        Option<&mut crate::select::FdSet>,
        Option<&mut crate::select::FdSet>,
    ) -> Result<usize, u32>,
) -> c_int {
    let [mut read, mut write, mut exceptions] = pointers.map(|set| {
        (!set.is_null()).then(|| unsafe { set.read() })
    });
    match wait(read.as_mut(), write.as_mut(), exceptions.as_mut()) {
        Ok(count) => {
            for (pointer, value) in pointers.into_iter().zip([read, write, exceptions]) {
                if let Some(set) = value {
                    unsafe { pointer.write(set) };
                }
            }
            count as c_int
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int {
    match crate::socket::socket(domain, kind, protocol) {
        Ok(fd) => fd,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

unsafe fn unix_address(
    address: *const c_void, length: c_uint,
) -> Result<crate::socket::UnixAddress, u32> {
    use crate::socket::{UnixAddress, ADDRESS_BYTES, AF_UNIX, UNIX_PATH_MAX};

    if address.is_null() {
        return Err(EFAULT as u32);
    }
    if !(2..=ADDRESS_BYTES).contains(&(length as usize)) {
        return Err(crate::EINVAL);
    }
    let address = address.cast::<u8>();
    let family = unsafe { u16::from_le_bytes([address.read(), address.add(1).read()]) };
    if family != AF_UNIX as u16 {
        return Err(crate::EAFNOSUPPORT);
    }
    if length > 2 && unsafe { address.add(2).read() } == 0 {
        return UnixAddress::decode(unsafe { core::slice::from_raw_parts(address, length as usize) });
    }
    let mut path = [0; UNIX_PATH_MAX];
    for (index, byte) in path[..length as usize - 2].iter_mut().enumerate() {
        *byte = unsafe { address.add(index + 2).read() };
        if *byte == 0 {
            return UnixAddress::new(&path[..index]);
        }
    }
    Err(crate::EINVAL)
}

/// # Safety
/// The address contains a readable family and NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn bind(fd: c_int, address: *const c_void, length: c_uint) -> c_int {
    if let Some(size) = unsafe { fixed_sockaddr_size(address, length) } {
        if length as usize != size {
            return failure(crate::EINVAL as c_int) as c_int;
        }
        return status_result(crate::socket::bind_raw(fd, unsafe {
            core::slice::from_raw_parts(address.cast::<u8>(), size)
        }));
    }
    status_result(unsafe { unix_address(address, length) }
        .and_then(|address| crate::socket::bind(fd, &address)))
}

/// # Safety
/// The address contains a readable family and NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn connect(fd: c_int, address: *const c_void, length: c_uint) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    if !address.is_null() && length >= 2 && unsafe { address.cast::<u16>().read_unaligned() } == crate::socket::AF_UNSPEC as u16 {
        return status_result(crate::socket::disconnect_datagram(fd));
    }
    if let Some(size) = unsafe { fixed_sockaddr_size(address, length) } {
        if length as usize != size {
            return failure(crate::EINVAL as c_int) as c_int;
        }
        return status_result(crate::socket::connect_request(fd, unsafe {
            core::slice::from_raw_parts(address.cast::<u8>(), size)
        }));
    }
    status_result(unsafe { unix_address(address, length) }
        .and_then(|address| crate::socket::connect_request(fd, address.bytes())))
}

#[no_mangle]
pub extern "C" fn listen(fd: c_int, backlog: c_int) -> c_int {
    status_result(crate::socket::listen(fd, backlog))
}

unsafe fn datagram_address(address: *const c_void, length: c_uint) -> Result<crate::socket::DatagramAddress, u32> {
    use crate::socket::DatagramAddress;
    if let Some(size) = unsafe { fixed_sockaddr_size(address, length) } {
        if (length as usize) < size {
            return Err(crate::EINVAL);
        }
        let bytes = unsafe { core::slice::from_raw_parts(address.cast::<u8>(), size) };
        return DatagramAddress::decode(bytes);
    }
    unsafe { unix_address(address, length) }.map(DatagramAddress::Unix)
}

unsafe fn fixed_sockaddr_size(address: *const c_void, length: c_uint) -> Option<usize> {
    if address.is_null() || length < 2 { return None; }
    let family = unsafe { address.cast::<u16>().read_unaligned() };
    if i32::from(family) == crate::netlink::AF_NETLINK { Some(12) } else { crate::socket::internet_address_bytes(family) }
}

unsafe fn output_datagram_address(address: *mut c_void, length: *mut c_uint, result: crate::socket::DatagramAddress) {
    result.with_bytes(|bytes| unsafe { output_address_bytes(address, length, bytes) });
}

unsafe fn output_address(
    address: *mut c_void, length: *mut c_uint, result: &crate::socket::UnixAddress,
) {
    unsafe { output_address_bytes(address, length, result.bytes()) };
}

unsafe fn output_address_bytes(address: *mut c_void, length: *mut c_uint, bytes: &[u8]) {
    let capacity = unsafe { length.read() } as usize;
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), address.cast(), bytes.len().min(capacity));
        length.write(bytes.len() as c_uint);
    }
}

/// # Safety
/// With a non-null address, length points to its readable capacity and is writable.
#[no_mangle]
pub unsafe extern "C" fn accept(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    unsafe { accept4(fd, address, length, 0) }
}

/// # Safety
/// With a non-null address, length points to its readable capacity and is writable.
#[no_mangle]
pub unsafe extern "C" fn accept4(
    fd: c_int, address: *mut c_void, length: *mut c_uint, flags: c_int,
) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    if !address.is_null() && length.is_null() {
        return failure(EFAULT) as c_int;
    }
    let mut discarded = 0u8;
    let capacity = if address.is_null() { 0 } else { (unsafe { length.read() }) as usize };
    let (buffer, capacity) = if capacity == 0 {
        (&mut discarded as *mut u8, 1)
    } else {
        (address.cast::<u8>(), capacity)
    };
    match unsafe { crate::socket::accept_raw(fd, flags, buffer, capacity) } {
        Ok((accepted, count)) => {
            if !address.is_null() {
                unsafe { length.write(count as c_uint) };
            }
            accepted
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

unsafe fn get_socket_address(
    fd: c_int, address: *mut c_void, length: *mut c_uint,
    peer: bool,
) -> c_int {
    if address.is_null() || length.is_null() {
        return failure(EFAULT) as c_int;
    }
    let mut bytes = [0; crate::socket::ADDRESS_BYTES];
    status_result(crate::socket::socket_address_raw(fd, peer, &mut bytes).map(|count| unsafe {
        let capacity = length.read() as usize;
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), address.cast(), count.min(capacity));
        length.write(count as c_uint);
    }))
}

/// # Safety
/// Address is writable through the capacity supplied by the writable length.
#[no_mangle]
pub unsafe extern "C" fn getsockname(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    unsafe { get_socket_address(fd, address, length, false) }
}

/// # Safety
/// Address is writable through the capacity supplied by the writable length.
#[no_mangle]
pub unsafe extern "C" fn getpeername(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int {
    unsafe { get_socket_address(fd, address, length, true) }
}

#[no_mangle]
pub extern "C" fn sockatmark(fd: c_int) -> c_int {
    crate::socket::sockatmark(fd).map_or_else(|error| failure(error as c_int) as c_int, c_int::from)
}

/// # Safety
/// The value buffer is writable up to its supplied capacity. Length is readable and writable.
#[no_mangle]
pub unsafe extern "C" fn getsockopt(
    fd: c_int, level: c_int, option: c_int, value: *mut c_void, length: *mut c_uint,
) -> c_int {
    if value.is_null() || length.is_null() {
        return failure(EFAULT) as c_int;
    }
    let write = |bytes: &[u8]| {
        unsafe {
            let capacity = length.read() as usize;
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), value.cast(), capacity.min(bytes.len()));
            if capacity >= bytes.len() {
                length.write(bytes.len() as c_uint);
            }
        }
    };
    use crate::socket::{SO_RCVTIMEO, SO_SNDTIMEO, SOL_SOCKET};
    if level == SOL_SOCKET && matches!(option, SO_RCVTIMEO | SO_SNDTIMEO) {
        status_result(crate::socket::getsockopt_timeval(fd, level, option).map(|time| {
            let mut bytes = [0; 16];
            bytes[..8].copy_from_slice(&time.tv_sec.to_ne_bytes());
            bytes[8..12].copy_from_slice(&time.tv_usec.to_ne_bytes());
            write(&bytes);
        }))
    } else {
        status_result(crate::socket::getsockopt(fd, level, option).map(|value| write(&value.to_ne_bytes())))
    }
}

/// # Safety
/// The option buffer must be readable through the supplied length.
#[no_mangle]
pub unsafe extern "C" fn setsockopt(
    fd: c_int, level: c_int, option: c_int, value: *const c_void, length: c_uint,
) -> c_int {
    use crate::{select::Timeval, socket::{IPPROTO_IP, IP_ADD_MEMBERSHIP, IP_DROP_MEMBERSHIP,
        IPPROTO_IPV6, IPV6_JOIN_GROUP, IPV6_LEAVE_GROUP, IPV6_V6ONLY, IPPROTO_TCP, TCP_NODELAY,
        SO_BROADCAST, SO_REUSEADDR, SO_RCVTIMEO, SO_SNDTIMEO, SOL_SOCKET}};
    if level==SOL_SOCKET && option==crate::socket::SO_DETACH_BPF {
        return status_result(crate::socket::setsockopt(fd,level,option,0));
    }
    if level==SOL_SOCKET && option==crate::socket::SO_ATTACH_BPF {
        if length<4{return failure(crate::EINVAL as i32) as c_int;}
        let reply=crate::transport::invoke(dcpu32_os_abi::READ_USER_WORDS,value as u32,[4,0,0,0]);
        if reply.status!=0{return failure(reply.words[0] as i32) as c_int;}
        return status_result(crate::socket::setsockopt(fd,level,option,reply.words[0] as i32));
    }
    if level == IPPROTO_IP && matches!(option, IP_ADD_MEMBERSHIP | IP_DROP_MEMBERSHIP) {
        if value.is_null() { return failure(EFAULT) as c_int; }
        if (length as usize) < crate::protocol::IPV4_MEMBERSHIP_BYTES {
            return failure(crate::EINVAL as c_int) as c_int;
        }
        let group = unsafe { value.cast::<[u8; 4]>().read_unaligned() };
        let interface = unsafe { value.cast::<u8>().add(4).cast::<[u8; 4]>().read_unaligned() };
        return status_result(crate::socket::set_ipv4_membership(fd, option, group.into(), interface.into()));
    }
    if level == IPPROTO_IPV6 && matches!(option, IPV6_JOIN_GROUP | IPV6_LEAVE_GROUP) {
        if value.is_null() { return failure(EFAULT) as c_int; }
        if (length as usize) < crate::protocol::IPV6_MEMBERSHIP_BYTES {
            return failure(crate::EINVAL as c_int) as c_int;
        }
        let address = unsafe { value.cast::<[u8; 16]>().read_unaligned() };
        let index = unsafe { value.cast::<u8>().add(16).cast::<u32>().read_unaligned() };
        return status_result(crate::socket::set_ipv6_membership(fd, option, address.into(), index));
    }
    if matches!((level, option), (IPPROTO_IPV6, IPV6_V6ONLY) | (IPPROTO_TCP, TCP_NODELAY)
        | (SOL_SOCKET, SO_BROADCAST | SO_REUSEADDR)
        | (crate::netlink::SOL_NETLINK, crate::netlink::NETLINK_ADD_MEMBERSHIP | crate::netlink::NETLINK_DROP_MEMBERSHIP))
    {
        if value.is_null() { return failure(EFAULT) as c_int; }
        if (length as usize) < core::mem::size_of::<c_int>() { return failure(crate::EINVAL as c_int) as c_int; }
        let value = unsafe { value.cast::<c_int>().read_unaligned() };
        return status_result(crate::socket::setsockopt(fd, level, option, value));
    }
    if level != SOL_SOCKET || !matches!(option, SO_RCVTIMEO | SO_SNDTIMEO) {
        return failure(crate::ENOPROTOOPT as c_int) as c_int;
    }
    if value.is_null() {
        return failure(EFAULT) as c_int;
    }
    const _: () = assert!(core::mem::size_of::<Timeval>() == 16);
    if (length as usize) < core::mem::size_of::<Timeval>() {
        return failure(crate::EINVAL as c_int) as c_int;
    }
    let time = value.cast::<Timeval>();
    let time = unsafe { Timeval {
        tv_sec: core::ptr::addr_of!((*time).tv_sec).read_unaligned(),
        tv_usec: core::ptr::addr_of!((*time).tv_usec).read_unaligned(),
    } };
    status_result(crate::socket::setsockopt_timeval(fd, level, option, time))
}

/// # Safety
/// A non-null fds points to two writable C integers.
#[no_mangle]
pub unsafe extern "C" fn socketpair(
    domain: c_int, kind: c_int, protocol: c_int, fds: *mut c_int,
) -> c_int {
    if fds.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::socket::socketpair(domain, kind, protocol) {
        Ok((first, second)) => {
            unsafe {
                fds.write(first);
                fds.add(1).write(second);
            }
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// A positive len requires initialized input bytes.
#[no_mangle]
pub unsafe extern "C" fn send(
    fd: c_int, buffer: *const c_void, len: usize, flags: c_int,
) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
    unsafe { send_bytes(fd, buffer, len, flags) }
}

unsafe fn send_bytes(fd: c_int, buffer: *const c_void, len: usize, flags: c_int) -> isize {
    let bytes = if len == 0 {
        &[]
    } else if buffer.is_null() {
        return failure(EFAULT);
    } else {
        let count = len.min(dcpu32_os_abi::IO_BUFFER_MAX);
        unsafe { slice::from_raw_parts(buffer.cast::<u8>(), count) }
    };
    match crate::socket::send_request(fd, bytes, flags) {
        Ok(count) => count as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// A positive len requires that many writable bytes.
#[no_mangle]
pub unsafe extern "C" fn recv(
    fd: c_int, buffer: *mut c_void, len: usize, flags: c_int,
) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
    unsafe { receive_bytes(fd, buffer, len, flags) }
}

unsafe fn receive_bytes(fd: c_int, buffer: *mut c_void, len: usize, flags: c_int) -> isize {
    if len != 0 && buffer.is_null() {
        return failure(EFAULT);
    }
    match unsafe { crate::socket::recv_into(fd, buffer.cast::<u8>(), len, flags) } {
        Ok(count) => count as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// Nonempty payloads and datagram addresses must be readable through their supplied lengths.
#[no_mangle]
pub unsafe extern "C" fn sendto(
    fd: c_int, buffer: *const c_void, len: usize, flags: c_int, address: *const c_void, length: c_uint,
) -> isize {
    use crate::socket::{getsockopt, SOCK_SEQPACKET, SOCK_STREAM, SOL_SOCKET, SO_TYPE};
    crate::pthread::cancellation::pthread_testcancel();
    if address.is_null() {
        return unsafe { send_bytes(fd, buffer, len, flags) };
    }
    match getsockopt(fd, SOL_SOCKET, SO_TYPE) {
        Ok(SOCK_STREAM | SOCK_SEQPACKET) => return unsafe { send_bytes(fd, buffer, len, flags) },
        Ok(_) => (),
        Err(errno) => return failure(errno as c_int),
    }
    let bytes = if len == 0 {
        &[]
    } else if buffer.is_null() || len > isize::MAX as usize {
        return failure(EFAULT);
    } else {
        unsafe { core::slice::from_raw_parts(buffer.cast(), len) }
    };
    let result = unsafe { datagram_address(address, length) }
        .and_then(|address| crate::socket::sendto_request(fd, bytes, flags, address));
    match result {
        Ok(count) => count as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// The payload and nonnull address destinations must be writable and the
/// nonnull address length must point to a readable and writable capacity.
#[no_mangle]
pub unsafe extern "C" fn recvfrom(
    fd: c_int, buffer: *mut c_void, len: usize, flags: c_int, address: *mut c_void, length: *mut c_uint,
) -> isize {
    use crate::socket::{getsockopt, SOCK_STREAM, SOL_SOCKET, SO_TYPE};
    crate::pthread::cancellation::pthread_testcancel();
    if address.is_null() {
        return unsafe { receive_bytes(fd, buffer, len, flags) };
    }
    if (buffer.is_null() && len != 0) || length.is_null() {
        return failure(EFAULT);
    }
    match getsockopt(fd, SOL_SOCKET, SO_TYPE) {
        Ok(SOCK_STREAM) => {
            let count = unsafe { receive_bytes(fd, buffer, len, flags) };
            if count >= 0 {
                unsafe { length.write(0) };
            }
            return count;
        }
        Ok(_) => (),
        Err(errno) => return failure(errno as c_int),
    }
    match unsafe { crate::socket::recvfrom_into(fd, buffer.cast(), len, flags) } {
        Ok((count, source)) => {
            if let Some(source) = source {
                unsafe { output_datagram_address(address, length, source) };
            } else {
                unsafe { length.write(0) };
            }
            count as isize
        }
        Err(errno) => failure(errno as c_int),
    }
}

#[no_mangle]
pub extern "C" fn shutdown(fd: c_int, how: c_int) -> c_int {
    status_result(crate::socket::shutdown(fd, how))
}

#[no_mangle]
pub extern "C" fn alarm(seconds: c_uint) -> c_uint {
    crate::time::alarm(seconds)
}

#[no_mangle]
pub extern "C" fn pause() -> c_int {
    status_result(crate::signal::pause())
}

/// # Safety
/// The mask points to a readable sigset_t.
#[no_mangle]
pub unsafe extern "C" fn sigsuspend(mask: *const u32) -> c_int {
    if mask.is_null() {
        return failure(EFAULT) as c_int;
    }
    status_result(crate::signal::sigsuspend(unsafe { mask.read() }))
}

/// # Safety
/// The set points to a readable sigset_t and number points to a writable int.
#[no_mangle]
pub unsafe extern "C" fn sigwait(set: *const u32, number: *mut c_int) -> c_int {
    if set.is_null() || number.is_null() {
        return EFAULT;
    }
    match crate::signal::sigwait(unsafe { set.read() }) {
        Ok(signal) => {
            unsafe { number.write(signal) };
            0
        }
        Err(errno) => errno as c_int,
    }
}

/// # Safety
/// `name` points to a writable buffer of at least `SIG2STR_MAX` bytes.
#[no_mangle]
pub unsafe extern "C" fn sig2str(number: c_int, name: *mut c_char) -> c_int {
    let Some(label) = crate::signal::signal_name(number) else { return -1 };
    let bytes = label.to_bytes_with_nul();
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), name.cast(), bytes.len()) };
    0
}

/// # Safety
/// `name` points to a readable C string and `number` is writable.
#[no_mangle]
pub unsafe extern "C" fn str2sig(name: *const c_char, number: *mut c_int) -> c_int {
    let bytes = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    let Some(value) = crate::signal::signal_number(bytes) else { return -1 };
    unsafe { number.write(value) };
    0
}

/// # Safety
/// The set is readable. A non-null info points to writable `siginfo_t`.
#[no_mangle]
pub unsafe extern "C" fn sigwaitinfo(set: *const u32, info: *mut crate::signal::SigInfo) -> c_int {
    unsafe { sigtimedwait(set, info, ptr::null()) }
}

/// # Safety
/// The set and a non-null timeout are readable. A non-null info is writable.
#[no_mangle]
pub unsafe extern "C" fn sigtimedwait(
    set: *const u32, info: *mut crate::signal::SigInfo, timeout: *const crate::time::Timespec,
) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    let set = unsafe { set.read() };
    let result = if timeout.is_null() {
        crate::signal::sigwaitinfo(set)
    } else {
        crate::signal::sigtimedwait(set, unsafe { timeout.read() })
    };
    match result {
        Ok(event) => {
            let number = event.si_signo;
            if !info.is_null() {
                unsafe { info.write(event) };
            }
            number
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn raise(number: c_int) -> c_int {
    status_result(crate::signal::raise(number))
}

#[no_mangle]
pub extern "C" fn sigqueue(pid: c_int, number: c_int, value: crate::signal::SigValue) -> c_int {
    // Both ILP32 union alternatives occupy the same 32-bit word.
    status_result(crate::signal::sigqueue(pid, number, unsafe { value.sival_int } as u32))
}

#[no_mangle]
pub extern "C" fn signal(number: c_int, handler: usize) -> usize {
    let action = crate::signal::SigAction { handler, mask: 0, flags: crate::signal::SA_RESTART };
    crate::signal::sigaction(number, Some(action))
        .map_or_else(|errno| failure(errno as c_int) as usize, |old| old.handler)
}

/// # Safety
/// Non-null action and previous pointers address readable and writable actions.
#[no_mangle]
pub unsafe extern "C" fn sigaction(
    number: c_int, action: *const crate::signal::SigAction, previous: *mut crate::signal::SigAction,
) -> c_int {
    let action = (!action.is_null()).then(|| unsafe { action.read() });
    status_result(crate::signal::sigaction(number, action).map(|old| {
        if !previous.is_null() {
            unsafe { previous.write(old) };
        }
    }))
}

/// # Safety
/// Non-null arguments address readable or writable `stack_t` objects,
/// respectively. An enabled stack must remain writable and reserved for signals.
#[no_mangle]
pub unsafe extern "C" fn sigaltstack(
    stack: *const crate::signal::SignalStack, previous: *mut crate::signal::SignalStack,
) -> c_int {
    let stack = (!stack.is_null()).then(|| unsafe { stack.read() });
    status_result(unsafe { crate::signal::sigaltstack(stack) }.map(|old| {
        if !previous.is_null() {
            unsafe { previous.write(old) };
        }
    }))
}

/// # Safety
/// Non-null set and previous pointers address readable and writable masks.
#[no_mangle]
pub unsafe extern "C" fn sigprocmask(how: c_int, set: *const u32, previous: *mut u32) -> c_int {
    let error = unsafe { pthread_sigmask(how, set, previous) };
    if error == 0 { 0 } else { failure(error) as c_int }
}

/// # Safety
/// Non-null set and previous pointers address readable and writable masks.
#[no_mangle]
pub unsafe extern "C" fn pthread_sigmask(how: c_int, set: *const u32, previous: *mut u32) -> c_int {
    let set = (!set.is_null()).then(|| unsafe { set.read() });
    match crate::signal::sigprocmask(how as u32, set) {
        Ok(old) => {
            if !previous.is_null() { unsafe { previous.write(old) }; }
            0
        }
        Err(error) => error as c_int,
    }
}

/// # Safety
/// A non-null set points to a writable mask.
#[no_mangle]
pub unsafe extern "C" fn sigpending(set: *mut u32) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    status_result(crate::signal::sigpending().map(|pending| unsafe { set.write(pending) }))
}

/// # Safety
/// A non-null set points to a writable mask.
#[no_mangle]
pub unsafe extern "C" fn sigemptyset(set: *mut u32) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    unsafe { set.write(0) };
    0
}

/// # Safety
/// A non-null set points to a writable mask.
#[no_mangle]
pub unsafe extern "C" fn sigfillset(set: *mut u32) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    unsafe { set.write(crate::signal::sigfillset()) };
    0
}

/// # Safety
/// A non-null set points to an initialized writable mask.
#[no_mangle]
pub unsafe extern "C" fn sigaddset(set: *mut u32, number: c_int) -> c_int {
    unsafe { modify_sigset(set, number, |set, bit| set | bit) }
}

/// # Safety
/// A non-null set points to an initialized writable mask.
#[no_mangle]
pub unsafe extern "C" fn sigdelset(set: *mut u32, number: c_int) -> c_int {
    unsafe { modify_sigset(set, number, |set, bit| set & !bit) }
}

unsafe fn modify_sigset(set: *mut u32, number: c_int, modify: impl FnOnce(u32, u32) -> u32) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    let Some(bit) = crate::signal::signal_bit(number) else { return failure(EINVAL as c_int) as c_int; };
    unsafe { set.write(modify(set.read(), bit)) };
    0
}

/// # Safety
/// A non-null set points to an initialized readable mask.
#[no_mangle]
pub unsafe extern "C" fn sigismember(set: *const u32, number: c_int) -> c_int {
    if set.is_null() {
        return failure(EFAULT) as c_int;
    }
    let Some(bit) = crate::signal::signal_bit(number) else { return failure(EINVAL as c_int) as c_int; };
    c_int::from((unsafe { set.read() } & bit) != 0)
}

#[no_mangle]
pub extern "C" fn getuid() -> u32 {
    id_result(crate::getuid())
}

#[no_mangle]
pub extern "C" fn geteuid() -> u32 {
    id_result(crate::geteuid())
}

#[no_mangle]
pub extern "C" fn getgid() -> u32 {
    id_result(crate::getgid())
}

#[no_mangle]
pub extern "C" fn getegid() -> u32 {
    id_result(crate::getegid())
}

unsafe fn read_ids(
    outputs: [*mut u32; 3], read: fn() -> Result<[u32; 3], u32>,
) -> c_int {
    if outputs.iter().any(|output| output.is_null()) {
        return failure(EFAULT) as c_int;
    }
    status_result(read().map(|ids| {
        for (output, id) in outputs.into_iter().zip(ids) {
            unsafe { output.write(id) };
        }
    }))
}

/// # Safety
/// All non-null outputs must point to writable user ID storage.
#[no_mangle]
pub unsafe extern "C" fn getresuid(real: *mut u32, effective: *mut u32, saved: *mut u32) -> c_int {
    unsafe { read_ids([real, effective, saved], crate::getresuid) }
}

/// # Safety
/// All non-null outputs must point to writable group ID storage.
#[no_mangle]
pub unsafe extern "C" fn getresgid(real: *mut u32, effective: *mut u32, saved: *mut u32) -> c_int {
    unsafe { read_ids([real, effective, saved], crate::getresgid) }
}

#[no_mangle]
pub extern "C" fn setresuid(real: u32, effective: u32, saved: u32) -> c_int {
    status_result(crate::setresuid(real, effective, saved))
}

#[no_mangle]
pub extern "C" fn setresgid(real: u32, effective: u32, saved: u32) -> c_int {
    status_result(crate::setresgid(real, effective, saved))
}

#[no_mangle]
pub extern "C" fn setreuid(real: u32, effective: u32) -> c_int {
    status_result(crate::setreuid(real, effective))
}

#[no_mangle]
pub extern "C" fn setregid(real: u32, effective: u32) -> c_int {
    status_result(crate::setregid(real, effective))
}

#[no_mangle]
pub extern "C" fn setuid(uid: u32) -> c_int {
    status_result(crate::setuid(uid))
}

#[no_mangle]
pub extern "C" fn seteuid(uid: u32) -> c_int {
    status_result(crate::seteuid(uid))
}

#[no_mangle]
pub extern "C" fn setgid(gid: u32) -> c_int {
    status_result(crate::setgid(gid))
}

#[no_mangle]
pub extern "C" fn setegid(gid: u32) -> c_int {
    status_result(crate::setegid(gid))
}

/// # Safety
/// A positive capacity requires that many writable group IDs.
#[no_mangle]
pub unsafe extern "C" fn getgroups(capacity: c_int, groups: *mut u32) -> c_int {
    if capacity < 0 {
        return failure(EINVAL as c_int) as c_int;
    }
    if capacity != 0 && groups.is_null() {
        return failure(EFAULT) as c_int;
    }
    let result = unsafe { crate::client::getgroups_into(groups, capacity as usize) };
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |count| count as c_int)
}

/// # Safety
/// A positive count requires that many readable group IDs.
#[no_mangle]
pub unsafe extern "C" fn setgroups(count: usize, groups: *const u32) -> c_int {
    if count > crate::NGROUPS_MAX {
        return failure(EINVAL as c_int) as c_int;
    }
    let groups = if count == 0 {
        &[]
    } else if groups.is_null() {
        return failure(EFAULT) as c_int;
    } else {
        unsafe { slice::from_raw_parts(groups, count) }
    };
    status_result(crate::setgroups(groups))
}

#[no_mangle]
pub extern "C" fn umask(mask: u32) -> u32 {
    id_result(crate::umask(mask))
}

#[no_mangle]
pub extern "C" fn fchmod(fd: c_int, mode: u32) -> c_int {
    status_result(crate::fchmod(fd, mode))
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn chmod(path: *const c_char, mode: u32) -> c_int {
    unsafe { fchmodat(crate::AT_FDCWD, path, mode, 0) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn fchmodat(dirfd: c_int, path: *const c_char, mode: u32, flags: c_int) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::fchmodat(dirfd, path, mode, flags as u32));
    status_result(result)
}

/// # Safety
/// A non-null times points to two timespecs, with seconds initialized for explicit values.
#[no_mangle]
pub unsafe extern "C" fn futimens(fd: c_int, times: *const crate::stat::Timespec) -> c_int {
    status_result(crate::futimens(fd, unsafe { read_file_times(times) }))
}

/// # Safety
/// Path points to a C string and a non-null times points to two timespecs.
/// Explicit values have both fields initialized.
#[no_mangle]
pub unsafe extern "C" fn utimensat(
    dirfd: c_int, path: *const c_char, times: *const crate::stat::Timespec, flags: c_int,
) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::utimensat(dirfd, path, unsafe { read_file_times(times) }, flags as u32));
    status_result(result)
}

/// # Safety
/// Path points to a readable C string. A non-null times points to two
/// initialized timeval records.
#[no_mangle]
pub unsafe extern "C" fn utimes(path: *const c_char, times: *const crate::select::Timeval) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| {
            let times = (!times.is_null()).then(|| unsafe { [times.read(), times.add(1).read()] });
            crate::utimes(path, times)
        });
    status_result(result)
}

unsafe fn read_file_times(times: *const crate::stat::Timespec) -> Option<[crate::stat::Timespec; 2]> {
    if times.is_null() {
        return None;
    }
    Some([0, 1].map(|index| unsafe {
        let time = times.add(index);
        let nanos = ptr::addr_of!((*time).tv_nsec).read();
        // POSIX ignores tv_sec for UTIME_NOW and UTIME_OMIT.
        let seconds = if (0..1_000_000_000).contains(&nanos) {
            ptr::addr_of!((*time).tv_sec).read()
        } else {
            0
        };
        crate::stat::Timespec::new(seconds, nanos)
    }))
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn access(path: *const c_char, mode: c_int) -> c_int {
    unsafe { faccessat(crate::AT_FDCWD, path, mode, 0) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn faccessat(dirfd: c_int, path: *const c_char, mode: c_int, flags: c_int) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::faccessat(dirfd, path, mode as u32, flags as u32));
    status_result(result)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn chown(path: *const c_char, owner: u32, group: u32) -> c_int {
    unsafe { fchownat(crate::AT_FDCWD, path, owner, group, 0) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn lchown(path: *const c_char, owner: u32, group: u32) -> c_int {
    unsafe { fchownat(crate::AT_FDCWD, path, owner, group, crate::AT_SYMLINK_NOFOLLOW as c_int) }
}

#[no_mangle]
pub extern "C" fn fchown(fd: c_int, owner: u32, group: u32) -> c_int {
    status_result(crate::fchown(fd, owner, group))
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn fchownat(
    dirfd: c_int, path: *const c_char, owner: u32, group: u32, flags: c_int,
) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::fchownat(dirfd, path, owner, group, flags as u32));
    status_result(result)
}

#[no_mangle]
pub extern "C" fn close(fd: c_int) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    status_result(crate::close(fd))
}

#[no_mangle]
pub extern "C" fn posix_close(fd: c_int, flags: c_int) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    status_result(crate::posix_close(fd, flags))
}

/// # Safety
/// A non-null fds points to two writable C ints.
#[no_mangle]
pub unsafe extern "C" fn pipe(fds: *mut c_int) -> c_int {
    unsafe { pipe2(fds, 0) }
}

/// # Safety
/// A non-null fds points to two writable C ints.
#[no_mangle]
pub unsafe extern "C" fn pipe2(fds: *mut c_int, flags: c_int) -> c_int {
    if fds.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::pipe2(flags as u32) {
        Ok((read, write)) => {
            unsafe {
                fds.write(read);
                fds.add(1).write(write);
            }
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn dup(fd: c_int) -> c_int {
    crate::dup(fd).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn dup2(fd: c_int, target: c_int) -> c_int {
    crate::dup2(fd, target).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn dup3(fd: c_int, target: c_int, flags: c_int) -> c_int {
    crate::dup3(fd, target, flags as u32).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// Status and duplicate setters require an int. Record-lock commands require
/// a pointer to a flock with initialized input fields.
#[no_mangle]
pub unsafe extern "C" fn fcntl(fd: c_int, command: c_int, mut args: ...) -> c_int {
    use crate::{F_DUPFD, F_DUPFD_CLOEXEC, F_DUPFD_CLOFORK, F_SETFD, F_SETFL};
    use crate::lock::{
        fcntl_lock, Flock, F_GETLK, F_OFD_GETLK, F_OFD_SETLK, F_OFD_SETLKW, F_SETLK, F_SETLKW, F_UNLCK,
    };
    let command = command as u32;
    if matches!(command, F_GETLK | F_SETLK | F_SETLKW | F_OFD_GETLK | F_OFD_SETLK | F_OFD_SETLKW) {
        let argument = unsafe { args.next_arg::<*mut Flock>() };
        if argument.is_null() {
            return failure(EFAULT) as c_int;
        }
        let ofd = matches!(command, F_OFD_GETLK | F_OFD_SETLK | F_OFD_SETLKW);
        let mut lock = unsafe {
            Flock {
                l_type: ptr::addr_of!((*argument).l_type).read(),
                l_whence: ptr::addr_of!((*argument).l_whence).read(),
                l_start: ptr::addr_of!((*argument).l_start).read(),
                l_len: ptr::addr_of!((*argument).l_len).read(),
                l_pid: if ofd { ptr::addr_of!((*argument).l_pid).read() } else { 0 },
            }
        };
        return status_result(fcntl_lock(fd, command, &mut lock).map(|()| {
            if matches!(command, F_GETLK | F_OFD_GETLK) {
                unsafe {
                    if lock.l_type == F_UNLCK {
                        ptr::addr_of_mut!((*argument).l_type).write(F_UNLCK);
                    } else {
                        argument.write(lock);
                    }
                }
            }
        }));
    }
    let arg = match command {
        F_DUPFD | F_DUPFD_CLOEXEC | F_DUPFD_CLOFORK | F_SETFD | F_SETFL | crate::memfd::F_ADD_SEALS => {
            unsafe { args.next_arg::<c_int>() as u32 }
        }
        _ => 0,
    };
    crate::fcntl(fd, command, arg).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn lockf(fd: c_int, function: c_int, length: i64) -> c_int {
    status_result(crate::lock::lockf(fd, function, length))
}

/// # Safety
/// The pathname points to a readable C string. O_CREAT requires a mode argument.
#[no_mangle]
pub unsafe extern "C" fn open(path: *const c_char, flags: c_int, mut args: ...) -> c_int {
    let flags = flags as u32;
    let mode = if flags & crate::O_CREAT != 0 { unsafe { args.next_arg::<u32>() } } else { 0 };
    unsafe { open_path(path, flags, mode) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn creat(path: *const c_char, mode: u32) -> c_int {
    unsafe { open_path(path, crate::O_WRONLY | crate::O_CREAT | crate::O_TRUNC, mode) }
}

unsafe fn open_path(path: *const c_char, flags: u32, mode: u32) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    let result = unsafe { bounded_string(path, crate::protocol::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|bytes| crate::client::open_mode_request(bytes, flags, mode, crate::protocol::CANCELLABLE_IO));
    crate::pthread::cancellation::checkpoint_io(result).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// The pathname points to a readable C string. O_CREAT requires a mode argument.
#[no_mangle]
pub unsafe extern "C" fn openat(dirfd: c_int, path: *const c_char, flags: c_int, mut args: ...) -> c_int {
    crate::pthread::cancellation::pthread_testcancel();
    let flags = flags as u32;
    let mode = if flags & crate::O_CREAT != 0 { unsafe { args.next_arg::<u32>() } } else { 0 };
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::client::openat_request(dirfd, path, flags, mode, crate::protocol::CANCELLABLE_IO));
    result.unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn chdir(path: *const c_char) -> c_int {
    let result = unsafe { bounded_string(path, crate::protocol::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(crate::chdir);
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn fchdir(fd: c_int) -> c_int {
    crate::fchdir(fd).map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// A nonzero size requires writable storage for that many bytes.
#[no_mangle]
pub unsafe extern "C" fn getcwd(buffer: *mut c_char, len: usize) -> *mut c_char {
    let result = if len != 0 && buffer.is_null() {
        Err(EFAULT as u32)
    } else {
        unsafe { crate::client::getcwd_into(buffer.cast(), len) }
    };
    match result {
        Ok(_) => buffer,
        Err(errno) => {
            failure(errno as c_int);
            ptr::null_mut()
        }
    }
}

/// The input must be a readable C string. A non-null destination must hold
/// PATH_MAX writable bytes. A null destination requests a freeable buffer.
#[no_mangle]
pub unsafe extern "C" fn realpath(path: *const c_char, output: *mut c_char) -> *mut c_char {
    let result = (|| {
        if path.is_null() {
            return Err(EINVAL);
        }
        let path = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }?;
        let mut frame = [0; crate::PATH_MAX];
        let length = crate::client::realpath_frame(path, &mut frame)?;
        let output = if output.is_null() {
            let buffer = crate::allocator::allocate(length, crate::allocator::ALIGN);
            if buffer.is_null() {
                return Err(crate::ENOMEM);
            }
            buffer.cast()
        } else {
            output
        };
        unsafe { ptr::copy_nonoverlapping(frame.as_ptr(), output.cast(), length) };
        Ok(output)
    })();
    result.unwrap_or_else(|error| {
        failure(error as c_int);
        ptr::null_mut()
    })
}

/// The caller owns a readable C string through its NUL or the scan limit.
pub(crate) unsafe fn bounded_string<'a>(
    p: *const core::ffi::c_char, limit: usize, too_long: u32,
) -> Result<&'a [u8], u32> {
    if p.is_null() {
        return Err(EFAULT as u32);
    }
    for len in 0..limit {
        if unsafe { p.add(len).read() } == 0 {
            return Ok(unsafe { slice::from_raw_parts(p.cast::<u8>(), len) });
        }
    }
    Err(too_long)
}

#[no_mangle]
pub extern "C" fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64 {
    crate::lseek(fd, offset, whence as u32).unwrap_or_else(|errno| failure(errno as c_int) as i64)
}

#[no_mangle]
pub extern "C" fn ftruncate(fd: c_int, length: i64) -> c_int {
    crate::ftruncate(fd, length).map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn posix_fadvise(fd: c_int, offset: i64, length: i64, advice: c_int) -> c_int {
    crate::posix_fadvise(fd, offset, length, advice).map_or_else(|errno| errno as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn posix_fallocate(fd: c_int, offset: i64, length: i64) -> c_int {
    crate::posix_fallocate(fd, offset, length).map_or_else(|errno| errno as c_int, |()| 0)
}

/// # Safety
/// The path must point to a readable, NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn truncate(path: *const c_char, length: i64) -> c_int {
    let result = unsafe { bounded_string(path, crate::protocol::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::truncate(path, length));
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn fsync(fd: c_int) -> c_int {
    crate::fsync(fd).map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn fdatasync(fd: c_int) -> c_int {
    crate::fdatasync(fd).map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn sync() {
    let _ = crate::sync();
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    let result = unsafe { bounded_string(path, crate::protocol::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(crate::unlink);
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mkdir(path: *const c_char, mode: u32) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::mkdir(path, mode));
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn rmdir(path: *const c_char) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(crate::rmdir);
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mkdirat(dirfd: c_int, path: *const c_char, mode: u32) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::mkdirat(dirfd, path, mode));
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mkfifo(path: *const c_char, mode: u32) -> c_int {
    unsafe { mkfifoat(crate::AT_FDCWD, path, mode) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mkfifoat(dirfd: c_int, path: *const c_char, mode: u32) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::mkfifoat(dirfd, path, mode));
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mknod(path: *const c_char, mode: u32, device: u32) -> c_int {
    unsafe { mknodat(crate::AT_FDCWD, path, mode, device) }
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn mknodat(dirfd: c_int, path: *const c_char, mode: u32, device: u32) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::mknodat(dirfd, path, mode, device));
    status_result(result)
}

/// # Safety
/// The pathname points to a readable C string.
#[no_mangle]
pub unsafe extern "C" fn unlinkat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int {
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::unlinkat(dirfd, path, flags as u32));
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// Both paths point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn rename(old: *const c_char, new: *const c_char) -> c_int {
    unsafe { with_path_pair(old, new, crate::rename) }
}

/// # Safety
/// Both paths point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn link(old: *const c_char, new: *const c_char) -> c_int {
    unsafe { with_path_pair(old, new, crate::link) }
}

/// # Safety
/// Both paths point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn renameat(oldfd: c_int, old: *const c_char, newfd: c_int, new: *const c_char) -> c_int {
    unsafe { with_path_pair(old, new, |old, new| crate::renameat(oldfd, old, newfd, new)) }
}

/// # Safety
/// Both paths point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn linkat(
    oldfd: c_int, old: *const c_char, newfd: c_int, new: *const c_char, flags: c_int,
) -> c_int {
    unsafe { with_path_pair(old, new, |old, new| crate::linkat(oldfd, old, newfd, new, flags as u32)) }
}

/// # Safety
/// Both arguments point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn symlink(target: *const c_char, path: *const c_char) -> c_int {
    unsafe { symlinkat(target, crate::AT_FDCWD, path) }
}

/// # Safety
/// The target and pathname point to readable C strings.
#[no_mangle]
pub unsafe extern "C" fn symlinkat(target: *const c_char, dirfd: c_int, path: *const c_char) -> c_int {
    unsafe { with_path_pair(target, path, |target, path| crate::symlinkat(target, dirfd, path)) }
}

/// # Safety
/// The pathname is a readable C string. A nonzero len requires writable storage.
#[no_mangle]
pub unsafe extern "C" fn readlink(path: *const c_char, output: *mut c_char, len: usize) -> isize {
    unsafe { readlinkat(crate::AT_FDCWD, path, output, len) }
}

/// # Safety
/// The pathname is a readable C string. A nonzero len requires writable storage.
#[no_mangle]
pub unsafe extern "C" fn readlinkat(
    dirfd: c_int, path: *const c_char, output: *mut c_char, len: usize,
) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    if len != 0 && output.is_null() {
        return failure(EFAULT);
    }
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| unsafe { crate::client::readlink_into(dirfd, path, output.cast(), len) });
    result.map_or_else(|errno| failure(errno as c_int), |count| count as isize)
}

/// # Safety
/// Both path arguments must be readable C strings.
#[no_mangle]
pub unsafe extern "C" fn pivot_root(new_root: *const c_char, put_old: *const c_char) -> c_int {
    unsafe { with_path_pair(new_root, put_old, crate::pivot_root) }
}

/// # Safety
/// For a directory bind mount the source and target must be readable C strings.
#[no_mangle]
pub unsafe extern "C" fn mount(
    source: *const c_char, target: *const c_char, _filesystem: *const c_char,
    flags: core::ffi::c_ulong, _data: *const core::ffi::c_void,
) -> c_int {
    const MS_BIND: core::ffi::c_ulong = 4096;
    if flags != MS_BIND {
        return failure(crate::EOPNOTSUPP as c_int) as c_int;
    }
    unsafe { with_path_pair(source, target, crate::bind_mount) }
}

unsafe fn with_path_pair(
    old: *const c_char, new: *const c_char, operation: impl FnOnce(&[u8], &[u8]) -> Result<(), u32>,
) -> c_int {
    let result = (|| {
        let old = unsafe { bounded_string(old, crate::PATH_MAX, crate::ENAMETOOLONG) }?;
        let new = unsafe { bounded_string(new, crate::PATH_MAX, crate::ENAMETOOLONG) }?;
        operation(old, new)
    })();
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |()| 0)
}

/// # Safety
/// The path is a readable C string. A non-null output points to a writable Stat.
#[no_mangle]
pub unsafe extern "C" fn stat(path: *const core::ffi::c_char, output: *mut crate::stat::Stat) -> c_int {
    unsafe { fstatat(crate::AT_FDCWD, path, output, 0) }
}

/// # Safety
/// The path must be a readable C string.
#[no_mangle]
pub unsafe extern "C" fn ftok(path: *const c_char, id: c_int) -> c_int {
    unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::stat::ftok(path, id))
        .unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// The path is a readable C string. A non-null output points to a writable Stat.
#[no_mangle]
pub unsafe extern "C" fn lstat(path: *const c_char, output: *mut crate::stat::Stat) -> c_int {
    unsafe { fstatat(crate::AT_FDCWD, path, output, crate::AT_SYMLINK_NOFOLLOW as c_int) }
}

/// # Safety
/// The path is a readable C string. A non-null output points to a writable Stat.
#[no_mangle]
pub unsafe extern "C" fn fstatat(
    dirfd: c_int, path: *const c_char, output: *mut crate::stat::Stat, flags: c_int,
) -> c_int {
    if output.is_null() {
        return failure(EFAULT) as c_int;
    }
    let result = unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|path| crate::fstatat(dirfd, path, flags as u32));
    match result {
        Ok(value) => {
            unsafe { output.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// A non-null output points to a writable Stat.
#[no_mangle]
pub unsafe extern "C" fn fstat(fd: c_int, output: *mut crate::stat::Stat) -> c_int {
    if output.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::fstat(fd) {
        Ok(value) => {
            unsafe { output.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn tcgetpgrp(fd: c_int) -> c_int {
    crate::tcgetpgrp(fd).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn tcgetsid(fd: c_int) -> c_int {
    crate::tcgetsid(fd).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// `size` points to writable, aligned storage for a `WinSize`.
#[no_mangle]
pub unsafe extern "C" fn tcgetwinsize(fd: c_int, size: *mut crate::termios::WinSize) -> c_int {
    if size.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::tcgetwinsize(fd) {
        Ok(value) => {
            unsafe { size.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// `size` points to an initialized, aligned `WinSize`.
#[no_mangle]
pub unsafe extern "C" fn tcsetwinsize(fd: c_int, size: *const crate::termios::WinSize) -> c_int {
    if size.is_null() {
        return failure(EFAULT) as c_int;
    }
    status_result(crate::tcsetwinsize(fd, unsafe { &*size }))
}

#[no_mangle]
pub extern "C" fn isatty(fd: c_int) -> c_int {
    let errno = match crate::isatty(fd) {
        Ok(true) => return 1,
        Ok(false) => crate::ENOTTY,
        Err(errno) => errno,
    };
    failure(errno as c_int);
    0
}

/// # Safety
/// Calls and access to the returned library-owned buffer must be serialized.
#[no_mangle]
pub unsafe extern "C" fn ttyname(fd: c_int) -> *mut c_char {
    static mut NAME: [u8; crate::TTY_NAME_MAX] = [0; crate::TTY_NAME_MAX];
    let name = ptr::addr_of_mut!(NAME).cast();
    let error = unsafe { ttyname_r(fd, name, crate::TTY_NAME_MAX) };
    if error != 0 {
        failure(error);
        return ptr::null_mut();
    }
    name
}

/// # Safety
/// A non-null `name` must point to at least `namesize` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn ttyname_r(fd: c_int, name: *mut c_char, namesize: usize) -> c_int {
    let mut buffer = [0; crate::TTY_NAME_MAX];
    let path = match crate::ttyname(fd, &mut buffer) {
        Ok(path) => path,
        Err(errno) => return errno as c_int,
    };
    let size = path.to_bytes_with_nul().len();
    if namesize < size {
        return crate::ERANGE as c_int;
    }
    if name.is_null() {
        return EFAULT;
    }
    unsafe { name.copy_from_nonoverlapping(path.as_ptr(), size) };
    0
}

#[no_mangle]
pub extern "C" fn tcsetpgrp(fd: c_int, group: c_int) -> c_int {
    status_result(crate::tcsetpgrp(fd, group))
}

/// # Safety
/// `attrs` points to writable, aligned storage for a `Termios`.
#[no_mangle]
pub unsafe extern "C" fn tcgetattr(fd: c_int, attrs: *mut crate::termios::Termios) -> c_int {
    if attrs.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::tcgetattr(fd) {
        Ok(value) => {
            unsafe { attrs.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// `attrs` points to an initialized, aligned `Termios`.
#[no_mangle]
pub unsafe extern "C" fn tcsetattr(
    fd: c_int,
    action: c_int,
    attrs: *const crate::termios::Termios,
) -> c_int {
    if attrs.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::tcsetattr(fd, action as u32, unsafe { &*attrs }) {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn tcflush(fd: c_int, queue_selector: c_int) -> c_int {
    status_result(crate::tcflush(fd, queue_selector as u32))
}

#[no_mangle]
pub extern "C" fn tcdrain(fd: c_int) -> c_int {
    status_result(crate::tcdrain(fd))
}

#[no_mangle]
pub extern "C" fn tcsendbreak(fd: c_int, duration: c_int) -> c_int {
    status_result(crate::tcsendbreak(fd, duration))
}

#[no_mangle]
pub extern "C" fn tcflow(fd: c_int, action: c_int) -> c_int {
    status_result(crate::tcflow(fd, action as u32))
}

#[no_mangle]
pub extern "C" fn fork() -> c_int {
    crate::fork().unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[allow(non_snake_case)]
#[no_mangle]
pub extern "C" fn _Fork() -> c_int {
    crate::fork_without_handlers().unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// Each callback must remain callable until exec or process exit.
#[no_mangle]
pub unsafe extern "C" fn pthread_atfork(
    prepare: Option<crate::atfork::Handler>,
    parent: Option<crate::atfork::Handler>,
    child: Option<crate::atfork::Handler>,
) -> c_int {
    unsafe { crate::atfork::register(prepare, parent, child) }
        .map_or_else(|errno| errno as c_int, |()| 0)
}

/// # Safety
/// A non-null status points to writable, aligned storage for an int.
#[no_mangle]
pub unsafe extern "C" fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int {
    match crate::waitpid(pid, options as u32) {
        Ok((child, encoded)) => {
            if child > 0 && !status.is_null() {
                unsafe { status.write(encoded) };
            }
            child
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// A non-null status points to writable, aligned storage for an int.
#[no_mangle]
pub unsafe extern "C" fn wait(status: *mut c_int) -> c_int {
    unsafe { waitpid(-1, status, 0) }
}

/// # Safety
/// A non-null info points to writable, aligned storage for siginfo_t.
#[no_mangle]
pub unsafe extern "C" fn waitid(
    idtype: c_uint,
    id: c_uint,
    info: *mut crate::signal::SigInfo,
    options: c_int,
) -> c_int {
    use crate::signal::{SigInfo, SIGCHLD};

    if info.is_null() {
        crate::pthread::cancellation::pthread_testcancel();
        return failure(EFAULT) as c_int;
    }
    let result = match crate::waitid(idtype, id, options as u32) {
        Ok(Some(event)) => SigInfo {
            si_signo: SIGCHLD,
            si_code: event.code as c_int,
            si_pid: event.pid,
            si_uid: event.uid,
            si_status: event.status,
            ..SigInfo::EMPTY
        },
        Ok(None) => SigInfo::EMPTY,
        Err(errno) => return failure(errno as c_int) as c_int,
    };
    unsafe { info.write(result) };
    0
}

#[no_mangle]
pub extern "C" fn _exit(status: c_int) -> ! {
    crate::exit(status)
}

/// # Safety
/// A non-null result points to writable storage for a struct tms.
#[no_mangle]
pub unsafe extern "C" fn times(result: *mut crate::time::ProcessTimes) -> c_long {
    if result.is_null() {
        return failure(EFAULT) as c_long;
    }
    match crate::time::times() {
        Ok((elapsed, value)) => {
            unsafe { result.write(value) };
            elapsed as c_long
        }
        Err(error) => failure(error as c_int) as c_long,
    }
}

/// # Safety
/// A non-null result points to writable storage for a struct rusage.
#[no_mangle]
pub unsafe extern "C" fn getrusage(who: c_int, result: *mut crate::time::ResourceUsage) -> c_int {
    if result.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::time::getrusage(who) {
        Ok(value) => {
            unsafe { result.write(value) };
            0
        }
        Err(error) => failure(error as c_int) as c_int,
    }
}

/// # Safety
/// A non-null limit points to writable storage for a struct rlimit.
#[no_mangle]
pub unsafe extern "C" fn getrlimit(resource: c_int, limit: *mut crate::resource::Rlimit) -> c_int {
    if limit.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::resource::getrlimit(resource) {
        Ok(value) => {
            unsafe { limit.write(value) };
            0
        }
        Err(error) => failure(error as c_int) as c_int,
    }
}

/// # Safety
/// A non-null limit points to a readable struct rlimit.
#[no_mangle]
pub unsafe extern "C" fn setrlimit(resource: c_int, limit: *const crate::resource::Rlimit) -> c_int {
    if limit.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::resource::setrlimit(resource, unsafe { limit.read() }) {
        Ok(()) => 0,
        Err(error) => failure(error as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn clock() -> c_long {
    match crate::time::clock() {
        Ok(ticks) => ticks as c_long,
        Err(error) => failure(error as c_int) as c_long,
    }
}

/// # Safety
/// A non-null result points to writable timespec storage.
#[no_mangle]
pub unsafe extern "C" fn clock_getres(clock: c_int, result: *mut crate::stat::Timespec) -> c_int {
    match crate::time::clock_getres(clock) {
        Ok(value) => {
            if !result.is_null() {
                unsafe { result.write(value) };
            }
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// A non-null result points to writable clockid_t storage.
#[no_mangle]
pub unsafe extern "C" fn clock_getcpuclockid(pid: c_int, result: *mut c_int) -> c_int {
    if result.is_null() {
        return EFAULT;
    }
    match crate::time::clock_getcpuclockid(pid) {
        Ok(clock) => {
            unsafe { result.write(clock) };
            0
        }
        Err(error) => error as c_int,
    }
}

/// # Safety
/// A non-null result must point to a writable, aligned time_t.
#[no_mangle]
pub unsafe extern "C" fn time(result: *mut i64) -> i64 {
    match crate::time::time() {
        Ok(seconds) => {
            if !result.is_null() {
                unsafe { result.write(seconds) };
            }
            seconds
        }
        Err(error) => failure(error as c_int) as i64,
    }
}

#[no_mangle]
pub extern "C" fn difftime(end: i64, start: i64) -> f64 {
    crate::time::difftime(end, start)
}

/// # Safety
/// A non-null result must point to a writable, aligned timespec.
#[no_mangle]
pub unsafe extern "C" fn timespec_get(result: *mut crate::stat::Timespec, base: c_int) -> c_int {
    if base != crate::time::TIME_UTC || result.is_null() {
        return 0;
    }
    let Ok(value) = crate::time::clock_gettime(crate::time::CLOCK_REALTIME) else {
        return 0;
    };
    unsafe { result.write(value) };
    base
}

/// # Safety
/// The result points to writable timespec storage.
#[no_mangle]
pub unsafe extern "C" fn clock_gettime(clock: c_int, result: *mut crate::stat::Timespec) -> c_int {
    if result.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::time::clock_gettime(clock) {
        Ok(value) => {
            unsafe { result.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// Time points to a readable timespec.
#[no_mangle]
pub unsafe extern "C" fn clock_settime(clock: c_int, time: *const crate::stat::Timespec) -> c_int {
    if time.is_null() {
        return failure(EFAULT) as c_int;
    }
    let time = unsafe { read_timespec(time) };
    match crate::time::clock_settime(clock, time) {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

unsafe fn read_timespec(time: *const crate::stat::Timespec) -> crate::stat::Timespec {
    // Read only the public fields. A C caller may leave the reserved word uninitialized.
    unsafe {
        crate::stat::Timespec::new(
            ptr::addr_of!((*time).tv_sec).read(),
            ptr::addr_of!((*time).tv_nsec).read(),
        )
    }
}

/// # Safety
/// A non-null event is readable and timer points to a writable timer_t.
#[no_mangle]
pub unsafe extern "C" fn timer_create(
    clock: c_int, event: *const crate::time::SignalEvent, timer: *mut u32,
) -> c_int {
    use crate::time::TimerNotification;
    use dcpu32_os_abi::{SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD};
    if timer.is_null() {
        return failure(EFAULT) as c_int;
    }
    let notification = if event.is_null() {
        None
    } else {
        match unsafe { ptr::addr_of!((*event).sigev_notify).read() } as u32 {
            SIGEV_NONE => Some(TimerNotification::None),
            SIGEV_SIGNAL => Some(TimerNotification::Signal {
                number: unsafe { ptr::addr_of!((*event).sigev_signo).read() },
                value: unsafe { ptr::addr_of!((*event).sigev_value.sival_int).read() } as u32,
            }),
            SIGEV_THREAD => return status_result(unsafe {
                timer_thread::create(clock, event).map(|id| timer.write(id))
            }),
            _ => return failure(EINVAL as c_int) as c_int,
        }
    };
    status_result(crate::time::timer_create(clock, notification).map(|id| unsafe { timer.write(id) }))
}

mod timer_thread;
pub(crate) use timer_thread::reset_in_child as reset_timer_threads_in_child;

#[no_mangle]
pub extern "C" fn timer_delete(timer: u32) -> c_int {
    status_result(crate::time::timer_delete(timer))
}

/// # Safety
/// Time points to a writable struct itimerspec.
#[no_mangle]
pub unsafe extern "C" fn timer_gettime(timer: u32, time: *mut crate::time::Itimerspec) -> c_int {
    if time.is_null() {
        return failure(EFAULT) as c_int;
    }
    status_result(crate::time::timer_gettime(timer).map(|value| unsafe { time.write(value) }))
}

/// # Safety
/// Time is readable and a non-null previous result is writable.
#[no_mangle]
pub unsafe extern "C" fn timer_settime(
    timer: u32, flags: c_int, time: *const crate::time::Itimerspec, previous: *mut crate::time::Itimerspec,
) -> c_int {
    if time.is_null() {
        return failure(EFAULT) as c_int;
    }
    let time = unsafe {
        crate::time::Itimerspec {
            it_interval: read_timespec(ptr::addr_of!((*time).it_interval)),
            it_value: read_timespec(ptr::addr_of!((*time).it_value)),
        }
    };
    status_result(crate::time::timer_settime(timer, flags as u32, time).map(|old| {
        if !previous.is_null() {
            unsafe { previous.write(old) };
        }
    }))
}

#[no_mangle]
pub extern "C" fn timer_getoverrun(timer: u32) -> c_int {
    crate::time::timer_getoverrun(timer).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn sleep(seconds: c_uint) -> c_uint {
    crate::time::sleep(seconds)
}

unsafe fn sleep_timespec(
    clock: c_int, flags: u32, request: *const crate::stat::Timespec, remaining: *mut crate::stat::Timespec,
) -> Result<(), u32> {
    if request.is_null() {
        crate::pthread::cancellation::pthread_testcancel();
        return Err(EFAULT as u32);
    }
    let request = unsafe { read_timespec(request) };
    let mut left = crate::stat::Timespec::default();
    let result = crate::time::clock_nanosleep(clock, flags, request, Some(&mut left));
    if result == Err(crate::EINTR) && flags == 0 && !remaining.is_null() {
        unsafe { remaining.write(left) };
    }
    result
}

/// # Safety
/// Request points to a readable timespec. Remaining may point to writable storage.
#[no_mangle]
pub unsafe extern "C" fn nanosleep(request: *const crate::stat::Timespec, remaining: *mut crate::stat::Timespec) -> c_int {
    match unsafe { sleep_timespec(crate::time::CLOCK_MONOTONIC, 0, request, remaining) } {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// Request points to a readable timespec. Remaining may point to writable storage.
#[no_mangle]
pub unsafe extern "C" fn clock_nanosleep(
    clock: c_int, flags: c_int, request: *const crate::stat::Timespec, remaining: *mut crate::stat::Timespec,
) -> c_int {
    unsafe { sleep_timespec(clock, flags as u32, request, remaining) }.err().unwrap_or(0) as c_int
}

mod linux_events;
mod io_uring;
