//! Gregorian date conversion and POSIX TZ rules for guest utilities.
use dcpu32_user::calendar::{civil_from_days, days_from_civil, month_length, CivilTime, TimeZone, SECONDS_PER_DAY as DAY};
use dcpu32_user::stat::Timespec;

extern crate alloc;
use alloc::vec::Vec;

/// Resolve a TZ rule or a named guest zone, borrowing the supplied storage.
pub fn resolve_timezone<'a>(timezone: &'a [u8], storage: &'a mut Vec<u8>) -> Option<TimeZone<'a>> {
    if let Some(zone) = TimeZone::parse(timezone) {
        return Some(zone);
    }
    #[cfg(target_arch = "dcpu32")]
    {
        const ZONE_FILE_LIMIT: usize = 64 * 1024;
        let name = timezone.strip_prefix(b":").unwrap_or(timezone);
        storage.try_reserve_exact(ZONE_FILE_LIMIT.saturating_sub(storage.len())).ok()?;
        storage.resize(ZONE_FILE_LIMIT, 0);
        dcpu32_user::calendar::load_named_zone(name, storage).ok()
    }
    #[cfg(not(target_arch = "dcpu32"))]
    {
        let _ = storage;
        None
    }
}

/// Resolve a TZ rule or a named guest zone for one calendar operation.
pub fn with_timezone<R>(timezone: &[u8], use_zone: impl FnOnce(&TimeZone<'_>) -> R) -> Option<R> {
    let mut storage = Vec::new();
    resolve_timezone(timezone, &mut storage).map(|zone| use_zone(&zone))
}

pub fn parse_date(input: &[u8], timezone: &[u8]) -> Option<Timespec> {
    let dash = input.iter().position(|&byte| byte == b'-')?;
    if dash < 4 {
        return None;
    }
    let year = decimal(&input[..dash])?;
    let [mo1, mo2, b'-', d1, d2, b'T' | b' ', h1, h2, b':', m1, m2, b':', s1, s2, tail @ ..] =
        &input[dash + 1..] else { return None };
    let mut tail = tail;
    let second = decimal(&[*s1, *s2])?;
    let local = civil_seconds(
        year, decimal(&[*mo1, *mo2])?, decimal(&[*d1, *d2])?,
        decimal(&[*h1, *h2])?, decimal(&[*m1, *m2])?, second,
    )?;
    let mut nanoseconds = 0;
    if matches!(tail.first(), Some(b'.' | b',')) {
        tail = &tail[1..];
        let count = tail.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if count == 0 {
            return None;
        }
        let used = count.min(9);
        nanoseconds = decimal(&tail[..used])? as i32 * 10_i32.pow((9 - used) as u32);
        tail = &tail[count..];
    }
    let seconds = match tail {
        b"Z" => local,
        b"" => with_timezone(timezone, |zone| zone.to_utc(local)).flatten()?,
        _ => return None,
    };
    Some(Timespec::new(seconds + i64::from(second == 60), nanoseconds))
}

pub fn parse_compact(input: &[u8], timezone: &[u8], now: i64) -> Option<Timespec> {
    with_timezone(timezone, |zone| parse_compact_in_zone(input, zone, now)).flatten()
}

fn parse_compact_in_zone(input: &[u8], zone: &TimeZone<'_>, now: i64) -> Option<Timespec> {
    let (fields, seconds) = match input.iter().position(|&byte| byte == b'.') {
        Some(dot) if input.len() == dot + 3 => (&input[..dot], decimal(&input[dot + 1..])?),
        Some(_) => return None,
        None => (input, 0),
    };
    let year = match fields.len() {
        8 => {
            let year = year_at(now.div_euclid(DAY));
            if !(-1..=1_000_000_000).contains(&year) {
                return None;
            }
            year_at((now - zone.offset_at(now)).div_euclid(DAY))
        }
        10 => match decimal(&fields[..2])? {
            year @ 0..=68 => 2000 + year,
            year => 1900 + year,
        },
        12 => decimal(&fields[..4])?,
        _ => return None,
    };
    let tail = &fields[fields.len() - 8..];
    let local = civil_seconds(
        year, decimal(&tail[0..2])?, decimal(&tail[2..4])?,
        decimal(&tail[4..6])?, decimal(&tail[6..8])?, seconds,
    )?;
    Some(Timespec::new(zone.to_utc(local)? + i64::from(seconds == 60), 0))
}

/// Convert the XSI date operand into the year-first form used by touch.
pub fn parse_clock_setting(input: &[u8], timezone: &[u8], now: i64) -> Option<Timespec> {
    with_timezone(timezone, |zone| parse_clock_setting_in_zone(input, zone, now)).flatten()
}

pub fn parse_clock_setting_in_zone(input: &[u8], zone: &TimeZone<'_>, now: i64) -> Option<Timespec> {
    if !matches!(input.len(), 8 | 10 | 12) {
        return None;
    }
    let (clock, year) = input.split_at(8);
    let mut compact = [0; 12];
    compact[..year.len()].copy_from_slice(year);
    compact[year.len()..input.len()].copy_from_slice(clock);
    parse_compact_in_zone(&compact[..input.len()], zone, now)
}

pub struct LocalTime<'a> {
    pub(crate) epoch: i64,
    pub(crate) year: i64,
    pub(crate) month: usize,
    pub(crate) day: i64,
    pub(crate) hour: i64,
    pub(crate) minute: i64,
    pub(crate) second: i64,
    pub(crate) weekday: usize,
    pub(crate) year_day: i64,
    pub(crate) offset: i64,
    pub(crate) zone: &'a str,
}

