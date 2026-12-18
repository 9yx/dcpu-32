#![no_std]
#![cfg_attr(target_arch = "dcpu32", feature(c_variadic_experimental_arch))]
#![cfg_attr(target_arch = "dcpu32", feature(rustc_private))]

//! User-side interfaces for the DCPU-32 microkernel.

#[cfg(any(target_arch = "dcpu32", test, all(target_arch = "aarch64", target_os = "none")))]
pub mod accounts;
pub mod aio;
#[cfg(any(target_arch = "dcpu32", test))]
mod protocols;
#[cfg(any(target_arch = "dcpu32", test))]
mod networks;
#[cfg(any(target_arch = "dcpu32", test))]
mod services;
#[cfg(any(target_arch = "dcpu32", test))]
mod hosts;
pub mod archive;
pub mod allocator;
#[cfg(target_arch = "dcpu32")]
mod atfork;
pub mod block;
pub mod calendar;
pub mod message_catalog;
pub mod locale_data;
pub mod config;
mod credentials;
mod descriptors;
pub mod dirent;
#[cfg(any(test, target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod curses;
#[cfg(any(target_arch = "dcpu32", test))]
pub mod dynamic;
pub mod encoding;
mod exec;
#[cfg(feature = "exfat")]
pub mod exfat;
#[path = "exfat/limits.rs"]
mod exfat_limits;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use exec::{execvp, execvp_iter};
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use client::{ctermid, execve, pipe, pipe2};
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use console_requests::{getsid, getpgid, getpgrp, setpgid};
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use client::{access, getresgid, getresuid, setgid, setgroups, setresgid, setresuid, tcflush, tcgetpgrp, tcsetpgrp};
mod filesystem;
pub mod format;
#[cfg(any(target_arch = "dcpu32", test))]
mod float_parse;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod glob;
#[cfg(any(target_arch = "dcpu32", test))]
mod integer;
pub mod lock;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod logging;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod login;
mod record_locks;
pub mod ninep;
#[cfg(feature = "graphics")]
mod message_atoms;
pub mod message_queue;
pub mod named_message_queue;
#[cfg(target_arch = "dcpu32")]
pub mod mqueue;
pub mod semaphore_set;
pub mod shared_memory;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod sysv_shared_memory;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod sysv_semaphore;
mod sysv_ipc;
pub mod ipc_status;
pub mod file_usage;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod sysv_message;
#[cfg(feature = "graphics")]
mod clipboard;
#[cfg(feature = "graphics")]
mod session_messages;
#[cfg(feature = "graphics")]
mod session_input;
#[cfg(feature = "graphics")]
mod session_timers;
#[cfg(feature = "graphics")]
mod session_calls;
#[cfg(feature = "graphics")]
mod session_windows;
pub mod options;
pub mod pattern;
pub mod regex;
#[cfg(any(target_arch = "dcpu32", test))]
mod scanf;
pub mod path_component;
mod pathname;
mod pipe;
mod pty;
#[cfg(target_arch = "dcpu32")]
pub mod pseudo_terminal;
pub mod poll;
pub mod linux_events;
pub mod io_uring;
pub mod linux_inotify;
mod linux_counter;
mod linux_epoll;
mod ebpf_objects;
#[cfg(target_arch = "dcpu32")]
pub mod cpu_profile;
#[cfg(any(test, target_arch = "dcpu32"))]
#[path = "cpu_profile/wire.rs"]
mod cpu_profile_wire;
mod ebpf_vm;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub mod request_profile;
pub mod process;
pub mod linux_process;
#[cfg(target_arch = "dcpu32")]
pub mod capability;
pub mod resource;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod printf;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod monetary;
#[cfg(any(target_arch = "dcpu32", test))]
mod ndbm;
#[cfg(any(target_arch = "dcpu32", test, all(target_arch = "aarch64", target_os = "none")))]
pub mod utmpx;
mod protocol;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
#[path = "../arm64/requests.rs"]
pub mod console_requests;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
use console_requests as transport;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use console_requests::{fork,waitpid,exit};
pub mod select;
pub mod wordexp;
pub mod socket;
pub mod netlink;
pub mod stat;
pub mod linux_file;
pub mod memfd;
pub mod statvfs;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod walk;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub mod temporary;
#[cfg(target_arch = "dcpu32")]
pub use client::{bind_mount, fstatvfs, mount_points, pivot_root, statvfs};
#[cfg(any(test, target_arch = "dcpu32"))]
mod dns;
pub mod server;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod signal;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod spawn;
mod terminal;
pub mod termios;
mod shared_ram;
pub use shared_ram::SharedRam;
pub mod sysmem;
mod tmpfs;
pub use tmpfs::{SharedExtent, SharedTmpRam, TMPFS_BYTES};
pub use protocol::{request_name, Message};
pub const E2BIG: u32 = 7;
pub const ENOEXEC: u32 = 8;
pub const EACCES: u32 = 13;
pub const EFAULT: u32 = 14;
pub const EBUSY: u32 = 16;
pub const EPERM: u32 = 1;
pub const EOWNERDEAD: u32 = dcpu32_os_abi::sync::ROBUST_OWNER_DEAD;
pub const ENOTRECOVERABLE: u32 = 131;
pub const ESRCH: u32 = 3;
pub const EINTR: u32 = 4;
pub const EBADF: u32 = 9;
pub const ECHILD: u32 = 10;
pub const EAGAIN: u32 = 11;
pub const EWOULDBLOCK: u32 = EAGAIN;
pub const ENOMEM: u32 = 12;
pub const EMFILE: u32 = 24;
pub const ENFILE: u32 = 23;
pub const EPIPE: u32 = 32;
pub use pipe::PIPE_BUF;
pub const EIO: u32 = 5;
pub const ENXIO: u32 = 6;
pub const EINVAL: u32 = 22;
pub const EDOM: u32 = 33;
pub const EEXIST: u32 = 17;
pub const EXDEV: u32 = 18;
pub const ENODEV: u32 = 19;
pub const ENOENT: u32 = 2;
pub const EISDIR: u32 = 21;
pub const ENOTDIR: u32 = 20;
pub const ENOTTY: u32 = 25;
pub const ETXTBSY: u32 = 26;
pub const EFBIG: u32 = 27;
pub const ENOSPC: u32 = 28;
pub const ENOBUFS: u32 = 105;
pub const ESPIPE: u32 = 29;
pub const EROFS: u32 = 30;
pub const EMLINK: u32 = 31;
pub const ERANGE: u32 = 34;
pub const ENAMETOOLONG: u32 = 36;
pub const ENOTEMPTY: u32 = 39;
pub const ELOOP: u32 = 40;
pub const EDEADLK: u32 = 35;
pub const ENOLCK: u32 = 37;
pub const ENOSYS: u32 = 38;
pub const ENOLINK: u32 = 67;
pub const EPROTO: u32 = 71;
pub const EMULTIHOP: u32 = 72;
pub const EBADMSG: u32 = 74;
pub const EOVERFLOW: u32 = 75;
pub const ENOTSOCK: u32 = 88;
pub const EDESTADDRREQ: u32 = 89;
pub const EMSGSIZE: u32 = 90;
pub const EILSEQ: u32 = 84;
pub const EPROTOTYPE: u32 = 91;
pub const ENOPROTOOPT: u32 = 92;
pub const EPROTONOSUPPORT: u32 = 93;
pub const ESOCKTNOSUPPORT: u32 = 94;
pub const EOPNOTSUPP: u32 = 95;
const ENOTSUP: u32 = EOPNOTSUPP;
pub const EAFNOSUPPORT: u32 = 97;
pub const EADDRINUSE: u32 = 98;
pub const EADDRNOTAVAIL: u32 = 99;
pub const ENETDOWN: u32 = 100;
pub const ENETUNREACH: u32 = 101;
pub const ENETRESET: u32 = 102;
pub const ECONNABORTED: u32 = 103;
pub const EISCONN: u32 = 106;
pub const ENOTCONN: u32 = 107;
pub const ETIMEDOUT: u32 = 110;
pub const ECONNRESET: u32 = 104;
pub const ECONNREFUSED: u32 = 111;
pub const EHOSTUNREACH: u32 = 113;
pub const EALREADY: u32 = 114;
pub const EINPROGRESS: u32 = 115;
pub const ESTALE: u32 = 116;
pub const EDQUOT: u32 = 122;
pub const ECANCELED: u32 = 125;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod client;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod posix_ipc;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub use client::{
    getuid, geteuid, getgid, getegid, getgroups, fchown, fchownat, mkfifoat, mknodat, mk_socket_at, tcgetsid, tcgetattr, tcsetwinsize, dup2, futimens, utimensat, readlinkat, pread, pwrite,
    close, dup, lseek, open, open_mode, read, sync, unlink, write,
    chmod, fchmodat, mkdir, rmdir, isatty, faccessat, getpid, renameat, linkat, symlinkat, lstat, fsync, rename, fcntl,
    ftruncate, fchmod, mkfifo, tcgetwinsize, getcwd, fchdir, chdir, openat, fstatat,
    read_dir, tcsetattr, ttyname, stat, fstat, statvfs, mount_points, readlink,
    realpath, realpath_allow_missing, umask, current_umask, mkdirat, unlinkat, link,
};
#[cfg(any(target_arch = "dcpu32", test))]
mod legacy_des;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
#[path="../arm64/time.rs"]
pub mod time;
#[cfg(target_arch = "dcpu32")]
pub mod time;
#[cfg(target_arch = "dcpu32")]
pub mod semaphore;
#[cfg(target_arch = "dcpu32")]
pub mod pthread;
#[cfg(target_arch = "dcpu32")]
mod transport;
#[cfg(any(target_arch = "dcpu32", test))]
mod fmtmsg;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
#[path = "../arm64/ctype.rs"]
pub mod ffi;
#[cfg(target_arch = "dcpu32")]
pub mod ffi;
#[cfg(any(target_arch = "dcpu32", test))]
mod stdio;
#[cfg(target_arch = "dcpu32")]
pub mod uio;
#[cfg(target_arch = "dcpu32")]
pub mod file_io;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod utsname;
#[cfg(target_arch = "dcpu32")]
pub mod vm;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub mod vm { pub use dcpu32_os_abi::vm::PAGE_SIZE; }
#[cfg(target_arch = "dcpu32")]
pub mod virtio;
#[cfg(target_arch = "dcpu32")]
pub use uio::{preadv, pwritev, readv, writev};
#[cfg(target_arch = "dcpu32")]
pub use client::{truncate, utimes};
#[cfg(target_arch = "dcpu32")]
pub use client::realpath_allow_missing;
#[cfg(target_arch = "dcpu32")]
pub use client::remove;
#[cfg(target_arch = "dcpu32")]
pub use client::{getresgid, getresuid, setregid, setresgid, setresuid, setreuid};
#[cfg(target_arch = "dcpu32")]
pub use atfork::fork;
#[cfg(target_arch = "dcpu32")]
pub use client::fork as fork_without_handlers;
#[cfg(target_arch = "dcpu32")]
pub use client::read_byte_with_sigmask;
#[cfg(target_arch = "dcpu32")]
pub use client::{
    access, chdir, chmod, chown, close, ctermid, dup, dup2, dup3, execve, faccessat, fchdir, fchmod, fchmodat,
    fchown, fchownat, fcntl, fexecve, fstat, fstatat, ftruncate, futimens, getcwd, getegid, geteuid, getgid,
    getgroups, getpid, getuid, isatty, lchown, link, linkat, lseek, lstat, mk_socket_at, mkdir, mkdirat, mkfifo, mkfifoat, mknod, mknodat, open, open_mode,
    openat, pipe, pipe2, posix_fadvise, posix_fallocate, pread, pwrite, read, read_dir, readlink, readlinkat, realpath, rename, renameat, rmdir, setegid,
    seteuid, setgid, setgroups, setuid, shm_open, shm_unlink, stat, symlink, symlinkat, tcdrain, tcflow, tcflush, tcgetattr,
    tcgetpgrp, tcgetsid, tcgetwinsize, tcsetattr, tcsetpgrp, tcsetwinsize, terminal_input_handshake, terminal_priority_byte, terminal_queue_status, terminal_set_break, terminal_set_serial_attributes, terminal_set_modem_line, terminal_take_queue_status, terminal_take_modem_status, terminal_event_snapshot, terminal_event_snapshot_with_char, ttyname, umask, unlink, utimensat,
    unlinkat, write, fdatasync, fsync,
};
#[cfg(target_arch = "dcpu32")]
pub use client::tcsendbreak;
#[cfg(target_arch = "dcpu32")]
pub use client::{current_umask, posix_close, sync, POSIX_CLOSE_RESTART};
/// Buffer size sufficient for any current directory, including the final NUL.
pub const CWD_MAX: usize = PATH_MAX;
/// Maximum input pathname size, including the final NUL.
pub const PATH_MAX: usize = protocol::PATH_MAX;
/// Bytes required for the controlling-terminal name, including NUL.
pub const L_CTERMID: usize = protocol::terminal_path(terminal::TerminalDevice::Controlling).to_bytes_with_nul().len();
/// Maximum terminal pathname size, including NUL.
pub const TTY_NAME_MAX: usize = pty::NAME_CAPACITY;
pub const AT_FDCWD: i32 = -100;
pub const AT_SYMLINK_NOFOLLOW: u32 = 0x100;
pub const AT_REMOVEDIR: u32 = 0x200;
pub const AT_SYMLINK_FOLLOW: u32 = 0x400;
pub const AT_EACCESS: u32 = 0x800;
pub const F_OK: u32 = 0;
pub const X_OK: u32 = credentials::EXECUTE;
pub const W_OK: u32 = credentials::WRITE;
pub const R_OK: u32 = credentials::READ;
/// Maximum number of supplementary groups per process.
pub const NGROUPS_MAX: usize = 8;
pub const O_CLOEXEC: u32 = 0x80000;
pub const O_CLOFORK: u32 = 0x1000000;
pub const O_NONBLOCK: u32 = 0x800;
pub const O_DSYNC: u32 = 0x1000;
pub const O_SYNC: u32 = 0x200000;
pub const O_RSYNC: u32 = 0x400000;
pub const O_TTY_INIT: u32 = 0x800000;
pub const O_DIRECTORY: u32 = 0x10000;
pub const O_NOFOLLOW: u32 = 0x20000;
pub const O_SEARCH: u32 = 0x40000;
pub const O_EXEC: u32 = 0x100000;
pub const O_CREAT: u32 = 0x40;
pub const O_EXCL: u32 = 0x80;
pub const O_NOCTTY: u32 = 0x100;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;
pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_ACCMODE: u32 = 3 | O_SEARCH | O_EXEC;
pub const FD_CLOEXEC: u32 = 1;
pub const FD_CLOFORK: u32 = 2;
pub const F_DUPFD: u32 = 0;
pub const F_GETFD: u32 = 1;
pub const F_SETFD: u32 = 2;
pub const F_GETFL: u32 = 3;
pub const F_SETFL: u32 = 4;
pub const F_DUPFD_CLOEXEC: u32 = 1030;
pub const F_DUPFD_CLOFORK: u32 = 1031;
pub const POSIX_FADV_NORMAL: i32 = 0;
pub const POSIX_FADV_RANDOM: i32 = 1;
pub const POSIX_FADV_SEQUENTIAL: i32 = 2;
pub const POSIX_FADV_WILLNEED: i32 = 3;
pub const POSIX_FADV_DONTNEED: i32 = 4;
pub const POSIX_FADV_NOREUSE: i32 = 5;
pub const SEEK_SET: u32 = 0;
pub const SEEK_CUR: u32 = 1;
pub const SEEK_END: u32 = 2;
pub const SEEK_DATA: u32 = 3;
pub const SEEK_HOLE: u32 = 4;
#[cfg(target_arch = "dcpu32")]
pub use transport::{
    cancel_deferred, decode_io_defer, defer_io_reply, deferred_cpu_client, deferred_priority_mask, deliver_queue_signal,
    copy_from_caller, copy_to_caller, defer_interruptible_reply, defer_reply, exchange_archive, exchange_graphics, exchange_graphics_for_process, exec_caller, exit, fork_caller, getpgid, getpgrp, notify_graphics_keyboard, notify_graphics_reset,
    getppid, getsid, receive, receive_device_event, receive_event, receive_event_until, receive_event_with_deadline,
    receive_device_event_until, receive_event_with_uart, receive_process_event_until, reply, reply_with_credentials, reply_with_signal, reply_with_uids,
    setpgid, setsid, wait_for_uart,
    terminal_access, terminal_foreground, terminal_interrupt, terminal_readers, terminal_readiness,
    terminal_control, terminal_session, terminal_signal, waitid, waitpid, ServerEvent, WaitInfo, GRAPHICS_PROCESS_RESET,
};

#[cfg(target_arch = "dcpu32")]
pub use transport::{exchange_network, exchange_network_broker, exchange_network_files, exchange_network_namespace};

#[macro_export]
macro_rules! entry {
    ($run:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn _start() -> ! {
            $crate::exit($run())
        }

        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            $crate::exit(127)
        }
    };
}

#[cfg(target_arch = "dcpu32")]
pub use transport::{exit_caller_thread, start_caller_thread};

pub use dcpu32_os_abi::{P_ALL, P_PGID, P_PID, WCONTINUED, WEXITED, WNOHANG, WNOWAIT, WSTOPPED, WUNTRACED};
