#![no_std]
#![no_main]

#[path = "common/time_locale.rs"]
mod time_locale;

use dcpu32_programs::{calendar::{parse_clock_setting_in_zone, with_timezone, LocalTime}, io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{
    calendar::{format, TimeZone},
    time::{clock_gettime, clock_settime, CLOCK_REALTIME}, EPERM,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const DEFAULT_FORMAT: &[u8] = b"%a %b %e %H:%M:%S %Z %Y";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut utc = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.starts_with(b"-")) {
        args.next();
        match arg {
            b"--" => break,
            b"-u" => utc = true,
            _ => return usage(),
        }
    }
    let operand = args.next();
    if args.next().is_some() {
        return usage();
    }
    let timezone = if utc {
        b"UTC0".as_slice()
    } else {
        start.environment().find_map(|entry| entry.strip_prefix(b"TZ=")).unwrap_or(b"")
    };
    let Ok(current) = clock_gettime(CLOCK_REALTIME) else {
        return error(b"cannot read clock");
    };
    with_timezone(timezone, |zone| run_in_zone(start, operand, zone, current))
        .unwrap_or_else(|| error(b"invalid date or timezone"))
}

fn run_in_zone(
    start: &Startup<'_>, operand: Option<&[u8]>, zone: &TimeZone<'_>,
    mut current: dcpu32_user::stat::Timespec,
) -> i32 {
    let pattern = match operand {
        Some(value) if value.starts_with(b"+") => &value[1..],
        Some(value) => {
            let Some(setting) = parse_clock_setting_in_zone(value, zone, current.tv_sec) else {
                return error(b"invalid date or timezone");
            };
            match clock_settime(CLOCK_REALTIME, setting) {
                Ok(()) => current = setting,
                Err(EPERM) => return error(b"permission denied"),
                Err(_) => return error(b"cannot set clock"),
            }
            DEFAULT_FORMAT
        }
        None => DEFAULT_FORMAT,
    };
    let Some(time) = LocalTime::from_zone(current.tv_sec, zone) else {
        return error(b"invalid date or timezone");
    };
    let locale = time_locale::from_environment(start);
    let mut out = Output { bytes: [0; 256], used: 0 };
    if format::format_localized(&mut |bytes: &[u8]| out.append(bytes), pattern, &time, locale)
        .and_then(|()| out.append(b"\n"))
        .and_then(|()| out.flush()).is_err()
    {
        return error(b"cannot format or write date");
    }
    0
}

struct Output {
    bytes: [u8; 256],
    used: usize,
}

impl Output {
    fn flush(&mut self) -> Result<(), u32> {
        write_all(1, &self.bytes[..self.used])?;
        self.used = 0;
        Ok(())
    }
    fn append(&mut self, mut input: &[u8]) -> Result<(), u32> {
        while !input.is_empty() {
            let count = input.len().min(self.bytes.len() - self.used);
            self.bytes[self.used..self.used + count].copy_from_slice(&input[..count]);
            self.used += count;
            input = &input[count..];
            if self.used == self.bytes.len() {
                self.flush()?;
            }
        }
        Ok(())
    }
}

fn error(message: &[u8]) -> i32 {
    diagnostic(b"date", b"", message);
    1
}

fn usage() -> i32 {
    diagnostic(b"date", b"", b"usage: date [-u] [+format | mmddhhmm[[cc]yy]]");
    2
}
