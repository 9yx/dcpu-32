//! Calendar formatting for guest utilities.
use core::fmt::{self, Write};
use dcpu32_user::{
    calendar::{TimeLocale, format::{self as calendar, CalendarField, CalendarFields}},
    stat::Timespec,
    EIO,
};

use crate::calendar::LocalTime;

pub fn format(out: &mut impl Write, pattern: &str, time: &LocalTime<'_>) -> fmt::Result {
    calendar::format(&mut |bytes: &[u8]| {
        let text = core::str::from_utf8(bytes).map_err(|_| EIO)?;
        out.write_str(text).map_err(|_| EIO)
    }, pattern.as_bytes(), time).map_err(|_| fmt::Error)
}

pub fn long_listing_date(
    out: &mut impl FnMut(&[u8]) -> Result<(), u32>,
    timestamp: Timespec, now: Timespec, timezone: &[u8], locale: &TimeLocale,
) -> Result<(), u32> {
    if let Some(time) = LocalTime::new(timestamp.tv_sec, timezone).or_else(|| LocalTime::new(timestamp.tv_sec, b"UTC0")) {
        calendar::format_localized(out, listing_pattern(timestamp, now), &time, locale)?;
    }
    Ok(())
}

fn listing_pattern(timestamp: Timespec, now: Timespec) -> &'static [u8] {
    // Half the mean Gregorian year (365.2425 days).
    const HALF_YEAR: i64 = 15_778_476;
    let age = (now.tv_sec.saturating_sub(timestamp.tv_sec), now.tv_nsec - timestamp.tv_nsec);
    if ((0, 0)..=(HALF_YEAR, 0)).contains(&age) {
        b"%b %e %H:%M"
    } else {
        b"%b %e  %Y"
    }
}

impl CalendarFields for LocalTime<'_> {
    fn get(&self, field: CalendarField) -> i64 {
        match field {
            CalendarField::Year => self.year,
            CalendarField::Month => self.month as i64,
            CalendarField::Day => self.day,
            CalendarField::Hour => self.hour,
            CalendarField::Minute => self.minute,
            CalendarField::Second => self.second,
            CalendarField::Weekday => self.weekday as i64,
            CalendarField::YearDay => self.year_day,
        }
    }

    fn epoch(&self) -> Result<i64, u32> { Ok(self.epoch) }
    fn offset(&self) -> Option<i64> { Some(self.offset) }
    fn zone(&self) -> &[u8] { self.zone.as_bytes() }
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
    fn listing_recency_respects_subsecond_boundaries() {
        let now = Timespec::new(1_700_000_000, 100);
        assert_eq!(listing_pattern(Timespec::new(now.tv_sec, 101), now), b"%b %e  %Y");
        assert_eq!(listing_pattern(Timespec::new(now.tv_sec, 100), now), b"%b %e %H:%M");
        let boundary = now.tv_sec - 15_778_476;
        assert_eq!(listing_pattern(Timespec::new(boundary, 100), now), b"%b %e %H:%M");
        assert_eq!(listing_pattern(Timespec::new(boundary, 99), now), b"%b %e  %Y");
    }

    #[test]
    fn expanded_date_width_and_xsi_setting() {
        assert_eq!(render(0, b"", "%+13F %06Y %+3C%y"), "+001970-01-01 001970 +1970");
        assert_eq!(crate::calendar::parse_clock_setting(b"010100002021", b"EST5", 0).unwrap().tv_sec, 1_609_477_200);
        assert!(crate::calendar::parse_clock_setting(b"0101000.", b"", 0).is_none());
    }
}
