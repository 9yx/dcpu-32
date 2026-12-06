#![no_std]
#![no_main]

use dcpu32_programs::{io::{number, write_all}, startup::Startup};
use dcpu32_user::signal::{
    kill, raise, sigaction, sigpending, sigprocmask, signal_bit, SigAction,
    SIGALRM, SIGINT, SIGKILL, SIGSTOP, SIG_BLOCK,
};
use dcpu32_user::termios::{ECHO, ICANON, TCSANOW};
use dcpu32_user::{getpgid, getpgrp, getppid, read, tcgetattr, tcgetpgrp, tcsetattr};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    match start.operands().next() {
        Some(mode @ (b"nonblock-stdin" | b"stdin-flags")) => {
            use dcpu32_user::{fcntl, F_GETFL, F_SETFL, O_NONBLOCK};
            let flags = fcntl(0, F_GETFL, 0).unwrap() as u32;
            if mode == b"nonblock-stdin" {
                fcntl(0, F_SETFL, flags | O_NONBLOCK).unwrap();
            } else {
                let state = if flags & O_NONBLOCK == 0 { b"blocking\n".as_slice() } else { b"nonblocking\n" };
                write_all(1, state).unwrap();
            }
            return 0;
        }
        Some(b"self-stop") => {
            raise(SIGSTOP).unwrap();
            return 0;
        }
        Some(b"hold-slots") => hold_slots(),
        Some(b"alarm") => {
            let pid = start.operands().nth(1).unwrap();
            let pid: i32 = core::str::from_utf8(pid).unwrap().parse().unwrap();
            assert!(pid > 1);
            kill(pid, SIGALRM).unwrap();
            return 0;
        }
        _ => {}
    }
    let group = getpgrp().unwrap();
    assert_ne!(getpgid(getppid().unwrap()), Ok(group));
    assert_eq!(tcgetpgrp(2), Ok(group));
    let mut args = start.operands();
    match args.next() {
        Some(mode @ (b"stop" | b"stop-pipe")) => {
            let mut modes = tcgetattr(2).unwrap();
            assert_eq!(modes.c_lflag & (ECHO | ICANON), ECHO | ICANON);
            modes.c_lflag &= !(ECHO | ICANON);
            tcsetattr(2, TCSANOW, &modes).unwrap();
            write_all(2, b"stopping with tty modes changed\n").unwrap();
            if mode == b"stop-pipe" {
                // Ctrl+C releases the test's last stage while this one is stopped.
                sigaction(SIGINT, Some(SigAction::IGNORE)).unwrap();
                write_all(1, b"1").unwrap();
            }
            raise(SIGSTOP).unwrap();
            assert_eq!(tcgetpgrp(2), Ok(group));
            assert_eq!(tcgetattr(2), Ok(modes));
            write_all(2, b"resumed with saved tty modes\n").unwrap();
            return 0;
        }
        Some(b"exit37") => {
            let interrupt = signal_bit(SIGINT).unwrap();
            sigprocmask(SIG_BLOCK, Some(interrupt)).unwrap();
            assert_eq!(read(0, &mut [0]), Ok(1));
            write_all(2, b"last stage armed\n").unwrap();
            while sigpending().unwrap() & interrupt == 0 {}
            return 37;
        }
        Some(b"kill") => {
            let group: i32 = core::str::from_utf8(args.next().unwrap()).unwrap().parse().unwrap();
            assert!(group > 1);
            kill(-group, SIGKILL).unwrap();
            return 0;
        }
        Some(status) => {
            write_all(2, b"status=").unwrap();
            write_all(2, status).unwrap();
            write_all(2, b"\n").unwrap();
            return 0;
        }
        None => (),
    }

    let mut line = *b"G=      ";
    let mut digits = [0; 20];
    let value = number(group as u64, &mut digits);
    let end = 2 + value.len();
    line[2..end].copy_from_slice(value);
    line[end] = b'\n';
    write_all(2, &line[..=end]).unwrap();
    loop {
        core::hint::spin_loop();
    }
}

fn hold_slots() -> ! {
    use dcpu32_user::{close, config::{sysconf, SC_CHILD_MAX}, fork, pipe};

    let limit = sysconf(SC_CHILD_MAX).unwrap().unwrap();
    let (reader, writer) = pipe().unwrap();
    // The shell and this process each use one slot. Leave one free for
    // the first pipeline stage, so launching the second stage fails.
    for _ in 0..limit - 3 {
        if fork().unwrap() == 0 {
            close(writer).unwrap();
            let _ = read(reader, &mut [0]);
            dcpu32_user::exit(0);
        }
    }
    let mut digits = [0; 20];
    write_all(2, b"holding G=").unwrap();
    write_all(2, number(getpgrp().unwrap() as u64, &mut digits)).unwrap();
    write_all(2, b"\n").unwrap();
    let _ = read(reader, &mut [0]);
    dcpu32_user::exit(1);
}
