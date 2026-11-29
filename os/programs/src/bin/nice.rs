#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{execvp_iter, resource::{nice, NZERO}, ENOENT, ENOTDIR, EPERM};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut increment = 10;
    let command = loop {
        match args.next() {
            Some(b"--") => break args.next(),
            Some(option) if option.starts_with(b"-n") => {
                let number = if option == b"-n" { args.next() } else { Some(&option[2..]) };
                let Some(value) = number.and_then(parse_increment) else {
                    diagnostic(b"nice", number.unwrap_or(b""), b"invalid increment");
                    return 2;
                };
                increment = value;
            }
            Some(option) if option.len() > 1 && option.starts_with(b"-") => {
                diagnostic(b"nice", option, b"invalid option");
                return 2;
            }
            command => break command,
        }
    };
    let Some(command) = command else {
        diagnostic(b"nice", b"", b"usage: nice [-n increment] utility [argument...]");
        return 2;
    };

    match nice(increment) {
        Ok(_) | Err(EPERM) => (),
        Err(_) => {
            diagnostic(b"nice", b"", b"cannot change priority");
            return 1;
        }
    }

    let path = start.environment().find_map(|entry| entry.strip_prefix(b"PATH="));
    let argv = core::iter::once(command).chain(args);
    match execvp_iter(command, path, argv, start.environment()) {
        Ok(never) => match never {},
        Err(ENOENT | ENOTDIR) => {
            diagnostic(b"nice", command, b"not found");
            127
        }
        Err(_) => {
            diagnostic(b"nice", command, b"cannot execute");
            126
        }
    }
}

fn parse_increment(argument: &[u8]) -> Option<i32> {
    let (sign, digits) = match argument.split_first()? {
        (b'-', rest) => (-1, rest),
        (b'+', rest) => (1, rest),
        _ => (1, argument),
    };
    if digits.is_empty() {
        return None;
    }
    // An increment of this magnitude already spans the entire nice range.
    let magnitude = digits.iter().try_fold(0, |value, &digit| {
        digit.is_ascii_digit().then(|| (value * 10 + i32::from(digit - b'0')).min(2 * NZERO))
    })?;
    Some(sign * magnitude)
}
