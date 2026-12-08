//! Guest checks for Unix stream sockets backed by the mounted namespace.

use core::{ffi::c_void, sync::atomic::{AtomicI32, Ordering::Relaxed}};
use dcpu32_user::{
    chmod, close, dup, exit, fcntl, fork, fstat, getpid, lstat, open, pipe, read, read_dir, rename, setuid,
    symlink, umask, unlink, waitpid, write,
    dirent::{DirEntry, DT_SOCK},
    ffi,
    poll::{poll, PollFd, POLLERR, POLLIN, POLLOUT},
    process::{set_scheduling, SchedParam, SCHED_OTHER, SCHED_SPORADIC},
    select::{select, FdSet, Timeval},
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    socket::{
        accept, accept4, bind, connect, getpeername, getsockname, getsockopt, listen, recv, send,
        socket, UnixAddress, AF_UNIX, SOCK_CLOEXEC, SOCK_CLOFORK, SOCK_NONBLOCK, SOCK_STREAM,
        SOL_SOCKET, SO_ACCEPTCONN, SO_ERROR, SO_TYPE,
    },
    stat::{S_IFMT, S_IFSOCK},
    time::{monotonic_micros, nanosleep, Timespec},
    EACCES, EADDRINUSE, EAGAIN, EALREADY, EBADF, ECONNREFUSED, EINPROGRESS, EINTR, EINVAL,
    EISCONN, ENOENT, ENOTCONN, ENOPROTOOPT, ENOTSOCK, ENXIO, ETIMEDOUT, FD_CLOEXEC, FD_CLOFORK,
    F_GETFD, F_GETFL, O_NONBLOCK, O_RDWR,
};

fn stream(flags: i32) -> i32 {
    socket(AF_UNIX, SOCK_STREAM | flags, 0).unwrap()
}

fn named(path: &[u8]) -> UnixAddress {
    UnixAddress::new(path).unwrap()
}

