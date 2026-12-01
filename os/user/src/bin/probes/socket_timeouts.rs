use core::ffi::c_void;
use dcpu32_user::{
    close, dup, exit, fcntl, fork, getpid, read, readv, unlink, waitpid, writev,
    ffi,
    select::Timeval,
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    socket::{
        accept, bind, connect, getsockopt_timeval, listen, recv, recvmsg_with_rights, send,
        sendmsg_with_rights, setsockopt_timeval, socket, socketpair, ReceivedMessage, UnixAddress,
        AF_UNIX, MSG_DONTWAIT, MSG_WAITALL, SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO, SO_SNDTIMEO,
    },
    time::{monotonic_micros, nanosleep, Timespec},
    EAGAIN, EDOM, EINTR, EINVAL, F_GETFL, O_RDWR,
};

const EMPTY: Timeval = Timeval { tv_sec: 0, tv_usec: 0 };

fn set(fd: i32, option: i32, micros: i32) {
    setsockopt_timeval(fd, SOL_SOCKET, option, Timeval { tv_usec: micros, ..EMPTY }).unwrap();
}

fn delay(millis: i32) {
    nanosleep(Timespec::new(0, millis * 1_000_000), None).unwrap();
}

pub(super) fn check() {
    c_options_and_nonblocking_override();
    timed_io_and_connect();
    fixed_waitall_deadline(false);
    fixed_waitall_deadline(true);
    timed_wait_does_not_restart();
}

fn c_options_and_nonblocking_override() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let alias = dup(b).unwrap();
    assert_eq!(getsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO), Ok(EMPTY));
    let value = Timeval { tv_sec: 8192, tv_usec: 4321 };
    let addr = (&value as *const Timeval).cast::<c_void>();
    assert_eq!(unsafe { ffi::setsockopt(alias, SOL_SOCKET, SO_RCVTIMEO, addr, 12) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EINVAL as i32);
    assert_eq!(unsafe { ffi::setsockopt(alias, SOL_SOCKET, SO_RCVTIMEO, addr, 16) }, 0);
    assert_eq!(getsockopt_timeval(b, SOL_SOCKET, SO_RCVTIMEO), Ok(value));
    assert_eq!(getsockopt_timeval(b, SOL_SOCKET, SO_SNDTIMEO), Ok(EMPTY));

    let mut bytes = [0xffu8; 20];
    let mut length = 20;
    assert_eq!(unsafe { ffi::getsockopt(b, SOL_SOCKET, SO_RCVTIMEO, bytes.as_mut_ptr().cast(), &mut length) }, 0);
    assert_eq!(length, 16);
    assert_eq!(bytes[..8], value.tv_sec.to_le_bytes());
    assert_eq!(bytes[8..12], value.tv_usec.to_le_bytes());
    assert_eq!(bytes[12..], [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(setsockopt_timeval(b, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_usec: 1_000_000, ..EMPTY }), Err(EDOM));
    assert_eq!(setsockopt_timeval(b, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: i64::MAX, ..EMPTY }), Err(EDOM));
    assert_eq!(getsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO), Ok(value));

    assert_eq!(recv(b, &mut [0], MSG_DONTWAIT), Err(EAGAIN));
    assert_eq!(recvmsg_with_rights(b, &mut [&mut [0]], &mut [-1], MSG_DONTWAIT | MSG_WAITALL), Err(EAGAIN));
    assert_eq!(fcntl(b, F_GETFL, 0), Ok(O_RDWR as i32));
    set(b, SO_RCVTIMEO, 0);
    assert_eq!(getsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO), Ok(EMPTY));
    close(alias).unwrap();
    close(a).unwrap();
    close(b).unwrap();
}

fn timed_io_and_connect() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    set(b, SO_RCVTIMEO, 25_000);
    set(a, SO_SNDTIMEO, 25_000);
    let start = monotonic_micros().unwrap();
    assert_eq!(read(b, &mut [0]), Err(EAGAIN));
    assert!(monotonic_micros().unwrap() >= start + 25_000);
    assert_eq!(readv(b, &mut [&mut [0]]), Err(EAGAIN));
    let payload = [0; dcpu32_os_abi::IO_BUFFER_MAX];
    assert_eq!(send(a, &payload, 0), Ok(payload.len()));
    assert_eq!(send(a, b"x", MSG_DONTWAIT), Err(EAGAIN));
    assert_eq!(sendmsg_with_rights(a, &[b"x"], &[1], MSG_DONTWAIT), Err(EAGAIN));
    assert_eq!(sendmsg_with_rights(a, &[b"x"], &[1], 0), Err(EAGAIN));
    assert_eq!(writev(a, &[b"x"]), Err(EAGAIN));
    close(a).unwrap();
    close(b).unwrap();

    let path = b"/tmp/timeout.sock";
    let address = UnixAddress::new(path).unwrap();
    let listener = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    bind(listener, &address).unwrap();
    listen(listener, 1).unwrap();
    set(listener, SO_RCVTIMEO, 25_000);
    assert!(matches!(accept(listener), Err(EAGAIN)));
    let queued = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    connect(queued, &address).unwrap();
    let blocked = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    set(blocked, SO_SNDTIMEO, 25_000);
    assert_eq!(connect(blocked, &address), Err(EAGAIN));
    let (accepted, _) = accept(listener).unwrap();
    assert_eq!(getsockopt_timeval(accepted, SOL_SOCKET, SO_RCVTIMEO), Ok(EMPTY));
    close(accepted).unwrap();
    close(blocked).unwrap();
    close(queued).unwrap();
    close(listener).unwrap();
    unlink(path).unwrap();
}

fn fixed_waitall_deadline(vectored: bool) {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    set(a, SO_RCVTIMEO, 200_000);
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        delay(120);
        assert_eq!(send(b, b"x", 0), Ok(1));
        delay(150);
        if vectored {
            assert_eq!(sendmsg_with_rights(b, &[b"y"], &[1], 0), Ok(1));
        } else {
            assert_eq!(send(b, b"y", 0), Ok(1));
        }
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    let mut data = [0; 2];
    let mut rights = [-1];
    if vectored {
        assert_eq!(recvmsg_with_rights(a, &mut [&mut data], &mut rights, MSG_WAITALL),
            Ok(ReceivedMessage { bytes: 1, descriptors: 0, flags: 0 }));
        assert_eq!(rights, [-1]);
    } else {
        assert_eq!(recv(a, &mut data, MSG_WAITALL), Ok(1));
    }
    assert_eq!(data, [b'x', 0]);
    if vectored {
        assert_eq!(recvmsg_with_rights(a, &mut [&mut data[1..]], &mut rights, MSG_WAITALL),
            Ok(ReceivedMessage { bytes: 1, descriptors: 1, flags: 0 }));
        close(rights[0]).unwrap();
    } else {
        assert_eq!(recv(a, &mut data[1..], 0), Ok(1));
    }
    assert_eq!(&data, b"xy");
    close(a).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn timed_wait_does_not_restart() {
    extern "C" fn caught(_: i32) {}
    let previous = sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, SA_RESTART))).unwrap();
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    set(a, SO_RCVTIMEO, 100_000);
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        delay(25);
        kill(parent, SIGUSR1).unwrap();
        let _ = recv(b, &mut [0], 0);
        exit(0);
    }
    close(b).unwrap();
    assert_eq!(recv(a, &mut [0], 0), Err(EINTR));
    close(a).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    sigaction(SIGUSR1, Some(previous)).unwrap();
}
