//! Guest checks for connection-oriented local records and their pathname lookup.

use core::sync::atomic::Ordering::Relaxed;
use dcpu32_user::{
    close, fcntl, pipe, read, unlink, write,
    poll::{poll, ppoll, PollFd, POLLERR, POLLHUP, POLLIN, POLLOUT},
    select::{select, FdSet, Timeval},
    socket::{
        accept, accept4, bind, connect, getpeername, getsockname, getsockopt, listen, recv, recvfrom,
        recvmsg_with_rights, send, sendmsg, sendmsg_to, shutdown, socket, socketpair, UnixAddress,
        AF_UNIX, DATAGRAM_MAX, MSG_CMSG_CLOEXEC, MSG_DONTWAIT, MSG_EOR, MSG_PEEK, MSG_TRUNC, MSG_WAITALL,
        SHUT_WR, SOCK_CLOEXEC, SOCK_DGRAM, SOCK_NONBLOCK, SOCK_SEQPACKET, SOCK_STREAM,
        SOL_SOCKET, SO_ACCEPTCONN, SO_ERROR, SO_TYPE,
    },
    time::Timespec,
    EAGAIN, ECONNREFUSED, ECONNRESET, EINPROGRESS, EMSGSIZE, ENOTCONN, EPIPE, EPROTOTYPE, FD_CLOEXEC, F_GETFD,
};

fn socket_events(fd: i32) -> i16 {
    let mut entry = [PollFd::new(fd, POLLIN | POLLOUT)];
    poll(&mut entry, 0).unwrap();
    entry[0].revents
}

