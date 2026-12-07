#![no_std]
#![no_main]
use core::{
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};
use dcpu32_user::{
    close, dup, exit, fork, io_uring::*, open, pipe, vm, waitpid, write, ECANCELED, O_CREAT, O_RDWR,
};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    unsafe { run() };
    write(1, b"Linux io_uring ok\n").unwrap();
    exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Errout;
    impl Write for Errout {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            write(2, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Errout, "linux-uring: {info}");
    exit(127)
}
struct Mapped {
    ring: *mut u8,
    sqes: *mut Sqe,
    fd: i32,
    n: u32,
    cq_mask: u32,
    sq_array: usize,
}
impl Mapped {
    unsafe fn index(&self, off: usize) -> &AtomicU32 {
        unsafe { &*self.ring.add(off).cast() }
    }
    unsafe fn submit(&self, s: Sqe) {
        let t = unsafe { self.index(4) };
        let tail = t.load(Ordering::Relaxed);
        let i = tail & (self.n - 1);
        unsafe {
            self.sqes.add(i as usize).write_volatile(s);
            self.ring
                .add(self.sq_array + i as usize * 4)
                .cast::<u32>()
                .write_volatile(i)
        };
        t.store(tail.wrapping_add(1), Ordering::Release);
    }
    unsafe fn take(&self) -> Cqe {
        let h = unsafe { self.index(CQ_HEAD) };
        let head = h.load(Ordering::Relaxed);
        assert_ne!(head, unsafe { self.index(CQ_TAIL) }.load(Ordering::Acquire));
        let c = unsafe {
            self.ring
                .add(CQES + (head & self.cq_mask) as usize * 16)
                .cast::<Cqe>()
                .read_volatile()
        };
        h.store(head.wrapping_add(1), Ordering::Release);
        c
    }
    unsafe fn one(&self, s: Sqe) -> Cqe {
        unsafe {
            self.submit(s);
            assert_eq!(enter(self.fd, 1, 1, 1, None), Ok(1));
            self.take()
        }
    }
}
extern "C" {
    fn syscall(number: i32, ...) -> i32;
}
unsafe fn raw_syscalls() {
    let mut params = Params::default();
    let fd = unsafe { syscall(425, 2u32, &mut params as *mut Params) };
    assert!(fd >= 0);
    assert_eq!(params.sq_entries, 2);
    let mut caps = [0u8; 16 + 8 * 24];
    assert_eq!(
        unsafe { syscall(427, fd, 8u32, caps.as_mut_ptr(), 24u32) },
        0
    );
    assert_eq!(caps[16 + READ as usize * 8 + 2], 1);
    assert_eq!(
        unsafe { syscall(426, fd, 0u32, 0u32, 0u32, ptr::null::<u32>(), 0usize) },
        0
    );
    close(fd).unwrap();
}
unsafe fn negotiated_rings() {
    let mut params = Params {
        flags: SETUP_CQSIZE,
        cq_entries: 500,
        ..Params::default()
    };
    let fd = setup(100, &mut params).unwrap();
    assert_eq!((params.sq_entries, params.cq_entries), (128, 512));
    let sq_array = params.sq_off.array_or_flags as usize;
    let ring_len = (sq_array + params.sq_entries as usize * 4).max(
        params.cq_off.dropped_or_cqes as usize + params.cq_entries as usize * size_of::<Cqe>(),
    );
    let sqes_len = params.sq_entries as usize * size_of::<Sqe>();
    let map = |off, len| unsafe {
        vm::mmap(
            ptr::null_mut(),
            len,
            vm::PROT_READ | vm::PROT_WRITE,
            vm::MAP_SHARED,
            fd,
            off,
        )
        .unwrap()
    };
    let ring = map(SQ_RING as i64, ring_len);
    let sqes = map(SQES as i64, sqes_len);
    let m = Mapped {
        fd,
        ring,
        sqes: sqes.cast(),
        n: params.sq_entries,
        cq_mask: params.cq_entries - 1,
        sq_array,
    };
    unsafe {
        for i in 0..m.n {
            m.submit(Sqe {
                user_data: i as u64,
                ..Sqe::default()
            });
        }
        assert_eq!(enter(fd, m.n, m.n, 1, None), Ok(m.n));
        for i in 0..m.n {
            assert_eq!(m.take().user_data, i as u64);
        }
        vm::munmap(ring, ring_len).unwrap();
        vm::munmap(sqes, sqes_len).unwrap();
    }
    let mut more = [-1; 4];
    for other in &mut more {
        *other = setup(1, &mut Params::default()).unwrap();
    }
    for other in more {
        close(other).unwrap();
    }
    close(fd).unwrap();
}

