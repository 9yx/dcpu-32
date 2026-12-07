//! Locale-aware byte-oriented calendar parsing.

use core::ffi::CStr;
use crate::encoding::{case::CaseMapping, conversion::decode_utf8, Charmap};
use super::{civil_from_days, days_from_civil, leap, month_length, CivilTime, TimeZone};
use super::locale::{POSIX_TIME, TimeLocale, uses_alternate_number};

#[derive(Clone, Copy, Default)]
pub struct ParsedTime {
    pub year: Option<i32>,
    pub month: Option<i32>,
    pub day: Option<i32>,
    pub hour: Option<i32>,
    pub minute: Option<i32>,
    pub second: Option<i32>,
    pub weekday: Option<i32>,
    pub year_day: Option<i32>,
    pub offset: Option<i32>,
    pub zone: Option<ParsedZone>,
}

#[derive(Clone, Copy)]
pub enum ParsedZone {
    Utc,
    Standard,
    Daylight,
}

#[derive(Clone, Copy, Default)]
struct ParseState<'a> {
    time: ParsedTime,
    zone_match: Option<(&'a str, i64)>,
    full_year: Option<i64>,
    century: Option<(i64, bool)>,
    short_year: Option<i64>,
    era_name: Option<&'static [u8]>,
    era_pattern: Option<&'static [u8]>,
    era_year: Option<i64>,
    hour12: Option<i32>,
    pm: bool,
    template: bool,
    invalid: bool,
}

#[derive(Clone, Copy)]
struct ParseSyntax<'a> {
    zones: [&'a [u8]; 2],
    template_zone: Option<&'a TimeZone<'a>>,
    locale: &'a TimeLocale,
    space_width: fn(&[u8]) -> usize,
    literal_case: CaseMapping,
}

impl ParseSyntax<'_> {
    fn skip_space(self, input: &mut &[u8]) {
        loop {
            let width = (self.space_width)(input);
            if width == 0 {
                break;
            }
            *input = &input[width..];
        }
    }

    fn match_template_literal(self, input: &mut &[u8], format: &mut &[u8]) -> Option<()> {
        let (expected, format_width) = self.literal_case.decode(format)?;
        let (actual, input_width) = self.literal_case.decode(input)?;
        if !self.literal_case.equivalent(expected, actual) {
            return None;
        }
        *format = &format[format_width..];
        *input = &input[input_width..];
        Some(())
    }
}

/// Parse a prefix and return the remaining input. Fields use POSIX tm indices.
/// Zone names, in standard and daylight order, match the process TZ names.
pub fn parse<'a>(
    input: &'a [u8],
    pattern: &[u8],
    zones: [&[u8]; 2],
) -> Option<(ParsedTime, &'a [u8])> {
    parse_localized(input, pattern, zones, &POSIX_TIME)
}

pub fn parse_localized<'a>(
    input: &'a [u8], pattern: &[u8], zones: [&[u8]; 2], locale: &TimeLocale,
) -> Option<(ParsedTime, &'a [u8])> {
    parse_with_whitespace(input, pattern, zones, locale, portable_space_width)
}

pub(crate) fn parse_with_whitespace<'a>(
    mut input: &'a [u8], pattern: &[u8], zones: [&[u8]; 2], locale: &TimeLocale,
    space_width: fn(&[u8]) -> usize,
) -> Option<(ParsedTime, &'a [u8])> {
    let mut state = ParseState::default();
    let syntax = ParseSyntax {
        zones, template_zone: None, locale, space_width, literal_case: CaseMapping::PORTABLE,
    };
    state.directives(&mut input, pattern, syntax)?;
    Some((state.finish(locale)?, input))
}

pub enum TemplateMatch<T = ParsedTime> {
    NoMatch,
    Invalid,
    Date(T),
}

/// Match an entire DATEMSK template, ignoring case and extra whitespace.
pub fn parse_template(input: &[u8], pattern: &[u8], zones: [&[u8]; 2]) -> TemplateMatch {
    parse_template_localized(input, pattern, zones, &POSIX_TIME)
}

