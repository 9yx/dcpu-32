//! Exercise ordinary POSIX IPv4 datagrams through the guest 9P network service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::c_void, net::{Ipv4Addr, SocketAddrV4}, ptr};
    use dcpu32_user::{
        close, dup, write, EAGAIN, EDESTADDRREQ, EMSGSIZE, ENOTCONN, EOPNOTSUPP,
        ffi::{connect as c_connect, recvfrom, recvmsg, sendmsg, sendto, MsgHdr},
        poll::{poll, PollFd, POLLIN, POLLOUT},
        select::Timeval,
        socket::{bind_ipv4, connect_ipv4, disconnect_datagram, getpeername_ipv4, getsockname_ipv4, getsockopt,
            listen, recvfrom_ipv4, recvmsg_from_ipv4, sendmsg as send_message,
            send, sendmsg_to_ipv4, sendto_ipv4, setsockopt_timeval, socket, AF_INET, IPV4_UDP_PAYLOAD_MAX,
            IPPROTO_UDP, MSG_DONTWAIT, MSG_PEEK, MSG_TRUNC, SOCK_DGRAM, SOL_SOCKET, SO_RCVTIMEO, SO_TYPE},
        time::monotonic_micros,
        uio::{readv, writev, IoVec},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn __dcpu_errno_location() -> *mut i32;
    }

    static READ_ONLY: [u8; 8] = [0xff; 8];

    fn connected_io(fd: i32, alias: i32, local: SocketAddrV4, first: SocketAddrV4) {
        let local_ip = Ipv4Addr::new(10, 77, 0, 2);
        let other_ip = Ipv4Addr::new(10, 77, 0, 1);
        let second = SocketAddrV4::new(other_ip, 32001);
        let ephemeral = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        connect_ipv4(ephemeral, first).unwrap();
        assert_eq!(getsockname_ipv4(ephemeral), Ok(SocketAddrV4::new(local_ip, 49152)));
        disconnect_datagram(ephemeral).unwrap();
        assert_eq!(getsockname_ipv4(ephemeral), Ok(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 49152)));
        close(ephemeral).unwrap();

        connect_ipv4(fd, first).unwrap();
        assert_eq!(getsockname_ipv4(alias), Ok(SocketAddrV4::new(local_ip, local.port())));
        assert_eq!(getpeername_ipv4(alias), Ok(first));
        assert_eq!(send(alias, b"send", 0), Ok(4));
        assert_eq!(write(alias, b"write"), Ok(5));
        assert_eq!(write(alias, b"long write path"), Ok(15));
        assert_eq!(writev(alias, &[b"vec", b"tor"]), Ok(6));
        assert_eq!(send_message(alias, &[b"mes", b"sage"], 0), Ok(7));
        assert_eq!(send(alias, b"", 0), Ok(0));
        assert_eq!(send(alias, &[0; IPV4_UDP_PAYLOAD_MAX + 1], 0), Err(EMSGSIZE));
        assert_eq!(sendto_ipv4(alias, b"explicit", 0, second), Ok(8));
        assert_eq!(getpeername_ipv4(alias), Ok(first));

        setsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: 0, tv_usec: 0 }).unwrap();
        let mut event = [PollFd::new(alias, POLLIN)];
        write(1, b"POSIX UDP filter ready\n").unwrap();
        assert_eq!(poll(&mut event, 100), Ok(0));
        write(1, b"POSIX UDP filter checked\n").unwrap();
        let mut bytes = [0; 8];
        assert_eq!(recvfrom_ipv4(alias, &mut bytes, MSG_PEEK), Ok((5, first)));
        assert_eq!(&bytes[..5], b"first");

        connect_ipv4(alias, second).unwrap();
        assert_eq!(getpeername_ipv4(fd), Ok(second));
        assert_eq!(poll(&mut event, 0), Ok(0));
        write(1, b"POSIX UDP reassociated\n").unwrap();
        assert_eq!(recvfrom_ipv4(fd, &mut bytes, MSG_PEEK), Ok((6, second)));
        assert_eq!(&bytes[..6], b"second");
        let unspecified = 0u16;
        assert_eq!(unsafe { c_connect(fd, ptr::from_ref(&unspecified).cast(), 2) }, 0);
        assert_eq!(getpeername_ipv4(alias), Err(ENOTCONN));
        assert_eq!(getsockname_ipv4(alias), Ok(local));
        assert_eq!(recvfrom_ipv4(alias, &mut bytes, 0), Ok((6, second)));
        assert_eq!(&bytes[..6], b"second");
        assert_eq!(send(alias, b"x", 0), Err(EDESTADDRREQ));
        write(1, b"POSIX UDP disconnected\n").unwrap();
        assert_eq!(recvfrom_ipv4(alias, &mut bytes, 0), Ok((5, first)));
        assert_eq!(&bytes[..5], b"again");
    }

    fn run() -> i32 {
        let socket = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let local = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080);
        let remote = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        bind_ipv4(socket, local).unwrap();
        assert_eq!(getsockname_ipv4(socket), Ok(local));
        assert_eq!(getsockopt(socket, SOL_SOCKET, SO_TYPE), Ok(SOCK_DGRAM));
        assert_eq!(listen(socket, 1), Err(EOPNOTSUPP));
        assert_eq!(send(socket, b"x", 0), Err(EDESTADDRREQ));
        assert_eq!(sendto_ipv4(socket, &[0; IPV4_UDP_PAYLOAD_MAX + 1], 0, remote), Err(EMSGSIZE));
        let alias = dup(socket).unwrap();
        let mut readiness = [PollFd::new(alias, POLLIN)];
        assert_eq!(poll(&mut readiness, 0), Ok(0));
        assert_eq!(recvfrom_ipv4(socket, &mut [0; 8], MSG_DONTWAIT), Err(EAGAIN));
        write(1, b"POSIX UDP receive ready\n").unwrap();
        assert_eq!(poll(&mut readiness, -1), Ok(1));
        assert_eq!(readv(socket, &mut [&mut []]), Ok(0));

        let mut source = [0xffu8; 16];
        let mut length = source.len() as u32;
        assert_eq!(unsafe {
            recvfrom(socket, READ_ONLY.as_ptr().cast_mut().cast(), READ_ONLY.len(), 0, source.as_mut_ptr().cast(), &mut length)
        }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        assert_eq!(poll(&mut readiness, 0), Ok(1));
        let mut start = [0xffu8; 3];
        let mut end = [0xffu8; 5];
        let (peek, peer) = recvmsg_from_ipv4(alias, &mut [&mut start, &mut end], MSG_PEEK | MSG_TRUNC).unwrap();
        assert_eq!(peer, remote);
        assert_eq!(peek.bytes, IPV4_UDP_PAYLOAD_MAX);
        assert_eq!(peek.flags, MSG_TRUNC);
        assert_eq!(start, [0, 1, 2]);
        assert_eq!(end, [3, 4, 5, 6, 7]);

        let mut payload = [0xffu8; 8];
        length = 8;
        assert_eq!(unsafe {
            recvfrom(alias, payload.as_mut_ptr().cast(), payload.len(), 0, source.as_mut_ptr().cast(), &mut length)
        }, 8);
        assert_eq!(payload, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(&source[..8], &[2, 0, 0x7d, 0, 10, 77, 0, 1]);
        assert_eq!(&source[8..], &[0xff; 8]);
        assert_eq!(length, 16);
        assert_eq!(recvfrom_ipv4(socket, &mut payload, MSG_DONTWAIT), Err(EAGAIN));
        assert_eq!(sendmsg_to_ipv4(socket, &[&payload[..3], &payload[3..]], 0, peer), Ok(8));

        let mut iov = IoVec { iov_base: payload.as_mut_ptr().cast(), iov_len: payload.len() };
        let mut header = MsgHdr {
            msg_name: source.as_mut_ptr().cast(), msg_namelen: source.len() as u32,
            msg_iov: &mut iov, msg_iovlen: 1, msg_control: ptr::null_mut(),
            msg_controllen: 0, msg_flags: -1,
        };
        assert_eq!(unsafe { recvmsg(alias, &mut header, 0) }, 0);
        assert_eq!(header.msg_flags, 0);
        assert_eq!(header.msg_namelen, 16);
        assert_eq!(&source[..8], &[2, 0, 0x7d, 0, 10, 77, 0, 1]);
        assert_eq!(unsafe { sendto(socket, ptr::null::<c_void>(), 0, 0, header.msg_name, header.msg_namelen) }, 0);

        let mut iov = IoVec { iov_base: b"C sendmsg".as_ptr().cast_mut().cast(), iov_len: 9 };
        header.msg_iov = &mut iov;
        assert_eq!(unsafe { sendmsg(socket, &header, 0) }, 9);
        let mut readiness = [PollFd::new(alias, POLLIN | POLLOUT)];
        assert_eq!(poll(&mut readiness, 0), Ok(1));
        assert_eq!(readiness[0].revents, POLLOUT);
        setsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: 0, tv_usec: 3_000 }).unwrap();
        let start = monotonic_micros().unwrap();
        assert_eq!(recvfrom_ipv4(alias, &mut payload, 0), Err(EAGAIN));
        assert!(monotonic_micros().unwrap() >= start + 3_000);
        connected_io(socket, alias, local, remote);
        close(alias).unwrap();
        close(socket).unwrap();
        write(1, b"POSIX UDP over 9P complete\n").unwrap();
        0
    }
}
