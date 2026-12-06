//! Exercise POSIX outbound TCP through the stock service and 9P.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_uint, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, dup, write, EADDRNOTAVAIL, EALREADY, ECONNREFUSED, ECONNRESET, EINPROGRESS, EISCONN, ENOTCONN, EPIPE,
        ffi::{recvfrom as c_recvfrom, sendto as c_sendto},
        socket::{bind_ipv4, connect_ipv4, getpeername_ipv4, getsockname_ipv4, getsockopt, listen, recv, send,
            sendmsg, setsockopt, shutdown, socket, socketpair, AF_INET, AF_UNIX, MSG_EOR, MSG_NOSIGNAL, MSG_PEEK,
            SHUT_RD, SHUT_RDWR, SOCK_NONBLOCK, SOCK_SEQPACKET, SOCK_STREAM, SOL_SOCKET, SO_ERROR, SO_REUSEADDR},
        poll::{poll, PollFd, POLLERR, POLLHUP, POLLIN, POLLOUT},
        select::{select, FdSet, Timeval},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn connect(fd: c_int, address: *const c_void, length: c_uint) -> c_int;
        fn __dcpu_errno_location() -> *mut c_int;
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
        let local = Ipv4Addr::new(10, 77, 0, 2);
        let remote = Ipv4Addr::new(10, 77, 0, 1);
        let listener = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        listen(listener, 1).unwrap();
        let listener_address = getsockname_ipv4(listener).unwrap();
        assert!(listener_address.ip().is_unspecified());
        assert!(listener_address.port() >= 49152);
        close(listener).unwrap();

        let first = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        let ignored_destination = [0xffu8; 16];
        let destination = ignored_destination.as_ptr().cast();
        assert_eq!(unsafe { c_sendto(first, b"".as_ptr().cast(), 0, MSG_NOSIGNAL, destination, 16) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, ENOTCONN as c_int);
        assert_eq!(send(first, b"", MSG_NOSIGNAL), Err(ENOTCONN));
        assert_eq!(sendmsg(first, &[b""], MSG_NOSIGNAL), Err(ENOTCONN));
        setsockopt(first, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        write(1, b"POSIX connect blocking ready\n").unwrap();
        let address = [2u8, 0, 0x1f, 0x90, 10, 77, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(unsafe { connect(first, address.as_ptr().cast(), address.len() as c_uint) }, 0);
        let peer = SocketAddrV4::new(remote, 8080);
        assert_eq!(getpeername_ipv4(first), Ok(peer));
        assert_eq!(send(first, b"", MSG_NOSIGNAL), Ok(0));
        assert_eq!(sendmsg(first, &[b""], MSG_NOSIGNAL), Ok(0));
        let first_local = getsockname_ipv4(first).unwrap();
        assert_eq!(*first_local.ip(), local);
        assert!(first_local.port() >= 49152);
        assert_eq!(connect_ipv4(first, peer), Err(EISCONN));
        let overlapping = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        setsockopt(overlapping, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(overlapping, first_local).unwrap();
        assert_eq!(connect_ipv4(overlapping, peer), Err(EADDRNOTAVAIL));
        assert_eq!(getpeername_ipv4(overlapping), Err(ENOTCONN));
        close(overlapping).unwrap();

        let alias = dup(first).unwrap();
        let mut bytes = [0; 7];
        let mut from = [0xffu8; 28];
        let mut from_len = from.len() as c_uint;
        write(1, b"POSIX shutdown receive ready\n").unwrap();
        assert_eq!(unsafe { c_recvfrom(alias, bytes.as_mut_ptr().cast(), bytes.len(), MSG_PEEK,
            from.as_mut_ptr().cast(), &mut from_len) }, 7);
        assert_eq!(from_len, 0);
        assert_eq!(from, [0xff; 28]);
        assert_eq!(&bytes, b"discard");
        from_len = from.len() as c_uint;
        assert_eq!(unsafe { c_recvfrom(alias, bytes.as_mut_ptr().cast(), 2, 0,
            from.as_mut_ptr().cast(), &mut from_len) }, 2);
        assert_eq!(&bytes[..2], b"di");
        assert_eq!(from_len, 0);
        assert_eq!(recv(alias, &mut bytes, MSG_PEEK), Ok(5));
        assert_eq!(&bytes[..5], b"scard");
        shutdown(first, SHUT_RD).unwrap();
        assert_eq!(recv(alias, &mut bytes, MSG_PEEK), Ok(0));
        assert_eq!(unsafe { c_sendto(alias, b"after RD".as_ptr().cast(), 8, MSG_NOSIGNAL, destination, 16) }, 8);
        close(alias).unwrap();

        let second = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        assert_eq!(shutdown(second, SHUT_RDWR), Err(ENOTCONN));
        let peer = SocketAddrV4::new(remote, 8081);
        assert_eq!(connect_ipv4(second, peer), Err(EINPROGRESS));
        assert_eq!(connect_ipv4(second, peer), Err(EALREADY));
        assert_eq!(getsockopt(second, SOL_SOCKET, SO_ERROR), Ok(0));
        let survivor = dup(second).unwrap();
        close(second).unwrap();
        write(1, b"POSIX connect refusal ready\n").unwrap();
        let mut ready = [PollFd::new(survivor, POLLOUT)];
        assert_eq!(poll(&mut ready, -1), Ok(1));
        assert_eq!(ready[0].revents, POLLERR | POLLHUP);
        let mut output = FdSet::new();
        let mut exceptions = FdSet::new();
        output.insert(survivor);
        exceptions.insert(survivor);
        let immediate = Some(Timeval { tv_sec: 0, tv_usec: 0 });
        assert_eq!(select(survivor + 1, None, Some(&mut output), Some(&mut exceptions), immediate), Ok(2));
        assert!(output.contains(survivor) && exceptions.contains(survivor));
        assert_eq!(getsockopt(survivor, SOL_SOCKET, SO_ERROR), Ok(ECONNREFUSED as i32));
        assert_eq!(getsockopt(survivor, SOL_SOCKET, SO_ERROR), Ok(0));
        assert_eq!(poll(&mut ready, 0), Ok(1));
        assert_eq!(ready[0].revents, POLLHUP);
        assert_eq!(select(survivor + 1, None, None, Some(&mut exceptions), immediate), Ok(0));
        assert!(!exceptions.contains(survivor));
        let second_local = getsockname_ipv4(survivor).unwrap();
        assert_eq!(*second_local.ip(), local);
        assert!(second_local.port() >= 49152);
        assert_ne!(second_local.port(), first_local.port());
        close(survivor).unwrap();
        shutdown(first, SHUT_RDWR).unwrap();
        assert_eq!(recv(first, &mut bytes, 0), Ok(0));
        assert_eq!(send(first, b"x", MSG_NOSIGNAL), Err(EPIPE));
        assert_eq!(send(first, b"", MSG_NOSIGNAL), Err(EPIPE));
        assert_eq!(sendmsg(first, &[b""], MSG_NOSIGNAL), Err(EPIPE));
        close(first).unwrap();
        let (sender, receiver) = socketpair(AF_UNIX, SOCK_SEQPACKET, 0).unwrap();
        assert_eq!(unsafe { c_sendto(sender, b"record".as_ptr().cast(), 6, MSG_EOR, destination, 16) }, 6);
        assert_eq!(recv(receiver, &mut bytes, 0), Ok(6));
        assert_eq!(&bytes[..6], b"record");
        close(sender).unwrap();
        close(receiver).unwrap();
        for (port, ready) in [
            (8082, b"POSIX reset read ready\n".as_slice()),
            (8083, b"POSIX reset option ready\n".as_slice()),
            (8084, b"POSIX reset send ready\n".as_slice()),
        ] {
            let fd = socket(AF_INET, SOCK_STREAM, 0).unwrap();
            connect_ipv4(fd, SocketAddrV4::new(remote, port)).unwrap();
            let alias = dup(fd).unwrap();
            write(1, ready).unwrap();
            if port == 8082 {
                let mut readable = [PollFd::new(alias, POLLIN)];
                assert_eq!(poll(&mut readable, -1), Ok(1));
                assert_eq!(readable[0].revents, POLLIN);
                write(1, b"POSIX reset data queued\n").unwrap();
            }
            let mut events = [PollFd::new(alias, 0)];
            assert_eq!(poll(&mut events, -1), Ok(1));
            assert_eq!(events[0].revents, POLLERR | POLLHUP);
            match port {
                8082 => {
                    assert_eq!(recv(fd, &mut bytes, 0), Ok(4));
                    assert_eq!(&bytes[..4], b"tail");
                    assert_eq!(recv(fd, &mut bytes, 0), Err(ECONNRESET));
                }
                8083 => assert_eq!(getsockopt(fd, SOL_SOCKET, SO_ERROR), Ok(ECONNRESET as i32)),
                _ => assert_eq!(send(fd, b"x", MSG_NOSIGNAL), Err(ECONNRESET)),
            }
            assert_eq!(getsockopt(alias, SOL_SOCKET, SO_ERROR), Ok(0));
            assert_eq!(poll(&mut events, 0), Ok(1));
            assert_eq!(events[0].revents, POLLHUP);
            assert_eq!(recv(alias, &mut bytes, 0), Ok(0));
            assert_eq!(send(alias, b"x", MSG_NOSIGNAL), Err(EPIPE));
            close(alias).unwrap();
            close(fd).unwrap();
        }
        write(1, b"POSIX connect over 9P complete\n").unwrap();
        0
    }
}
