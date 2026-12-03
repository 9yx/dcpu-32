#![no_std]
#![no_main]

#[path = "cal/layout.rs"]
mod layout;

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    calendar::{CivilTime, TimeZone},
    time::{CLOCK_REALTIME, clock_gettime},
};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    args.next_if_eq(&b"--".as_slice());
    let first = args.next();
    let second = args.next();
    if args.next().is_some() {
        return usage();
    }
    let (year, month) = match (first, second) {
        (None, _) => {
            let timezone = start.environment()
                .find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or(b"");
            let (Ok(now), Some(zone)) = (clock_gettime(CLOCK_REALTIME), TimeZone::parse(timezone)) else {
                diagnostic(b"cal", b"", b"cannot determine the current date");
                return 1;
            };
            let (west, _, _) = zone.at(now.tv_sec);
            let Some(seconds) = now.tv_sec.checked_sub(west) else {
                diagnostic(b"cal", b"", b"cannot determine the current date");
                return 1;
            };
            let local = CivilTime::from_epoch(seconds);
            (Some(local.year), Some(local.month as i64))
        }
        (Some(year), None) => (decimal(year), None),
        (Some(month), Some(year)) => match decimal(month) {
            Some(month @ 1..=12) => (decimal(year), Some(month)),
            _ => return usage(),
        },
    };
    let Some(year @ 1..=9999) = year else { return usage(); };
    let mut buffer = [0; 20];
    let digits = number(year as u64, &mut buffer);
    let output = |bytes: &[u8]| write_all(1, bytes);
    let result = match month {
        Some(month) => layout::month(year, month, digits, output),
        None => layout::year(year, digits, output),
    };
    if result.is_err() {
        diagnostic(b"cal", b"", b"cannot write calendar");
        return 1;
    }
    0
}

fn decimal(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(bytes).ok()?.parse().ok()
}

fn usage() -> i32 {
    diagnostic(b"cal", b"", b"usage: cal [[month] year]");
    2
}
