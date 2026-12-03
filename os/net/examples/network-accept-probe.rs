//! Stock POSIX accept through the guest 9P TCP service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_uint, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, fcntl, write, EAGAIN, FD_CLOEXEC, F_GETFD, F_GETFL, F_SETFL, O_NONBLOCK,
        poll::{poll, PollFd, POLLIN},
        select::Timeval,
        socket::{accept4_ipv4, bind_ipv4, getsockname_ipv4, listen, setsockopt_timeval, socket,
            AF_INET, SOCK_CLOEXEC, SOCK_NONBLOCK, SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO},
        time::monotonic_micros,
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn accept4(fd: c_int, address: *mut c_void, length: *mut c_uint, flags: c_int) -> c_int;
        fn __dcpu_errno_location() -> *mut c_int;
    }

    static READ_ONLY: [u8; 16] = [31; 16];

    fn run() -> i32 {
        let listener = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        bind_ipv4(listener, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080)).unwrap();
        listen(listener, 2).unwrap();
        assert_eq!(accept4_ipv4(listener, 0), Err(EAGAIN));
        fcntl(listener, F_SETFL, 0).unwrap();
        setsockopt_timeval(listener, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: 0, tv_usec: 2000 }).unwrap();
        let start = monotonic_micros().unwrap();
        assert_eq!(accept4_ipv4(listener, 0), Err(EAGAIN));
        assert!(monotonic_micros().unwrap() >= start + 2000);
        setsockopt_timeval(listener, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: 0, tv_usec: 0 }).unwrap();
        write(1, b"POSIX accept ready\n").unwrap();

        // The rejected output grant must leave the first peer available.
        let mut length = 16;
        let result = unsafe { accept4(listener, READ_ONLY.as_ptr().cast_mut().cast(), &mut length, 0) };
        assert_eq!(result, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        assert_eq!(length, 16);
        let mut ready = [PollFd::new(listener, POLLIN)];
        assert_eq!(poll(&mut ready, 0), Ok(1));
        assert_eq!(ready[0].revents, POLLIN);
        write(1, b"POSIX staged accept ready\n").unwrap();

        let mut address = [0xffu8; 16];
        length = 8;
        let first = unsafe {
            accept4(listener, address.as_mut_ptr().cast(), &mut length, SOCK_NONBLOCK | SOCK_CLOEXEC)
        };
        assert!(first >= 0);
        assert_eq!(length, 16);
        assert_eq!(&address[..8], &[2, 0, 0x7d, 0, 10, 77, 0, 1]);
        assert_eq!(&address[8..], &[0xff; 8]);
        assert_ne!(fcntl(first, F_GETFD, 0).unwrap() & FD_CLOEXEC as i32, 0);
        assert_ne!(fcntl(first, F_GETFL, 0).unwrap() & O_NONBLOCK as i32, 0);

        let (second, peer) = accept4_ipv4(listener, 0).unwrap();
        assert_ne!(first, second);
        assert_eq!(peer, SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32001));
        close(listener).unwrap();
        for accepted in [first, second] {
            assert_eq!(getsockname_ipv4(accepted), Ok(SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 2), 8080)));
            close(accepted).unwrap();
        }
        write(1, b"POSIX accept over 9P complete\n").unwrap();
        0
    }
}
