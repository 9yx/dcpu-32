use dcpu32_user::{
    close, ffi, read, readv, unlink, write, writev,
    poll::{poll, PollFd, POLLHUP, POLLIN},
    select::Timeval,
    socket::{
        bind, connect, disconnect_datagram, getpeername, getsockopt, listen, recv, recvfrom,
        recvmsg_with_rights, send, sendmsg, sendto, setsockopt_timeval, shutdown, socket, socketpair,
        ReceivedMessage, UnixAddress, AF_UNIX, DATAGRAM_MAX, MSG_DONTWAIT, MSG_PEEK, MSG_TRUNC,
        MSG_WAITALL, SCM_MAX_FD, SHUT_RD, SOCK_DGRAM, SO_RCVTIMEO, SO_SNDTIMEO, SO_TYPE, SOL_SOCKET,
    },
    EAGAIN, ECONNREFUSED, EDESTADDRREQ, EMSGSIZE, EOPNOTSUPP, EPERM, EPIPE,
};

#[path = "unix_datagram_rights.rs"]
mod rights;

pub(super) fn check() {
    records_and_flags();
    named_endpoints();
    deadlines_and_shutdown();
    rights::check();
}

fn records_and_flags() {
    let (a, b) = socketpair(AF_UNIX, SOCK_DGRAM, 0).unwrap();
    assert_eq!(getsockopt(a, SOL_SOCKET, SO_TYPE), Ok(SOCK_DGRAM));
    assert_eq!(listen(a, 2), Err(EOPNOTSUPP));
    assert_eq!(getpeername(a).unwrap().path(), None);
    let mut readiness = [PollFd::new(b, POLLIN | POLLHUP)];
    assert_eq!(poll(&mut readiness, 0), Ok(0));

    assert_eq!(send(a, b"", 0), Ok(0));
    assert_eq!(writev(a, &[b"abcd", b"ef"]), Ok(6));
    assert_eq!(sendmsg(a, &[b"second"], 0), Ok(6));
    assert_eq!(poll(&mut readiness, 0), Ok(1));
    assert_eq!(readiness[0].revents, POLLIN);
    assert_eq!(read(b, &mut []), Ok(0));
    let (length, source) = recvfrom(b, &mut [], 0).unwrap();
    assert_eq!(length, 0);
    assert!(source.is_none());

    let mut data = [0; 2];
    assert_eq!(recv(b, &mut data, MSG_TRUNC | MSG_PEEK), Ok(6));
    assert_eq!(&data, b"ab");
    let mut control = [-1];
    assert_eq!(recvmsg_with_rights(b, &mut [&mut data], &mut control, 0),
        Ok(ReceivedMessage { bytes: 2, descriptors: 0, flags: MSG_TRUNC }));
    assert_eq!(control, [-1]);
    let mut output = [0; 16];
    assert_eq!(recv(b, &mut output, MSG_WAITALL), Ok(6));
    assert_eq!(&output[..6], b"second");

    assert_eq!(send(a, b"a", 0), Ok(1));
    assert_eq!(send(a, b"b", 0), Ok(1));
    assert_eq!(recvmsg_with_rights(b, &mut [&mut output], &mut [], MSG_WAITALL),
        Ok(ReceivedMessage { bytes: 1, descriptors: 0, flags: 0 }));
    assert_eq!(output[0], b'a');
    assert_eq!(readv(b, &mut [&mut output, &mut data]), Ok(1));
    assert_eq!(output[0], b'b');

    let maximum = [b'm'; DATAGRAM_MAX];
    assert_eq!(send(a, &maximum, 0), Ok(maximum.len()));
    let mut whole = [0; DATAGRAM_MAX];
    let mut control = [-1; SCM_MAX_FD];
    assert_eq!(recvmsg_with_rights(b, &mut [&mut whole], &mut control, 0),
        Ok(ReceivedMessage { bytes: maximum.len(), descriptors: 0, flags: 0 }));
    assert_eq!(whole, maximum);
    assert_eq!(control, [-1; SCM_MAX_FD]);

    let oversized = [0; 4097];
    assert_eq!(send(a, &oversized[..DATAGRAM_MAX + 1], 0), Err(EMSGSIZE));
    assert_eq!(send(a, &oversized, 0), Err(EMSGSIZE));
    assert_eq!(write(a, &oversized), Err(EMSGSIZE));
    assert_eq!(sendmsg(a, &[&oversized], 0), Err(EMSGSIZE));
    assert_eq!(poll(&mut readiness, 0), Ok(0));
    assert_eq!(recv(b, &mut data, MSG_DONTWAIT), Err(EAGAIN));
    close(a).unwrap();
    assert_eq!(poll(&mut readiness, 0), Ok(0));
    assert_eq!(send(b, b"gone", 0), Err(ECONNREFUSED));
    assert_eq!(send(b, b"gone", 0), Err(EDESTADDRREQ));
    close(b).unwrap();
}

