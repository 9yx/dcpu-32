#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use dcpu32_user::{
    close, dup, exit, fcntl, fork, fstat, getpid, lseek, read, waitpid, write,
    ffi::{self, MsgHdr},
    poll::{poll, PollFd, POLLERR, POLLHUP, POLLIN, POLLOUT},
    select::{select, FdSet, Timeval},
    signal::{kill, sigaction, SigAction, SIGPIPE, SIGUSR1},
    socket::{
        getsockopt, recv, recvmsg, send, sendmsg, shutdown, socketpair, AF_UNIX,
        MSG_EOR, MSG_NOSIGNAL, MSG_OOB, MSG_PEEK,
        MSG_WAITALL, SHUT_RD, SHUT_WR, SOCK_CLOEXEC, SOCK_CLOFORK, SOCK_NONBLOCK,
        SOCK_STREAM, SOL_SOCKET, SO_RCVBUF, SO_SNDBUF,
    },
    stat::{S_IFMT, S_IFSOCK},
    time::{nanosleep, Timespec},
    uio::IoVec,
    EAFNOSUPPORT, EAGAIN, EBADF, EINTR, EMSGSIZE, ENOTCONN, ENOTSOCK, EOPNOTSUPP, EPIPE,
    EPROTONOSUPPORT, EPROTOTYPE,
    FD_CLOEXEC, FD_CLOFORK, F_GETFD, F_GETFL, F_SETFL, O_NONBLOCK, O_RDWR, SEEK_SET,
};

#[path = "probes/unix_socket.rs"]
mod unix_socket;
#[path = "probes/socket_rights.rs"]
mod socket_rights;
#[path = "probes/socket_timeouts.rs"]
mod socket_timeouts;
#[path = "probes/unix_datagram.rs"]
mod unix_datagram;
#[path = "probes/unix_seqpacket.rs"]
mod unix_seqpacket;

dcpu32_user::entry!(run);
static BROKEN_PIPE: AtomicBool = AtomicBool::new(false);

extern "C" fn mark_pipe(_: i32) {
    BROKEN_PIPE.store(true, Relaxed);
}

extern "C" fn ignore_for_interrupt_test(_: i32) {}

fn delay() {
    nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
}

