//! Exercise POSIX IPv4 and IPv6 datagrams through the guest 9P network service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::c_void, net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6}, ptr};
    use dcpu32_user::{
        close, dup, write, EACCES, EADDRINUSE, EAFNOSUPPORT, EAGAIN, EDESTADDRREQ, EINVAL, EMSGSIZE, ENODEV, ENOTCONN, EOPNOTSUPP, EPIPE,
        ffi::{bind as c_bind, connect as c_connect, recvfrom, recvmsg, sendmsg, sendto, setsockopt, MsgHdr},
        poll::{poll, PollFd, POLLHUP, POLLIN, POLLOUT},
        select::Timeval,
        socket::{bind_ipv4, connect_ipv4, connect_ipv6, disconnect_datagram, getpeername_ipv4,
            getpeername_ipv6, getsockname_ipv4, getsockname_ipv6, getsockopt,
            listen, recv, recvfrom_ipv4, recvmsg_from_ipv4, sendmsg as send_message, shutdown,
            recvfrom_ipv6, recvmsg_from_ipv6, send, sendmsg_to_ipv4, sendto_ipv4, sendto_ipv6,
            setsockopt as set_option, setsockopt_timeval, socket, AF_INET, AF_INET6, IPV4_UDP_PAYLOAD_MAX, IPV6_UDP_PAYLOAD_MAX,
            join_ipv4_group, leave_ipv4_group, join_ipv6_group, leave_ipv6_group,
            IPPROTO_IP, IPPROTO_IPV6, IPPROTO_UDP, IP_ADD_MEMBERSHIP, IP_DROP_MEMBERSHIP, IPV6_JOIN_GROUP, IPV6_V6ONLY,
            MSG_DONTWAIT, MSG_PEEK, MSG_TRUNC, SHUT_RD, SHUT_WR, SOCK_DGRAM, SOL_SOCKET,
            SO_BROADCAST, SO_RCVTIMEO, SO_REUSEADDR, SO_TYPE},
        time::monotonic_micros,
        uio::{readv, writev, IoVec},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn __dcpu_errno_location() -> *mut i32;
    }

    static READ_ONLY: [u8; 8] = [0xff; 8];

    fn shutdown_datagram() {
        let fd = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        assert_eq!(shutdown(fd, 3), Err(EINVAL));
        assert_eq!(shutdown(fd, SHUT_WR), Err(ENOTCONN));
        bind_ipv4(fd, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8087)).unwrap();
        let peer = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        connect_ipv4(fd, peer).unwrap();
        let alias = dup(fd).unwrap();
        shutdown(fd, SHUT_WR).unwrap();
        assert_eq!(send(alias, b"blocked", 0), Err(EPIPE));
        assert_eq!(sendto_ipv4(alias, b"blocked", 0, peer), Err(EPIPE));
        write(1, b"POSIX UDP shutdown ready\n").unwrap();
        let mut readable = [PollFd::new(alias, POLLIN)];
        assert_eq!(poll(&mut readable, -1), Ok(1));
        assert_eq!(readable[0].revents, POLLIN);
        let mut bytes = [0; 8];
        assert_eq!(recv(alias, &mut bytes, MSG_PEEK), Ok(6));
        assert_eq!(&bytes[..6], b"queued");
        shutdown(alias, SHUT_RD).unwrap();
        let mut both = [PollFd::new(fd, POLLIN | POLLOUT)];
        assert_eq!(poll(&mut both, 0), Ok(1));
        assert_eq!(both[0].revents, POLLIN | POLLHUP);
        assert_eq!(recvfrom_ipv4(fd, &mut bytes, 0), Ok((6, peer)));
        assert_eq!(&bytes[..6], b"queued");
        let mut address = [0xffu8; 16];
        let mut length = 16;
        assert_eq!(unsafe { recvfrom(alias, bytes.as_mut_ptr().cast(), bytes.len(), MSG_DONTWAIT,
            address.as_mut_ptr().cast(), &mut length) }, 0);
        assert_eq!(length, 0);
        assert_eq!(address, [0xff; 16]);
        let witness = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        bind_ipv4(witness, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8088)).unwrap();
        write(1, b"POSIX UDP shutdown closed\n").unwrap();
        assert_eq!(recv(witness, &mut bytes, 0), Ok(7));
        assert_eq!(&bytes[..7], b"witness");
        assert_eq!(recv(alias, &mut bytes, MSG_DONTWAIT), Ok(0));
        assert_eq!(recvfrom_ipv4(alias, &mut bytes, MSG_DONTWAIT), Err(ENOTCONN));
        assert_eq!(getpeername_ipv4(alias), Ok(peer));
        close(witness).unwrap();
        close(alias).unwrap();
        close(fd).unwrap();
    }

    fn connected_io(fd: i32, alias: i32, local: SocketAddrV4, first: SocketAddrV4) {
        let local_ip = Ipv4Addr::new(10, 77, 0, 2);
        let other_ip = Ipv4Addr::new(10, 77, 0, 1);
        let second = SocketAddrV4::new(other_ip, 32001);
        let ephemeral = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        connect_ipv4(ephemeral, first).unwrap();
        let assigned = getsockname_ipv4(ephemeral).unwrap();
        assert_eq!(*assigned.ip(), local_ip);
        assert!(assigned.port() >= 49152);
        let bound = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        bind_ipv4(bound, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let bound_address = getsockname_ipv4(bound).unwrap();
        assert!(bound_address.ip().is_unspecified());
        assert!(bound_address.port() >= 49152);
        assert_ne!(bound_address.port(), assigned.port());
        close(bound).unwrap();
        disconnect_datagram(ephemeral).unwrap();
        assert_eq!(getsockname_ipv4(ephemeral), Ok(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, assigned.port())));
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

    fn sockaddr6(address: SocketAddrV6) -> [u8; 28] {
        let mut bytes = [0; 28];
        bytes[..2].copy_from_slice(&(AF_INET6 as u16).to_le_bytes());
        bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
        bytes[8..24].copy_from_slice(&address.ip().octets());
        bytes
    }

    fn ipv6_io() {
        let ipv4 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        bind_ipv4(ipv4, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8081)).unwrap();
        let fd = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let local = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8081, 0, 0);
        let peer = SocketAddrV6::new("fd77::1".parse().unwrap(), 32000, 0, 0);
        let mapped = SocketAddrV6::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped(), 32000, 0, 0);
        let index = dcpu32_user::socket::network_interface().unwrap().unwrap().index();
        assert_eq!(connect_ipv6(fd, mapped), Err(EAFNOSUPPORT));
        assert_eq!(connect_ipv6(fd, SocketAddrV6::new(*peer.ip(), peer.port(), 0, index + 1)), Err(ENODEV));
        assert_eq!(connect_ipv6(fd, SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, peer.port(), 0, 0)), Err(EINVAL));
        assert_eq!(bind_ipv4(fd, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8081)), Err(EAFNOSUPPORT));
        let raw_local = sockaddr6(local);
        assert_eq!(unsafe { c_bind(fd, raw_local.as_ptr().cast(), 28) }, 0);
        let duplicate = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        assert_eq!(dcpu32_user::socket::bind_ipv6(duplicate, local), Err(EADDRINUSE));
        close(duplicate).unwrap();
        assert_eq!(getsockname_ipv6(fd), Ok(local));
        assert_eq!(getsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY), Ok(1));
        assert_eq!(unsafe { setsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY, ptr::from_ref(&1i32).cast(), 4) }, 0);
        assert_eq!(unsafe { setsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY, ptr::from_ref(&0i32).cast(), 4) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, EINVAL as i32);
        assert_eq!(sendto_ipv6(fd, &[0; IPV6_UDP_PAYLOAD_MAX + 1], 0, peer), Err(EMSGSIZE));

        write(1, b"POSIX UDP6 ready\n").unwrap();
        let mut event = [PollFd::new(fd, POLLIN)];
        assert_eq!(poll(&mut event, -1), Ok(1));
        let peer4 = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        let mut ipv4_data = [0; 8];
        assert_eq!(recvfrom_ipv4(ipv4, &mut ipv4_data, 0), Ok((7, peer4)));
        assert_eq!(&ipv4_data[..7], b"unicast");
        assert_eq!(recvfrom_ipv4(ipv4, &mut ipv4_data, 0), Ok((8, peer4)));
        assert_eq!(&ipv4_data, b"directed");
        assert_eq!(recvfrom_ipv4(ipv4, &mut ipv4_data, MSG_DONTWAIT), Err(EAGAIN));
        close(ipv4).unwrap();
        let mut data = [0xffu8; 8];
        let (peek, source) = recvmsg_from_ipv6(fd, &mut [&mut data], MSG_TRUNC | MSG_PEEK).unwrap();
        assert_eq!(source, peer);
        assert_eq!(peek.bytes, IPV6_UDP_PAYLOAD_MAX);
        assert_eq!(peek.flags, MSG_TRUNC);
        assert_eq!(data, [0, 1, 2, 3, 4, 5, 6, 7]);
        let mut raw_source = [0xffu8; 28];
        let mut length = 24;
        assert_eq!(unsafe { recvfrom(fd, data.as_mut_ptr().cast(), data.len(), 0, raw_source.as_mut_ptr().cast(), &mut length) }, 8);
        let mut raw_peer = sockaddr6(peer);
        assert_eq!(length, 28);
        assert_eq!(raw_source[..24], raw_peer[..24]);
        assert_eq!(raw_source[24..], [0xff; 4]);
        assert_eq!(unsafe { sendto(fd, data.as_ptr().cast(), data.len(), 0, raw_peer.as_ptr().cast(), 28) }, 8);
        let mut outgoing = IoVec { iov_base: b"C IPv6 sendmsg".as_ptr().cast_mut().cast(), iov_len: 14 };
        let mut message = MsgHdr {
            msg_name: raw_peer.as_mut_ptr().cast(), msg_namelen: 28, msg_iov: &mut outgoing, msg_iovlen: 1,
            msg_control: ptr::null_mut(), msg_controllen: 0, msg_flags: 0,
        };
        assert_eq!(unsafe { sendmsg(fd, &message, 0) }, 14);

        assert_eq!(unsafe { c_connect(fd, raw_peer.as_ptr().cast(), 28) }, 0);
        assert_eq!(getpeername_ipv6(fd), Ok(peer));
        let configured = SocketAddrV6::new("fd77::2".parse().unwrap(), local.port(), 0, 0);
        assert_eq!(getsockname_ipv6(fd), Ok(configured));
        assert_eq!(recvfrom_ipv6(fd, &mut data, MSG_PEEK), Ok((0, peer)));
        let mut incoming = IoVec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
        message.msg_name = raw_source.as_mut_ptr().cast();
        message.msg_iov = &mut incoming;
        assert_eq!(unsafe { recvmsg(fd, &mut message, 0) }, 0);
        assert_eq!(message.msg_namelen, 28);
        assert_eq!(raw_source, raw_peer);
        assert_eq!(send(fd, b"", 0), Ok(0));
        let unspecified = 0u16;
        assert_eq!(unsafe { c_connect(fd, ptr::from_ref(&unspecified).cast(), 2) }, 0);
        assert_eq!(getpeername_ipv6(fd), Err(ENOTCONN));
        assert_eq!(getsockname_ipv6(fd), Ok(local));
        connect_ipv6(fd, SocketAddrV6::new(*peer.ip(), peer.port(), 0, index)).unwrap();
        assert_eq!(getpeername_ipv6(fd), Ok(peer));
        disconnect_datagram(fd).unwrap();
        let link_local = SocketAddrV6::new("fe80::1".parse().unwrap(), 32000, 0, index);
        write(1, b"POSIX UDP6 scope ready\n").unwrap();
        assert_eq!(recvfrom_ipv6(fd, &mut data, 0), Ok((4, link_local)));
        assert_eq!(&data[..4], b"zone");
        close(fd).unwrap();
    }

    fn dual_stack_udp() {
        let dual = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let alias = dup(dual).unwrap();
        assert_eq!(getsockopt(dual, IPPROTO_IPV6, IPV6_V6ONLY), Ok(1));
        set_option(alias, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        assert_eq!(getsockopt(dual, IPPROTO_IPV6, IPV6_V6ONLY), Ok(0));
        close(alias).unwrap();

        let bind6 = dcpu32_user::socket::bind_ipv6;
        let local = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8081, 0, 0);
        let local4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8081);
        let ipv4 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        bind_ipv4(ipv4, local4).unwrap();
        assert_eq!(bind6(dual, local), Err(EADDRINUSE));
        close(ipv4).unwrap();
        bind6(dual, local).unwrap();
        assert_eq!(set_option(dual, IPPROTO_IPV6, IPV6_V6ONLY, 1), Err(EINVAL));
        let ipv4 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        assert_eq!(bind_ipv4(ipv4, local4), Err(EADDRINUSE));
        close(ipv4).unwrap();

        let host4 = SocketAddrV6::new(Ipv4Addr::new(10, 77, 0, 1).to_ipv6_mapped(), 32000, 0, 0);
        let host6 = SocketAddrV6::new("fd77::1".parse().unwrap(), 32000, 0, 0);
        write(1, b"POSIX dual UDP ready\n").unwrap();
        let mut bytes = [0; IPV4_UDP_PAYLOAD_MAX];
        let (peek, peer) = recvmsg_from_ipv6(dual, &mut [&mut bytes[..8]], MSG_PEEK | MSG_TRUNC).unwrap();
        assert_eq!(peer, host4);
        assert_eq!((peek.bytes, peek.flags), (bytes.len(), MSG_TRUNC));
        assert_eq!(recvfrom_ipv6(dual, &mut bytes, 0), Ok((bytes.len(), host4)));
        assert!(bytes.iter().enumerate().all(|(index, &byte)| byte == (index % 251) as u8));
        assert_eq!(sendto_ipv6(dual, &bytes, 0, host4), Ok(bytes.len()));
        assert_eq!(recvfrom_ipv6(dual, &mut bytes, 0), Ok((6, host6)));
        assert_eq!(&bytes[..6], b"native");
        assert_eq!(sendto_ipv6(dual, &bytes[..6], 0, host6), Ok(6));

        connect_ipv6(dual, host4).unwrap();
        assert_eq!(getpeername_ipv6(dual), Ok(host4));
        let mapped_local = Ipv4Addr::new(10, 77, 0, 2).to_ipv6_mapped();
        assert_eq!(getsockname_ipv6(dual), Ok(SocketAddrV6::new(mapped_local, 8081, 0, 0)));
        bytes.fill(b'Z');
        assert_eq!(send(dual, &bytes, 0), Ok(bytes.len()));
        assert_eq!(recvfrom_ipv6(dual, &mut bytes, 0), Ok((5, host4)));
        assert_eq!(&bytes[..5], b"reply");
        disconnect_datagram(dual).unwrap();
        assert_eq!(getsockname_ipv6(dual), Ok(local));
        close(dual).unwrap();

        let mapped = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        set_option(mapped, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        let mapped_any = SocketAddrV6::new(Ipv4Addr::UNSPECIFIED.to_ipv6_mapped(), 8081, 0, 0);
        bind6(mapped, mapped_any).unwrap();
        assert_eq!(getsockname_ipv6(mapped), Ok(mapped_any));
        assert_eq!(sendto_ipv6(mapped, b"bad family", 0, host6), Err(EAFNOSUPPORT));
        let native = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        bind6(native, local).unwrap();
        close(native).unwrap();
        close(mapped).unwrap();
    }

    fn broadcast_udp() {
        let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let directed = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 255), 32000);
        let limited = SocketAddrV4::new(Ipv4Addr::BROADCAST, 32000);
        assert_eq!(getsockopt(fd, SOL_SOCKET, SO_BROADCAST), Ok(0));
        assert_eq!(sendto_ipv4(fd, b"blocked", 0, directed), Err(EACCES));
        assert_eq!(connect_ipv4(fd, limited), Err(EACCES));
        assert_eq!(getsockname_ipv4(fd), Ok(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)));
        assert_eq!(getpeername_ipv4(fd), Err(ENOTCONN));
        bind_ipv4(fd, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8083)).unwrap();
        let alias = dup(fd).unwrap();
        let enabled = 1i32;
        assert_eq!(unsafe { setsockopt(alias, SOL_SOCKET, SO_BROADCAST, ptr::from_ref(&enabled).cast(), 4) }, 0);
        assert_eq!(getsockopt(fd, SOL_SOCKET, SO_BROADCAST), Ok(1));
        write(1, b"POSIX UDP broadcast ready\n").unwrap();
        assert_eq!(sendto_ipv4(fd, b"directed", 0, directed), Ok(8));
        connect_ipv4(fd, limited).unwrap();
        assert_eq!(send(fd, b"limited", 0), Ok(7));
        set_option(alias, SOL_SOCKET, SO_BROADCAST, 0).unwrap();
        assert_eq!(send(fd, b"blocked", 0), Err(EACCES));
        assert_eq!(getpeername_ipv4(fd), Ok(limited));
        close(alias).unwrap();
        close(fd).unwrap();

        let fd = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        set_option(fd, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        let mapped = SocketAddrV6::new(Ipv4Addr::BROADCAST.to_ipv6_mapped(), 32000, 0, 0);
        assert_eq!(getsockopt(fd, SOL_SOCKET, SO_BROADCAST), Ok(0));
        assert_eq!(sendto_ipv6(fd, b"blocked", 0, mapped), Err(EACCES));
        dcpu32_user::socket::bind_ipv6(fd, SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8083, 0, 0)).unwrap();
        set_option(fd, SOL_SOCKET, SO_BROADCAST, 1).unwrap();
        assert_eq!(sendto_ipv6(fd, b"mapped", 0, mapped), Ok(6));
        close(fd).unwrap();
    }

    fn reuse_udp() {
        let host = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        let exact = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        bind_ipv4(exact, SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 2), 8084)).unwrap();
        let latest = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let older = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let wildcard = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8084);
        assert_eq!(getsockopt(older, SOL_SOCKET, SO_REUSEADDR), Ok(0));
        set_option(older, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        assert_eq!(bind_ipv4(older, wildcard), Err(EADDRINUSE));
        set_option(exact, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(older, wildcard).unwrap();
        assert_eq!(bind_ipv4(latest, wildcard), Err(EADDRINUSE));
        set_option(latest, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(latest, wildcard).unwrap();
        let dual = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        set_option(dual, IPPROTO_IPV6, IPV6_V6ONLY, 0).unwrap();
        set_option(dual, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        dcpu32_user::socket::bind_ipv6(dual, SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8084, 0, 0)).unwrap();

        let mut bytes = [0; 9];
        write(1, b"POSIX UDP reuse exact\n").unwrap();
        assert_eq!(recvfrom_ipv4(exact, &mut bytes, 0), Ok((5, host)));
        assert_eq!(&bytes[..5], b"exact");
        assert_eq!(recvfrom_ipv4(latest, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        assert_eq!(recvfrom_ipv4(older, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        connect_ipv4(older, host).unwrap();
        write(1, b"POSIX UDP reuse connected\n").unwrap();
        assert_eq!(recvfrom_ipv4(older, &mut bytes, 0), Ok((9, host)));
        assert_eq!(&bytes, b"connected");
        assert_eq!(recvfrom_ipv4(exact, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        disconnect_datagram(older).unwrap();

        write(1, b"POSIX UDP reuse broadcast\n").unwrap();
        for fd in [older, latest] {
            assert_eq!(recvfrom_ipv4(fd, &mut bytes, 0), Ok((9, host)));
            assert_eq!(&bytes, b"broadcast");
        }
        let mapped = SocketAddrV6::new(host.ip().to_ipv6_mapped(), host.port(), 0, 0);
        assert_eq!(recvfrom_ipv6(dual, &mut bytes, 0), Ok((9, mapped)));
        assert_eq!(&bytes, b"broadcast");
        assert_eq!(recvfrom_ipv4(exact, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        close(exact).unwrap();

        write(1, b"POSIX UDP reuse latest\n").unwrap();
        assert_eq!(recvfrom_ipv4(latest, &mut bytes, 0), Ok((6, host)));
        assert_eq!(&bytes[..6], b"latest");
        assert_eq!(recvfrom_ipv4(older, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        assert_eq!(recvfrom_ipv6(dual, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        for fd in [latest, older, dual] {
            close(fd).unwrap();
        }
    }

    fn multicast_ipv4() {
        let group = Ipv4Addr::new(239, 77, 0, 3);
        let interface = Ipv4Addr::new(10, 77, 0, 2);
        let default = Ipv4Addr::UNSPECIFIED;
        let port = 8086;
        let first = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        let second = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        for (fd, address) in [(first, default), (second, group)] {
            set_option(fd, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
            bind_ipv4(fd, SocketAddrV4::new(address, port)).unwrap();
        }
        assert_eq!(join_ipv4_group(first, group, Ipv4Addr::LOCALHOST), Err(ENODEV));
        assert_eq!(join_ipv4_group(first, interface, default), Err(EINVAL));
        let alias = dup(first).unwrap();
        let request = [group.octets(), interface.octets()];
        assert_eq!(unsafe { setsockopt(alias, IPPROTO_IP, IP_ADD_MEMBERSHIP, request.as_ptr().cast(), 7) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, EINVAL as i32);
        assert_eq!(unsafe { setsockopt(alias, IPPROTO_IP, IP_ADD_MEMBERSHIP, request.as_ptr().cast(), 8) }, 0);
        assert_eq!(join_ipv4_group(first, group, default), Err(EADDRINUSE));
        assert_eq!(getsockopt(first, IPPROTO_IP, IP_ADD_MEMBERSHIP), Err(EOPNOTSUPP));
        let peer = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        let mut bytes = [0; 8];
        write(1, b"POSIX multicast4 first\n").unwrap();
        assert_eq!(recvfrom_ipv4(first, &mut bytes, 0), Ok((5, peer)));
        assert_eq!(&bytes[..5], b"first");
        assert_eq!(recvfrom_ipv4(second, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));

        join_ipv4_group(second, group, default).unwrap();
        assert_eq!(unsafe { setsockopt(alias, IPPROTO_IP, IP_DROP_MEMBERSHIP, request.as_ptr().cast(), 8) }, 0);
        assert_eq!(leave_ipv4_group(first, group, interface), Err(dcpu32_user::EADDRNOTAVAIL));
        close(alias).unwrap();
        write(1, b"POSIX multicast4 second\n").unwrap();
        assert_eq!(recvfrom_ipv4(second, &mut bytes, 0), Ok((6, peer)));
        assert_eq!(&bytes[..6], b"second");
        assert_eq!(sendto_ipv4(second, b"reply", 0, peer), Ok(5));
        assert_eq!(recvfrom_ipv4(first, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));

        close(second).unwrap();
        write(1, b"POSIX multicast4 closed\n").unwrap();
        let (count, _) = recvfrom_ipv4(first, &mut bytes, 0).unwrap();
        assert_eq!(&bytes[..count], b"unicast");
        close(first).unwrap();
    }

    fn multicast_udp() {
        let group: Ipv6Addr = "ff02::1234".parse().unwrap();
        let index = dcpu32_user::socket::network_interface().unwrap().unwrap().index();
        let wildcard = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 8085, 0, 0);
        let first = socket(AF_INET6, SOCK_DGRAM, 0).unwrap();
        let second = socket(AF_INET6, SOCK_DGRAM, 0).unwrap();
        let observer = socket(AF_INET6, SOCK_DGRAM, 0).unwrap();
        for (fd, address) in [(first, wildcard), (second, SocketAddrV6::new(group, 8085, 0, index)), (observer, wildcard)] {
            set_option(fd, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
            dcpu32_user::socket::bind_ipv6(fd, address).unwrap();
        }
        assert_eq!(join_ipv6_group(first, group, index + 1), Err(ENODEV));
        assert_eq!(join_ipv6_group(first, Ipv6Addr::LOCALHOST, index), Err(EINVAL));
        let alias = dup(first).unwrap();
        let mut membership = [0; 20];
        membership[..16].copy_from_slice(&group.octets());
        membership[16..].copy_from_slice(&index.to_le_bytes());
        assert_eq!(unsafe { setsockopt(alias, IPPROTO_IPV6, IPV6_JOIN_GROUP, membership.as_ptr().cast(), 19) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, EINVAL as i32);
        assert_eq!(unsafe { setsockopt(alias, IPPROTO_IPV6, IPV6_JOIN_GROUP, membership.as_ptr().cast(), 20) }, 0);
        assert_eq!(join_ipv6_group(first, group, 0), Err(EADDRINUSE));
        assert_eq!(getsockopt(first, IPPROTO_IPV6, IPV6_JOIN_GROUP), Err(EOPNOTSUPP));
        join_ipv6_group(second, group, 0).unwrap();
        let peer = SocketAddrV6::new("fe80::1".parse().unwrap(), 32000, 0, index);
        let mut bytes = [0; 8];
        write(1, b"POSIX multicast both\n").unwrap();
        for fd in [first, second] {
            assert_eq!(recvfrom_ipv6(fd, &mut bytes, 0), Ok((4, peer)));
            assert_eq!(&bytes[..4], b"both");
        }
        assert_eq!(sendto_ipv6(second, b"reply", 0, peer), Ok(5));
        assert_eq!(recvfrom_ipv6(observer, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));

        leave_ipv6_group(alias, group, 0).unwrap();
        assert_eq!(leave_ipv6_group(first, group, index), Err(dcpu32_user::EADDRNOTAVAIL));
        close(alias).unwrap();
        write(1, b"POSIX multicast second\n").unwrap();
        assert_eq!(recvfrom_ipv6(second, &mut bytes, 0), Ok((6, peer)));
        assert_eq!(&bytes[..6], b"second");
        for fd in [first, observer] {
            assert_eq!(recvfrom_ipv6(fd, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        }

        close(second).unwrap();
        write(1, b"POSIX multicast closed\n").unwrap();
        let (count, _) = recvfrom_ipv6(observer, &mut bytes, 0).unwrap();
        assert_eq!(&bytes[..count], b"unicast");
        assert_eq!(recvfrom_ipv6(first, &mut bytes, MSG_DONTWAIT), Err(EAGAIN));
        close(observer).unwrap();
        close(first).unwrap();
    }

    fn run() -> i32 {
        use dcpu32_user::{process::{set_scheduling, SchedParam, SCHED_OTHER, SCHED_SPORADIC}, time::Timespec};
        assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
            sched_priority: 9,
            sched_ss_low_priority: 2,
            sched_ss_repl_period: Timespec::new(0, 20_000_000),
            sched_ss_init_budget: Timespec::new(0, 2_000_000),
            sched_ss_max_repl: 4,
        }), Ok(SCHED_OTHER));
        let socket = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP).unwrap();
        let local = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080);
        let remote = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32000);
        bind_ipv4(socket, local).unwrap();
        assert_eq!(getsockname_ipv4(socket), Ok(local));
        assert_eq!(getsockopt(socket, SOL_SOCKET, SO_TYPE), Ok(SOCK_DGRAM));
        assert_eq!(listen(socket, 1), Err(EOPNOTSUPP));
        assert_eq!(send(socket, b"x", 0), Err(EDESTADDRREQ));
        assert_eq!(sendto_ipv4(socket, &[0; IPV4_UDP_PAYLOAD_MAX + 1], 0, remote), Err(EMSGSIZE));
        for byte in b"1234" {
            assert_eq!(sendto_ipv4(socket, &[*byte], MSG_DONTWAIT, remote), Ok(1));
        }
        assert_eq!(sendto_ipv4(socket, b"5", MSG_DONTWAIT, remote), Err(EAGAIN));
        let timeout = dcpu32_user::socket::SO_SNDTIMEO;
        setsockopt_timeval(socket, SOL_SOCKET, timeout, Timeval { tv_sec: 0, tv_usec: 3_000 }).unwrap();
        let start = monotonic_micros().unwrap();
        assert_eq!(sendto_ipv4(socket, b"5", 0, remote), Err(EAGAIN));
        assert!(monotonic_micros().unwrap() >= start + 3_000);
        setsockopt_timeval(socket, SOL_SOCKET, timeout, Timeval { tv_sec: 0, tv_usec: 0 }).unwrap();
        write(1, b"POSIX UDP send queue full\n").unwrap();
        assert_eq!(sendto_ipv4(socket, b"5", 0, remote), Ok(1));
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
        ipv6_io();
        dual_stack_udp();
        broadcast_udp();
        reuse_udp();
        multicast_udp();
        multicast_ipv4();
        shutdown_datagram();
        write(1, b"POSIX UDP over 9P complete\n").unwrap();
        0
    }
}
