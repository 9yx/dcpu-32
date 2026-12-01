use core::ptr;
use dcpu32_user::{
    close, exit, fcntl, fork, getpid, lseek, open_mode, pipe, read, unlink, waitpid, write,
    ffi::{self, MsgHdr},
    resource::{getrlimit, setrlimit, Rlimit, RLIMIT_NOFILE},
    signal::{kill, SIGUSR1},
    socket::{
        recv, recvmsg_with_rights, send, sendmsg_with_rights, shutdown, socketpair,
        ReceivedMessage, AF_UNIX, MSG_CMSG_CLOEXEC, MSG_CMSG_CLOFORK, MSG_CTRUNC, MSG_PEEK,
        MSG_WAITALL, SCM_RIGHTS, SHUT_RD, SOCK_NONBLOCK, SOCK_STREAM, SOL_SOCKET,
    },
    uio::IoVec,
    EAGAIN, EBADF, EINTR, ENOBUFS, EOPNOTSUPP, EPIPE, FD_CLOEXEC, FD_CLOFORK, F_GETFD, F_SETFL,
    O_CREAT, O_NONBLOCK, O_RDWR, O_TRUNC, SEEK_CUR, SEEK_SET,
};

pub(super) fn check() {
    shared_file();
    c_control_and_descriptor_limit();
    discard_and_collect();
    control_pool_and_broken_peer();
    cancelled_send_does_not_hold_a_reference();
}

