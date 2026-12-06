#![no_std]
#![no_main]

use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    close, dup, dup2, exit, ffi, fork, getpid, lseek, open, open_mode, pipe, read, rename, unlink, waitpid, write,
    lock::{
        fcntl_lock, lockf, Flock, F_GETLK, F_OFD_GETLK, F_OFD_SETLK, F_RDLCK,
        F_SETLK, F_SETLKW, F_TEST, F_TLOCK, F_ULOCK, F_UNLCK, F_WRLCK,
    },
    process::{set_scheduling, SchedParam, SCHED_OTHER, SCHED_SPORADIC},
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    time::{nanosleep, Timespec},
    EAGAIN, EBADF, EDEADLK, EINTR, O_CREAT, O_RDONLY, O_RDWR, SEEK_CUR, SEEK_END, SEEK_SET,
};

#[unsafe(no_mangle)]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    let args = unsafe { block.as_ref().and_then(|block| Args::from_start(block)) };
    let root = args.as_ref().and_then(|args| args.get(1)) == Some(b"root");
    let (original, name) = if root {
        (b"/records".as_slice(), b"/renamed-records".as_slice())
    } else {
        (b"/tmp/records".as_slice(), b"/tmp/renamed-records".as_slice())
    };
    run(original, name);
    exit(0)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes()).map(|_| ()).map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

fn region(kind: i16, start: i64, len: i64) -> Flock {
    Flock { l_type: kind, l_whence: SEEK_SET as i16, l_start: start, l_len: len, l_pid: 0 }
}

fn apply(fd: i32, command: u32, kind: i16, start: i64, len: i64) -> Result<(), u32> {
    fcntl_lock(fd, command, &mut region(kind, start, len))
}

fn query(fd: i32, command: u32, start: i64) -> Flock {
    let mut query = region(F_WRLCK, start, 1);
    fcntl_lock(fd, command, &mut query).unwrap();
    query
}

