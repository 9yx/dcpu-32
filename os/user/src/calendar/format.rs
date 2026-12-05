//! Locale-aware calendar formatting.

use crate::{encoding::Charmap, format::{Field, Output}};
use crate::{EINVAL, ERANGE};
use super::{civil_from_days, days_from_civil};
use super::era::Date;
use super::locale::{POSIX_TIME, TimeLocale, uses_alternate_number};

#[derive(Clone, Copy)]
pub enum CalendarField { Year, Month, Day, Hour, Minute, Second, Weekday, YearDay }

/// Read only the fields used by the current conversion.
pub trait CalendarFields {
    /// Year is absolute, month is one-based, weekday and year day are zero-based.
    fn get(&self, field: CalendarField) -> i64;
    fn epoch(&self) -> Result<i64, u32>;
    fn offset(&self) -> Option<i64>;
    fn zone(&self) -> &[u8];
}

pub fn format(
    out: &mut impl Output<Error = u32>,
    pattern: &[u8],
    time: &impl CalendarFields,
) -> Result<(), u32> {
    format_localized(out, pattern, time, &POSIX_TIME)
}

pub fn format_localized(
    out: &mut impl Output<Error = u32>,
    pattern: &[u8],
    time: &impl CalendarFields,
    locale: &TimeLocale,
) -> Result<(), u32> {
    render(out, pattern, time, locale, Output::bytes)
}

struct WideOutput<F>(F, bool);

impl<F: FnMut(&[i32]) -> Result<(), u32>> Output for WideOutput<F> {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        let mut wide = [0; 32];
        if self.1 {
            let text = core::str::from_utf8(bytes).map_err(|_| crate::EILSEQ)?;
            let mut chars = text.chars();
            loop {
                let mut count = 0;
                for (slot, character) in wide.iter_mut().zip(chars.by_ref()) {
                    *slot = character as i32;
                    count += 1;
                }
                if count == 0 { return Ok(()); }
                (self.0)(&wide[..count])?;
            }
        }
        for chunk in bytes.chunks(wide.len()) {
            for (dst, &src) in wide.iter_mut().zip(chunk) {
                *dst = i32::from(src);
            }
            (self.0)(&wide[..chunk.len()])?;
        }
        Ok(())
    }
}

pub fn format_wide(
    out: impl FnMut(&[i32]) -> Result<(), u32>,
    pattern: &[i32],
    time: &impl CalendarFields,
) -> Result<(), u32> {
    format_wide_localized(out, pattern, time, &POSIX_TIME)
}

pub fn format_wide_localized(
    out: impl FnMut(&[i32]) -> Result<(), u32>,
    pattern: &[i32],
    time: &impl CalendarFields,
    locale: &TimeLocale,
) -> Result<(), u32> {
    let locale = locale.unicode_view();
    render(&mut WideOutput(out, !core::ptr::eq(locale, &POSIX_TIME)), pattern, time, locale,
        |out, literal| (out.0)(literal))
}

fn syntax(value: impl Into<i32>) -> u8 {
    u8::try_from(value.into()).unwrap_or(u8::MAX)
}