fn flags_and_half_close() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0).unwrap();
    let other = dup(a).unwrap();
    assert_eq!(fcntl(a, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fcntl(b, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fcntl(other, F_GETFD, 0), Ok(0));
    assert_eq!(fstat(a).unwrap().st_mode & S_IFMT, S_IFSOCK);
    assert_ne!(fstat(a).unwrap().st_ino, fstat(b).unwrap().st_ino);
    assert_eq!(lseek(a, 0, SEEK_SET), Err(29));
    fcntl(other, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(fcntl(a, F_GETFL, 0), Ok((O_RDWR | O_NONBLOCK) as i32));
    assert_eq!(fcntl(b, F_GETFL, 0), Ok(O_RDWR as i32));
    assert_eq!(read(a, &mut [0; 16]), Err(EAGAIN));

    let mut ready = [PollFd::new(a, POLLIN | POLLOUT)];
    assert_eq!(poll(&mut ready, 0), Ok(1));
    assert_eq!(ready[0].revents, POLLOUT);
    let payload = [b'x'; 4096];
    assert_eq!(getsockopt(a, SOL_SOCKET, SO_SNDBUF), Ok(payload.len() as i32));
    assert_eq!(getsockopt(b, SOL_SOCKET, SO_RCVBUF), Ok(payload.len() as i32));
    assert_eq!(write(a, &payload), Ok(payload.len()));
    assert_eq!(poll(&mut ready, 0), Ok(0));
    assert_eq!(getsockopt(b, SOL_SOCKET, SO_RCVBUF), Ok(payload.len() as i32));
    assert_eq!(write(a, b"full"), Err(EAGAIN));
    let mut prefix = [0; 100];
    assert_eq!(read(b, &mut prefix), Ok(prefix.len()));
    assert_eq!(&prefix, &[b'x'; 100]);
    assert_eq!(write(a, &[b'y'; 512]), Ok(100));
    let mut received = [0; 5000];
    assert_eq!(read(b, &mut received), Ok(4096));
    assert_eq!(&received[..3996], &[b'x'; 3996]);
    assert_eq!(&received[3996..4096], &[b'y'; 100]);

    assert_eq!(write(a, b"queued before shutdown"), Ok(22));
    shutdown(other, SHUT_WR).unwrap();
    assert_eq!(write(a, b"closed"), Err(EPIPE));
    assert!(!BROKEN_PIPE.load(Relaxed));
    ready[0] = PollFd::new(b, POLLIN | POLLOUT);
    assert_eq!(poll(&mut ready, 0), Ok(1));
    assert_eq!(ready[0].revents, POLLIN | POLLOUT);
    assert_eq!(read(b, &mut received), Ok(22));
    assert_eq!(&received[..22], b"queued before shutdown");
    assert_eq!(read(b, &mut received), Ok(0));
    assert_eq!(write(b, b"reverse"), Ok(7));
    assert_eq!(read(a, &mut received), Ok(7));
    assert_eq!(&received[..7], b"reverse");

    close(a).unwrap();
    assert_eq!(write(b, b"still open"), Ok(10));
    shutdown(other, SHUT_RD).unwrap();
    assert_eq!(read(other, &mut received), Ok(0));
    close(other).unwrap();
    assert_eq!(shutdown(b, SHUT_RD), Err(ENOTCONN));
    assert_eq!(poll(&mut ready, 0), Ok(1));
    assert_eq!(ready[0].revents, POLLIN | POLLHUP | POLLERR);
    let mut writes = FdSet::new();
    writes.insert(b);
    let now = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    assert_eq!(select(b + 1, None, Some(&mut writes), None, now), Ok(1));
    assert!(writes.contains(b));
    assert_eq!(write(b, b"gone"), Err(EPIPE));
    assert!(BROKEN_PIPE.load(Relaxed));
    close(b).unwrap();
}

fn blocked_buffers() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        delay();
        kill(parent, SIGUSR1).unwrap();
        delay();
        assert_eq!(write(b, b"from child through the socket"), Ok(29));
        let mut buf = [0; 32];
        assert_eq!(read(b, &mut buf), Ok(buf.len()));
        assert_eq!(buf, [b'P'; 32]);
        delay();
        let mut rest = [0; 4096];
        assert_eq!(read(b, &mut rest), Ok(rest.len()));
        assert_eq!(&rest[..4064], &[b'P'; 4064]);
        assert_eq!(&rest[4064..], &[b'Q'; 32]);
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    let mut buf = [0; 64];
    assert_eq!(read(a, &mut buf), Err(EINTR));
    assert_eq!(read(a, &mut buf), Ok(29));
    assert_eq!(&buf[..29], b"from child through the socket");
    assert_eq!(write(a, &[b'P'; 4096]), Ok(4096));
    assert_eq!(write(a, &[b'Q'; 64]), Ok(32));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(read(a, &mut buf), Ok(0));
    close(a).unwrap();
}

fn message_flags() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
    let mut buffer = [0; 192];
    assert_eq!(send(-1, b"x", 0), Err(EBADF));
    assert_eq!(send(1, b"x", 0), Err(ENOTSOCK));
    assert_eq!(recv(1, &mut buffer, 0), Err(ENOTSOCK));
    assert_eq!(send(a, b"x", MSG_EOR), Err(EOPNOTSUPP));
    assert_eq!(recv(b, &mut buffer, MSG_OOB), Err(EOPNOTSUPP));
    assert_eq!(send(a, b"", 0), Ok(0));
    assert_eq!(recv(b, &mut [], 0), Ok(0));
    assert_eq!(recv(b, &mut buffer, MSG_WAITALL), Err(EAGAIN));

    assert_eq!(send(a, b"peek at this message", 0), Ok(20));
    assert_eq!(recv(b, &mut buffer, MSG_PEEK | MSG_WAITALL), Ok(20));
    assert_eq!(&buffer[..20], b"peek at this message");
    assert_eq!(recv(b, &mut buffer[..4], MSG_PEEK), Ok(4));
    assert_eq!(&buffer[..4], b"peek");
    assert_eq!(recv(b, &mut buffer, MSG_WAITALL), Ok(20));
    assert_eq!(&buffer[..20], b"peek at this message");
    assert_eq!(recv(b, &mut buffer, MSG_PEEK), Err(EAGAIN));

    close(b).unwrap();
    BROKEN_PIPE.store(false, Relaxed);
    assert_eq!(send(a, b"", MSG_NOSIGNAL), Err(EPIPE));
    assert_eq!(send(a, b"x", MSG_NOSIGNAL), Err(EPIPE));
    assert!(!BROKEN_PIPE.load(Relaxed));
    assert_eq!(send(a, b"x", 0), Err(EPIPE));
    assert!(BROKEN_PIPE.load(Relaxed));
    close(a).unwrap();
}

