//! Proleptic Gregorian calendar arithmetic shared by libc and guest utilities.

pub mod format;
pub mod parse;
pub mod template;
mod zone;
pub use zone::TimeZone;

/// Maximum length of a TZ abbreviation, excluding its terminating NUL.
pub const TZNAME_MAX: usize = 255;

pub const SECONDS_PER_DAY: i64 = 86_400;

const WEEKDAYS: [&[u8]; 7] = [b"Sunday", b"Monday", b"Tuesday", b"Wednesday", b"Thursday", b"Friday", b"Saturday"];
const MONTHS: [&[u8]; 12] = [
    b"January", b"February", b"March", b"April", b"May", b"June", b"July", b"August",
    b"September", b"October", b"November", b"December",
];

/// A Unix timestamp split into calendar fields at UTC offset zero.
pub struct CivilTime {
    pub days: i64,
    pub year: i64,
    pub month: usize,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    /// Sunday is zero.
    pub weekday: usize,
    /// The first day of the year is zero.
    pub year_day: i64,
}

impl CivilTime {
    pub fn from_epoch(seconds: i64) -> Self {
        let days = seconds.div_euclid(SECONDS_PER_DAY);
        let within = seconds.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Self {
            days,
            year,
            month: month as usize,
            day,
            hour: within / 3600,
            minute: within % 3600 / 60,
            second: within % 60,
            weekday: (days + 4).rem_euclid(7) as usize,
            year_day: days - days_from_civil(year, 1, 1),
        }
    }
}

// Shift the calendar to March so every 400-year era has the same shape.
/// Normalize the six signed POSIX calendar fields to a wall-clock timestamp.
/// The month is zero-based and the year is relative to 1900. The result
/// counts seconds from 1970 without applying a timezone offset.
pub fn normalize_wall_time(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> i64 {
    let month = i64::from(month);
    let year = i64::from(year) + 1900 + month.div_euclid(12);
    let month_start = days_from_civil(year, month.rem_euclid(12) + 1, 1);
    let days = month_start + i64::from(day) - 1;
    days * SECONDS_PER_DAY + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
}

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Number of days in the Gregorian month (1 through 12).
pub fn month_length(year: i64, month: i64) -> i64 {
    const MONTH_LENGTHS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    MONTH_LENGTHS[(month - 1) as usize] + i64::from(month == 2 && leap(year))
}

/// Days relative to the Unix epoch for a valid proleptic Gregorian date.
/// The year must be within the range of an i64 Unix timestamp.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let within = year.rem_euclid(400);
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    era * 146_097 + 365 * within + within / 4 - within / 100 + day_of_year - 719_468
}

/// Proleptic Gregorian date for a day in the i64 Unix timestamp range.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let month_day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 { march_month + 3 } else { march_month - 9 };
    (era * 400 + year + i64::from(month <= 2), month, month_day)
}
