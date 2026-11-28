#![no_std]
#![no_main]

use dcpu32_programs::{io::{number, write_all}, startup::Startup};
use dcpu32_user::signal::{
    kill, raise, sigaction, sigpending, sigprocmask, signal_bit, SigAction,
    SIGINT, SIGKILL, SIGSTOP, SIG_BLOCK,
};
use dcpu32_user::termios::{ECHO, ICANON, TCSANOW};
use dcpu32_user::{getpgid, getpgrp, getppid, read, tcgetattr, tcgetpgrp, tcsetattr};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    if start.operands().next() == Some(b"self-stop") {
        raise(SIGSTOP).unwrap();
        return 0;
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