fn waitall_across_wakeups() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        assert_eq!(send(b, &[b'A'; 4096], 0), Ok(4096));
        delay();
        assert_eq!(send(b, &[b'B'; 1024], 0), Ok(1024));
        let mut ready = [0];
        assert_eq!(recv(b, &mut ready, 0), Ok(1));
        assert_eq!(ready, [b'1']);
        delay();
        assert_eq!(send(b, b"partial", 0), Ok(7));
        delay();
        kill(parent, SIGUSR1).unwrap();
        assert_eq!(recv(b, &mut ready, 0), Ok(1));
        assert_eq!(ready, [b'2']);
        assert_eq!(send(b, b"end", 0), Ok(3));
        shutdown(b, SHUT_WR).unwrap();
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    let mut large = [0; 5120];
    assert_eq!(recv(a, &mut large, MSG_WAITALL), Ok(large.len()));
    assert_eq!(&large[..4096], &[b'A'; 4096]);
    assert_eq!(&large[4096..], &[b'B'; 1024]);
    assert_eq!(send(a, b"1", 0), Ok(1));
    let mut short = [0; 64];
    assert_eq!(recv(a, &mut short, MSG_WAITALL), Ok(7));
    assert_eq!(&short[..7], b"partial");
    assert_eq!(send(a, b"2", 0), Ok(1));
    assert_eq!(recv(a, &mut short, MSG_WAITALL), Ok(3));
    assert_eq!(&short[..3], b"end");
    assert_eq!(recv(a, &mut short, MSG_WAITALL), Ok(0));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(a).unwrap();
}

fn vector_messages() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
    assert_eq!(sendmsg(0, &[b"x"], 0), Err(ENOTSOCK));
    assert_eq!(sendmsg(-1, &[b"x"], 0), Err(EBADF));
    assert_eq!(sendmsg(a, &[], 0), Err(EMSGSIZE));
    assert_eq!(recvmsg(b, &mut [], 0), Err(EMSGSIZE));
    assert_eq!(sendmsg(a, &[b""], 0), Ok(0));
    assert_eq!(recvmsg(b, &mut [&mut []], MSG_WAITALL), Ok(0));
    assert_eq!(sendmsg(a, &[b"ignored"], MSG_OOB), Err(EOPNOTSUPP));

    let mut left = [0; 2];
    let mut right = [0; 4];
    assert_eq!(recvmsg(b, &mut [&mut left, &mut right], 0), Err(EAGAIN));
    assert_eq!(sendmsg(a, &[b"a", b"", b"bcdef"], 0), Ok(6));
    assert_eq!(recvmsg(b, &mut [&mut left, &mut right], MSG_PEEK | MSG_WAITALL), Ok(6));
    assert_eq!(left, *b"ab");
    assert_eq!(right, *b"cdef");

    let mut address = [0x5a_u8; 4];
    let mut control = [0xa5_u8; 4];
    let mut iov = [
        IoVec { iov_base: left.as_mut_ptr().cast(), iov_len: left.len() },
        IoVec { iov_base: right.as_mut_ptr().cast(), iov_len: right.len() },
    ];
    let mut header = MsgHdr {
        msg_name: address.as_mut_ptr().cast(),
        msg_namelen: address.len() as u32,
        msg_iov: iov.as_mut_ptr(),
        msg_iovlen: iov.len() as i32,
        msg_control: control.as_mut_ptr().cast(),
        msg_controllen: control.len() as u32,
        msg_flags: -1,
    };
    assert_eq!(unsafe { ffi::sendmsg(b, &header, 0) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, dcpu32_user::EINVAL as i32);
    assert_eq!(unsafe { ffi::recvmsg(b, &mut header, 0) }, 6);
    assert_eq!(header.msg_flags, 0);
    assert_eq!(header.msg_namelen, 4);
    assert_eq!(header.msg_controllen, 0);
    assert_eq!(address, [0x5a; 4]);
    assert_eq!(control, [0xa5; 4]);
    assert_eq!(unsafe { ffi::sendmsg(b, &header, 0) }, 6);
    let mut returned = [0; 6];
    assert_eq!(recv(a, &mut returned, 0), Ok(6));
    assert_eq!(returned, *b"abcdef");

    close(b).unwrap();
    BROKEN_PIPE.store(false, Relaxed);
    assert_eq!(sendmsg(a, &[b"a", b"b"], MSG_NOSIGNAL), Err(EPIPE));
    assert!(!BROKEN_PIPE.load(Relaxed));
    assert_eq!(sendmsg(a, &[b"a", b"b"], 0), Err(EPIPE));
    assert!(BROKEN_PIPE.load(Relaxed));
    close(a).unwrap();
}