fn shared_file() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let (ready, release) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        close(release).unwrap();
        assert_eq!(read(ready, &mut [0]), Ok(1));
        close(ready).unwrap();

        let mut bytes = [0; 16];
        let mut descriptors = [-1; 2];
        let expected = ReceivedMessage { bytes: 6, descriptors: 2, flags: 0 };
        let flags = MSG_CMSG_CLOEXEC | MSG_CMSG_CLOFORK;
        assert_eq!(recvmsg_with_rights(b, &mut [&mut bytes], &mut descriptors, flags | MSG_PEEK), Ok(expected));
        assert_eq!(&bytes[..6], b"preabc");
        assert_eq!(fcntl(descriptors[0], F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
        let mut byte = [0];
        assert_eq!(read(descriptors[0], &mut byte), Ok(1));
        assert_eq!(byte, *b"b");
        close(descriptors[0]).unwrap();
        close(descriptors[1]).unwrap();

        let short = ReceivedMessage { bytes: 4, ..expected };
        assert_eq!(recvmsg_with_rights(b, &mut [&mut bytes[..4]], &mut descriptors, MSG_WAITALL), Ok(short));
        assert_eq!(&bytes[..4], b"prea");
        assert_eq!(fcntl(descriptors[0], F_GETFD, 0), Ok(0));
        assert_ne!(descriptors[0], descriptors[1]);
        assert_eq!(lseek(descriptors[1], 0, SEEK_CUR), Ok(2));
        assert_eq!(read(descriptors[0], &mut byte), Ok(1));
        assert_eq!(byte, *b"c");
        assert_eq!(lseek(descriptors[1], 0, SEEK_CUR), Ok(3));
        close(descriptors[0]).unwrap();
        close(descriptors[1]).unwrap();
        assert_eq!(recv(b, &mut bytes, 0), Ok(6));
        assert_eq!(&bytes[..6], b"bcpost");
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    close(ready).unwrap();
    let path = b"/tmp/scm-rights-file";
    let file = open_mode(path, O_CREAT | O_TRUNC | O_RDWR, 0o600).unwrap();
    assert_eq!(write(file, b"abcdef"), Ok(6));
    assert_eq!(lseek(file, 1, SEEK_SET), Ok(1));
    assert_eq!(send(a, b"pre", 0), Ok(3));
    assert_eq!(sendmsg_with_rights(a, &[b"a", b"bc"], &[file, file], 0), Ok(3));
    close(file).unwrap();
    assert_eq!(send(a, b"post", 0), Ok(4));
    assert_eq!(write(release, b"x"), Ok(1));
    close(release).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(a).unwrap();
    unlink(path).unwrap();
}

fn control_pool_and_broken_peer() {
    use dcpu32_user::socket::MSG_NOSIGNAL;

    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let (c, d) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    for _ in 0..32 {
        assert_eq!(sendmsg_with_rights(a, &[b"x"], &[1], 0), Ok(1));
    }
    assert_eq!(sendmsg_with_rights(a, &[b"x"], &[1], 0), Err(ENOBUFS));
    close(d).unwrap();
    assert_eq!(sendmsg_with_rights(c, &[b"x"], &[1], MSG_NOSIGNAL), Err(EPIPE));
    close(b).unwrap();
    close(a).unwrap();
    close(c).unwrap();
}

fn cancelled_send_does_not_hold_a_reference() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let (ready, release) = pipe().unwrap();
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        close(release).unwrap();
        super::delay();
        kill(parent, SIGUSR1).unwrap();
        assert_eq!(read(ready, &mut [0]), Ok(1));
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    close(ready).unwrap();
    let (reader, writer) = pipe().unwrap();
    fcntl(reader, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(send(a, &[0; dcpu32_os_abi::IO_BUFFER_MAX], 0), Ok(dcpu32_os_abi::IO_BUFFER_MAX));
    assert_eq!(sendmsg_with_rights(a, &[b"x"], &[writer], 0), Err(EINTR));
    close(writer).unwrap();
    assert_eq!(read(reader, &mut [0]), Ok(0));
    assert_eq!(write(release, b"y"), Ok(1));
    close(release).unwrap();
    close(reader).unwrap();
    close(a).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn c_control_and_descriptor_limit() {
    let (a, b) = socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
    let mut bytes = *b"x";
    let mut span = IoVec { iov_base: bytes.as_mut_ptr().cast(), iov_len: 1 };
    let mut control = [20, SOL_SOCKET, 99, 1, 1];
    let mut message = MsgHdr {
        msg_name: ptr::null_mut(), msg_namelen: 0, msg_iov: &mut span, msg_iovlen: 1,
        msg_control: control.as_mut_ptr().cast(), msg_controllen: 20, msg_flags: 0,
    };
    assert_eq!(unsafe { ffi::sendmsg(a, &message, 0) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EOPNOTSUPP as i32);
    control[2] = SCM_RIGHTS;
    control[4] = -1;
    assert_eq!(unsafe { ffi::sendmsg(a, &message, 0) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EBADF as i32);
    control[4] = 1;
    assert_eq!(unsafe { ffi::sendmsg(a, &message, 0) }, 1);

    let original = getrlimit(RLIMIT_NOFILE).unwrap();
    setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: (b + 2) as u32, rlim_max: original.rlim_max }).unwrap();
    assert_eq!(unsafe { ffi::recvmsg(b, &mut message, MSG_CMSG_CLOEXEC) }, 1);
    assert_eq!(message.msg_flags, MSG_CTRUNC);
    assert_eq!(message.msg_controllen, 16);
    assert_eq!(control[..3], [16, SOL_SOCKET, SCM_RIGHTS]);
    assert_eq!(fcntl(control[3], F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    close(control[3]).unwrap();
    setrlimit(RLIMIT_NOFILE, original).unwrap();

    assert_eq!(sendmsg_with_rights(a, &[b"z"], &[1], 0), Ok(1));
    message.msg_controllen = 12;
    assert_eq!(unsafe { ffi::recvmsg(b, &mut message, 0) }, 1);
    assert_eq!(bytes, *b"z");
    assert_eq!(message.msg_controllen, 0);
    assert_eq!(message.msg_flags, MSG_CTRUNC);
    let mut descriptor = [-1];
    assert_eq!(recvmsg_with_rights(b, &mut [&mut []], &mut descriptor, 0), Err(EAGAIN));
    assert_eq!(sendmsg_with_rights(a, &[b""], &[1], 0), Ok(0));
    assert_eq!(recv(b, &mut bytes, 0), Err(EAGAIN));
    assert_eq!(sendmsg_with_rights(a, &[b"q"], &[1], 0), Ok(1));
    assert_eq!(recvmsg_with_rights(b, &mut [&mut []], &mut descriptor, 0),
        Ok(ReceivedMessage { bytes: 0, descriptors: 1, flags: 0 }));
    close(descriptor[0]).unwrap();
    assert_eq!(recv(b, &mut bytes, 0), Ok(1));
    assert_eq!(bytes, *b"q");
    close(a).unwrap();
    close(b).unwrap();
}

fn discard_and_collect() {
    for shutdown_read in [false, true] {
        let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
        let (reader, writer) = pipe().unwrap();
        fcntl(reader, F_SETFL, O_NONBLOCK).unwrap();
        assert_eq!(sendmsg_with_rights(a, &[b"x"], &[writer], 0), Ok(1));
        close(writer).unwrap();
        assert_eq!(read(reader, &mut [0]), Err(EAGAIN));
        if shutdown_read {
            shutdown(b, SHUT_RD).unwrap();
        } else {
            assert_eq!(read(b, &mut [0; 16]), Ok(1));
        }
        assert_eq!(read(reader, &mut [0]), Ok(0));
        close(reader).unwrap();
        close(a).unwrap();
        close(b).unwrap();
    }
    // Both receive queues keep the other socket alive after the process closes it.
    // Repeated pairs exceed the number of pipe queues unless the cycle is collected.
    for _ in 0..20 {
        let (a, b) = socketpair(AF_UNIX, SOCK_STREAM, 0).unwrap();
        assert_eq!(sendmsg_with_rights(a, &[b"x"], &[a], 0), Ok(1));
        assert_eq!(sendmsg_with_rights(b, &[b"y"], &[b], 0), Ok(1));
        close(a).unwrap();
        close(b).unwrap();
    }
}
