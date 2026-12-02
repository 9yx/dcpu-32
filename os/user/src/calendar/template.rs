//! Resolve an XSI getdate template using the current time and zone.

use super::{civil_from_days, days_from_civil, month_length, CivilTime, TimeZone, SECONDS_PER_DAY};
use super::parse::{ParsedTime, ParsedZone};

/// Resolve supplied fields and fill defaults using the caller's reference time.
pub fn resolve(time: &ParsedTime, now: i64, zone: &TimeZone<'_>) -> Option<i64> {
    let dst = match time.zone {
        Some(ParsedZone::Standard) => Some(false),
        Some(ParsedZone::Daylight) => Some(true),
        _ => None,
    };
    let west = match dst {
        Some(dst) => zone.resolve_wall_time(0, Some(dst))?,
        None => zone.at(now).0,
    };
    let current = CivilTime::from_epoch(now.checked_sub(west)?);
    let year = time.year.map(|year| i64::from(year) + 1900).unwrap_or_else(|| {
        current.year + i64::from(time.month.is_some_and(|month| i64::from(month) + 1 < current.month as i64))
    });
    let month = time.month.map(|month| i64::from(month) + 1)
        .unwrap_or(if time.year.is_some() { 1 } else { current.month as i64 });
    let day = time.day.map(i64::from).unwrap_or_else(|| {
        if time.month.is_some() || time.year.is_some() { 1 } else { current.day }
    });
    if !(1..=12).contains(&month) || !(1..=month_length(year, month)).contains(&day) {
        return None;
    }

    let mut days = days_from_civil(year, month, day);
    if let Some(weekday) = time.weekday {
        let shift = (i64::from(weekday) - (days + 4).rem_euclid(7)).rem_euclid(7);
        if time.day.is_some() && shift != 0 {
            return None;
        }
        days += shift;
    }

    let calendar_specified = time.year.is_some() || time.month.is_some()
        || time.day.is_some() || time.weekday.is_some();
    let time_specified = time.hour.is_some() || time.minute.is_some() || time.second.is_some();
    let hour = time.hour.map(i64::from).unwrap_or(if time_specified { 0 } else { current.hour });
    let minute = time.minute.map(i64::from).unwrap_or(if time_specified { 0 } else { current.minute });
    let second = time.second.map(i64::from).unwrap_or(if time_specified { 0 } else { current.second });
    if !calendar_specified && time_specified && hour < current.hour {
        days += 1;
    }

    // Reject a requested weekday that would overflow an explicitly selected month.
    if time.month.is_some() && civil_from_days(days).1 != month {
        return None;
    }

    let local = days.checked_mul(SECONDS_PER_DAY)?.checked_add(hour * 3600 + minute * 60 + second)?;
    match dst {
        None => zone.to_utc(local),
        Some(dst) => {
            let utc = zone.resolve_wall_time(local, Some(dst))?;
            (zone.at(utc).2 == dst).then_some(utc)
        }
    }
}
