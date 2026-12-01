#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    EOVERFLOW, exit,
    signal::{SIGALRM, SigAction, sigaction},
    stat::Timespec,
    time::nanosleep,
};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.peek() == Some(&b"--".as_slice()) {
        args.next();
    }
    let (Some(operand), None) = (args.next(), args.next()) else {
        return usage();
    };
    let seconds = core::str::from_utf8(operand)
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|_| !operand.starts_with(b"-"));
    let Some(seconds) = seconds else {
        return usage();
    };
    if sigaction(SIGALRM, Some(SigAction::handler(alarm_received, 0, 0))).is_err() {
        diagnostic(b"sleep", b"", b"cannot install alarm handler");
        return 1;
    }
    match nanosleep(Timespec::new(seconds, 0), None) {
        Ok(()) => 0,
        Err(EOVERFLOW) => {
            diagnostic(b"sleep", operand, b"duration is too large");
            1
        }
        Err(_) => {
            diagnostic(b"sleep", operand, b"cannot wait for timer");
            1
        }
    }
}

extern "C" fn alarm_received(_: i32) {
    exit(0);
}

fn usage() -> i32 {
    diagnostic(b"sleep", b"", b"usage: sleep seconds");
    2
}