fn vector_waitall_carries_a_partial_iovec_into_the_next_grant() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        assert_eq!(sendmsg(b, &[&[b'A'; 2048], &[b'A'; 3072]], 0), Ok(4096));
        delay();
        assert_eq!(sendmsg(b, &[&[b'B'; 512], &[b'B'; 512]], 0), Ok(1024));
        let mut ready = [0];
        assert_eq!(recv(b, &mut ready, 0), Ok(1));
        assert_eq!(sendmsg(b, &[b"part", b"ial"], 0), Ok(7));
        delay();
        kill(parent, SIGUSR1).unwrap();
        assert_eq!(recv(b, &mut ready, 0), Ok(1));
        assert_eq!(sendmsg(b, &[b"end"], 0), Ok(3));
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    let mut first = [0; 4097];
    let mut second = [0; 1023];
    assert_eq!(recvmsg(a, &mut [&mut first, &mut [], &mut second], MSG_WAITALL), Ok(5120));
    assert!(first[..4096].iter().all(|&byte| byte == b'A'));
    assert_eq!(first[4096], b'B');
    assert!(second.iter().all(|&byte| byte == b'B'));

    send(a, b"1", 0).unwrap();
    let mut short = [0; 32];
    let mut suffix = [0; 32];
    assert_eq!(recvmsg(a, &mut [&mut short, &mut suffix], MSG_WAITALL), Ok(7));
    assert_eq!(&short[..7], b"partial");
    send(a, b"2", 0).unwrap();
    assert_eq!(recvmsg(a, &mut [&mut short, &mut suffix], MSG_WAITALL), Ok(3));
    assert_eq!(&short[..3], b"end");
    assert_eq!(recvmsg(a, &mut [&mut short], 0), Ok(0));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(a).unwrap();
}

fn run() -> i32 {
    assert_eq!(socketpair(999, SOCK_STREAM, 0), Err(EAFNOSUPPORT));
    assert_eq!(socketpair(AF_UNIX, 999, 0), Err(EPROTOTYPE));
    assert_eq!(socketpair(AF_UNIX, SOCK_STREAM, 999), Err(EPROTONOSUPPORT));
    assert_eq!(shutdown(0, SHUT_WR), Err(ENOTSOCK));
    sigaction(SIGPIPE, Some(SigAction::handler(mark_pipe, 0, 0))).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(ignore_for_interrupt_test, 0, 0))).unwrap();
    flags_and_half_close();
    blocked_buffers();
    message_flags();
    waitall_across_wakeups();
    vector_messages();
    vector_waitall_carries_a_partial_iovec_into_the_next_grant();
    socket_rights::check();
    socket_timeouts::check();
    unix_datagram::check();
    unix_seqpacket::check();

    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOFORK, 0).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fcntl(a, F_GETFD, 0), Err(EBADF));
        assert_eq!(fcntl(b, F_GETFD, 0), Err(EBADF));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(fcntl(a, F_GETFD, 0), Ok(FD_CLOFORK as i32));
    close(a).unwrap();
    close(b).unwrap();
    unix_socket::run();
    write(1, b"socketpair and Unix sockets ok\n").unwrap();
    0
}
