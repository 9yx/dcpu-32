//! Shared command behavior for /bin/kill and the shell builtin.
use crate::io::{diagnostic, write_all};
use dcpu32_user::{
    EPERM, ESRCH,
    signal::{SIGHUP, SIGRTMAX, SIGTERM, kill, signal_bit, signal_name},
};

const NAME: &[u8] = b"kill";

fn signal_names() -> impl Iterator<Item = (i32, &'static [u8])> {
    (SIGHUP..=SIGRTMAX)
        .filter_map(|number| signal_name(number).map(|name| (number, name.to_bytes())))
}

pub fn run<'a>(
    arguments: impl Iterator<Item = &'a [u8]>,
    resolve_job: impl Fn(&[u8]) -> Option<i32>,
) -> u8 {
    let mut args = arguments.peekable();
    let mut signal = SIGTERM;
    match args.peek().copied() {
        Some(b"-l") => {
            args.next();
            skip_delimiter(&mut args);
            return list(args);
        }
        Some(b"--") => { args.next(); }
        Some(option) if option.starts_with(b"-") && option.len() > 1 => {
            args.next();
            let value = if option == b"-s" { args.next().unwrap_or(b"") } else { &option[1..] };
            let Some(number) = signal_number(value) else {
                diagnostic(NAME, value, b"unknown signal");
                return 2;
            };
            signal = number;
            skip_delimiter(&mut args);
        }
        _ => {}
    }

    if args.peek().is_none() {
        return usage();
    }
    let mut failed = false;
    for operand in args {
        let target = if operand.starts_with(b"%") {
            resolve_job(operand)
        } else {
            signed_decimal(operand)
        };
        let message = match target.map(|pid| kill(pid, signal)) {
            Some(Ok(())) => continue,
            Some(Err(EPERM)) => b"permission denied".as_slice(),
            Some(Err(ESRCH)) => b"no matching process",
            Some(Err(_)) => b"cannot send signal",
            None if operand.starts_with(b"%") => b"no matching job",
            None => b"invalid process ID",
        };
        diagnostic(NAME, operand, message);
        failed = true;
    }
    u8::from(failed)
}

fn skip_delimiter<'a, I: Iterator<Item = &'a [u8]>>(args: &mut core::iter::Peekable<I>) {
    if args.peek() == Some(&b"--".as_slice()) {
        args.next();
    }
}

fn signed_decimal(bytes: &[u8]) -> Option<i32> {
    core::str::from_utf8(bytes).ok()?.parse().ok()
}

fn signal_number(bytes: &[u8]) -> Option<i32> {
    if bytes.iter().all(u8::is_ascii_digit) {
        return signed_decimal(bytes).filter(|&value| value == 0 || signal_bit(value).is_some());
    }
    let name = match bytes.get(..3) {
        Some(prefix) if prefix.eq_ignore_ascii_case(b"SIG") => &bytes[3..],
        _ => bytes,
    };
    signal_names().find(|(_, label)| name.eq_ignore_ascii_case(label)).map(|(number, _)| number)
}

fn list<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
    let result = if let Some(operand) = args.next() {
        if args.next().is_some() {
            return usage();
        }
        let signal = signed_decimal(operand).map(|value| if value > 128 { value - 128 } else { value });
        let Some(name) = signal.and_then(signal_name) else {
            diagnostic(NAME, operand, b"unknown signal");
            return 2;
        };
        write_all(1, name.to_bytes()).and_then(|()| write_all(1, b"\n"))
    } else {
        signal_names().try_for_each(|(_, name)| {
            write_all(1, name).and_then(|()| write_all(1, b"\n"))
        })
    };
    if result.is_err() {
        diagnostic(NAME, b"", b"cannot write stdout");
        return 1;
    }
    0
}

fn usage() -> u8 {
    diagnostic(NAME, b"", b"usage: kill [-s signal|-signal] pid... or kill -l [status]");
    2
}