fn render<T: Copy + Into<i32>, O: Output<Error = u32>>(
    out: &mut O,
    mut pattern: &[T],
    time: &impl CalendarFields,
    locale: &TimeLocale,
    literal: impl Fn(&mut O, &[T]) -> Result<(), u32>,
) -> Result<(), u32> {
    use CalendarField::*;
    while let Some(percent) = pattern.iter().position(|&value| syntax(value) == b'%') {
        literal(out, &pattern[..percent])?;
        let (&first, mut tail) = pattern[percent + 1..].split_first().ok_or(EINVAL)?;
        let mut conversion = syntax(first);
        let mut width = None;
        let mut expanded = false;
        let mut standalone = false;
        let mut era = false;
        if matches!(conversion, b'+' | b'0') {
            expanded = conversion == b'+';
            let digits = tail.iter().take_while(|&&value| syntax(value).is_ascii_digit()).count();
            if digits == 0 {
                return Err(EINVAL);
            }
            width = Some(tail[..digits].iter().try_fold(0_usize, |n, &digit| {
                n.checked_mul(10).and_then(|n| n.checked_add(usize::from(syntax(digit) - b'0'))).ok_or(ERANGE)
            })?);
            let (&specifier, rest) = tail[digits..].split_first().ok_or(EINVAL)?;
            conversion = syntax(specifier);
            tail = rest;
            if !matches!(conversion, b'C' | b'F' | b'G' | b'Y') {
                return Err(EINVAL);
            }
        } else if matches!(conversion, b'E' | b'O') {
            standalone = conversion == b'O';
            era = conversion == b'E';
            let (&specifier, rest) = tail.split_first().ok_or(EINVAL)?;
            conversion = syntax(specifier);
            tail = rest;
        }

        let get = |field| time.get(field);
        if era {
            if let Some(template) = locale.era_template(conversion) {
                format_localized(out, template, time, locale)?;
                pattern = tail;
                continue;
            }
            if matches!(conversion, b'C' | b'y' | b'Y') && !locale.eras.is_empty() {
                let date = Date(get(Year), get(Month), get(Day));
                if let Some(era) = locale.eras().find(|era| era.contains(date)) {
                    match conversion {
                        b'C' => out.bytes(era.name)?,
                        b'y' => number(out, era.year_number(date.0).ok_or(ERANGE)?, 0)?,
                        b'Y' => format_localized(out, era.pattern, time, locale)?,
                        _ => unreachable!(),
                    }
                    pattern = tail;
                    continue;
                }
            }
        }
        let alternate = |value| {
            if !standalone || !uses_alternate_number(conversion) || locale.alternate_digits.is_empty() {
                return None;
            }
            locale.alternate_digits.to_bytes().split(|&byte| byte == b';')
                .nth(usize::try_from(value).ok()?).filter(|symbol| !symbol.is_empty())
        };
        let number = |out: &mut O, value, width| match alternate(value) {
            Some(symbol) => out.bytes(symbol),
            None => number(out, value, width),
        };
        match conversion {
            b'a' | b'A' => {
                let names = if conversion == b'a' { &locale.short_weekdays } else { &locale.weekdays };
                let name = names.get(get(Weekday) as usize).ok_or(EINVAL)?;
                out.bytes(name.to_bytes())?;
            }
            b'b' | b'B' | b'h' => {
                let month = get(Month).checked_sub(1).ok_or(EINVAL)?;
                let names = match (standalone, conversion) {
                    (true, b'B') => &locale.standalone_months,
                    (true, _) => &locale.short_standalone_months,
                    (false, b'B') => &locale.months,
                    (false, _) => &locale.short_months,
                };
                let name = names.get(month as usize).ok_or(EINVAL)?;
                out.bytes(name.to_bytes())?;
            }
            b'c' => format_localized(out, locale.date_time.to_bytes(), time, locale)?,
            b'C' => year(out, get(Year) / 100, 2, width, expanded)?,
            b'd' | b'e' => {
                let day = get(Day);
                if let Some(symbol) = alternate(day) {
                    let single = if locale.charmap == Charmap::Utf8 {
                        core::str::from_utf8(symbol).map_err(|_| crate::EILSEQ)?.chars().nth(1).is_none()
                    } else {
                        symbol.len() == 1
                    };
                    if single {
                        let fill = if conversion == b'd' { alternate(0).unwrap_or(b" ") } else { b" " };
                        out.bytes(fill)?;
                    }
                    out.bytes(symbol)?;
                } else if conversion == b'd' {
                    number(out, day, 2)?;
                } else {
                    Field { width: 2, ..Field::default() }.integer(b'd', day.unsigned_abs(), day < 0, out)?;
                }
            }
            b'D' => format(out, b"%m/%d/%y", time)?,
            b'x' => format_localized(out, locale.date.to_bytes(), time, locale)?,
            b'F' => {
                year(out, get(Year), 4, width.map(|n| n.saturating_sub(6)), expanded)?;
                format(out, b"-%m-%d", time)?;
            }
            b'g' => number(out, iso_week(time)?.0.rem_euclid(100), 2)?,
            b'G' => year(out, iso_week(time)?.0, 4, width, expanded)?,
            b'H' => number(out, get(Hour), 2)?,
            b'I' => number(out, (get(Hour).rem_euclid(12) + 11) % 12 + 1, 2)?,
            b'j' => number(out, get(YearDay).checked_add(1).ok_or(EINVAL)?, 3)?,
            b'm' => number(out, get(Month), 2)?,
            b'M' => number(out, get(Minute), 2)?,
            b'n' => out.bytes(b"\n")?,
            b'p' => out.bytes(if get(Hour) < 12 { locale.am.to_bytes() } else { locale.pm.to_bytes() })?,
            b'r' => format_localized(out, locale.time_ampm.to_bytes(), time, locale)?,
            b'R' => format(out, b"%H:%M", time)?,
            b's' => number(out, time.epoch()?, 0)?,
            b'S' => number(out, get(Second), 2)?,
            b't' => out.bytes(b"\t")?,
            b'T' => format(out, b"%H:%M:%S", time)?,
            b'X' => format_localized(out, locale.time.to_bytes(), time, locale)?,
            b'u' => number(out, iso_weekday(get(Weekday)), 0)?,
            b'U' => number(out, week_offset(get(YearDay), get(Weekday), 7)?, 2)?,
            b'V' => number(out, iso_week(time)?.1, 2)?,
            b'w' => number(out, get(Weekday), 0)?,
            b'W' => number(out, week_offset(get(YearDay), iso_weekday(get(Weekday)), 8)?, 2)?,
            b'y' => number(out, get(Year).rem_euclid(100), 2)?,
            b'Y' => year(out, get(Year), 4, width, expanded)?,
            b'z' => {
                if let Some(offset) = time.offset() {
                    let minutes = (offset.unsigned_abs() / 60) as i64;
                    out.bytes(if offset < 0 { b"-" } else { b"+" })?;
                    number(out, minutes / 60, 2)?;
                    number(out, minutes % 60, 2)?;
                }
            }
            b'Z' => out.bytes(time.zone())?,
            b'%' => out.bytes(b"%")?,
            _ => return Err(EINVAL),
        }
        pattern = tail;
    }
    literal(out, pattern)
}

