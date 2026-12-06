//! Transfer actual TCP bytes through ordinary guest POSIX descriptors.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_void}, net::{Ipv4Addr, SocketAddrV4}, sync::atomic::{AtomicBool, Ordering}};
    use dcpu32_user::{
        close, dup, pipe, read, write, EAGAIN, EINVAL, ENOTCONN, EOPNOTSUPP, EPIPE,
        ffi::{recvmsg as c_recvmsg, sendmsg as c_sendmsg, MsgHdr},
        linux_file::{splice, SPLICE_F_NONBLOCK},
        poll::{poll, PollFd, POLLHUP, POLLIN, POLLOUT},
        select::{select, FdSet, Timeval},
        signal::{sigaction, SigAction, SIGPIPE},
        socket::{accept4_ipv4, bind_ipv4, listen, recv, recvmsg, send, sendmsg_with_rights,
            setsockopt_timeval, shutdown, socket, AF_INET, MSG_DONTWAIT, MSG_NOSIGNAL,
            MSG_PEEK, MSG_WAITALL, SHUT_WR, SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO},
        time::monotonic_micros,
        uio::{readv, writev, IoVec},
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

    fn message_io(stream: i32, alias: i32) {
        let mut first = [0u8; 800];
        let mut second = [0u8; 500];
        let mut control = [0xa5u8; 16];
        let mut spans = [
            IoVec { iov_base: first.as_mut_ptr().cast(), iov_len: 8 },
            IoVec { iov_base: READ_ONLY.as_ptr().cast_mut().cast(), iov_len: READ_ONLY.len() },
        ];
        let name = 1usize as *mut c_void;
        let mut msg = MsgHdr {
            msg_name: name, msg_namelen: 99, msg_iov: spans.as_mut_ptr(), msg_iovlen: spans.len() as i32,
            msg_control: control.as_mut_ptr().cast(), msg_controllen: control.len() as u32, msg_flags: -1,
        };
        write(1, b"POSIX vector first ready\n").unwrap();
        // Keep the first destination smaller than the available TCP data so the
        // second span fails in the same vector copy.
        assert_eq!(unsafe { c_recvmsg(stream, &mut msg, 0) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        assert_eq!(&first[..8], &[0; 8]);
        spans = [
            IoVec { iov_base: first.as_mut_ptr().cast(), iov_len: 8 },
            IoVec { iov_base: second.as_mut_ptr().cast(), iov_len: 8 },
        ];
        msg.msg_iov = spans.as_mut_ptr();
        assert_eq!(unsafe { c_recvmsg(alias, &mut msg, MSG_PEEK) }, 16);
        assert_eq!(&first[..8], &[0x37; 8]);
        assert_eq!(&second[..8], &[0x37; 8]);
        assert_eq!((msg.msg_name, msg.msg_namelen, msg.msg_controllen, msg.msg_flags), (name, 99, 0, 0));
        assert_eq!(control, [0xa5; 16]);

        spans = [
            IoVec { iov_base: first.as_mut_ptr().cast(), iov_len: first.len() },
            IoVec { iov_base: second.as_mut_ptr().cast(), iov_len: second.len() },
        ];
        msg.msg_iov = spans.as_mut_ptr();
        msg.msg_controllen = control.len() as u32;
        write(1, b"POSIX vector waitall ready\n").unwrap();
        assert_eq!(unsafe { c_recvmsg(stream, &mut msg, MSG_WAITALL) }, 1300);
        assert_eq!(&first[..700], &[0x37; 700]);
        assert_eq!(&first[700..], &[0xa6; 100]);
        assert_eq!(second, [0xa6; 500]);
        assert_eq!((msg.msg_controllen, msg.msg_flags), (0, 0));
        assert_eq!(recvmsg(alias, &mut [&mut [0; 8]], MSG_DONTWAIT), Err(EAGAIN));
        assert_eq!(sendmsg_with_rights(stream, &[b"x"], &[alias], MSG_NOSIGNAL), Err(EOPNOTSUPP));
        spans = [
            IoVec { iov_base: first.as_ptr().cast_mut().cast(), iov_len: first.len() },
            IoVec { iov_base: second.as_ptr().cast_mut().cast(), iov_len: second.len() },
        ];
        msg.msg_iov = spans.as_mut_ptr();
        assert_eq!(unsafe { c_sendmsg(alias, &msg, MSG_NOSIGNAL) }, 1024);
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
        message_io(stream, alias);
        let (reader, writer) = pipe().unwrap();
        assert_eq!(splice(stream, None, writer, None, 1, SPLICE_F_NONBLOCK), Err(EAGAIN));
        write(1, b"POSIX TCP splice ready\n").unwrap();
        assert_eq!(splice(stream, None, writer, None, 1, 0), Ok(1));
        assert_eq!(read(reader, &mut marker[..1]), Ok(1));
        assert_eq!(marker[0], b'!');
        close(reader).unwrap();
        close(writer).unwrap();
        assert_eq!(unsafe { c_shutdown(stream, SHUT_WR) }, 0);
        sigaction(SIGPIPE, Some(SigAction::handler(mark_pipe, 0, 0))).unwrap();
        assert_eq!(send(alias, b"x", MSG_NOSIGNAL), Err(EPIPE));
        assert!(!BROKEN_PIPE.load(Ordering::Relaxed));
        assert_eq!(write(alias, b"x"), Err(EPIPE));
        assert!(BROKEN_PIPE.load(Ordering::Relaxed));
        ready[0] = PollFd::new(alias, POLLIN);
        assert_eq!(poll(&mut ready, -1), Ok(1));
        setsockopt_timeval(alias, SOL_SOCKET, SO_RCVTIMEO, Timeval { tv_sec: 0, tv_usec: 6_000 }).unwrap();
        let start = monotonic_micros().unwrap();
        assert_eq!(recvmsg(alias, &mut [&mut scalar[..3], &mut marker], MSG_WAITALL), Ok(7));
        assert!(monotonic_micros().unwrap() >= start + 6_000);
        assert_eq!(&scalar[..3], b"rev");
        assert_eq!(&marker[..4], b"erse");
        write(1, b"POSIX vector timeout complete\n").unwrap();
        close(stream).unwrap();
        // Wait for the peer FIN even if the locally shut down writer is ready to return EPIPE.
        ready[0] = PollFd::new(alias, POLLIN);
        assert_eq!(poll(&mut ready, -1), Ok(1));
        ready[0] = PollFd::new(alias, POLLIN | POLLOUT);
        assert_eq!(poll(&mut ready, 0), Ok(1));
        assert_eq!(ready[0].revents, POLLIN | POLLHUP);
        assert_eq!(read(alias, &mut marker), Ok(0));
        close(alias).unwrap();
        write(1, b"POSIX stream over 9P complete\n").unwrap();
        0
    }
}
