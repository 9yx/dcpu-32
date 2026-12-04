//! Transfer actual TCP bytes through ordinary guest POSIX descriptors.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_void}, net::{Ipv4Addr, SocketAddrV4}, sync::atomic::{AtomicBool, Ordering}};
    use dcpu32_user::{
        close, dup, read, write, EAGAIN, EINVAL, ENOTCONN, EPIPE,
        poll::{poll, PollFd, POLLHUP, POLLIN, POLLOUT},
        select::{select, FdSet, Timeval},
        signal::{sigaction, SigAction, SIGPIPE},
        socket::{accept4_ipv4, bind_ipv4, listen, recv, send, shutdown, socket,
            AF_INET, MSG_DONTWAIT, MSG_NOSIGNAL, MSG_PEEK, SHUT_WR, SOCK_STREAM},
        uio::{readv, writev},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        #[link_name = "read"]
        fn c_read(fd: c_int, buffer: *mut c_void, length: usize) -> isize;
        #[link_name = "shutdown"]
        fn c_shutdown(fd: c_int, how: c_int) -> c_int;
        fn __dcpu_errno_location() -> *mut c_int;
    }

    static READ_ONLY: [u8; 16] = [31; 16];
    static BROKEN_PIPE: AtomicBool = AtomicBool::new(false);

    extern "C" fn mark_pipe(_: c_int) {
        BROKEN_PIPE.store(true, Ordering::Relaxed);
    }

    fn run() -> i32 {
        let listener = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        bind_ipv4(listener, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080)).unwrap();
        listen(listener, 1).unwrap();
        assert_eq!(shutdown(listener, SHUT_WR), Err(ENOTCONN));
        assert_eq!(shutdown(listener, -1), Err(EINVAL));
        let mut ready = [PollFd::new(listener, POLLIN)];
        assert_eq!(poll(&mut ready, 2), Ok(0));
        write(1, b"POSIX stream listen ready\n").unwrap();
        assert_eq!(poll(&mut ready, -1), Ok(1));
        assert_eq!(ready[0].revents, POLLIN);
        let (stream, _) = accept4_ipv4(listener, 0).unwrap();
        close(listener).unwrap();
        let alias = dup(stream).unwrap();

        // The handshake probe sends one byte before the actual payload. A failed
        // write grant on one descriptor must leave that byte for the duplicate.
        assert_eq!(unsafe { c_read(stream, READ_ONLY.as_ptr().cast_mut().cast(), READ_ONLY.len()) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        ready[0] = PollFd::new(alias, POLLIN | POLLOUT);
        assert_eq!(poll(&mut ready, 0), Ok(1));
        assert_eq!(ready[0].revents, POLLIN | POLLOUT);
        let mut marker = [0xff; 16];
        assert_eq!(read(alias, &mut marker), Ok(1));
        assert_eq!(marker[0], 0);
        assert_eq!(recv(alias, &mut marker, MSG_DONTWAIT), Err(EAGAIN));
        let mut input = FdSet::new();
        input.insert(alias);
        let timeout = Timeval { tv_sec: 0, tv_usec: 2_000 };
        assert_eq!(select(alias + 1, Some(&mut input), None, None, Some(timeout)), Ok(0));
        assert!(!input.contains(alias));
        write(1, b"POSIX stream receive ready\n").unwrap();
        input.insert(alias);
        assert_eq!(select(alias + 1, Some(&mut input), None, None, None), Ok(1));
        assert!(input.contains(alias));

        let expected: [u8; 400] = core::array::from_fn(|index| (index % 251) as u8);
        let mut peek = [0xff; 400];
        assert_eq!(recv(alias, &mut peek, MSG_PEEK), Ok(expected.len()));
        assert_eq!(peek, expected);
        let mut aliases = [PollFd::new(stream, POLLIN), PollFd::new(alias, POLLIN)];
        assert_eq!(poll(&mut aliases, 0), Ok(2));
        assert!(aliases.iter().all(|fd| fd.revents == POLLIN));
        let mut first = [0xff; 128];
        let mut second = [0xff; 272];
        assert_eq!(readv(stream, &mut [&mut first, &mut second]), Ok(expected.len()));
        assert_eq!(&first, &expected[..128]);
        assert_eq!(&second, &expected[128..]);
        assert_eq!(writev(alias, &[&first, &second]), Ok(expected.len()));
        let mut short = [0; 5];
        assert_eq!(read(stream, &mut short), Ok(short.len()));
        assert_eq!(&short, b"short");
        assert_eq!(write(alias, &short), Ok(short.len()));
        let mut scalar = [0; 20];
        let count = recv(alias, &mut scalar, 0).unwrap();
        assert_eq!(&scalar[..count], b"scalar send and recv");
        assert_eq!(send(stream, &scalar[..count], MSG_NOSIGNAL), Ok(count));
        assert_eq!(read(stream, &mut marker), Ok(1));
        assert_eq!(marker[0], b'!');
        assert_eq!(unsafe { c_shutdown(stream, SHUT_WR) }, 0);
        sigaction(SIGPIPE, Some(SigAction::handler(mark_pipe, 0, 0))).unwrap();
        assert_eq!(send(alias, b"x", MSG_NOSIGNAL), Err(EPIPE));
        assert!(!BROKEN_PIPE.load(Ordering::Relaxed));
        assert_eq!(write(alias, b"x"), Err(EPIPE));
        assert!(BROKEN_PIPE.load(Ordering::Relaxed));
        assert_eq!(read(alias, &mut scalar), Ok(7));
        assert_eq!(&scalar[..7], b"reverse");
        close(stream).unwrap();
        ready[0] = PollFd::new(alias, POLLIN | POLLOUT);
        assert_eq!(poll(&mut ready, -1), Ok(1));
        assert_eq!(ready[0].revents, POLLIN | POLLHUP);
        assert_eq!(read(alias, &mut marker), Ok(0));
        close(alias).unwrap();
        write(1, b"POSIX stream over 9P complete\n").unwrap();
        0
    }
}
