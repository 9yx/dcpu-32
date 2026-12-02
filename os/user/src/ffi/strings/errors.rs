use core::{ffi::{c_char, c_int, CStr}, ptr};

use crate::{
    ffi::{__dcpu_errno_location, fputc, fputs, stderr},
    E2BIG, EACCES, EADDRINUSE, EAFNOSUPPORT, EAGAIN, EALREADY, EBADF, EBUSY, ECHILD,
    ECONNREFUSED, ECONNRESET, EDEADLK, EDESTADDRREQ, EDOM, EEXIST, EFBIG, EILSEQ,
    EINPROGRESS, EINTR, EINVAL, EIO, EISCONN, EISDIR, ELOOP, EMFILE, EMLINK, EMSGSIZE,
    ENAMETOOLONG, ENFILE, ENOBUFS, ENODEV, ENOENT, ENOEXEC, ENOLCK, ENOMEM, ENOPROTOOPT,
    ENOSPC, ENOSYS, ENOTCONN, ENOTDIR, ENOTEMPTY, ENOTSOCK, ENOTTY, ENXIO,
    EOPNOTSUPP, EOVERFLOW, EPERM, EPIPE, EPROTONOSUPPORT, EPROTOTYPE, ERANGE, EROFS,
    ESPIPE, ESRCH, ETIMEDOUT, EXDEV,
};

const BAD_ADDRESS: u32 = crate::ffi::EFAULT as u32;
const UNKNOWN: &CStr = c"Unknown error";

fn message(code: c_int) -> Option<&'static CStr> {
    Some(match code as u32 {
        0 => c"Success",
        EPERM => c"Operation not permitted",
        ENOENT => c"No such file or directory",
        ESRCH => c"No such process",
        EINTR => c"Interrupted system call",
        EIO => c"Input/output error",
        ENXIO => c"No such device or address",
        E2BIG => c"Argument list too long",
        ENOEXEC => c"Exec format error",
        EBADF => c"Bad file descriptor",
        ECHILD => c"No child processes",
        EAGAIN => c"Resource temporarily unavailable",
        ENOMEM => c"Cannot allocate memory",
        EACCES => c"Permission denied",
        BAD_ADDRESS => c"Bad address",
        EBUSY => c"Device or resource busy",
        EEXIST => c"File exists",
        EXDEV => c"Cross-device link",
        ENODEV => c"No such device",
        ENOTDIR => c"Not a directory",
        EISDIR => c"Is a directory",
        EINVAL => c"Invalid argument",
        ENFILE => c"Too many open files in system",
        EMFILE => c"Too many open files",
        ENOTTY => c"Inappropriate ioctl for device",
        EFBIG => c"File too large",
        ENOSPC => c"No space left on device",
        ESPIPE => c"Illegal seek",
        EROFS => c"Read-only file system",
        EMLINK => c"Too many links",
        EPIPE => c"Broken pipe",
        EDOM => c"Numerical argument out of domain",
        ERANGE => c"Numerical result out of range",
        EDEADLK => c"Resource deadlock avoided",
        ENAMETOOLONG => c"File name too long",
        ENOLCK => c"No locks available",
        ENOSYS => c"Function not implemented",
        ENOTEMPTY => c"Directory not empty",
        ELOOP => c"Too many levels of symbolic links",
        EOVERFLOW => c"Value too large for defined data type",
        EILSEQ => c"Invalid byte sequence",
        ENOTSOCK => c"Socket operation on non-socket",
        EDESTADDRREQ => c"Destination address required",
        EMSGSIZE => c"Message too long",
        EPROTOTYPE => c"Protocol wrong type for socket",
        ENOPROTOOPT => c"Protocol not available",
        EPROTONOSUPPORT => c"Protocol not supported",
        EOPNOTSUPP => c"Operation not supported",
        EAFNOSUPPORT => c"Address family not supported",
        EADDRINUSE => c"Address already in use",
        ECONNRESET => c"Connection reset by peer",
        ENOBUFS => c"No buffer space available",
        EISCONN => c"Socket is already connected",
        ENOTCONN => c"Socket is not connected",
        ETIMEDOUT => c"Connection timed out",
        ECONNREFUSED => c"Connection refused",
        EALREADY => c"Operation already in progress",
        EINPROGRESS => c"Operation now in progress",
        _ => return None,
    })
}

/// The returned string has static lifetime and must not be modified.
#[no_mangle]
pub extern "C" fn strerror(code: c_int) -> *mut c_char {
    error_text(code)
}

/// The returned C-locale string has static lifetime and must not be modified.
#[no_mangle]
pub extern "C" fn strerror_l(code: c_int, _locale: *mut super::Locale) -> *mut c_char {
    error_text(code)
}

fn error_text(code: c_int) -> *mut c_char {
    message(code).unwrap_or_else(|| {
        unsafe { __dcpu_errno_location().write(EINVAL as c_int) };
        UNKNOWN
    }).as_ptr().cast_mut()
}

#[no_mangle]
pub unsafe extern "C" fn strerror_r(code: c_int, output: *mut c_char, capacity: usize) -> c_int {
    let found = message(code);
    let bytes = found.unwrap_or(UNKNOWN).to_bytes();
    if capacity != 0 {
        let count = bytes.len().min(capacity - 1);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>(), count);
            output.add(count).write(0);
        }
    }
    if found.is_none() {
        EINVAL as c_int
    } else if capacity <= bytes.len() {
        ERANGE as c_int
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn perror(prefix: *const c_char) {
    let errno = __dcpu_errno_location();
    let saved = unsafe { errno.read() };
    let stream = unsafe { stderr };
    unsafe {
        if !prefix.is_null() && prefix.read() != 0 {
            fputs(prefix, stream);
            fputs(c": ".as_ptr(), stream);
        }
        fputs(message(saved).unwrap_or(UNKNOWN).as_ptr(), stream);
        fputc(c_int::from(b'\n'), stream);
        errno.write(saved);
    }
}

/// The returned string has static lifetime and must not be modified.
#[no_mangle]
pub extern "C" fn strsignal(signal: c_int) -> *mut c_char {
    use dcpu32_os_abi::signal::*;
    let text = match signal {
        SIGHUP => c"Hangup",
        SIGINT => c"Interrupt",
        SIGQUIT => c"Quit",
        SIGILL => c"Illegal instruction",
        SIGTRAP => c"Trace trap",
        SIGABRT => c"Aborted",
        SIGBUS => c"Bus error",
        SIGFPE => c"Floating-point exception",
        SIGKILL => c"Killed",
        SIGUSR1 => c"User signal 1",
        SIGSEGV => c"Segmentation fault",
        SIGUSR2 => c"User signal 2",
        SIGPIPE => c"Broken pipe",
        SIGALRM => c"Alarm clock",
        SIGTERM => c"Terminated",
        SIGSTOP | SIGTSTP => c"Stopped",
        SIGCONT => c"Continued",
        SIGCHLD => c"Child exited",
        SIGTTIN => c"Stopped (terminal input)",
        SIGTTOU => c"Stopped (terminal output)",
        SIGXCPU => c"CPU time limit exceeded",
        SIGXFSZ => c"File size limit exceeded",
        SIGWINCH => c"Window size changed",
        SIGRTMIN..=SIGRTMAX => c"Real-time signal",
        _ => c"Unknown signal",
    };
    text.as_ptr().cast_mut()
}