fn child_test(test: impl FnOnce()) {
    let child = fork().unwrap();
    if child == 0 {
        test();
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn wait_byte(reader: i32) {
    assert_eq!(read(reader, &mut [0]), Ok(1));
}

fn run(original: &[u8], name: &[u8]) {
    let fd = open_mode(original, O_CREAT | O_RDWR, 0o600).unwrap();
    assert_eq!(write(fd, &[42; 32]), Ok(32));
    let mut lock = region(F_WRLCK, 0, 20);
    assert_eq!(unsafe { ffi::fcntl(fd, F_SETLK as i32, &mut lock as *mut Flock) }, 0);
    apply(fd, F_SETLK, F_UNLCK, 4, 3).unwrap();
    rename(original, name).unwrap();

    let pid = getpid().unwrap() as i32;
    child_test(|| {
        let other = open(name, O_RDWR).unwrap();
        let right = query(other, F_GETLK, 8);
        assert_eq!((right.l_pid, right.l_start, right.l_len), (pid, 7, 13));
        assert_eq!(query(other, F_GETLK, 4).l_type, F_UNLCK);
        assert_eq!(apply(fd, F_SETLK, F_WRLCK, 1, 1), Err(EAGAIN));
        lseek(other, 0, SEEK_SET).unwrap();
        assert_eq!(read(other, &mut [0]), Ok(1)); // Advisory locking.
    });

    // Replacing any descriptor of that file drops this process's locks.
    let alias = open(name, O_RDONLY).unwrap();
    assert_eq!(apply(alias, F_SETLK, F_WRLCK, 0, 1), Err(EBADF));
    assert_eq!(dup2(1, alias), Ok(alias));
    child_test(|| assert_eq!(query(fd, F_GETLK, 8).l_type, F_UNLCK));
    close(alias).unwrap();

    let mut backwards = region(F_WRLCK, -2, -4);
    backwards.l_whence = SEEK_END as i16;
    fcntl_lock(fd, F_SETLK, &mut backwards).unwrap();
    child_test(|| {
        let result = query(fd, F_GETLK, 26);
        assert_eq!((result.l_start, result.l_len, result.l_pid), (26, 4, pid));
        assert_eq!(query(fd, F_GETLK, 30).l_type, F_UNLCK);
    });
    apply(fd, F_SETLK, F_UNLCK, 0, 0).unwrap();

    ofd_lifetime(name);
    blocked_range(fd, false);
    blocked_range(fd, true);
    deadlock(fd);
    lseek(fd, 0, SEEK_SET).unwrap();
    lockf(fd, F_TLOCK, 4).unwrap();
    child_test(|| assert_eq!(lockf(fd, F_TEST, 1), Err(EAGAIN)));
    lockf(fd, F_ULOCK, 4).unwrap();
    close(fd).unwrap();
    unlink(name).unwrap();
    assert_eq!(write(1, b"record locks ok\n"), Ok(16));
}

fn ofd_lifetime(name: &[u8]) {
    let description = open(name, O_RDWR).unwrap();
    let alias = dup(description).unwrap();
    let other = open(name, O_RDWR).unwrap();
    apply(description, F_OFD_SETLK, F_WRLCK, 12, 0).unwrap();
    assert_eq!(query(alias, F_OFD_GETLK, 12).l_type, F_UNLCK);
    assert_eq!(query(other, F_OFD_GETLK, 17).l_pid, -1);
    assert_eq!(apply(alias, F_SETLK, F_RDLCK, 12, 1), Err(EAGAIN));
    child_test(|| {
        assert_eq!(query(description, F_OFD_GETLK, 12).l_type, F_UNLCK);
        close(description).unwrap();
        assert_eq!(query(other, F_OFD_GETLK, 12).l_type, F_WRLCK);
    });
    close(description).unwrap();
    assert_eq!(query(other, F_OFD_GETLK, i64::MAX).l_pid, -1);
    close(alias).unwrap();
    assert_eq!(query(other, F_OFD_GETLK, i64::MAX).l_type, F_UNLCK);
    close(other).unwrap();
}

extern "C" fn caught(_: i32) {}

fn blocked_range(fd: i32, interrupted: bool) {
    lseek(fd, 2, SEEK_SET).unwrap();
    apply(fd, F_SETLK, F_WRLCK, 2, 4).unwrap();
    let (read_state, write_state) = pipe().unwrap();
    let (read_done, write_done) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(read_state).unwrap();
        close(write_done).unwrap();
        sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, SA_RESTART))).unwrap();
        assert_eq!(write(write_state, b"r"), Ok(1));
        let mut lock = region(F_WRLCK, 0, 2);
        lock.l_whence = SEEK_CUR as i16;
        assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
            sched_priority: 9,
            sched_ss_low_priority: 2,
            sched_ss_repl_period: Timespec::new(0, 20_000_000),
            sched_ss_init_budget: Timespec::new(0, 2_000_000),
            sched_ss_max_repl: 4,
        }), Ok(SCHED_OTHER));
        let result = fcntl_lock(fd, F_SETLKW, &mut lock);
        assert_eq!(set_scheduling(0, Some(SCHED_OTHER), SchedParam::with_priority(0)), Ok(SCHED_SPORADIC));
        assert_eq!(result, if interrupted { Err(EINTR) } else { Ok(()) });
        assert_eq!(write(write_state, b"a"), Ok(1));
        wait_byte(read_done);
        exit(0);
    }
    close(write_state).unwrap();
    close(read_done).unwrap();
    wait_byte(read_state);
    nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
    lseek(fd, 10, SEEK_SET).unwrap();
    if interrupted {
        kill(child, SIGUSR1).unwrap();
        wait_byte(read_state);
        apply(fd, F_SETLK, F_UNLCK, 2, 4).unwrap();
        assert_eq!(query(fd, F_GETLK, 2).l_type, F_UNLCK);
    } else {
        apply(fd, F_SETLK, F_UNLCK, 2, 4).unwrap();
        wait_byte(read_state);
        let held = query(fd, F_GETLK, 2);
        assert_eq!((held.l_start, held.l_len, held.l_pid), (2, 2, child));
        assert_eq!(query(fd, F_GETLK, 10).l_type, F_UNLCK);
    }
    assert_eq!(write(write_done, b"a"), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(query(fd, F_GETLK, 2).l_type, F_UNLCK);
    close(read_state).unwrap();
    close(write_done).unwrap();
}

fn deadlock(fd: i32) {
    apply(fd, F_SETLK, F_WRLCK, 0, 1).unwrap();
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        apply(fd, F_SETLK, F_WRLCK, 1, 1).unwrap();
        assert_eq!(write(writer, b"r"), Ok(1));
        apply(fd, F_SETLKW, F_WRLCK, 0, 1).unwrap();
        exit(0);
    }
    close(writer).unwrap();
    wait_byte(reader);
    nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
    assert_eq!(apply(fd, F_SETLKW, F_WRLCK, 1, 1), Err(EDEADLK));
    apply(fd, F_SETLK, F_UNLCK, 0, 1).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(reader).unwrap();
}
