#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_user::{
    close, dup, exit, fcntl, fork, fstat, fstatvfs, ftruncate, link, lseek, mkfifo, open, openat, pipe,
    pread, read, stat, statvfs, unlink, waitpid, write, AT_FDCWD, EAGAIN, EBADF, EINTR, EINVAL, ENOENT, ENXIO,
    ESPIPE, F_GETFL, F_SETFL, O_NONBLOCK, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, SEEK_SET, WNOHANG,
    poll::{poll, PollFd, POLLHUP, POLLIN, POLLOUT},
    select::{select, FdSet, Timeval},
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    stat::{S_IFIFO, S_IFMT},
    uio::{readv, writev},
};

dcpu32_user::entry!(run);

const FIFO: &[u8] = b"/tmp/events";
const ALIAS: &[u8] = b"/tmp/alias";

fn run() -> i32 {
    let initial_space = statvfs(b"/tmp").unwrap();
    assert_eq!(unsafe { dcpu32_user::ffi::mknod(c"/tmp/events".as_ptr(), S_IFIFO | 0o600, 0) }, 0);
    check_mknodat();
    inode_and_stream();
    rendezvous(O_RDONLY);
    rendezvous(O_WRONLY);
    interrupted_open(false);
    interrupted_open(true);
    unlink(FIFO).unwrap();
    assert_eq!(statvfs(b"/tmp"), Ok(initial_space));
    let message = b"FIFO ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

fn check_mknodat() {
    use dcpu32_user::{
        ffi, fstatat, getegid, geteuid, mknodat, setgid, setuid, symlinkat, unlinkat, umask,
        EEXIST, EPERM, O_SEARCH,
        stat::{S_IFCHR, S_IFREG},
    };

    let dir = open(b"/tmp", O_SEARCH).unwrap();
    let name = b"relative-fifo";
    let previous = umask(0o027).unwrap();
    mknodat(dir, name, S_IFIFO | 0o666, 0).unwrap();
    umask(previous).unwrap();
    let node = fstatat(dir, name, 0).unwrap();
    assert_eq!(node.st_mode, S_IFIFO | 0o640);
    assert_eq!((node.st_uid, node.st_gid, node.st_rdev), (geteuid().unwrap(), getegid().unwrap(), 0));
    assert_eq!(mknodat(dir, name, S_IFIFO | 0o600, 0), Err(EEXIST));
    assert_eq!(fstatat(dir, name, 0).unwrap(), node);

    symlinkat(b"does-not-exist", dir, b"fifo-link").unwrap();
    assert_eq!(unsafe { ffi::mknodat(dir, c"fifo-link".as_ptr(), S_IFIFO | 0o600, 0) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EEXIST as i32);
    assert_eq!(fstatat(dir, b"does-not-exist", 0), Err(ENOENT));
    assert_eq!(mknodat(-1, b"relative", S_IFIFO | 0o600, 0), Err(EBADF));
    assert_eq!(mknodat(dir, b"bad-device", S_IFIFO | 0o600, 1), Err(EINVAL));
    assert_eq!(mknodat(dir, b"bad-type", S_IFREG | 0o600, 0), Err(EPERM));
    for name in [b"bad-device".as_slice(), b"bad-type"] {
        assert_eq!(fstatat(dir, name, 0), Err(ENOENT));
    }

    mknodat(-1, b"/tmp/absolute-fifo", S_IFIFO | 0o600, 0).unwrap();
    unlink(b"/tmp/absolute-fifo").unwrap();
    unlinkat(dir, name, 0).unwrap();
    unlinkat(dir, b"fifo-link", 0).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        setgid(123).unwrap();
        setuid(456).unwrap();
        mknodat(dir, name, S_IFIFO | 0o600, 0).unwrap();
        let node = fstatat(dir, name, 0).unwrap();
        assert_eq!((node.st_uid, node.st_gid), (456, 123));
        assert_eq!(mknodat(dir, b"bad-type", S_IFCHR | 0o600, 0), Err(EPERM));
        unlinkat(dir, name, 0).unwrap();
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(dir).unwrap();
}

fn inode_and_stream() {
    assert_eq!(open(FIFO, O_RDWR), Err(EINVAL));
    assert_eq!(open(FIFO, O_WRONLY | O_NONBLOCK), Err(ENXIO));
    let input = openat(AT_FDCWD, FIFO, O_RDONLY | O_NONBLOCK | O_TRUNC, 0).unwrap();
    let path = stat(FIFO).unwrap();
    let file = fstat(input).unwrap();
    let space = fstatvfs(input).unwrap();
    assert_eq!(statvfs(FIFO), Ok(space));
    assert_eq!(file.st_mode & S_IFMT, S_IFIFO);
    assert_eq!((file.st_dev, file.st_ino), (path.st_dev, path.st_ino));
    assert_eq!(lseek(input, 0, SEEK_SET), Err(ESPIPE));
    let mut bytes = [0; 701];
    assert_eq!(pread(input, &mut bytes, 0), Err(ESPIPE));
    assert_eq!(read(input, &mut bytes), Ok(0));
    assert_eq!(write(input, b"x"), Err(EBADF));
    assert_ready(input, POLLIN);
    assert_select_readable(input);

    link(FIFO, ALIAS).unwrap();
    let output = open(ALIAS, O_WRONLY | O_NONBLOCK).unwrap();
    assert_eq!(ftruncate(output, 0), Err(EINVAL));
    assert_eq!(read(input, &mut bytes), Err(EAGAIN));
    assert_ready(input, 0);
    assert_eq!(read(output, &mut bytes), Err(EBADF));
    let mut readers = FdSet::new();
    readers.insert(input);
    readers.insert(output);
    let mut writers = readers;
    let zero = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    assert_eq!(select(input.max(output) + 1, Some(&mut readers), Some(&mut writers), None, zero), Ok(3));
    assert!(!readers.contains(input));
    assert!(readers.contains(output));
    assert!(writers.contains(input));
    assert!(writers.contains(output));
    let mut wrong_end = [PollFd::new(input, POLLOUT), PollFd::new(output, POLLIN)];
    assert_eq!(poll(&mut wrong_end, 0), Ok(0));
    assert!(wrong_end.iter().all(|fd| fd.revents == 0));
    let independent = open(FIFO, O_RDONLY | O_NONBLOCK).unwrap();
    let duplicate = dup(input).unwrap();
    fcntl(input, F_SETFL, 0).unwrap();
    assert_eq!(fcntl(duplicate, F_GETFL, 0), Ok(0));
    assert_eq!(fcntl(independent, F_GETFL, 0), Ok(O_NONBLOCK as i32));
    assert_eq!(read(independent, &mut bytes), Err(EAGAIN));
    close(independent).unwrap();
    close(input).unwrap();

    unlink(FIFO).unwrap();
    unlink(ALIAS).unwrap();
    assert_eq!(statvfs(FIFO), Err(ENOENT));
    assert_eq!(fstatvfs(duplicate), Ok(space));
    mkfifo(FIFO, 0o600).unwrap();
    let both = fstatvfs(duplicate).unwrap();
    assert_eq!(both.f_bfree + 1, space.f_bfree);
    assert_eq!(both.f_ffree + 1, space.f_ffree);
    assert_ne!(stat(FIFO).unwrap().st_ino, file.st_ino);
    assert_eq!(open(FIFO, O_WRONLY | O_NONBLOCK), Err(ENXIO));
    assert_eq!(write(output, &[42; 701]), Ok(701));
    assert_ready(duplicate, POLLIN);
    assert_eq!(read(duplicate, &mut bytes), Ok(bytes.len()));
    assert_eq!(bytes, [42; 701]);

    let child = fork().unwrap();
    if child == 0 {
        close(duplicate).unwrap();
        assert_eq!(writev(output, &[b"named", b" pipe"]), Ok(10));
        exit(0);
    }
    close(output).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_ready(duplicate, POLLIN | POLLHUP);
    let (left, right) = bytes[..10].split_at_mut(5);
    assert_eq!(readv(duplicate, &mut [left, right]), Ok(10));
    assert_eq!(&bytes[..10], b"named pipe");
    assert_ready(duplicate, POLLIN | POLLHUP);
    assert_select_readable(duplicate);
    assert_eq!(read(duplicate, &mut bytes), Ok(0));
    close(duplicate).unwrap();
    assert_eq!(statvfs(FIFO), Ok(space));
}

fn assert_ready(fd: i32, events: i16) {
    let mut descriptors = [PollFd::new(fd, POLLIN)];
    assert_eq!(poll(&mut descriptors, 0), Ok(usize::from(events != 0)));
    assert_eq!(descriptors[0].revents, events);
}

fn assert_select_readable(fd: i32) {
    let mut ready = FdSet::new();
    ready.insert(fd);
    assert_eq!(select(
        fd + 1, Some(&mut ready), None, None,
        Some(Timeval { tv_sec: 0, tv_usec: 0 }),
    ), Ok(1));
    assert!(ready.contains(fd));
}

fn rendezvous(child_mode: u32) {
    let (events, ack) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(events).unwrap();
        assert_eq!(write(ack, b"R"), Ok(1));
        close(ack).unwrap();
        let fd = open(FIFO, child_mode).unwrap();
        if child_mode == O_RDONLY {
            receive_byte(fd);
        } else {
            assert_eq!(write(fd, b"Q"), Ok(1));
        }
        close(fd).unwrap();
        exit(0);
    }
    close(ack).unwrap();
    read_mark(events, b'R');
    wait_for_open(child);
    close(events).unwrap();
    let parent_mode = if child_mode == O_RDONLY { O_WRONLY } else { O_RDONLY };
    let fd = openat(AT_FDCWD, FIFO, parent_mode, 0).unwrap();
    if parent_mode == O_RDONLY {
        receive_byte(fd);
    } else {
        assert_eq!(write(fd, b"Q"), Ok(1));
    }
    close(fd).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

static mut SIGNAL_ACK: i32 = -1;

extern "C" fn on_signal(signal: i32) {
    assert_eq!(signal, SIGUSR1);
    let ack = unsafe { addr_of_mut!(SIGNAL_ACK).read_volatile() };
    assert_eq!(write(ack, b"H"), Ok(1));
}

fn interrupted_open(restart: bool) {
    let (events, ack) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(events).unwrap();
        unsafe { addr_of_mut!(SIGNAL_ACK).write_volatile(ack) };
        let flags = if restart { SA_RESTART } else { 0 };
        sigaction(SIGUSR1, Some(SigAction::handler(on_signal, 0, flags))).unwrap();
        assert_eq!(write(ack, b"R"), Ok(1));
        let result = open(FIFO, O_RDONLY);
        if restart {
            let fd = result.unwrap();
            receive_byte(fd);
            close(fd).unwrap();
        } else {
            assert_eq!(result, Err(EINTR));
            // A cancelled open must also release its reserved descriptor.
            assert_eq!(dup(0), Ok(3));
        }
        exit(0);
    }
    close(ack).unwrap();
    read_mark(events, b'R');
    wait_for_open(child);
    kill(child, SIGUSR1).unwrap();
    read_mark(events, b'H');
    if restart {
        let fd = open(FIFO, O_WRONLY).unwrap();
        assert_eq!(write(fd, b"Q"), Ok(1));
        close(fd).unwrap();
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(events).unwrap();
    assert_eq!(open(FIFO, O_WRONLY | O_NONBLOCK), Err(ENXIO));
}

fn wait_for_open(child: i32) {
    // The ready byte is sent before the child enters open.
    for _ in 0..16 {
        assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    }
}

fn read_mark(fd: i32, expected: u8) {
    let mut byte = [0];
    assert_eq!(read(fd, &mut byte), Ok(1));
    assert_eq!(byte, [expected]);
}

fn receive_byte(fd: i32) {
    read_mark(fd, b'Q');
    assert_eq!(read(fd, &mut [0]), Ok(0));
}
