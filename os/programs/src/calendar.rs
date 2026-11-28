//! Gregorian date conversion and POSIX TZ rules for guest utilities.
use dcpu32_user::stat::Timespec;

const DAY: i64 = 86_400;
const MONTH_LENGTHS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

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
        b"" => Zone::parse(timezone)?.to_utc(local)?,
        _ => return None,
    };
    Some(Timespec::new(seconds + i64::from(second == 60), nanoseconds))
}

pub fn parse_compact(input: &[u8], timezone: &[u8], now: i64) -> Option<Timespec> {
    let zone = Zone::parse(timezone)?;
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

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn month_length(year: i64, month: i64) -> i64 {
    MONTH_LENGTHS[(month - 1) as usize] + i64::from(month == 2 && leap(year))
}

fn civil_seconds(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> Option<i64> {
    if !(0..=999_999_999).contains(&year) || !(1..=12).contains(&month)
        || !(1..=month_length(year, month)).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * DAY + hour * 3600 + minute * 60 + second.min(59))
}

// Shift the calendar to March so every 400-year era has the same shape.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let within = year.rem_euclid(400);
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    era * 146_097 + 365 * within + within / 4 - within / 100 + day_of_year - 719_468
}

fn year_at(days: i64) -> i64 {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    era * 400 + year + i64::from((5 * day_of_year + 2) / 153 >= 10)
}

struct Zone {
    standard: i64,
    daylight: Option<(i64, Rule, Rule)>,
}

impl Zone {
    fn parse(mut input: &[u8]) -> Option<Self> {
        if matches!(input, b"" | b"UTC" | b":UTC" | b"GMT" | b"Etc/UTC") {
            return Some(Self { standard: 0, daylight: None });
        }
        abbreviation(&mut input)?;
        let standard = clock_value(&mut input, 24)?;
        if input.is_empty() {
            return Some(Self { standard, daylight: None });
        }
        abbreviation(&mut input)?;
        let daylight = if matches!(input.first(), Some(b'+' | b'-' | b'0'..=b'9')) {
            clock_value(&mut input, 24)?
        } else {
            standard - 3600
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
        Some(Self { standard, daylight: Some((daylight, start, end)) })
    }

    fn offset_at(&self, utc: i64) -> i64 {
        let Some((daylight, start, end)) = self.daylight else { return self.standard };
        let year = year_at(utc.div_euclid(DAY));
        let mut latest = (i64::MIN, false);
        // A rule time and its UTC offset may place it outside its nominal year.
        for year in year - 1..=year + 1 {
            for transition in [(start.seconds(year) + self.standard, true), (end.seconds(year) + daylight, false)] {
                if transition.0 <= utc && transition > latest {
                    latest = transition;
                }
            }
        }
        if latest.1 { daylight } else { self.standard }
    }

    fn to_utc(&self, local: i64) -> Option<i64> {
        let standard = local + self.standard;
        let Some((offset, _, _)) = self.daylight else { return Some(standard) };
        let daylight = local + offset;
        match (self.offset_at(standard) == self.standard, self.offset_at(daylight) == offset) {
            (true, true) => Some(standard.min(daylight)),
            (true, false) => Some(standard),
            (false, true) => Some(daylight),
            (false, false) => None,
        }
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

    fn seconds(&self, year: i64) -> i64 {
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
        days * DAY + self.1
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
    let value = decimal(&input[..count])?;
    *input = &input[count..];
    Some(value)
}

fn abbreviation(input: &mut &[u8]) -> Option<()> {
    let quoted = take(input, b'<');
    let count = input.iter().take_while(|&&byte| {
        byte.is_ascii_alphabetic() || (quoted && (byte.is_ascii_digit() || matches!(byte, b'+' | b'-')))
    }).count();
    *input = &input[count..];
    (count >= 3 && (!quoted || take(input, b'>'))).then_some(())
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