unsafe fn run() {
    unsafe {
        raw_syscalls();
        negotiated_rings();
    }
    let mut params = Params::default();
    let fd = setup(3, &mut params).unwrap();
    assert_eq!((params.sq_entries, params.cq_entries), (4, 8));
    let map = |off| unsafe {
        vm::mmap(
            ptr::null_mut(),
            4096,
            vm::PROT_READ | vm::PROT_WRITE,
            vm::MAP_SHARED,
            fd,
            off,
        )
        .unwrap()
    };
    let ring = map(SQ_RING as i64);
    let sqes = map(SQES as i64).cast();
    let cq = map(CQ_RING as i64);
    let alias = dup(fd).unwrap();
    let m = Mapped {
        ring,
        sqes,
        fd: alias,
        n: 4,
        cq_mask: params.cq_entries - 1,
        sq_array: params.sq_off.array_or_flags as usize,
    };
    close(fd).unwrap();
    let mut caps = [0; 16 + 8 * 24];
    probe(alias, &mut caps, 24).unwrap();
    assert_eq!(caps[16 + WRITE as usize * 8 + 2], 1);
    unsafe {
        for i in 0..10 {
            let c = m.one(Sqe {
                user_data: i,
                ..Default::default()
            });
            assert_eq!((c.user_data, c.res), (i, 0));
        }
        assert_eq!(cq.add(CQ_HEAD).cast::<u32>().read_volatile(), 10);
        let pid = fork().unwrap();
        if pid == 0 {
            let c = m.one(Sqe {
                user_data: 77,
                ..Default::default()
            });
            exit(if c.user_data == 77 { 0 } else { 1 })
        }
        assert_eq!(waitpid(pid, 0), Ok((pid, 0)));
        assert_eq!(m.index(CQ_HEAD).load(Ordering::Acquire), 11);
        for _ in 0..2 {
            for id in 0..4 {
                m.submit(Sqe {
                    user_data: id,
                    ..Default::default()
                })
            }
            assert_eq!(enter(alias, 4, 0, 0, None), Ok(4));
        }
        m.submit(Sqe::default());
        assert_eq!(enter(alias, 1, 0, 0, None), Err(dcpu32_user::EBUSY));
        use dcpu32_user::poll::{poll, PollFd, POLLIN};
        let mut readiness = [PollFd {
            fd: alias,
            events: POLLIN,
            revents: 0,
        }];
        assert_eq!(poll(&mut readiness, 0), Ok(1));
        for _ in 0..2 {
            for id in 0..4 {
                assert_eq!(m.take().user_data, id)
            }
        }
        assert_eq!(poll(&mut readiness, 0), Ok(0));
        assert_eq!(enter(alias, 1, 1, 1, None), Ok(1));
        assert_eq!(m.take().res, 0);
        let file = open(b"/tmp/ring", O_RDWR | O_CREAT).unwrap();
        let data = *b"uring";
        let mut got = [0u8; 5];
        for (opcode, ptr) in [
            (WRITE, data.as_ptr() as usize),
            (READ, got.as_mut_ptr() as usize),
        ] {
            let c = m.one(Sqe {
                opcode,
                fd: file,
                off: 7,
                addr: ptr as u64,
                len: 5,
                ..Default::default()
            });
            assert_eq!(c.res, 5);
        }
        assert_eq!(got, data);
        let mut fixed = [-1; 24];
        fixed[23] = file;
        register_files(alias, &fixed).unwrap();
        close(file).unwrap();
        got.fill(0);
        assert_eq!(
            m.one(Sqe {
                opcode: READ,
                flags: 1,
                fd: 23,
                off: 7,
                addr: got.as_mut_ptr() as u64,
                len: 5,
                ..Default::default()
            })
            .res,
            5
        );
        assert_eq!(got, data);
        unregister_files(alias).unwrap();
        let (r, w) = pipe().unwrap();
        m.submit(Sqe {
            opcode: POLL_ADD,
            fd: r,
            op_flags: 1,
            user_data: 101,
            ..Default::default()
        });
        assert_eq!(enter(alias, 1, 0, 0, None), Ok(1));
        m.submit(Sqe {
            opcode: ASYNC_CANCEL,
            addr: 101,
            user_data: 102,
            ..Default::default()
        });
        assert_eq!(enter(alias, 1, 2, 1, None), Ok(1));
        let a = m.take();
        let b = m.take();
        assert_eq!(
            (a.user_data, a.res, b.user_data, b.res),
            (101, -(ECANCELED as i32), 102, 0)
        );
        m.submit(Sqe {
            opcode: POLL_ADD,
            fd: r,
            op_flags: 1,
            user_data: 103,
            ..Default::default()
        });
        assert_eq!(enter(alias, 1, 0, 0, None), Ok(1));
        write(w, b"x").unwrap();
        enter(alias, 0, 1, 1, None).unwrap();
        let event = m.take();
        assert_eq!(event.res & 1, 1);
        let mut byte = 0u8;
        assert_eq!(
            m.one(Sqe {
                opcode: READ,
                fd: r,
                off: u64::MAX,
                addr: (&mut byte as *mut u8) as u64,
                len: 1,
                ..Default::default()
            })
            .res,
            1
        );
        m.submit(Sqe {
            opcode: READ,
            fd: r,
            off: u64::MAX,
            addr: (&mut byte as *mut u8) as u64,
            len: 1,
            ..Default::default()
        });
        assert_eq!(enter(alias, 1, 0, 0, None), Ok(1));
        write(w, b"y").unwrap();
        enter(alias, 0, 1, 1, None).unwrap();
        assert_eq!((m.take().res, byte), (1, b'y'));
        assert!(
            m.one(Sqe {
                opcode: 255,
                ..Default::default()
            })
            .res < 0
        );
        let mut cancel_blocked = |opcode, fd| {
            m.submit(Sqe {
                opcode,
                fd,
                off: u64::MAX,
                addr: (&mut byte as *mut u8) as u64,
                len: 1,
                user_data: 201,
                ..Sqe::default()
            });
            assert_eq!(enter(alias, 1, 0, 0, None), Ok(1));
            dcpu32_user::time::nanosleep(dcpu32_user::time::Timespec::new(0, 10_000_000), None)
                .unwrap();
            m.submit(Sqe {
                opcode: ASYNC_CANCEL,
                addr: 201,
                user_data: 202,
                ..Sqe::default()
            });
            assert_eq!(enter(alias, 1, 1, 1, None), Ok(1));
            let a = m.take();
            if a.user_data == 202 {
                assert_eq!(a.res, 0);
            }
            assert_eq!(enter(alias, 0, 1, 1, None), Ok(0));
            let b = m.take();
            let (target, cancel) = if a.user_data == 201 { (a, b) } else { (b, a) };
            assert_eq!(
                (target.user_data, target.res, cancel.user_data, cancel.res),
                (201, -(ECANCELED as i32), 202, 0)
            );
        };
        cancel_blocked(READ, r);
        use dcpu32_user::{fcntl, EAGAIN, F_SETFL, O_NONBLOCK};
        fcntl(w, F_SETFL, O_NONBLOCK).unwrap();
        while write(w, &[0; 512]) == Ok(512) {}
        while write(w, b"z") == Ok(1) {}
        assert_eq!(write(w, b"z"), Err(EAGAIN));
        fcntl(w, F_SETFL, 0).unwrap();
        cancel_blocked(WRITE, w);
        close(r).unwrap();
        close(w).unwrap();
        close(alias).unwrap();
        vm::munmap(ring, 4096).unwrap();
        vm::munmap(sqes.cast(), 4096).unwrap();
        vm::munmap(cq, 4096).unwrap();
    }
}
