//! Stock POSIX server entry points backed by the isolated 9P TCP service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_uint, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, dup, exit, fcntl, fork, waitpid, write, EADDRINUSE, EAFNOSUPPORT, EBADF, F_GETFL, O_NONBLOCK,
        socket::{bind_ipv4, getsockname_ipv4, listen, socket, AF_INET, IPPROTO_TCP, SOCK_NONBLOCK, SOCK_STREAM},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn bind(fd: c_int, address: *const c_void, length: c_uint) -> c_int;
        fn getsockname(fd: c_int, address: *mut c_void, length: *mut c_uint) -> c_int;
    }

    fn run() -> i32 {
        let local = SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 2), 8080);
        let fd = match socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, IPPROTO_TCP) {
            Ok(fd) => fd,
            Err(EAFNOSUPPORT) => {
                write(1, b"POSIX IPv4 unavailable\n").unwrap();
                return 0;
            }
            Err(_) => return 1,
        };
        let alias = dup(fd).unwrap();
        assert_ne!(fcntl(alias, F_GETFL, 0).unwrap() & O_NONBLOCK as i32, 0);
        assert_eq!(getsockname_ipv4(fd), Ok(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)));
        let c_address = [2u8, 0, 0x1f, 0x90, 10, 77, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(unsafe { bind(fd, c_address.as_ptr().cast(), 16) }, 0);
        let mut reply = [0xffu8; 16];
        let mut length = 8;
        assert_eq!(unsafe { getsockname(alias, reply.as_mut_ptr().cast(), &mut length) }, 0);
        assert_eq!(length, 16);
        assert_eq!(&reply[..8], &c_address[..8]);
        assert_eq!(&reply[8..], &[0xff; 8]);
        close(fd).unwrap();
        assert_eq!(getsockname_ipv4(fd), Err(EBADF));
        assert_eq!(getsockname_ipv4(alias), Ok(local));
        let child = fork().unwrap();
        if child == 0 {
            assert_eq!(getsockname_ipv4(alias), Ok(local));
            close(alias).unwrap();
            exit(0);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
        let other = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        assert_eq!(bind_ipv4(other, local), Err(EADDRINUSE));
        listen(alias, 2).unwrap();
        listen(alias, 1).unwrap();
        close(alias).unwrap();
        bind_ipv4(other, local).unwrap();
        close(other).unwrap();
        write(1, b"POSIX IPv4 bind and listen over 9P complete\n").unwrap();
        0
    }
}