pub fn run() {
    let original = named(b"/tmp/stream.sock");
    let renamed = named(b"/tmp/renamed.sock");
    let link = named(b"/tmp/alias.sock");
    let listener = stream(SOCK_NONBLOCK);
    let duplicate = dup(listener).unwrap();
    let replacement = stream(0);
    assert_eq!(getsockopt(listener, SOL_SOCKET, SO_TYPE), Ok(SOCK_STREAM));
    assert_eq!(getsockopt(listener, SOL_SOCKET, SO_ACCEPTCONN), Ok(0));
    assert_eq!(getsockopt(listener, 0, SO_TYPE), Err(ENOPROTOOPT));
    assert_eq!(getsockopt(-1, SOL_SOCKET, SO_TYPE), Err(EBADF));
    assert_eq!(getsockopt(0, SOL_SOCKET, SO_TYPE), Err(ENOTSOCK));
    assert!(getsockname(listener).unwrap().path().is_none());
    assert_eq!(getpeername(listener).err(), Some(ENOTCONN));
    assert_eq!(read(listener, &mut [0; 2]), Err(ENOTCONN));
    let before = fstat(listener).unwrap();
    let mask = umask(0o077).unwrap();
    bind(duplicate, &original).unwrap();
    umask(mask).unwrap();
    assert_eq!(getsockname(listener).unwrap().path(), original.path());
    assert_eq!(fstat(listener).unwrap().st_ino, before.st_ino);
    let node = lstat(original.path().unwrap()).unwrap();
    assert_eq!(node.st_mode & (S_IFMT | 0o777), S_IFSOCK | 0o700);
    assert_eq!(open(original.path().unwrap(), 0), Err(ENXIO));

    let directory = open(b"/tmp", 0).unwrap();
    let mut entries = [DirEntry::EMPTY; 4];
    let count = read_dir(directory, &mut entries, 0).unwrap();
    assert!(entries[..count].iter().any(|entry| {
        entry.name() == b"stream.sock" && entry.d_type == DT_SOCK && entry.d_ino == node.st_ino
    }));
    close(directory).unwrap();
    assert_eq!(bind(replacement, &original), Err(EADDRINUSE));
    assert_eq!(connect(replacement, &original), Err(ECONNREFUSED));
    assert_eq!(getsockopt(duplicate, SOL_SOCKET, SO_ACCEPTCONN), Ok(0));
    listen(listener, 1).unwrap();
    assert_eq!(getsockopt(duplicate, SOL_SOCKET, SO_ACCEPTCONN), Ok(1));
    assert_eq!(accept(duplicate).err(), Some(EAGAIN));
    assert_eq!(accept4(duplicate, SOCK_CLOFORK).err(), Some(EAGAIN));
    let mut option = [-1_i32; 2];
    let mut length = core::mem::size_of_val(&option) as u32;
    assert_eq!(unsafe {
        ffi::getsockopt(duplicate, SOL_SOCKET, SO_ACCEPTCONN, option.as_mut_ptr().cast(), &mut length)
    }, 0);
    assert_eq!(length, core::mem::size_of::<i32>() as u32);
    assert_eq!(option, [1, -1]);

    let child = fork().unwrap();
    if child == 0 {
        setuid(1000).unwrap();
        assert_eq!(connect(replacement, &original), Err(EACCES));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    rename(original.path().unwrap(), renamed.path().unwrap()).unwrap();
    assert_eq!(lstat(renamed.path().unwrap()).unwrap().st_ino, node.st_ino);
    assert_eq!(connect(replacement, &original), Err(ENOENT));
    symlink(renamed.path().unwrap(), link.path().unwrap()).unwrap();
    assert_eq!(bind(replacement, &link), Err(EADDRINUSE));

    let client = stream(0);
    connect(client, &link).unwrap();
    assert_eq!(getpeername(client).unwrap().path(), original.path());
    let mut readiness = [PollFd::new(listener, POLLIN | POLLOUT)];
    assert_eq!(poll(&mut readiness, 0), Ok(1));
    assert_eq!(readiness[0].revents, POLLIN);
    let excess = stream(SOCK_NONBLOCK);
    let alias = dup(excess).unwrap();
    assert_eq!(connect(excess, &renamed), Err(EINPROGRESS));
    assert_eq!(connect(alias, &renamed), Err(EALREADY));
    let mut writer = [PollFd::new(alias, POLLOUT)];
    assert_eq!(poll(&mut writer, 0), Ok(0));
    assert_eq!(accept4(duplicate, SOCK_STREAM).err(), Some(EINVAL));
    let (accepted, peer) = accept(duplicate).unwrap();
    assert_eq!(poll(&mut writer, 1000), Ok(1));
    assert_eq!(writer[0].revents, POLLOUT);
    assert_eq!(getsockopt(excess, SOL_SOCKET, SO_ERROR), Ok(0));
    assert_eq!(connect(alias, &renamed), Err(EISCONN));
    let flags = SOCK_NONBLOCK | SOCK_CLOEXEC | SOCK_CLOFORK;
    let (second, _) = accept4(duplicate, flags).unwrap();
    assert_eq!(fcntl(second, F_GETFL, 0), Ok((O_RDWR | O_NONBLOCK) as i32));
    assert_eq!(fcntl(second, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
    assert_eq!(read(second, &mut [0; 1]), Err(EAGAIN));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fcntl(second, F_GETFD, 0), Err(EBADF));
        assert_eq!(fcntl(excess, F_GETFD, 0), Ok(0));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(second).unwrap();
    close(alias).unwrap();
    close(excess).unwrap();
    assert!(peer.path().is_none());
    assert!(getpeername(accepted).unwrap().path().is_none());
    assert_eq!(getsockopt(accepted, SOL_SOCKET, SO_ACCEPTCONN), Ok(0));
    assert_eq!(getsockopt(accepted, SOL_SOCKET, SO_TYPE), Ok(SOCK_STREAM));
    assert_eq!(fcntl(accepted, F_GETFL, 0), Ok(O_RDWR as i32));
    assert_eq!(fcntl(accepted, F_GETFD, 0), Ok(0));
    assert_eq!(getsockname(accepted).unwrap().path(), original.path());

    // A one-byte C sockaddr buffer receives the prefix and the full length.
    let mut prefix = 0_u8;
    let mut length = 1;
    assert_eq!(unsafe { ffi::getpeername(client, (&mut prefix as *mut u8).cast::<c_void>(), &mut length) }, 0);
    assert_eq!(prefix, AF_UNIX as u8);
    assert_eq!(length as usize, original.path().unwrap().len() + 3);

    unlink(renamed.path().unwrap()).unwrap();
    unlink(link.path().unwrap()).unwrap();
    bind(replacement, &renamed).unwrap();
    assert_ne!(lstat(renamed.path().unwrap()).unwrap().st_ino, node.st_ino);
    assert_eq!(send(client, b"still connected", 0), Ok(15));
    let mut received = [0; 16];
    assert_eq!(recv(accepted, &mut received, 0), Ok(15));
    assert_eq!(&received[..15], b"still connected");
    close(client).unwrap();
    close(accepted).unwrap();
    close(listener).unwrap();
    close(duplicate).unwrap();

    listen(replacement, 2).unwrap();
    chmod(renamed.path().unwrap(), 0o777).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(replacement).unwrap();
        nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
        let client = stream(0);
        let mut sockaddr = [0_u8; 110];
        sockaddr[0] = AF_UNIX as u8;
        let path = renamed.path().unwrap();
        sockaddr[2..2 + path.len()].copy_from_slice(path);
        assert_eq!(unsafe { ffi::connect(client, sockaddr.as_ptr().cast(), sockaddr.len() as u32) }, 0);
        assert_eq!(send(client, b"wake", 0), Ok(4));
        close(client).unwrap();
        exit(0);
    }
    let mut address = [0x5a_u8; 2];
    let mut length = 1;
    let accepted = unsafe { ffi::accept4(replacement, address.as_mut_ptr().cast(), &mut length, flags) };
    assert!(accepted >= 0);
    assert_eq!(length, 2);
    assert_eq!(address, [AF_UNIX as u8, 0x5a]);
    assert_eq!(fcntl(accepted, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
    assert_eq!(fcntl(accepted, F_GETFL, 0), Ok((O_RDWR | O_NONBLOCK) as i32));
    let mut readiness = [PollFd::new(accepted, POLLIN)];
    assert_eq!(poll(&mut readiness, 1000), Ok(1));
    assert_ne!(readiness[0].revents & POLLIN, 0);
    assert_eq!(recv(accepted, &mut received, 0), Ok(4));
    assert_eq!(&received[..4], b"wake");
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(accepted).unwrap();
    close(replacement).unwrap();
    let client = stream(0);
    assert_eq!(connect(client, &renamed), Err(ECONNREFUSED));
    close(client).unwrap();
    unlink(renamed.path().unwrap()).unwrap();
    blocking_connect(None);
    blocking_connect(Some(0));
    blocking_connect(Some(SA_RESTART));
    listener_close_wakes_connect();
    connect_deadline();
}

fn full_listener(path: &[u8], flags: i32) -> (i32, i32, UnixAddress) {
    let address = named(path);
    let listener = stream(flags);
    bind(listener, &address).unwrap();
    listen(listener, 1).unwrap();
    let first = stream(0);
    connect(first, &address).unwrap();
    (listener, first, address)
}

static HANDLER_ACK: AtomicI32 = AtomicI32::new(-1);

extern "C" fn caught(_: i32) {
    let fd = HANDLER_ACK.load(Relaxed);
    if fd >= 0 {
        let _ = write(fd, b"x");
    }
}

fn blocking_connect(signal_flags: Option<u32>) {
    let (listener, first, address) = full_listener(b"/tmp/connect.sock", 0);
    let next = stream(0);
    let (resume, release) = pipe().unwrap();
    if let Some(flags) = signal_flags {
        HANDLER_ACK.store(if flags == SA_RESTART { release } else { -1 }, Relaxed);
        sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, flags))).unwrap();
    }
    let pid = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(release).unwrap();
        close(next).unwrap();
        close(first).unwrap();
        // Let the parent submit connect while this listener is still full.
        nanosleep(Timespec::new(0, 50_000_000), None).unwrap();
        if signal_flags.is_some() {
            kill(pid, SIGUSR1).unwrap();
            assert_eq!(read(resume, &mut [0; 1]), Ok(1));
        }
        close(resume).unwrap();
        let (older, _) = accept(listener).unwrap();
        let (newer, _) = accept(listener).unwrap();
        close(older).unwrap();
        assert_eq!(send(newer, b"new", 0), Ok(3));
        assert_eq!(recv(newer, &mut [0; 1], 0), Ok(1));
        close(newer).unwrap();
        exit(0);
    }
    close(listener).unwrap();
    close(resume).unwrap();
    assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
        sched_priority: 9,
        sched_ss_low_priority: 2,
        sched_ss_repl_period: Timespec::new(0, 20_000_000),
        sched_ss_init_budget: Timespec::new(0, 2_000_000),
        sched_ss_max_repl: 4,
    }), Ok(SCHED_OTHER));
    let result = connect(next, &address);
    assert_eq!(set_scheduling(0, Some(SCHED_OTHER), SchedParam::with_priority(0)), Ok(SCHED_SPORADIC));
    if signal_flags == Some(0) {
        assert_eq!(result, Err(EINTR));
        assert_eq!(connect(next, &address), Err(EALREADY));
        assert_eq!(write(release, b"x"), Ok(1));
        let mut writer = [PollFd::new(next, POLLOUT)];
        assert_eq!(poll(&mut writer, 1000), Ok(1));
        assert_eq!(writer[0].revents, POLLOUT);
        assert_eq!(getsockopt(next, SOL_SOCKET, SO_ERROR), Ok(0));
    } else {
        assert_eq!(result, Ok(()));
    }
    HANDLER_ACK.store(-1, Relaxed);
    close(release).unwrap();
    let mut bytes = [0; 3];
    assert_eq!(recv(next, &mut bytes, 0), Ok(3));
    assert_eq!(&bytes, b"new");
    assert_eq!(send(next, b"x", 0), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(first).unwrap();
    close(next).unwrap();
    unlink(address.path().unwrap()).unwrap();
}

