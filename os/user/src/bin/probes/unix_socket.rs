//! Guest checks for Unix stream sockets backed by the mounted namespace.

use core::ffi::c_void;
use dcpu32_user::{
    chmod, close, dup, exit, fcntl, fork, fstat, lstat, open, read, read_dir, rename, setuid,
    symlink, umask, unlink, waitpid,
    dirent::{DirEntry, DT_SOCK},
    ffi,
    poll::{poll, PollFd, POLLIN, POLLOUT},
    socket::{
        accept, bind, connect, getpeername, getsockname, listen, recv, send, socket, UnixAddress,
        AF_UNIX, SOCK_NONBLOCK, SOCK_STREAM,
    },
    stat::{S_IFMT, S_IFSOCK},
    time::{nanosleep, Timespec},
    EACCES, EADDRINUSE, EAGAIN, ECONNREFUSED, ENOENT, ENOTCONN, ENXIO, F_GETFL, O_RDWR,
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
    listen(listener, 1).unwrap();
    assert_eq!(accept(duplicate).err(), Some(EAGAIN));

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
    assert_eq!(connect(excess, &renamed), Err(EAGAIN));
    close(excess).unwrap();
    let (accepted, peer) = accept(duplicate).unwrap();
    assert!(peer.path().is_none());
    assert!(getpeername(accepted).unwrap().path().is_none());
    assert_eq!(fcntl(accepted, F_GETFL, 0), Ok(O_RDWR as i32));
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
    let accepted = unsafe { ffi::accept(replacement, core::ptr::null_mut(), core::ptr::null_mut()) };
    assert!(accepted >= 0);
    assert_eq!(recv(accepted, &mut received, 0), Ok(4));
    assert_eq!(&received[..4], b"wake");
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(accepted).unwrap();
    close(replacement).unwrap();
    let client = stream(0);
    assert_eq!(connect(client, &renamed), Err(ECONNREFUSED));
    close(client).unwrap();
    unlink(renamed.path().unwrap()).unwrap();
}