fn named_endpoints() {
    let address = |path: &[u8]| UnixAddress::new(path).unwrap();
    let (left, right, third) = (address(b"/tmp/dgram-left"), address(b"/tmp/dgram-right"), address(b"/tmp/dgram-third"));
    let create = |name: &UnixAddress| {
        let fd = socket(AF_UNIX, SOCK_DGRAM, 0).unwrap();
        bind(fd, name).unwrap();
        fd
    };
    let (a, b, c) = (create(&left), create(&right), create(&third));
    let mut raw = [0; 110];
    raw[0] = AF_UNIX as u8;
    let path = right.path().unwrap();
    raw[2..2 + path.len()].copy_from_slice(path);
    assert_eq!(unsafe { ffi::sendto(a, b"xy".as_ptr().cast(), 2, 0, raw.as_ptr().cast(), (path.len() + 3) as u32) }, 2);
    let mut output = [0; 16];
    let mut address = [0xffu8; 110];
    let mut address_len = 2;
    assert_eq!(unsafe { ffi::recvfrom(b, output.as_mut_ptr().cast(), output.len(), 0, address.as_mut_ptr().cast(), &mut address_len) }, 2);
    assert_eq!(&output[..2], b"xy");
    assert_eq!(address_len, (left.path().unwrap().len() + 3) as u32);
    assert_eq!(&address[..3], &[AF_UNIX as u8, 0, 0xff]);

    connect(b, &left).unwrap();
    assert_eq!(sendto(c, b"denied", 0, &right), Err(EPERM));
    assert_eq!(connect(c, &right), Err(EPERM));
    connect(a, &third).unwrap();
    assert_eq!(sendto(a, b"override", 0, &right), Ok(8));
    let (length, source) = recvfrom(b, &mut output, 0).unwrap();
    assert_eq!(&output[..length], b"override");
    assert_eq!(source.unwrap().path(), left.path());
    assert_eq!(send(a, b"default", 0), Ok(7));
    assert_eq!(recv(c, &mut output, 0), Ok(7));
    disconnect_datagram(b).unwrap();
    assert_eq!(sendto(c, b"open", 0, &right), Ok(4));
    assert_eq!(recv(b, &mut output, 0), Ok(4));
    for (fd, name) in [(a, left), (b, right), (c, third)] {
        close(fd).unwrap();
        unlink(name.path().unwrap()).unwrap();
    }
}

fn deadlines_and_shutdown() {
    let (a, b) = socketpair(AF_UNIX, SOCK_DGRAM, 0).unwrap();
    let time = Timeval { tv_sec: 0, tv_usec: 15_000 };
    setsockopt_timeval(a, SOL_SOCKET, SO_SNDTIMEO, time).unwrap();
    setsockopt_timeval(b, SOL_SOCKET, SO_RCVTIMEO, time).unwrap();
    let mut data = [0; 1];
    assert_eq!(recv(b, &mut data, 0), Err(EAGAIN));
    for _ in 0..8 {
        assert_eq!(send(a, b"q", 0), Ok(1));
    }
    assert_eq!(send(a, b"x", 0), Err(EAGAIN));
    shutdown(b, SHUT_RD).unwrap();
    assert_eq!(send(a, b"x", 0), Err(EPIPE));
    for _ in 0..8 {
        assert_eq!(recv(b, &mut data, 0), Ok(1));
        assert_eq!(data, *b"q");
    }
    assert_eq!(recv(b, &mut data, 0), Ok(0));
    close(a).unwrap();
    close(b).unwrap();
}
