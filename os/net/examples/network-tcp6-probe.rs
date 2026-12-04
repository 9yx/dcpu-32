//! Exercise the POSIX IPv6 TCP socket path through the guest 9P network service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6}, ptr};
    use dcpu32_user::{
        close, fcntl, read, write, EADDRINUSE, EAGAIN, EINPROGRESS, EINVAL, ENOPROTOOPT, F_SETFL,
        ffi::{accept4, setsockopt as c_setsockopt},
        poll::{poll, PollFd, POLLHUP, POLLIN, POLLOUT},
        socket::{accept4_ipv4, accept4_ipv6, bind_ipv4, bind_ipv6, connect_ipv6, getpeername_ipv6, getsockname_ipv6,
            getsockopt, listen, setsockopt, shutdown, socket, AF_INET, AF_INET6, IPPROTO_IPV6, IPPROTO_TCP,
            IPV6_V6ONLY, SHUT_WR, SOCK_DGRAM, SOCK_NONBLOCK, SOCK_STREAM, SOL_SOCKET, SO_ERROR, TCP_NODELAY},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn __dcpu_errno_location() -> *mut i32;
    }

    static READ_ONLY: [u8; 28] = [31; 28];

    fn echo(connection: i32) {
        let mut data = [0; 16];
        assert_eq!(read(connection, &mut data), Ok(7));
        assert_eq!(&data[..7], b"inbound");
        assert_eq!(read(connection, &mut data), Ok(0));
        assert_eq!(write(connection, b"echo"), Ok(4));
        shutdown(connection, SHUT_WR).unwrap();
        close(connection).unwrap();
    }

    fn echo_ipv4(connection: i32) {
        let mut byte = [0xff];
        assert_eq!(read(connection, &mut byte), Ok(1));
        assert_eq!(byte, [0]);
        assert_eq!(read(connection, &mut byte), Ok(1));
        assert_eq!(byte, [b'!']);
        assert_eq!(write(connection, b"v4"), Ok(2));
        close(connection).unwrap();
    }

    fn dual_stack_tcp() {
        let listener = socket(AF_INET6, SOCK_STREAM, IPPROTO_TCP).unwrap();
        assert_eq!(getsockopt(listener, IPPROTO_IPV6, IPV6_V6ONLY), Ok(1));
        setsockopt(listener, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        assert_eq!(getsockopt(listener, IPPROTO_IPV6, IPV6_V6ONLY), Ok(0));
        setsockopt(listener, IPPROTO_TCP, TCP_NODELAY, 1).unwrap();
        let wildcard = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8082, 0, 0);
        let ipv4 = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP).unwrap();
        let wildcard4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8082);
        bind_ipv4(ipv4, wildcard4).unwrap();
        assert_eq!(bind_ipv6(listener, wildcard), Err(EADDRINUSE));
        close(ipv4).unwrap();
        bind_ipv6(listener, wildcard).unwrap();
        let ipv4 = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP).unwrap();
        assert_eq!(bind_ipv4(ipv4, wildcard4), Err(EADDRINUSE));
        close(ipv4).unwrap();
        assert_eq!(setsockopt(listener, IPPROTO_IPV6, IPV6_V6ONLY, 1), Err(EINVAL));
        listen(listener, 2).unwrap();
        assert_eq!(getsockname_ipv6(listener), Ok(wildcard));
        write(1, b"POSIX dual TCP listen ready\n").unwrap();

        let mapped_host = Ipv4Addr::new(10, 77, 0, 1).to_ipv6_mapped();
        let mapped_guest = Ipv4Addr::new(10, 77, 0, 2).to_ipv6_mapped();
        for (host, address, scope) in [
            (mapped_host, mapped_guest, 0),
            ("fd77::1".parse().unwrap(), "fd77::2".parse().unwrap(), 0),
            ("fe80::1".parse().unwrap(), "fe80::2".parse().unwrap(), 1),
        ] {
            let (connection, peer) = accept4_ipv6(listener, 0).unwrap();
            assert_eq!(peer, SocketAddrV6::new(host, 32000, 0, scope));
            assert_eq!(getpeername_ipv6(connection), Ok(peer));
            assert_eq!(getsockname_ipv6(connection), Ok(SocketAddrV6::new(address, 8082, 0, scope)));
            assert_eq!(getsockopt(connection, IPPROTO_IPV6, IPV6_V6ONLY), Ok(0));
            assert_eq!(getsockopt(connection, IPPROTO_TCP, TCP_NODELAY), Ok(1));
            if host == mapped_host { echo_ipv4(connection); } else { echo(connection); }
        }
        close(listener).unwrap();

        let outbound = socket(AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        setsockopt(outbound, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        bind_ipv6(outbound, SocketAddrV6::new(Ipv4Addr::UNSPECIFIED.to_ipv6_mapped(), 49081, 0, 0)).unwrap();
        let peer = SocketAddrV6::new(mapped_host, 8081, 0, 0);
        assert_eq!(connect_ipv6(outbound, peer), Err(EINPROGRESS));
        write(1, b"POSIX dual TCP connect pending\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(outbound, POLLOUT)], -1), Ok(1));
        assert_eq!(getsockopt(outbound, SOL_SOCKET, SO_ERROR), Ok(0));
        assert_eq!(getpeername_ipv6(outbound), Ok(peer));
        assert_eq!(getsockname_ipv6(outbound), Ok(SocketAddrV6::new(mapped_guest, 49081, 0, 0)));
        fcntl(outbound, F_SETFL, 0).unwrap();
        assert_eq!(write(outbound, b"out4"), Ok(4));
        shutdown(outbound, SHUT_WR).unwrap();
        let mut events = [PollFd::new(outbound, POLLIN)];
        assert_eq!(poll(&mut events, -1), Ok(1));
        assert_eq!(events[0].revents, POLLIN | POLLHUP);
        let mut data = [0; 8];
        assert_eq!(read(outbound, &mut data), Ok(5));
        assert_eq!(&data[..5], b"reply");
        assert_eq!(read(outbound, &mut data), Ok(0));
        write(1, b"POSIX TCP closing before ACK\n").unwrap();
        close(outbound).unwrap();
    }

    fn run() -> i32 {
        let host: Ipv6Addr = "fd77::1".parse().unwrap();
        let address: Ipv6Addr = "fd77::2".parse().unwrap();
        let udp = socket(AF_INET6, SOCK_DGRAM, 0).unwrap();
        assert_eq!(getsockopt(udp, IPPROTO_TCP, TCP_NODELAY), Err(ENOPROTOOPT));
        assert_eq!(setsockopt(udp, IPPROTO_TCP, TCP_NODELAY, 1), Err(ENOPROTOOPT));
        close(udp).unwrap();
        let ipv4 = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        assert_eq!(getsockopt(ipv4, IPPROTO_TCP, TCP_NODELAY), Ok(0));
        assert_eq!(setsockopt(ipv4, IPPROTO_TCP, TCP_NODELAY, 1), Ok(()));
        assert_eq!(getsockopt(ipv4, IPPROTO_TCP, TCP_NODELAY), Ok(1));
        bind_ipv4(ipv4, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080)).unwrap();
        listen(ipv4, 1).unwrap();
        let listener = socket(AF_INET6, SOCK_STREAM, IPPROTO_TCP).unwrap();
        assert_eq!(getsockopt(listener, IPPROTO_TCP, TCP_NODELAY), Ok(0));
        assert_eq!(unsafe { c_setsockopt(listener, IPPROTO_TCP, TCP_NODELAY, ptr::from_ref(&1i32).cast(), 4) }, 0);
        let wildcard = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8080, 0, 0);
        bind_ipv6(listener, wildcard).unwrap();
        listen(listener, 1).unwrap();
        assert_eq!(getsockname_ipv6(listener), Ok(wildcard));
        assert_eq!(getsockopt(listener, IPPROTO_IPV6, IPV6_V6ONLY), Ok(1));
        write(1, b"POSIX TCP6 listen ready\n").unwrap();

        let mut length = 28;
        assert_eq!(unsafe { accept4(listener, READ_ONLY.as_ptr().cast_mut().cast(), &mut length, 0) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        assert_eq!(accept4_ipv4(ipv4, 0), Err(EAGAIN));
        let mut source = [0xff; 28];
        length = 24;
        let connection = unsafe { accept4(listener, source.as_mut_ptr().cast(), &mut length, 0) };
        assert!(connection >= 0);
        assert_eq!(length, 28);
        assert_eq!(&source[..8], &[10, 0, 0x7d, 0, 0, 0, 0, 0]);
        assert_eq!(&source[8..24], &host.octets());
        assert_eq!(&source[24..], &[0xff; 4]);
        assert_eq!(getpeername_ipv6(connection), Ok(SocketAddrV6::new(host, 32000, 0, 0)));
        assert_eq!(getsockopt(connection, IPPROTO_TCP, TCP_NODELAY), Ok(1));
        assert_eq!(getsockname_ipv6(connection), Ok(SocketAddrV6::new(address, 8080, 0, 0)));
        echo(connection);

        let link_local: Ipv6Addr = "fe80::2".parse().unwrap();
        let link_peer: Ipv6Addr = "fe80::1".parse().unwrap();
        let (connection, peer) = accept4_ipv6(listener, 0).unwrap();
        assert_eq!(peer, SocketAddrV6::new(link_peer, 32000, 0, 1));
        assert_eq!(getpeername_ipv6(connection), Ok(peer));
        assert_eq!(getsockname_ipv6(connection), Ok(SocketAddrV6::new(link_local, 8080, 0, 1)));
        assert_eq!(getsockopt(connection, IPPROTO_TCP, TCP_NODELAY), Ok(1));
        assert_eq!(getsockname_ipv6(listener), Ok(wildcard));
        assert_eq!(accept4_ipv4(ipv4, 0), Err(EAGAIN));
        echo(connection);

        assert_eq!(poll(&mut [PollFd::new(ipv4, POLLIN)], -1), Ok(1));
        let (connection, peer) = accept4_ipv4(ipv4, 0).unwrap();
        assert_eq!(peer, SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000));
        close(listener).unwrap();
        close(ipv4).unwrap();
        echo_ipv4(connection);

        let outbound = socket(AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        assert_eq!(getsockopt(outbound, IPPROTO_TCP, TCP_NODELAY), Ok(0));
        assert_eq!(setsockopt(outbound, IPPROTO_TCP, TCP_NODELAY, -1), Ok(()));
        bind_ipv6(outbound, SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 49080, 0, 0)).unwrap();
        let peer = SocketAddrV6::new(link_peer, 8081, 0, 1);
        assert_eq!(connect_ipv6(outbound, peer), Err(EINPROGRESS));
        write(1, b"POSIX TCP6 connect pending\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(outbound, POLLOUT)], -1), Ok(1));
        assert_eq!(getsockopt(outbound, SOL_SOCKET, SO_ERROR), Ok(0));
        assert_eq!(getsockname_ipv6(outbound), Ok(SocketAddrV6::new(link_local, 49080, 0, 1)));
        assert_eq!(getpeername_ipv6(outbound), Ok(peer));
        fcntl(outbound, F_SETFL, 0).unwrap();
        let mut data = [0; 16];
        assert_eq!(write(outbound, b"out"), Ok(3));
        assert_eq!(read(outbound, &mut data), Ok(1));
        assert_eq!(data[0], b'!');
        assert_eq!(write(outbound, b"bound"), Ok(5));
        let mut events = [PollFd::new(outbound, POLLIN)];
        assert_eq!(poll(&mut events, -1), Ok(1));
        events[0].events |= POLLOUT;
        assert_eq!(poll(&mut events, 0), Ok(1));
        assert_eq!(events[0].revents, POLLIN | POLLOUT);
        shutdown(outbound, SHUT_WR).unwrap();
        assert_eq!(poll(&mut events, 0), Ok(1));
        assert_eq!(events[0].revents, POLLIN | POLLHUP);
        assert_eq!(read(outbound, &mut data), Ok(5));
        assert_eq!(&data[..5], b"reply");
        assert_eq!(read(outbound, &mut data), Ok(0));
        write(1, b"POSIX TCP last ACK pending\n").unwrap();
        assert_eq!(setsockopt(outbound, IPPROTO_TCP, TCP_NODELAY, 0), Ok(()));
        assert_eq!(getsockopt(outbound, IPPROTO_TCP, TCP_NODELAY), Ok(0));
        close(outbound).unwrap();

        dual_stack_tcp();
        write(1, b"POSIX TCP6 over 9P complete\n").unwrap();
        0
    }
}
