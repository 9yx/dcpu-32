#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    EOVERFLOW,
    stat::Timespec,
    time::nanosleep,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.peek() == Some(&b"--".as_slice()) {
        args.next();
    }
    let (Some(operand), None) = (args.next(), args.next()) else {
        return usage();
    };
    let Some(duration) = duration(operand) else {
        return usage();
    };
    #[cfg(target_arch = "dcpu32")]
    use dcpu32_user::signal::{SIGALRM, SigAction, sigaction};
    #[cfg(target_arch = "dcpu32")]
    if sigaction(SIGALRM, Some(SigAction::handler(alarm_received, 0, 0))).is_err() {
        diagnostic(b"sleep", b"", b"cannot install alarm handler");
        return 1;
    }
    match nanosleep(duration, None) {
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

fn duration(operand: &[u8]) -> Option<Timespec> {
    let digits = operand.strip_prefix(b"+").unwrap_or(operand);
    let mut parts = digits.splitn(2, |&byte| byte == b'.');
    let whole = parts.next()?;
    let fraction = parts.next().unwrap_or_default();
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let mut seconds = 0i64;
    for &byte in whole {
        if !byte.is_ascii_digit() { return None; }
        seconds = seconds.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    let mut nanos = 0;
    let mut place = 100_000_000;
    let mut round_up = false;
    for &byte in fraction {
        if !byte.is_ascii_digit() { return None; }
        nanos += i32::from(byte - b'0') * place;
        round_up |= place == 0 && byte != b'0';
        place /= 10;
    }
    nanos += i32::from(round_up);
    if nanos == 1_000_000_000 {
        seconds = seconds.checked_add(1)?;
        nanos = 0;
    }
    Some(Timespec::new(seconds, nanos))
}

#[cfg(target_arch = "dcpu32")]
extern "C" fn alarm_received(_: i32) {
    dcpu32_user::exit(0);
}

fn usage() -> i32 {
    diagnostic(b"sleep", b"", b"usage: sleep seconds");
    2
}
