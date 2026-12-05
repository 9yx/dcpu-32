#![no_std]
#![no_main]

use core::fmt::{self, Write};
use dcpu32_programs::{calendar::{parse_clock_setting, LocalTime}, calendar_format, io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{ffi::{locale_name_from_environment, setlocale, time_locale, LC_TIME}, time::{clock_gettime, clock_settime, CLOCK_REALTIME}, EPERM};

dcpu32_programs::entry!(run);

const DEFAULT_FORMAT: &str = "%a %b %e %H:%M:%S %Z %Y";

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
    let Ok(mut current) = clock_gettime(CLOCK_REALTIME) else {
        return error(b"cannot read clock");
    };
    let pattern = match operand {
        Some(value) if value.starts_with(b"+") => match core::str::from_utf8(&value[1..]) {
            Ok(format) => format,
            Err(_) => return error(b"invalid output format"),
        },
        Some(value) => {
            let Some(setting) = parse_clock_setting(value, timezone, current.tv_sec) else {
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
    let Some(time) = LocalTime::new(current.tv_sec, timezone) else {
        return error(b"invalid date or timezone");
    };
    if let Some(locale) = locale_name_from_environment(LC_TIME, |name| start.environment_value(name)) {
        // With an unsupported locale name, keep the initial C locale.
        unsafe { setlocale(LC_TIME, locale.as_ptr()) };
    }
    let mut out = Output { bytes: [0; 256], used: 0 };
    if calendar_format::format_localized(&mut out, pattern, &time, time_locale())
        .and_then(|()| out.write_char('\n'))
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
    fn flush(&mut self) -> fmt::Result {
        write_all(1, &self.bytes[..self.used]).map_err(|_| fmt::Error)?;
        self.used = 0;
        Ok(())
    }
}

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut input = text.as_bytes();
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