fn listener_close_wakes_connect() {
    let (listener, first, address) = full_listener(b"/tmp/refused.sock", 0);
    let next = stream(SOCK_NONBLOCK);
    let alias = dup(next).unwrap();
    assert_eq!(connect(next, &address), Err(EINPROGRESS));
    close(listener).unwrap();
    let mut writer = [PollFd::new(next, POLLOUT)];
    assert_eq!(poll(&mut writer, 1000), Ok(1));
    assert_eq!(writer[0].revents, POLLOUT | POLLERR);
    assert_eq!(recv(alias, &mut [0; 1], 0), Err(ENOTCONN));
    let zero = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    let mut exceptions = FdSet::new();
    exceptions.insert(alias);
    let mut readers = exceptions;
    let mut writers = exceptions;
    assert_eq!(select(alias + 1, Some(&mut readers), Some(&mut writers), Some(&mut exceptions), zero), Ok(3));
    assert!(readers.contains(alias));
    assert!(writers.contains(alias));
    assert!(exceptions.contains(alias));
    assert_eq!(getsockopt(next, SOL_SOCKET, -1), Err(ENOPROTOOPT));
    assert_eq!(getsockopt(alias, SOL_SOCKET, SO_TYPE), Ok(SOCK_STREAM));

    // A short C optval receives the prefix and consumes the same error as Rust.
    let mut error = 0_u8;
    let mut length = 1;
    assert_eq!(unsafe {
        ffi::getsockopt(alias, SOL_SOCKET, SO_ERROR, (&mut error as *mut u8).cast(), &mut length)
    }, 0);
    assert_eq!(length, 1);
    assert_eq!(error, ECONNREFUSED as u8);
    assert_eq!(getsockopt(next, SOL_SOCKET, SO_ERROR), Ok(0));
    assert_eq!(poll(&mut writer, 0), Ok(0));
    assert_eq!(select(alias + 1, Some(&mut readers), Some(&mut writers), Some(&mut exceptions), zero), Ok(2));
    assert!(readers.contains(alias));
    assert!(writers.contains(alias));
    assert!(!exceptions.contains(alias));
    close(first).unwrap();
    close(next).unwrap();
    close(alias).unwrap();
    unlink(address.path().unwrap()).unwrap();
}

fn connect_deadline() {
    let (listener, first, address) = full_listener(b"/tmp/timeout.sock", SOCK_NONBLOCK);
    let next = stream(0);
    let start = monotonic_micros().unwrap();
    assert_eq!(connect(next, &address), Err(ETIMEDOUT));
    assert!(monotonic_micros().unwrap() - start >= 5_000_000);
    assert_eq!(getsockopt(next, SOL_SOCKET, SO_ERROR), Ok(0));
    let (accepted, _) = accept(listener).unwrap();
    // Expiry removed the attempt, so accepting the oldest connection
    // cannot subsequently admit the timed-out connection.
    assert_eq!(accept(listener).err(), Some(EAGAIN));
    connect(next, &address).unwrap();
    let (fresh, _) = accept(listener).unwrap();
    for fd in [fresh, accepted, next, first, listener] {
        close(fd).unwrap();
    }
    unlink(address.path().unwrap()).unwrap();
}