fn week_offset(day: i64, weekday: i64, anchor: i64) -> Result<i64, u32> {
    day.checked_add(anchor).and_then(|n| n.checked_sub(weekday))
        .map(|n| n / 7).ok_or(EINVAL)
}

fn iso_weekday(day: i64) -> i64 { if day == 0 { 7 } else { day } }

fn iso_week(time: &impl CalendarFields) -> Result<(i64, i64), u32> {
    let year = time.get(CalendarField::Year);
    let day = time.get(CalendarField::YearDay);
    let weekday = time.get(CalendarField::Weekday);
    if !(-300_000_000_000..=300_000_000_000).contains(&year)
        || !(0..=365).contains(&day) || !(0..=6).contains(&weekday) {
        return Err(EINVAL);
    }
    let thursday = days_from_civil(year, 1, 1) + day + 4 - iso_weekday(weekday);
    let week_year = civil_from_days(thursday).0;
    Ok((week_year, (thursday - days_from_civil(week_year, 1, 1)) / 7 + 1))
}

fn number(out: &mut impl Output<Error = u32>, value: i64, width: usize) -> Result<(), u32> {
    Field { width, zero: true, ..Field::default() }
        .integer(b'd', value.unsigned_abs(), value < 0, out)
}

fn year(
    out: &mut impl Output<Error = u32>,
    value: i64,
    default: usize,
    width: Option<usize>,
    expanded: bool,
) -> Result<(), u32> {
    let width = width.unwrap_or(default);
    let magnitude = value.unsigned_abs();
    let digits = magnitude.checked_ilog10().unwrap_or(0) as usize + 1;
    Field { width, zero: true, plus: expanded && width.max(digits) > default, ..Field::default() }
        .integer(b'd', magnitude, value < 0, out)
}