pub fn parse_template_localized(
    input: &[u8], pattern: &[u8], zones: [&[u8]; 2], locale: &TimeLocale,
) -> TemplateMatch {
    let syntax = ParseSyntax {
        zones, template_zone: None, locale, space_width: portable_space_width,
        literal_case: CaseMapping::PORTABLE,
    };
    match parse_template_with_syntax(input, pattern, syntax) {
        TemplateMatch::Date((time, _)) => TemplateMatch::Date(time),
        TemplateMatch::NoMatch => TemplateMatch::NoMatch,
        TemplateMatch::Invalid => TemplateMatch::Invalid,
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn parse_template_in_zone<'a>(
    input: &[u8], pattern: &[u8], zone: &'a TimeZone<'a>, locale: &'a TimeLocale,
    space_width: fn(&[u8]) -> usize, literal_case: CaseMapping,
) -> TemplateMatch<(ParsedTime, Option<(&'a str, i64)>)> {
    let syntax = ParseSyntax {
        zones: [b"", b""], template_zone: Some(zone), locale, space_width, literal_case,
    };
    parse_template_with_syntax(input, pattern, syntax)
}

fn parse_template_with_syntax<'a>(
    mut input: &[u8], pattern: &[u8], syntax: ParseSyntax<'a>,
) -> TemplateMatch<(ParsedTime, Option<(&'a str, i64)>)> {
    let mut state = ParseState { template: true, ..ParseState::default() };
    if state.directives(&mut input, pattern, syntax).is_none() {
        return TemplateMatch::NoMatch;
    }
    syntax.skip_space(&mut input);
    if !input.is_empty() {
        return TemplateMatch::NoMatch;
    }
    if state.invalid {
        return TemplateMatch::Invalid;
    }
    match state.finish(syntax.locale) {
        Some(time) => TemplateMatch::Date((time, state.zone_match)),
        None => TemplateMatch::Invalid,
    }
}

impl<'a> ParseState<'a> {
    fn directives(&mut self, input: &mut &[u8], mut format: &[u8], syntax: ParseSyntax<'a>) -> Option<()> {
        while let Some(&directive) = format.first() {
            if self.template {
                syntax.skip_space(input);
            }
            let space = (syntax.space_width)(format);
            if space != 0 {
                syntax.skip_space(input);
                format = &format[space..];
                continue;
            }
            if self.template && directive != b'%' {
                syntax.match_template_literal(input, &mut format)?;
                continue;
            }
            format = &format[1..];
            if directive != b'%' {
                literal(input, directive)?;
            } else {
                if format.first().is_some_and(|b| matches!(b, b'+' | b'0')) {
                    format = &format[1..];
                }
                let mut width = None;
                while let Some((&digit, rest)) = format.split_first().filter(|(b, _)| b.is_ascii_digit()) {
                    let current = width.unwrap_or(0_usize);
                    width = Some(current.saturating_mul(10).saturating_add(usize::from(digit - b'0')));
                    format = rest;
                }
                let alternate = format.first() == Some(&b'O');
                let era = format.first() == Some(&b'E');
                if format.first().is_some_and(|b| matches!(b, b'E' | b'O')) {
                    format = &format[1..];
                }
                let (&specifier, rest) = format.split_first()?;
                format = rest;
                let original = *input;
                let mut field = &original[..width.unwrap_or(original.len()).min(original.len())];
                if !era || !self.era_conversion(&mut field, specifier, syntax)? {
                    self.conversion(&mut field, specifier, width, syntax, alternate)?;
                }
                let consumed = width.unwrap_or(original.len()).min(original.len()) - field.len();
                *input = &original[consumed..];
            }
        }
        Some(())
    }

    fn era_conversion(
        &mut self, input: &mut &[u8], specifier: u8, syntax: ParseSyntax<'a>,
    ) -> Option<bool> {
        let locale = syntax.locale;
        if let Some(template) = locale.era_template(specifier) {
            self.directives(input, template, syntax)?;
            return Some(true);
        }
        if locale.eras.is_empty() {
            return Some(false);
        }
        match specifier {
            b'C' => {
                let name = locale.eras().map(|era| era.name)
                    .filter(|&name| self.era_name.is_none_or(|selected| selected == name))
                    .filter_map(|name| Some((name, name_prefix_len(input, name, locale.charmap)?)))
                    .max_by_key(|&(_, length)| length);
                if let Some((name, length)) = name {
                    *input = &input[length..];
                    self.era_name = Some(name);
                } else if self.era_name.is_some() {
                    return None;
                } else {
                    return Some(false);
                }
            }
            b'y' if self.era_name.is_some() || self.century.is_none() => {
                self.era_year = Some(number(input, input.len(), true)?);
            }
            b'Y' => {
                let mut best = None;
                let mut consumed = 0;
                for era in locale.eras().filter(|era| self.era_name.is_none_or(|name| era.name == name)) {
                    let mut trial = *self;
                    trial.era_name = Some(era.name);
                    trial.era_pattern = Some(era.pattern);
                    let mut remaining = *input;
                    if trial.directives(&mut remaining, era.pattern, syntax).is_some() {
                        let length = input.len() - remaining.len();
                        if length > consumed {
                            best = Some(trial);
                            consumed = length;
                        }
                    }
                }
                if let Some(trial) = best {
                    *input = &input[consumed..];
                    *self = trial;
                } else {
                    return Some(false);
                }
            }
            _ => return Some(false),
        }
        Some(true)
    }

    fn conversion(
        &mut self,
        input: &mut &[u8],
        specifier: u8,
        width: Option<usize>,
        syntax: ParseSyntax<'a>,
        alternate: bool,
    ) -> Option<()> {
        let locale = syntax.locale;
        let alternate = if alternate && uses_alternate_number(specifier) {
            locale.alternate_digits.to_bytes()
        } else {
            b""
        };
        match specifier {
            b'a' | b'A' => self.time.weekday =
                Some(match_locale_name(input, &[&locale.weekdays, &locale.short_weekdays], locale.charmap)? as i32),
            b'b' | b'B' | b'h' => self.time.month = Some(match_locale_name(input, &[
                &locale.months, &locale.short_months, &locale.standalone_months, &locale.short_standalone_months,
            ], locale.charmap)? as i32),
            b'c' => self.directives(input, locale.date_time.to_bytes(), syntax)?,
            b'C' => {
                let negative = input.first() == Some(&b'-');
                let century = number(input, width.unwrap_or(2), true)?;
                self.century = Some((century, negative));
                self.full_year = None;
            }
            b'd' | b'e' => {
                if specifier == b'e' || !alternate.is_empty() {
                    syntax.skip_space(input);
                }
                let value = number_with_alternate(input, 2, false, alternate, specifier == b'd')? as i32;
                self.time.day = Some(self.validate_range(value, 1, 31)?);
            }
            b'D' => self.directives(input, b"%m/%d/%y", syntax)?,
            b'x' => self.directives(input, locale.date.to_bytes(), syntax)?,
            b'F' => {
                self.set_year(number(input, input.len(), true)?);
                self.directives(input, b"-%m-%d", syntax)?;
            }
            b'g' | b'G' => {
                let limit = if specifier == b'g' { 2 } else { input.len() };
                number(input, width.unwrap_or(limit), true)?;
            }
            b'H' => {
                self.time.hour = Some(self.ranged(input, 0, 23, alternate)?);
                self.hour12 = None;
            }
            b'I' => self.hour12 = Some(self.ranged(input, 1, 12, alternate)?),
            b'j' => self.time.year_day = Some(self.ranged(input, 1, 366, alternate)? - 1),
            b'm' => self.time.month = Some(self.ranged(input, 1, 12, alternate)? - 1),
            b'M' => self.time.minute = Some(self.ranged(input, 0, 59, alternate)?),
            b'n' | b't' => syntax.skip_space(input),
            b'p' => self.pm = match_locale_name(input, &[&[locale.am, locale.pm]], locale.charmap)? == 1,
            b'r' => self.directives(input, locale.time_ampm.to_bytes(), syntax)?,
            b'R' => self.directives(input, b"%H:%M", syntax)?,
            b's' => self.set_epoch(number(input, input.len(), true)?)?,
            b'S' => self.time.second = Some(self.ranged(input, 0, 60, alternate)?),
            b'T' => self.directives(input, b"%H:%M:%S", syntax)?,
            b'X' => self.directives(input, locale.time.to_bytes(), syntax)?,
            b'u' => self.time.weekday = Some(self.ranged(input, 1, 7, alternate)? % 7),
            b'U' | b'W' => { self.ranged(input, 0, 53, alternate)?; }
            b'V' => { self.ranged(input, 1, 53, alternate)?; }
            b'w' => self.time.weekday = Some(self.ranged(input, 0, 6, alternate)?),
            b'y' => {
                self.short_year = Some(number_with_alternate(input, 2, true, alternate, false)?.unsigned_abs() as i64);
                self.full_year = None;
            }
            b'Y' => self.set_year(number(input, width.unwrap_or(4), true)?),
            b'z' => {
                let sign = match input.first()? {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                *input = &input[1..];
                let hour = fixed_pair(input)?;
                let minute = fixed_pair(input)?;
                if hour > 23 || minute > 59 {
                    return None;
                }
                self.time.offset = Some(sign * (hour * 3600 + minute * 60));
            }
            b'Z' => {
                if let Some(zone) = syntax.template_zone {
                    if let Some((name, west)) = zone.match_abbreviation(input) {
                        *input = &input[name.len()..];
                        self.zone_match = Some((name, west));
                        return Some(());
                    }
                }
                match match_name(input, &syntax.zones) {
                    Some(0) => self.time.zone = Some(ParsedZone::Standard),
                    Some(_) => self.time.zone = Some(ParsedZone::Daylight),
                    None if self.template => {
                        let length = input.iter().take_while(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-')
                        }).count();
                        if length == 0 {
                            return None;
                        }
                        *input = &input[length..];
                        self.invalid = true;
                    }
                    None => return None,
                }
            }
            b'%' => literal(input, b'%')?,
            _ => return None,
        }
        Some(())
    }

    fn ranged(&mut self, input: &mut &[u8], min: i32, max: i32, alternate: &[u8]) -> Option<i32> {
        let digits = max.ilog10() as usize + 1;
        let value = number_with_alternate(input, digits, false, alternate, false)? as i32;
        self.validate_range(value, min, max)
    }

    fn validate_range(&mut self, value: i32, min: i32, max: i32) -> Option<i32> {
        if (min..=max).contains(&value) {
            Some(value)
        } else if self.template {
            self.invalid = true;
            Some(min)
        } else {
            None
        }
    }

    fn set_year(&mut self, year: i64) {
        self.full_year = Some(year);
        self.century = None;
        self.short_year = None;
    }

    fn set_epoch(&mut self, seconds: i64) -> Option<()> {
        let date = CivilTime::from_epoch(seconds);
        i32::try_from(date.year - 1900).ok()?;
        self.set_year(date.year);
        self.hour12 = None;
        self.zone_match = None;
        self.time = ParsedTime {
            month: Some(date.month as i32 - 1),
            day: Some(date.day as i32),
            hour: Some(date.hour as i32),
            minute: Some(date.minute as i32),
            second: Some(date.second as i32),
            weekday: Some(date.weekday as i32),
            year_day: Some(date.year_day as i32),
            offset: Some(0),
            zone: Some(ParsedZone::Utc),
            ..ParsedTime::default()
        };
        Some(())
    }

    fn finish(mut self, locale: &TimeLocale) -> Option<ParsedTime> {
        if let Some(hour) = self.hour12 {
            self.time.hour = Some(hour % 12 + if self.pm { 12 } else { 0 });
        }
        if self.era_name.is_none() && self.century.is_some() {
            if let Some(number) = self.era_year.take() {
                self.short_year = Some(i64::try_from(number.unsigned_abs()).ok()?);
            }
        }
        let year = if self.era_name.is_some() || self.era_year.is_some() {
            locale.eras().filter(|era| {
                self.era_name.is_none_or(|name| name == era.name)
                    && self.era_pattern.is_none_or(|pattern| pattern == era.pattern)
            }).find_map(|era| {
                let number = self.era_year.or_else(|| self.full_year.and_then(|year| era.year_number(year)));
                let year = era.resolve_year(number, self.time.month, self.time.day, self.time.year_day)?;
                self.full_year.is_none_or(|full| year == full).then_some(year)
            })?
        } else if let Some(year) = self.full_year {
            year
        } else if let Some((century, negative)) = self.century {
            let digits = self.short_year.unwrap_or(0);
            century.checked_mul(100)?.checked_add(if negative { -digits } else { digits })?
        } else if let Some(last) = self.short_year {
            last + if last < 69 { 2000 } else { 1900 }
        } else {
            return Some(self.time);
        };

        self.time.year = Some(i32::try_from(year.checked_sub(1900)?).ok()?);
        self.complete_date(year);
        Some(self.time)
    }

    fn complete_date(&mut self, year: i64) {
        let first = days_from_civil(year, 1, 1);
        let days = match (self.time.month, self.time.day, self.time.year_day) {
            (Some(month), Some(day), _) if i64::from(day) <= month_length(year, i64::from(month) + 1) =>
                days_from_civil(year, i64::from(month) + 1, i64::from(day)),
            (None, None, Some(ordinal)) if ordinal < 365 + i32::from(leap(year)) => {
                let days = first + i64::from(ordinal);
                let (_, month, day) = civil_from_days(days);
                self.time.month = Some(month as i32 - 1);
                self.time.day = Some(day as i32);
                days
            }
            _ => return,
        };
        self.time.weekday.get_or_insert((days + 4).rem_euclid(7) as i32);
        self.time.year_day.get_or_insert((days - first) as i32);
    }
}

fn portable_space_width(input: &[u8]) -> usize {
    usize::from(matches!(input.first(), Some(b' ' | 9..=13)))
}

fn literal(input: &mut &[u8], byte: u8) -> Option<()> {
    *input = input.strip_prefix(&[byte])?;
    Some(())
}

fn fixed_pair(input: &mut &[u8]) -> Option<i32> {
    let pair = input.get(..2)?;
    if !pair.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(number(input, 2, false)? as i32)
}

fn number(input: &mut &[u8], width: usize, signed: bool) -> Option<i64> {
    let mut scanned = &input[..input.len().min(width)];
    let negative = signed && scanned.first() == Some(&b'-');
    if signed && matches!(scanned.first(), Some(b'+' | b'-')) {
        scanned = &scanned[1..];
    }
    let sign_bytes = input.len().min(width) - scanned.len();
    let mut count = 0;
    let mut value = 0_i64;
    for &byte in scanned.iter().take_while(|byte| byte.is_ascii_digit()) {
        let digit = i64::from(byte - b'0');
        value = value.checked_mul(10)?.checked_add(if negative { -digit } else { digit })?;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    *input = &input[sign_bytes + count..];
    Some(value)
}

fn number_with_alternate(
    input: &mut &[u8], width: usize, signed: bool, symbols: &[u8], zero_padding: bool,
) -> Option<i64> {
    if symbols.is_empty() {
        return number(input, width, signed);
    }
    let mut plain = *input;
    let fallback = number(&mut plain, width, signed);
    let fallback_len = input.len() - plain.len();
    let mut matched = match_alternate_number(input, symbols);
    if zero_padding {
        let zero = symbols.split(|&byte| byte == b';').next().filter(|zero| !zero.is_empty());
        let padded = zero.and_then(|zero| {
            let tail = input.strip_prefix(zero)?;
            let (value, length) = match_alternate_number(tail, symbols)?;
            Some((value, zero.len() + length))
        });
        if let Some(padded) = padded.filter(|&(_, length)| matched.is_none_or(|(_, previous)| length > previous)) {
            matched = Some(padded);
        }
    }
    if let Some((value, length)) = matched.filter(|&(_, length)| length >= fallback_len) {
        *input = &input[length..];
        Some(value as i64)
    } else {
        *input = plain;
        fallback
    }
}

fn match_alternate_number(input: &[u8], symbols: &[u8]) -> Option<(usize, usize)> {
    symbols.split(|&byte| byte == b';').enumerate()
        .filter(|&(_, symbol)| !symbol.is_empty() && input.starts_with(symbol))
        .map(|(value, symbol)| (value, symbol.len()))
        .max_by_key(|&(value, length)| (length, core::cmp::Reverse(value)))
}

fn match_name(input: &mut &[u8], names: &[&[u8]]) -> Option<usize> {
    let (index, name) = names.iter().enumerate()
        .filter(|&(_, name)| !name.is_empty() && input.get(..name.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name)))
        .max_by_key(|&(index, name)| (name.len(), core::cmp::Reverse(index)))?;
    *input = &input[name.len()..];
    Some(index)
}

fn match_locale_name(input: &mut &[u8], forms: &[&[&CStr]], charmap: Charmap) -> Option<usize> {
    let mut best = None;
    let mut length = 0;
    for names in forms {
        for (index, name) in names.iter().enumerate() {
            if let Some(matched) = name_prefix_len(input, name.to_bytes(), charmap).filter(|&matched| matched > length) {
                best = Some(index);
                length = matched;
            }
        }
    }
    *input = &input[length..];
    best
}

fn name_prefix_len(input: &[u8], name: &[u8], charmap: Charmap) -> Option<usize> {
    let prefix = input.get(..name.len());
    if prefix.is_some_and(|prefix| prefix.eq_ignore_ascii_case(name)) {
        return Some(name.len());
    }
    if charmap != Charmap::Utf8 {
        return prefix?.iter().zip(name).all(|(&left, &right)| {
            match (charmap.decode_byte(left), charmap.decode_byte(right)) {
                (Some(left), Some(right)) => left.to_lowercase().eq(right.to_lowercase()),
                _ => false,
            }
        }).then_some(name.len());
    }

    let mut expected = core::str::from_utf8(name).ok()?.chars().flat_map(char::to_lowercase).peekable();
    let mut consumed = 0;
    while expected.peek().is_some() {
        let (character, width) = decode_utf8(&input[consumed..]).ok()?;
        for folded in character.to_lowercase() {
            if expected.next() != Some(folded) {
                return None;
            }
        }
        consumed += width;
    }
    Some(consumed)
}
