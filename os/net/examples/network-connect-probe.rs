//! Exercise POSIX outbound TCP through the stock service and 9P.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_uint, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, dup, write, EALREADY, ECONNREFUSED, EINPROGRESS, EISCONN,
        socket::{connect_ipv4, getpeername_ipv4, getsockname_ipv4, getsockopt, socket,
            AF_INET, SOCK_NONBLOCK, SOCK_STREAM, SOL_SOCKET, SO_ERROR},
        stat::Timespec,
        time::nanosleep,
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn connect(fd: c_int, address: *const c_void, length: c_uint) -> c_int;
    }

    fn run() -> i32 {
        let local = Ipv4Addr::new(10, 77, 0, 2);
        let remote = Ipv4Addr::new(10, 77, 0, 1);
        let first = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        write(1, b"POSIX connect blocking ready\n").unwrap();
        let address = [2u8, 0, 0x1f, 0x90, 10, 77, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(unsafe { connect(first, address.as_ptr().cast(), address.len() as c_uint) }, 0);
        let peer = SocketAddrV4::new(remote, 8080);
        assert_eq!(getpeername_ipv4(first), Ok(peer));
        assert_eq!(getsockname_ipv4(first), Ok(SocketAddrV4::new(local, 49152)));
        assert_eq!(connect_ipv4(first, peer), Err(EISCONN));

        let second = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        let peer = SocketAddrV4::new(remote, 8081);
        assert_eq!(connect_ipv4(second, peer), Err(EINPROGRESS));
        assert_eq!(connect_ipv4(second, peer), Err(EALREADY));
        assert_eq!(getsockopt(second, SOL_SOCKET, SO_ERROR), Ok(0));
        let survivor = dup(second).unwrap();
        close(second).unwrap();
        write(1, b"POSIX connect refusal ready\n").unwrap();
        loop {
            let error = getsockopt(survivor, SOL_SOCKET, SO_ERROR).unwrap();
            if error == 0 {
                nanosleep(Timespec::new(0, 1_000_000), None).unwrap();
            } else {
                assert_eq!(error as u32, ECONNREFUSED);
                break;
            }
        }
        assert_eq!(getsockopt(survivor, SOL_SOCKET, SO_ERROR), Ok(0));
        assert_eq!(getsockname_ipv4(survivor), Ok(SocketAddrV4::new(local, 49153)));
        close(survivor).unwrap();
        close(first).unwrap();
        write(1, b"POSIX connect over 9P complete\n").unwrap();
        0
    }
}
