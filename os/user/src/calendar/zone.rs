//! POSIX TZ rules without access to the environment or filesystem.

use super::zonefile::Tzif;
use super::{civil_from_days, days_from_civil, leap, month_length, SECONDS_PER_DAY as DAY};

pub struct TimeZone<'a> {
    standard: (i64, &'a str),
    daylight: Option<(i64, &'a str, Rule, Rule)>,
    table: Option<Tzif<'a>>,
}

impl<'a> TimeZone<'a> {
    pub const UTC: Self = Self { standard: (0, "UTC"), daylight: None, table: None };

    /// Parse a POSIX TZ string or a supported special zone name.
    pub fn parse(mut input: &'a [u8]) -> Option<Self> {
        if input == b"GMT" { return Some(Self { standard: (0, "GMT"), daylight: None, table: None }); }
        if matches!(input, b"" | b"UTC" | b":UTC" | b"Etc/UTC") {
            return Some(Self::UTC);
        }
        let name = abbreviation(&mut input)?;
        let standard = (clock_value(&mut input, 24)?, name);
        if input.is_empty() {
            return Some(Self { standard, daylight: None, table: None });
        }
        let name = abbreviation(&mut input)?;
        let daylight = if matches!(input.first(), Some(b'+' | b'-' | b'0'..=b'9')) {
            clock_value(&mut input, 24)?
        } else {
            standard.0 - 3600
        };
        let (start, end) = if input.is_empty() {
            // Implementation default when a TZ names DST without supplying rules.
            (Rule(Day::Month(3, 2, 0), 7200), Rule(Day::Month(11, 1, 0), 7200))
        } else {
            input = input.strip_prefix(b",")?;
            let start = Rule::parse(&mut input)?;
            input = input.strip_prefix(b",")?;
            let end = Rule::parse(&mut input)?;
            if !input.is_empty() {
                return None;
            }
            (start, end)
        };
        Some(Self { standard, daylight: Some((daylight, name, start, end)), table: None })
    }

    /// Read a TZif file compiled without leap-second corrections.
    /// The table and its footer borrow the original file buffer.
    pub fn from_tzif(bytes: &'a [u8]) -> Option<Self> {
        let table = Tzif::parse(bytes)?;
        let mut zone = if table.footer.is_empty() {
            let (west, name, _) = table.latest().find(|&(_, _, dst)| !dst)
                .unwrap_or_else(|| table.at(i64::MAX));
            Self { standard: (west, name), daylight: None, table: None }
        } else {
            Self::parse(table.footer)?
        };
        zone.table = Some(table);
        Some(zone)
    }

    pub fn offset_at(&self, utc: i64) -> i64 {
        self.at(utc).0
    }

    /// Standard and daylight abbreviations, and seconds west of UTC in standard time.
    pub fn standard_info(&self) -> (&'a str, Option<&'a str>, i64) {
        (self.standard.1, self.daylight_info().map(|(_, name)| name), self.standard.0)
    }

    fn daylight_info(&self) -> Option<(i64, &'a str)> {
        self.daylight.map(|(west, name, _, _)| (west, name)).or_else(|| {
            self.table.as_ref()?.latest().find(|&(_, _, dst)| dst).map(|(west, name, _)| (west, name))
        })
    }

    /// Find the longest case-insensitive designation prefix and its default offset.
    pub(super) fn match_abbreviation(&self, input: &[u8]) -> Option<(&'a str, i64)> {
        self.table.iter().flat_map(|table| table.types().map(|(west, name, _)| (west, name)))
            .chain(self.daylight_info())
            .chain(core::iter::once(self.standard))
            .filter(|&(_, name)| !name.is_empty() && input.get(..name.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name.as_bytes())))
            .max_by_key(|&(_, name)| name.len())
            .map(|(west, name)| (name, west))
    }

    #[cfg(target_arch = "dcpu32")]
    pub(crate) fn table_designation(&self, name: &str) -> Option<&'a core::ffi::CStr> {
        self.table.as_ref()?.designation(name)
    }

    pub(crate) fn abbreviation_offset(&self, dst: bool) -> i64 {
        if !dst {
            return self.standard.0;
        }
        self.daylight_info().map_or(self.standard.0, |(west, _)| west)
    }

    /// Return seconds west of UTC, the abbreviation, and whether DST is active.
    pub fn at(&self, utc: i64) -> (i64, &'a str, bool) {
        if let Some(table) = &self.table {
            if table.footer.is_empty() || !table.after_last_transition(utc) {
                return table.at(utc);
            }
        }
        let Some((daylight, name, start, end)) = self.daylight else {
            return (self.standard.0, self.standard.1, false);
        };
        let instant = (utc.div_euclid(DAY), utc.rem_euclid(DAY));
        let year = civil_from_days(instant.0).0;
        let mut latest = ((i64::MIN, 0), false);
        // Rule times and UTC offsets may cross the nominal year's boundary.
        for year in year - 1..=year + 1 {
            for event in [(start.at(year, self.standard.0), true), (end.at(year, daylight), false)] {
                if event.0 <= instant && event > latest {
                    latest = event;
                }
            }
        }
        if latest.1 { (daylight, name, true) } else { (self.standard.0, self.standard.1, false) }
    }

    /// Convert a wall-clock timestamp using the POSIX mktime DST hint.
    /// Automatic selection uses the earlier instant in an overlap and the
    /// standard offset in a gap.
    pub fn resolve_wall_time(&self, local: i64, dst: Option<bool>) -> Option<i64> {
        let standard = local.checked_add(self.standard.0);
        if let Some(table) = &self.table {
            if let Some(utc) = self.table_wall_time(table, local, dst, None) {
                return Some(utc);
            }
            if let Some((before, after)) = table.gap(local) {
                let offset = match dst {
                    Some(hint) if hint == after.2 && hint != before.2 => after.0,
                    _ => before.0,
                };
                return local.checked_add(offset);
            }
        }
        let Some((daylight, _, _, _)) = self.daylight else { return standard };
        match dst {
            Some(false) => standard,
            Some(true) => local.checked_add(daylight),
            None => self.to_utc(local).or(standard),
        }
    }

    /// Resolve a local timestamp, choosing the earlier instant in an overlap.
    pub fn to_utc(&self, local: i64) -> Option<i64> {
        self.to_utc_with_name(local, None)
    }

    pub(super) fn to_utc_named(&self, local: i64, name: &str) -> Option<i64> {
        self.to_utc_with_name(local, Some(name))
    }

    fn to_utc_with_name(&self, local: i64, name: Option<&str>) -> Option<i64> {
        if let Some(table) = &self.table {
            return self.table_wall_time(table, local, None, name);
        }
        let candidate = |west| {
            let utc = local.checked_add(west)?;
            let (actual_west, actual_name, _) = self.at(utc);
            (west == actual_west
                && name.is_none_or(|name| name.eq_ignore_ascii_case(actual_name))).then_some(utc)
        };
        let standard = candidate(self.standard.0);
        let daylight = self.daylight.and_then(|(west, _, _, _)| candidate(west));
        match (standard, daylight) {
            (Some(standard), Some(daylight)) => Some(standard.min(daylight)),
            _ => standard.or(daylight),
        }
    }

    fn table_wall_time(
        &self, table: &Tzif<'_>, local: i64, hint: Option<bool>, name: Option<&str>,
    ) -> Option<i64> {
        table.types().map(|(west, _, dst)| (west, dst))
            .chain(core::iter::once((self.standard.0, false)))
            .chain(self.daylight.map(|(west, _, _, _)| (west, true)))
            .filter(|&(_, dst)| hint.is_none_or(|hint| hint == dst))
            .filter_map(|(west, dst)| {
                let utc = local.checked_add(west)?;
                let (actual_west, actual_name, actual_dst) = self.at(utc);
                (west == actual_west && dst == actual_dst
                    && name.is_none_or(|name| name.eq_ignore_ascii_case(actual_name))).then_some(utc)
            })
            .min()
    }
}

