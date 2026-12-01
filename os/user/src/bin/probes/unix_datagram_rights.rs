use core::ptr;
use dcpu32_user::{
    close, exit, fcntl, fork, pipe, read, unlink, waitpid, write,
    ffi::{self, MsgHdr},
    socket::{
        bind, connect, disconnect_datagram, recvmsg_from, sendmsg_to, sendmsg_with_rights, socket,
        socketpair, UnixAddress, AF_UNIX, DATAGRAM_MAX, MSG_CMSG_CLOEXEC, MSG_CTRUNC,
        MSG_PEEK, MSG_TRUNC, SCM_MAX_FD, SCM_RIGHTS, SOCK_DGRAM, SOL_SOCKET,
    },
    uio::IoVec,
    EAGAIN, FD_CLOEXEC, F_GETFD, F_SETFL, O_NONBLOCK,
};

const LEFT: &[u8] = b"/tmp/dgram-rights-left";
const RIGHT: &[u8] = b"/tmp/dgram-rights-right";

pub(super) fn check() {
    addressed_c_round_trip();
    truncate_and_split();
    purge_and_cycles();
}

fn endpoints() -> (i32, i32, UnixAddress, UnixAddress) {
    let left = UnixAddress::new(LEFT).unwrap();
    let right = UnixAddress::new(RIGHT).unwrap();
    let open = |name| {
        let fd = socket(AF_UNIX, SOCK_DGRAM, 0).unwrap();
        bind(fd, name).unwrap();
        fd
    };
    (open(&left), open(&right), left, right)
}

fn unlink_endpoints() {
    unlink(LEFT).unwrap();
    unlink(RIGHT).unwrap();
}

fn addressed_c_round_trip() {
    let (a, b, _, _) = endpoints();
    let (ready, release) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(a).unwrap();
        close(release).unwrap();
        assert_eq!(read(ready, &mut [0]), Ok(1));
        close(ready).unwrap();

        let mut iov = IoVec { iov_base: ptr::null_mut(), iov_len: 0 };
        let mut address = [0xffu8; 110];
        let mut control = [-1i32; 4];
        let mut message = MsgHdr {
            msg_name: address.as_mut_ptr().cast(), msg_namelen: address.len() as u32,
            msg_iov: &mut iov, msg_iovlen: 1,
            msg_control: control.as_mut_ptr().cast(), msg_controllen: 16, msg_flags: -1,
        };
        assert_eq!(unsafe { ffi::recvmsg(b, &mut message, MSG_PEEK | MSG_CMSG_CLOEXEC) }, 0);
        assert_eq!(message.msg_namelen, (LEFT.len() + 3) as u32);
        assert_eq!(&address[2..2 + LEFT.len()], LEFT);
        assert_eq!(address[LEFT.len() + 2], 0);
        assert_eq!(message.msg_controllen, 16);
        assert_eq!(message.msg_flags, 0);
        assert_eq!(control[..3], [16, SOL_SOCKET, SCM_RIGHTS]);
        assert_eq!(fcntl(control[3], F_GETFD, 0), Ok(FD_CLOEXEC as i32));
        assert_eq!(write(control[3], b"P"), Ok(1));
        close(control[3]).unwrap();

        let mut rights = [-1];
        let (result, name) = recvmsg_from(b, &mut [&mut []], &mut rights, 0).unwrap();
        assert_eq!(result.bytes, 0);
        assert_eq!(result.descriptors, 1);
        assert_eq!(name.unwrap().path(), Some(LEFT));
        assert_eq!(write(rights[0], b"Q"), Ok(1));
        close(rights[0]).unwrap();
        close(b).unwrap();
        exit(0);
    }
    close(b).unwrap();
    close(ready).unwrap();
    let (reader, writer) = pipe().unwrap();
    let mut iov = IoVec { iov_base: ptr::null_mut(), iov_len: 0 };
    let mut address = [0; 110];
    address[0] = AF_UNIX as u8;
    address[2..2 + RIGHT.len()].copy_from_slice(RIGHT);
    let mut control = [16, SOL_SOCKET, SCM_RIGHTS, writer];
    let message = MsgHdr {
        msg_name: address.as_mut_ptr().cast(), msg_namelen: (RIGHT.len() + 3) as u32,
        msg_iov: &mut iov, msg_iovlen: 1,
        msg_control: control.as_mut_ptr().cast(), msg_controllen: 16, msg_flags: 0,
    };
    assert_eq!(unsafe { ffi::sendmsg(a, &message, 0) }, 0);
    close(writer).unwrap();
    close(a).unwrap();
    fcntl(reader, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(read(reader, &mut [0]), Err(EAGAIN));
    fcntl(reader, F_SETFL, 0).unwrap();
    assert_eq!(write(release, b"x"), Ok(1));
    close(release).unwrap();
    for expected in [b'P', b'Q'] {
        let mut byte = [0];
        assert_eq!(read(reader, &mut byte), Ok(1));
        assert_eq!(byte, [expected]);
    }
    assert_eq!(read(reader, &mut [0]), Ok(0));
    close(reader).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    unlink_endpoints();
}

