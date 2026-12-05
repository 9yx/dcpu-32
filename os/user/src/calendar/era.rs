//! POSIX calendar eras and their mapping to Gregorian dates.

use super::{civil_from_days, days_from_civil, leap, month_length};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Date(pub i64, pub i64, pub i64);

impl Date {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('/');
        let year = parts.next()?.parse::<i32>().ok()?;
        let month = parts.next()?.parse::<i64>().ok()?;
        let day = parts.next()?.parse::<i64>().ok()?;
        if parts.next().is_some() || year == 0 || !(1..=12).contains(&month) {
            return None;
        }
        // POSIX era dates count 1 BC as -1, omitting the astronomical year zero.
        let year = i64::from(year) + i64::from(year < 0);
        (1..=month_length(year, month)).contains(&day).then_some(Self(year, month, day))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Era<'a> {
    start: Date,
    lower: Date,
    upper: Date,
    offset: i64,
    slope: i64,
    pub name: &'a [u8],
    pub pattern: &'a [u8],
}

impl<'a> Era<'a> {
    pub(crate) fn parse(text: &'a [u8]) -> Option<Self> {
        let mut fields = text.splitn(6, |&byte| byte == b':');
        let direction = match fields.next()? {
            b"+" => 1,
            b"-" => -1,
            _ => return None,
        };
        let offset = i64::from(core::str::from_utf8(fields.next()?).ok()?.parse::<u32>().ok()?);
        let start = Date::parse(core::str::from_utf8(fields.next()?).ok()?)?;
        let end = match fields.next()? {
            b"-*" => Date(i64::MIN, 1, 1),
            b"+*" => Date(i64::MAX, 12, 31),
            date => Date::parse(core::str::from_utf8(date).ok()?)?,
        };
        let name = fields.next()?;
        let pattern = fields.next()?;
        if name.is_empty() || pattern.is_empty() {
            return None;
        }
        let slope = if end < start { -direction } else { direction };
        Some(Self { start, lower: start.min(end), upper: start.max(end), offset, slope, name, pattern })
    }

    pub(super) fn contains(self, date: Date) -> bool {
        self.lower <= date && date <= self.upper
    }

    pub(super) fn year_number(self, year: i64) -> Option<i64> {
        year.checked_sub(self.start.0)?.checked_mul(self.slope)?.checked_add(self.offset)
    }

    pub(super) fn resolve_year(
        self, number: Option<i64>, month: Option<i32>, day: Option<i32>, ordinal: Option<i32>,
    ) -> Option<i64> {
        let year = number.unwrap_or(self.offset).checked_sub(self.offset)?
            .checked_mul(self.slope)?.checked_add(self.start.0)?;
        // Keep Gregorian arithmetic within years that can be represented by tm_year.
        i32::try_from(year.checked_sub(1900)?).ok()?;
        if let Some(ordinal) = ordinal {
            if !(0..365 + i32::from(leap(year))).contains(&ordinal) {
                return None;
            }
            let (y, m, d) = civil_from_days(days_from_civil(year, 1, 1) + i64::from(ordinal));
            if month.is_some_and(|month| i64::from(month) + 1 != m)
                || day.is_some_and(|day| i64::from(day) != d)
            {
                return None;
            }
            return self.contains(Date(y, m, d)).then_some(year);
        }
        let months = month.map_or(1..=12, |month| i64::from(month) + 1..=i64::from(month) + 1);
        months.into_iter().any(|month| {
            let last = month_length(year, month);
            let first = day.map_or(1, i64::from);
            let end = day.map_or(last, i64::from);
            first <= last && Date(year, month, first) <= self.upper && self.lower <= Date(year, month, end)
        }).then_some(year)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn era_years_follow_direction_and_check_full_date_boundaries() {
        let current = Era::parse(b"+:1:2020/07/01:+*:Current:%EC %Ey").unwrap();
        assert_eq!(current.year_number(2020), Some(1));
        assert_eq!(current.resolve_year(Some(1), Some(5), Some(30), None), None);
        assert_eq!(current.resolve_year(Some(1), Some(6), Some(1), None), Some(2020));
        let countdown = Era::parse(b"-:10:1900/01/01:1909/12/31:Down:%EC %Ey").unwrap();
        assert_eq!(countdown.year_number(1903), Some(7));
        assert_eq!(countdown.resolve_year(Some(7), None, None, None), Some(1903));
        let before = Era::parse(b"+:1:-1/12/31:-*:Before:%EC %Ey").unwrap();
        assert!(before.contains(Date(0, 12, 31)));
        assert!(!before.contains(Date(1, 1, 1)));
        assert_eq!(before.resolve_year(Some(2), Some(11), Some(31), None), Some(-1));
        assert!(Era::parse(b"+:1:1900/02/29:+*:Bad:%Ey").is_none());
    }
}