fn records() {
    let (a, b) = socketpair(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
    assert_eq!(getsockopt(a, SOL_SOCKET, SO_TYPE), Ok(SOCK_SEQPACKET));
    assert_eq!(send(a, &[0; DATAGRAM_MAX + 1], 0), Err(EMSGSIZE));
    assert_eq!(sendmsg(a, &[b"rec", b"ord"], MSG_EOR), Ok(6));
    assert_eq!(send(a, b"", 0), Ok(0));
    assert_eq!(send(a, b"tail", 0), Ok(4));
    let mut head = [0; 2];
    let mut tail = [0; 8];
    let result = recvmsg_with_rights(b, &mut [&mut head], &mut [], MSG_PEEK | MSG_TRUNC).unwrap();
    assert_eq!((result.bytes, result.flags, &head), (6, MSG_TRUNC, b"re"));
    let result = recvmsg_with_rights(b, &mut [&mut head, &mut tail], &mut [], MSG_WAITALL).unwrap();
    assert_eq!((result.bytes, result.flags, &tail[..4]), (6, MSG_EOR, &b"cord"[..]));
    let result = recvmsg_with_rights(b, &mut [&mut tail], &mut [], 0).unwrap();
    assert_eq!((result.bytes, result.flags), (0, MSG_EOR));
    assert_eq!(recv(b, &mut tail[..2], 0), Ok(2));
    assert_eq!(&tail[..2], b"ta");
    assert_eq!(recv(b, &mut tail, MSG_DONTWAIT), Err(EAGAIN));

    assert_eq!(write(a, b"last"), Ok(4));
    shutdown(a, SHUT_WR).unwrap();
    assert_eq!(socket_events(b), POLLIN | POLLOUT);
    assert_eq!(read(b, &mut tail), Ok(4));
    assert_eq!(&tail[..4], b"last");
    let eof = recvmsg_with_rights(b, &mut [&mut tail], &mut [], MSG_DONTWAIT).unwrap();
    assert_eq!((eof.bytes, eof.flags), (0, 0));
    assert_eq!(send(b, b"reply", 0), Ok(5));
    assert_eq!(recv(a, &mut tail, 0), Ok(5));
    close(b).unwrap();
    assert_eq!(socket_events(a), POLLIN | POLLHUP);
    let mut entry = [PollFd::new(a, POLLOUT)];
    assert_eq!(ppoll(&mut entry, Some(Timespec::new(0, 0)), None), Ok(1));
    assert_eq!(entry[0].revents, POLLHUP);
    let mut writers = FdSet::new();
    writers.insert(a);
    let zero = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    assert_eq!(select(a + 1, None, Some(&mut writers), None, zero), Ok(1));
    assert!(writers.contains(a));
    super::BROKEN_PIPE.store(false, Relaxed);
    assert_eq!(send(a, b"closed", 0), Err(EPIPE));
    assert!(!super::BROKEN_PIPE.load(Relaxed));
    close(a).unwrap();
}

fn names_and_backlog() {
    // Reserve lower slots so a child can later occupy a slot below its listener.
    let (spare_a, spare_b) = socketpair(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
    let addr = UnixAddress::new(b"/tmp/seqpacket.sock").unwrap();
    let source = UnixAddress::new(b"/tmp/seqpacket-client.sock").unwrap();
    let ignored = UnixAddress::new(b"/tmp/seqpacket-unused.sock").unwrap();
    let listener = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_NONBLOCK, 0).unwrap();
    bind(listener, &addr).unwrap();
    let stream = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let datagram = socket(AF_UNIX, SOCK_DGRAM, 0).unwrap();
    assert_eq!(connect(stream, &addr), Err(EPROTOTYPE));
    assert_eq!(connect(datagram, &addr), Err(EPROTOTYPE));
    for fd in [datagram, stream, spare_a, spare_b] {
        close(fd).unwrap();
    }

    let first = socket(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
    assert_eq!(send(first, b"", 0), Err(ENOTCONN));
    assert_eq!(recv(first, &mut [0; 1], 0), Err(ENOTCONN));
    let mut readers = FdSet::new();
    readers.insert(first);
    let zero = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    assert_eq!(select(first + 1, Some(&mut readers), None, None, zero), Ok(1));
    assert!(readers.contains(first));
    assert_eq!(connect(first, &addr), Err(ECONNREFUSED));
    bind(first, &source).unwrap();
    listen(listener, 1).unwrap();
    assert_eq!(getsockopt(listener, SOL_SOCKET, SO_ACCEPTCONN), Ok(1));
    assert_eq!(socket_events(listener), 0);
    connect(first, &addr).unwrap();
    assert_eq!(socket_events(listener), POLLIN);
    let (reader, writer) = pipe().unwrap();
    assert_eq!(sendmsg_to(first, &[b"f", b"d"], &[writer], MSG_EOR, &ignored), Ok(2));
    close(writer).unwrap();
    let (accepted, peer) = accept4(listener, SOCK_NONBLOCK | SOCK_CLOEXEC).unwrap();
    assert_eq!(peer.path(), source.path());
    assert_eq!(getsockname(accepted).unwrap().path(), addr.path());
    assert_eq!(getpeername(first).unwrap().path(), addr.path());
    assert_eq!(fcntl(accepted, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let mut bytes = [0; 8];
    let mut rights = [-1];
    let result = recvmsg_with_rights(accepted, &mut [&mut bytes], &mut rights, MSG_CMSG_CLOEXEC).unwrap();
    assert_eq!((result.bytes, result.flags, result.descriptors), (2, MSG_EOR, 1));
    assert_eq!(&bytes[..2], b"fd");
    assert_eq!(fcntl(rights[0], F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(write(rights[0], b"x"), Ok(1));
    assert_eq!(read(reader, &mut bytes), Ok(1));
    assert_eq!(bytes[0], b'x');
    close(reader).unwrap();
    close(rights[0]).unwrap();
    assert_eq!(send(accepted, b"named", 0), Ok(5));
    let (count, from) = recvfrom(first, &mut bytes, 0).unwrap();
    assert_eq!(count, 5);
    assert_eq!(from.unwrap().path(), addr.path());

    let next = socket(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
    connect(next, &addr).unwrap();
    let excess = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_NONBLOCK, 0).unwrap();
    assert_eq!(connect(excess, &addr), Err(EINPROGRESS));
    assert_eq!(socket_events(excess), 0);
    assert_eq!(send(next, b"before accept", 0), Ok(13));
    close(next).unwrap();
    let (second, _) = accept(listener).unwrap();
    let mut ready = [PollFd::new(excess, POLLOUT)];
    assert_eq!(poll(&mut ready, 1000), Ok(1));
    assert_eq!(ready[0].revents, POLLOUT);
    assert_eq!(recv(second, &mut bytes, 0), Ok(8));
    assert_eq!(&bytes, b"before a");
    assert_eq!(recv(second, &mut bytes, MSG_DONTWAIT), Ok(0));
    close(listener).unwrap();
    assert_eq!(socket_events(excess), POLLIN | POLLHUP | POLLERR);
    assert_eq!(recv(excess, &mut bytes, MSG_DONTWAIT), Err(ECONNRESET));
    assert_eq!(getsockopt(excess, SOL_SOCKET, SO_ERROR), Ok(0));
    assert_eq!(recv(excess, &mut bytes, MSG_DONTWAIT), Ok(0));
    assert_eq!(send(excess, b"gone", 0), Err(EPIPE));
    for fd in [first, accepted, second, excess] {
        close(fd).unwrap();
    }
    unlink(addr.path().unwrap()).unwrap();
    unlink(source.path().unwrap()).unwrap();
}

fn reset_after_unread_record() {
    let (a, b) = socketpair(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
    assert_eq!(send(a, b"lost", 0), Ok(4));
    assert_eq!(send(b, b"kept", 0), Ok(4));
    close(b).unwrap();
    let mut bytes = [0; 4];
    assert_eq!(recv(a, &mut bytes, MSG_PEEK), Err(ECONNRESET));
    assert_eq!(recv(a, &mut bytes, 0), Ok(4));
    assert_eq!(&bytes, b"kept");
    assert_eq!(recv(a, &mut bytes, MSG_DONTWAIT), Ok(0));
    close(a).unwrap();
}

pub fn check() {
    records();
    names_and_backlog();
    reset_after_unread_record();
}
