//! POSIX-locale strftime conversions used by date.
use core::fmt::{self, Write};

use crate::calendar::LocalTime;

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August",
    "September", "October", "November", "December",
];

pub fn format(out: &mut impl Write, mut pattern: &str, time: &LocalTime<'_>) -> fmt::Result {
    while let Some(percent) = pattern.find('%') {
        out.write_str(&pattern[..percent])?;
        let (&first, mut tail) = pattern.as_bytes()[percent + 1..].split_first().ok_or(fmt::Error)?;
        let mut conversion = first;
        let mut width = None;
        let mut expanded = false;
        if matches!(conversion, b'+' | b'0') {
            expanded = conversion == b'+';
            let digits = tail.iter().take_while(|byte| byte.is_ascii_digit()).count();
            width = Some(core::str::from_utf8(&tail[..digits])
                .map_err(|_| fmt::Error)?.parse::<usize>().map_err(|_| fmt::Error)?);
            let (&specifier, rest) = tail[digits..].split_first().ok_or(fmt::Error)?;
            conversion = specifier;
            tail = rest;
            if !matches!(conversion, b'C' | b'F' | b'G' | b'Y') {
                return Err(fmt::Error);
            }
        } else if matches!(conversion, b'E' | b'O') {
            // The POSIX locale has no alternative representations.
            let (&specifier, rest) = tail.split_first().ok_or(fmt::Error)?;
            conversion = specifier;
            tail = rest;
        }

        match conversion {
            b'a' => out.write_str(&WEEKDAYS[time.weekday][..3])?,
            b'A' => out.write_str(WEEKDAYS[time.weekday])?,
            b'b' | b'h' => out.write_str(&MONTHS[time.month - 1][..3])?,
            b'B' => out.write_str(MONTHS[time.month - 1])?,
            b'c' => format(out, "%a %b %e %H:%M:%S %Y", time)?,
            b'C' => year(out, time.year / 100, 2, width, expanded)?,
            b'd' => write!(out, "{:02}", time.day)?,
            b'D' | b'x' => format(out, "%m/%d/%y", time)?,
            b'e' => write!(out, "{:2}", time.day)?,
            b'F' => {
                year(out, time.year, 4, width.map(|n| n.saturating_sub(6)), expanded)?;
                format(out, "-%m-%d", time)?;
            }
            b'g' => write!(out, "{:02}", time.iso_week().0.rem_euclid(100))?,
            b'G' => year(out, time.iso_week().0, 4, width, expanded)?,
            b'H' => write!(out, "{:02}", time.hour)?,
            b'I' => write!(out, "{:02}", (time.hour + 11) % 12 + 1)?,
            b'j' => write!(out, "{:03}", time.year_day + 1)?,
            b'm' => write!(out, "{:02}", time.month)?,
            b'M' => write!(out, "{:02}", time.minute)?,
            b'n' => out.write_char('\n')?,
            b'p' => out.write_str(if time.hour < 12 { "AM" } else { "PM" })?,
            b'r' => format(out, "%I:%M:%S %p", time)?,
            b'R' => format(out, "%H:%M", time)?,
            b's' => write!(out, "{}", time.epoch)?,
            b'S' => write!(out, "{:02}", time.second)?,
            b't' => out.write_char('\t')?,
            b'T' | b'X' => format(out, "%H:%M:%S", time)?,
            b'u' => write!(out, "{}", time.iso_weekday())?,
            b'U' => write!(out, "{:02}", (time.year_day + 7 - time.weekday as i64) / 7)?,
            b'V' => write!(out, "{:02}", time.iso_week().1)?,
            b'w' => write!(out, "{}", time.weekday)?,
            b'W' => write!(out, "{:02}", (time.year_day + 8 - time.iso_weekday()) / 7)?,
            b'y' => write!(out, "{:02}", time.year.rem_euclid(100))?,
            b'Y' => year(out, time.year, 4, width, expanded)?,
            b'z' => {
                let sign = if time.offset < 0 { '-' } else { '+' };
                let minutes = time.offset.unsigned_abs() / 60;
                write!(out, "{sign}{:02}{:02}", minutes / 60, minutes % 60)?;
            }
            b'Z' => out.write_str(time.zone)?,
            b'%' => out.write_char('%')?,
            _ => return Err(fmt::Error),
        }
        pattern = pattern.get(pattern.len() - tail.len()..).ok_or(fmt::Error)?;
    }
    out.write_str(pattern)
}

fn year(out: &mut impl Write, value: i64, default: usize, width: Option<usize>, expanded: bool) -> fmt::Result {
    let width = width.unwrap_or(default);
    let magnitude = value.unsigned_abs();
    let digits = magnitude.checked_ilog10().unwrap_or(0) as usize + 1;
    let signed = value < 0 || (expanded && width.max(digits) > default);
    if signed {
        out.write_char(if value < 0 { '-' } else { '+' })?;
    }
    let width = width.saturating_sub(usize::from(signed));
    write!(out, "{magnitude:0width$}")
}

#[cfg(test)]
mod tests {
    extern crate std;
    use self::std::string::String;
    use super::*;

    fn render(seconds: i64, tz: &[u8], pattern: &str) -> String {
        let mut out = String::new();
        format(&mut out, pattern, &LocalTime::new(seconds, tz).unwrap()).unwrap();
        out
    }

    #[test]
    fn iso_week_uses_local_date_and_can_cross_a_year() {
        let seconds = 1_609_459_200;
        assert_eq!(render(seconds, b"", "%F %G-W%V-%u %U %W"), "2021-01-01 2020-W53-5 00 00");
        assert_eq!(render(seconds, b"EST5", "%F %G-W%V-%u %U %W"), "2020-12-31 2020-W53-4 52 52");
        assert_eq!(render(1_609_718_400, b"", "%F %G-W%V-%u %U %W"), "2021-01-04 2021-W01-1 01 01");
    }

    #[test]
    fn formats_default_locale_and_uses_active_zone() {
        let zone = b"EST5EDT,M3.2.0,M11.1.0";
        assert_eq!(render(1_710_053_999, zone, "%a %b %e %T %Z %Y %z"), "Sun Mar 10 01:59:59 EST 2024 -0500");
        assert_eq!(render(1_710_054_000, zone, "%c %Z %z %r"), "Sun Mar 10 03:00:00 2024 EDT -0400 03:00:00 AM");
        assert_eq!(render(-1, b"", "%D %X %% %s %j %Od"), "12/31/69 23:59:59 % -1 365 31");
    }

    #[test]
    fn expanded_date_width_and_xsi_setting() {
        assert_eq!(render(0, b"", "%+13F %06Y %+3C%y"), "+001970-01-01 001970 +1970");
        assert_eq!(crate::calendar::parse_clock_setting(b"010100002021", b"EST5", 0).unwrap().tv_sec, 1_609_477_200);
        assert!(crate::calendar::parse_clock_setting(b"0101000.", b"", 0).is_none());
    }
}
