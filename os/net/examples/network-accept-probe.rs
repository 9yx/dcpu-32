//! Stock POSIX accept through the guest 9P TCP service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_uint, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, fcntl, read, write, EADDRINUSE, EAGAIN, FD_CLOEXEC, F_GETFD, F_GETFL, F_SETFL, O_NONBLOCK,
        poll::{poll, PollFd, POLLIN},
        select::Timeval,
        socket::{accept4_ipv4, bind_ipv4, getsockname_ipv4, getsockopt, listen, setsockopt, setsockopt_timeval,
            shutdown, socket, AF_INET, SHUT_WR, SOCK_CLOEXEC, SOCK_NONBLOCK, SOCK_STREAM, SOL_SOCKET,
            SO_RCVTIMEO, SO_REUSEADDR},
        time::monotonic_micros,
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn accept4(fd: c_int, address: *mut c_void, length: *mut c_uint, flags: c_int) -> c_int;
        fn __dcpu_errno_location() -> *mut c_int;
    }

    static READ_ONLY: [u8; 16] = [31; 16];

    fn run() -> i32 {
        use dcpu32_user::{process::{set_scheduling, SchedParam, SCHED_OTHER, SCHED_SPORADIC}, time::Timespec};
        assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
            sched_priority: 9,
            sched_ss_low_priority: 2,
            sched_ss_repl_period: Timespec::new(0, 20_000_000),
            sched_ss_init_budget: Timespec::new(0, 2_000_000),
            sched_ss_max_repl: 4,
        }), Ok(SCHED_OTHER));
        let listener = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0).unwrap();
        let local = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080);
        assert_eq!(getsockopt(listener, SOL_SOCKET, SO_REUSEADDR), Ok(0));
        setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(listener, local).unwrap();
        let overlapping = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        setsockopt(overlapping, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(overlapping, local).unwrap();
        listen(listener, 2).unwrap();
        assert_eq!(listen(overlapping, 2), Err(EADDRINUSE));
        close(overlapping).unwrap();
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
            assert_eq!(getsockopt(accepted, SOL_SOCKET, SO_REUSEADDR), Ok(1));
        }

        let mut byte = [0xff];
        assert_eq!(read(second, &mut byte), Ok(1));
        assert_eq!(byte, [0]);
        write(1, b"POSIX reuse TCP closing\n").unwrap();
        assert_eq!(read(second, &mut byte), Ok(1));
        assert_eq!(byte, [b'!']);
        shutdown(second, SHUT_WR).unwrap();
        assert_eq!(read(second, &mut byte), Ok(0));
        close(second).unwrap();

        let replacement = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        assert_eq!(bind_ipv4(replacement, local), Err(EADDRINUSE));
        setsockopt(replacement, SOL_SOCKET, SO_REUSEADDR, 1).unwrap();
        bind_ipv4(replacement, local).unwrap();
        listen(replacement, 1).unwrap();
        write(1, b"POSIX reuse accept ready\n").unwrap();
        let (third, peer) = accept4_ipv4(replacement, 0).unwrap();
        assert_eq!(peer, SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), 32002));
        assert_eq!(read(first, &mut byte), Ok(1));
        assert_eq!(byte, [0]);
        assert_eq!(read(third, &mut byte), Ok(1));
        assert_eq!(byte, [0]);
        close(third).unwrap();
        close(first).unwrap();
        close(replacement).unwrap();
        write(1, b"POSIX accept over 9P complete\n").unwrap();
        0
    }
}