fn truncate_and_split() {
    let (a, b, _, right) = endpoints();
    let mut bytes = [0; DATAGRAM_MAX];
    let mut fd = [-1];
    assert_eq!(sendmsg_to(a, &[b"abcd"], &[1], 0, &right), Ok(4));
    let (result, name) = recvmsg_from(b, &mut [&mut bytes[..2]], &mut fd, 0).unwrap();
    assert_eq!(&bytes[..2], b"ab");
    assert_eq!(result.bytes, 2);
    assert_eq!(result.flags, MSG_TRUNC);
    assert_eq!(result.descriptors, 1);
    assert_eq!(name.unwrap().path(), Some(LEFT));
    close(fd[0]).unwrap();

    let payload = [b'd'; DATAGRAM_MAX];
    assert_eq!(sendmsg_to(a, &[&payload[..32], &payload[32..]], &[1; SCM_MAX_FD], 0, &right), Ok(DATAGRAM_MAX));
    let mut slots = [-1; SCM_MAX_FD];
    let (result, name) = recvmsg_from(b, &mut [&mut bytes], &mut slots, 0).unwrap();
    assert_eq!(result.bytes, DATAGRAM_MAX);
    assert_eq!(bytes, payload);
    assert_eq!(result.flags, MSG_CTRUNC);
    assert_eq!(name.unwrap().path(), Some(LEFT));
    assert!(result.descriptors != 0 && result.descriptors < SCM_MAX_FD);
    for &fd in &slots[..result.descriptors] {
        close(fd).unwrap();
    }
    assert!(slots[result.descriptors..].iter().all(|&fd| fd == -1));
    close(a).unwrap();
    close(b).unwrap();
    unlink_endpoints();
}

fn purge_and_cycles() {
    let (a, b, left, right) = endpoints();
    for consume in [true, false] {
        let (reader, writer) = pipe().unwrap();
        assert_eq!(sendmsg_to(a, &[b"x"], &[writer], 0, &right), Ok(1));
        close(writer).unwrap();
        connect(b, &left).unwrap();
        fcntl(reader, F_SETFL, O_NONBLOCK).unwrap();
        assert_eq!(read(reader, &mut [0]), Err(EAGAIN));
        if consume {
            assert_eq!(read(b, &mut [0]), Ok(1));
        }
        disconnect_datagram(b).unwrap();
        assert_eq!(read(reader, &mut [0]), Ok(0));
        close(reader).unwrap();
    }
    close(a).unwrap();
    close(b).unwrap();
    unlink_endpoints();

    for _ in 0..20 {
        let (a, b) = socketpair(AF_UNIX, SOCK_DGRAM, 0).unwrap();
        assert_eq!(sendmsg_with_rights(a, &[b""], &[a], 0), Ok(0));
        assert_eq!(sendmsg_with_rights(b, &[b""], &[b], 0), Ok(0));
        close(a).unwrap();
        close(b).unwrap();
    }
}