impl<'a> LocalTime<'a> {
    pub fn new(epoch: i64, timezone: &'a [u8]) -> Option<Self> {
        Self::from_zone(epoch, &TimeZone::parse(timezone)?)
    }

    pub fn from_zone(epoch: i64, zone: &TimeZone<'a>) -> Option<Self> {
        if !(-1..=1_000_000_000).contains(&year_at(epoch.div_euclid(DAY))) {
            return None;
        }
        let (west, name, _) = zone.at(epoch);
        let CivilTime { year, month, day, hour, minute, second, weekday, year_day, .. } =
            CivilTime::from_epoch(epoch - west);
        Some(Self { epoch, year, month, day, hour, minute, second, weekday, year_day,
            offset: -west, zone: name })
    }
}

fn decimal(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0_i64, |value, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))
    })
}

fn civil_seconds(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> Option<i64> {
    if !(0..=999_999_999).contains(&year) || !(1..=12).contains(&month)
        || !(1..=month_length(year, month)).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * DAY + hour * 3600 + minute * 60 + second.min(59))
}

fn year_at(days: i64) -> i64 {
    civil_from_days(days).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_uses_signed_seconds_and_truncates_fraction() {
        assert_eq!(parse_date(b"1969-12-31T23:59:59,1234567897Z", b"ignored"), Some(Timespec::new(-1, 123_456_789)));
        assert_eq!(parse_date(b"2038-01-19 03:14:08Z", b""), Some(Timespec::new(2_147_483_648, 0)));
        assert_eq!(parse_date(b"1999-12-31T23:59:60Z", b""), Some(Timespec::new(946_684_800, 0)));
        for invalid in [b"1900-02-29T00:00:00Z".as_slice(), b"2000-02-30T00:00:00", b"2000-01-01T00:00:00.Z"] {
            assert_eq!(parse_date(invalid, b""), None);
        }
    }

    #[test]
    fn compact_uses_local_year_and_posix_pivot() {
        let east = b"<+03>-3";
        assert_eq!(parse_compact(b"01010000", east, -1), Some(Timespec::new(-10_800, 0)));
        assert_eq!(parse_compact(b"6901010000", b"UTC0", 0), Some(Timespec::new(-31_536_000, 0)));
        assert_eq!(parse_compact(b"6801010000", b"", 0), Some(Timespec::new(3_092_601_600, 0)));
    }

    #[test]
    fn zone_rules_cover_gaps_overlaps_and_southern_summer() {
        let northern = b"EST5EDT,M3.2.0,M11.1.0";
        assert_eq!(parse_date(b"2024-03-10T02:30:00", northern), None);
        assert_eq!(parse_date(b"2024-11-03T01:30:00", northern), parse_date(b"2024-11-03T05:30:00Z", b""));
        let southern = b"AEST-10AEDT,M10.1.0,M4.1.0/3";
        assert_eq!(parse_date(b"2024-01-01T01:00:00", southern), parse_date(b"2023-12-31T14:00:00Z", b""));
        let all_year = b"EST5EDT,0/0,J365/25";
        assert_eq!(parse_date(b"2024-12-31T23:30:00", all_year), parse_date(b"2025-01-01T03:30:00Z", b""));
    }
}