#[derive(Clone, Copy)]
enum Day {
    Julian(i64),
    Ordinal(i64),
    Month(i64, i64, i64),
}

#[derive(Clone, Copy)]
struct Rule(Day, i64);

impl Rule {
    fn parse(input: &mut &[u8]) -> Option<Self> {
        let day = if take(input, b'J') {
            let n = number(input)?;
            if !(1..=365).contains(&n) {
                return None;
            }
            Day::Julian(n)
        } else if take(input, b'M') {
            let month = number(input)?;
            let week = if take(input, b'.') { number(input)? } else { return None };
            let weekday = if take(input, b'.') { number(input)? } else { return None };
            if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                return None;
            }
            Day::Month(month, week, weekday)
        } else {
            let n = number(input)?;
            if n > 365 {
                return None;
            }
            Day::Ordinal(n)
        };
        let time = if take(input, b'/') { clock_value(input, 167)? } else { 7200 };
        Some(Self(day, time))
    }

    fn at(&self, year: i64, west: i64) -> (i64, i64) {
        let days = match self.0 {
            Day::Julian(n) => days_from_civil(year, 1, 1) + n - 1 + i64::from(n >= 60 && leap(year)),
            Day::Ordinal(n) => days_from_civil(year, 1, 1) + n,
            Day::Month(month, week, weekday) => {
                let first = days_from_civil(year, month, 1);
                let first_weekday = (first + 4).rem_euclid(7);
                let day = 1 + (weekday - first_weekday).rem_euclid(7) + (week - 1) * 7;
                first + if day <= month_length(year, month) { day - 1 } else { day - 8 }
            }
        };
        let seconds = self.1 + west;
        (days + seconds.div_euclid(DAY), seconds.rem_euclid(DAY))
    }
}

fn take(input: &mut &[u8], byte: u8) -> bool {
    if input.first() == Some(&byte) {
        *input = &input[1..];
        true
    } else {
        false
    }
}

fn number(input: &mut &[u8]) -> Option<i64> {
    let count = input.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if count == 0 {
        return None;
    }
    let value = input[..count].iter().try_fold(0_i64, |value, &byte| {
        value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))
    })?;
    *input = &input[count..];
    Some(value)
}

fn abbreviation<'a>(input: &mut &'a [u8]) -> Option<&'a str> {
    let quoted = take(input, b'<');
    let count = input.iter().take_while(|&&byte| {
        byte.is_ascii_alphabetic() || (quoted && (byte.is_ascii_digit() || matches!(byte, b'+' | b'-')))
    }).count();
    let (name, rest) = input.split_at(count);
    *input = rest;
    if !(3..=super::TZNAME_MAX).contains(&count) || (quoted && !take(input, b'>')) {
        return None;
    }
    core::str::from_utf8(name).ok()
}

fn clock_value(input: &mut &[u8], max_hour: i64) -> Option<i64> {
    let sign = if take(input, b'-') { -1 } else { take(input, b'+'); 1 };
    let hour = number(input)?;
    let mut minute = 0;
    let mut second = 0;
    if take(input, b':') {
        minute = number(input)?;
        if take(input, b':') {
            second = number(input)?;
        }
    }
    (hour <= max_hour && minute <= 59 && second <= 59)
        .then(|| sign * (hour * 3600 + minute * 60 + second))
}
