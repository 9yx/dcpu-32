//! POSIX sort keys and comparison.
/// Internal option used by the shell to request a permutation of raw pathnames.
pub const PATHNAME_ORDER_OPTION: &[u8] = b"--dcpu32-pathname-order";

use core::{cmp::Ordering, ops::Range};
use dcpu32_user::encoding::conversion::LocaleCodeset;
use crate::tabs::Character;

const BLANKS: u8 = 1 << 0;
const DICTIONARY: u8 = 1 << 1;
const FOLD: u8 = 1 << 2;
const PRINTABLE: u8 = 1 << 3;
const NUMERIC: u8 = 1 << 4;
const REVERSE: u8 = 1 << 5;

#[derive(Clone, Copy, Default)]
pub struct Modifiers(u8);

impl Modifiers {
    pub fn add(&mut self, flag: u8) -> bool {
        self.0 |= match flag {
            b'b' => BLANKS,
            b'd' => DICTIONARY,
            b'f' => FOLD,
            b'i' => PRINTABLE,
            b'n' => NUMERIC,
            b'r' => REVERSE,
            _ => return false,
        };
        true
    }

    fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    pub fn uses_locale_blanks(self) -> bool {
        self.0 & (BLANKS | NUMERIC) != 0
    }

    pub fn numeric(self) -> bool {
        self.has(NUMERIC)
    }

    pub fn text(self) -> Option<TextModifiers> {
        (self.0 & (DICTIONARY | PRINTABLE | FOLD) != 0).then(|| TextModifiers {
            dictionary: self.has(DICTIONARY),
            printable: self.has(PRINTABLE),
            fold: self.has(FOLD),
        })
    }

    fn direction(self, order: Ordering) -> Ordering {
        if self.has(REVERSE) { order.reverse() } else { order }
    }

    fn compare(self, left: &[u8], right: &[u8], order: &Order<'_>) -> Ordering {
        let order = if self.numeric() {
            let parse = |text| Decimal::parse(order.strip_blanks(text), order.numeric);
            parse(left).cmp(parse(right), order.numeric.thousands)
        } else if let Some(modifiers) = self.text() {
            order.text.expect("text key comparison requires a locale adapter").compare(left, right, modifiers)
        } else {
            (order.collate)(left, right)
        };
        self.direction(order)
    }
}

pub struct TextModifiers {
    pub dictionary: bool,
    pub printable: bool,
    pub fold: bool,
}

pub trait TextKeyOrder {
    /// Reserve storage for a line before it can enter the sort or merge.
    fn reserve(&self, bytes: usize) -> Result<(), u32>;

    fn compare(&self, left: &[u8], right: &[u8], modifiers: TextModifiers) -> Ordering;
}

#[derive(Clone, Copy)]
struct Position {
    field: usize,
    character: usize,
}

pub struct Key {
    start: Position,
    end: Option<Position>,
    local: Modifiers,
    skip_start: bool,
    skip_end: bool,
}

impl Key {
    pub fn uses_numeric(&self) -> bool {
        self.local.numeric()
    }

    pub fn uses_text(&self) -> bool {
        self.local.text().is_some()
    }

    pub fn parse(spec: &[u8]) -> Option<Self> {
        let mut parts = spec.split(|&byte| byte == b',');
        let (start, start_flags) = position(parts.next()?, 1)?;
        let (end, end_flags) = if let Some(part) = parts.next() {
            let (end, flags) = position(part, 0)?;
            (Some(end), flags)
        } else {
            (None, Modifiers::default())
        };
        if parts.next().is_some() || start.character == 0 {
            return None;
        }
        Some(Self {
            start,
            end,
            local: Modifiers(start_flags.0 | end_flags.0),
            skip_start: start_flags.has(BLANKS),
            skip_end: end_flags.has(BLANKS),
        })
    }

    fn extract<'a>(&self, line: &'a [u8], order: &Order<'_>) -> &'a [u8] {
        let bounds = |position: Position, skip: bool| {
            let mut field = order.field_range(line, position.field);
            if skip {
                field.start += order.span(&line[field.clone()], true);
            }
            field
        };
        let global_skip = self.local.0 == 0 && order.modifiers.has(BLANKS);
        let first = bounds(self.start, self.skip_start || global_skip);
        let start = first.start + order.codeset.byte_offset(&line[first.start..], self.start.character - 1);
        let end = match self.end {
            None => line.len(),
            Some(position) => {
                let last = bounds(position, self.skip_end || global_skip);
                if position.character == 0 {
                    last.end
                } else {
                    last.start + order.codeset.byte_offset(&line[last.start..], position.character)
                }
            }
        };
        line.get(start..end).unwrap_or_default()
    }
}

fn position(spec: &[u8], default_character: usize) -> Option<(Position, Modifiers)> {
    let (field, rest) = number(spec)?;
    if field == 0 {
        return None;
    }
    let (character, flags) = match rest.strip_prefix(b".") {
        Some(rest) => number(rest)?,
        None => (default_character, rest),
    };
    let mut modifiers = Modifiers::default();
    for &flag in flags {
        if !modifiers.add(flag) {
            return None;
        }
    }
    Some((Position { field, character }, modifiers))
}

fn number(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let number = bytes[..digits].iter().try_fold(0usize, |value, &byte| {
        value.checked_mul(10)?.checked_add(usize::from(byte - b'0'))
    })?;
    Some((number, &bytes[digits..]))
}

/// Centralize the final tie-break and key equality so check, sort and merge agree.
pub type Collate<'a> = dyn Fn(&[u8], &[u8]) -> Ordering + 'a;

/// Total ordering of whole lines for sort and comm. Key equality uses the locale alone.
pub fn compare_lines(left: &[u8], right: &[u8], collate: &Collate<'_>) -> Ordering {
    collate(left, right).then_with(|| left.cmp(right))
}

#[derive(Clone, Copy)]
pub struct NumericSymbols<'a> {
    pub radix: u8,
    pub thousands: &'a [u8],
}

impl NumericSymbols<'_> {
    pub const POSIX: Self = Self { radix: b'.', thousands: b"" };
}

pub struct Order<'a> {
    pub modifiers: Modifiers,
    pub separator: Option<&'a [u8]>,
    pub keys: &'a [Key],
    pub unique: bool,
    pub collate: &'a Collate<'a>,
    pub codeset: LocaleCodeset,
    pub decode: &'a dyn Fn(&[u8]) -> Option<Character>,
    pub numeric: NumericSymbols<'a>,
    pub text: Option<&'a dyn TextKeyOrder>,
}

impl Order<'_> {
    pub fn reserve_text(&self, bytes: usize) -> Result<(), u32> {
        self.text.map_or(Ok(()), |text| text.reserve(bytes))
    }

    fn span(&self, line: &[u8], blanks: bool) -> usize {
        let mut offset = 0;
        while offset < line.len() {
            let character = (self.decode)(&line[offset..]).unwrap_or(Character::UNDECODED);
            if character.blank != blanks { break; }
            offset += character.bytes;
        }
        offset
    }

    fn strip_blanks<'a>(&self, line: &'a [u8]) -> &'a [u8] {
        &line[self.span(line, true)..]
    }

    fn field_range(&self, line: &[u8], field: usize) -> Range<usize> {
        let mut start = 0;
        if let Some(separator) = self.separator {
            for (index, part) in crate::fields::split(line, Some(separator)).enumerate() {
                let end = start + part.len();
                if index + 1 == field {
                    return start..end;
                }
                start = end + separator.len();
            }
            return line.len()..line.len();
        }
        for index in 1..=field {
            let data = start + self.span(&line[start..], true);
            let end = data + self.span(&line[data..], false);
            if index == field {
                return start..end;
            }
            if end == line.len() {
                break;
            }
            // The next field includes the preceding sequence of blanks.
            start = end;
        }
        line.len()..line.len()
    }

    pub fn compare(&self, left: &[u8], right: &[u8]) -> Ordering {
        let order = if self.keys.is_empty() {
            let key = |line| if self.modifiers.has(BLANKS) { self.strip_blanks(line) } else { line };
            self.modifiers.compare(key(left), key(right), self)
        } else {
            self.keys.iter().map(|key| {
                let modifiers = if key.local.0 == 0 { self.modifiers } else { key.local };
                let extract = |line| key.extract(line, self);
                modifiers.compare(extract(left), extract(right), self)
            }).find(|&order| order != Ordering::Equal).unwrap_or(Ordering::Equal)
        };
        if order == Ordering::Equal && !self.unique {
            self.modifiers.direction(compare_lines(left, right, self.collate))
        } else {
            order
        }
    }
}

struct Decimal<'a> {
    negative: bool,
    integer: &'a [u8],
    integer_digits: usize,
    fraction: &'a [u8],
}

impl<'a> Decimal<'a> {
    fn parse(text: &'a [u8], symbols: NumericSymbols<'_>) -> Self {
        let (negative, text) = match text.strip_prefix(b"-") {
            Some(magnitude) => (true, magnitude),
            None => (false, text),
        };
        let mut end = 0;
        let mut start = None;
        let mut integer_digits = 0;
        while let Some(&digit) = text.get(end).filter(|byte| byte.is_ascii_digit()) {
            if digit != b'0' || start.is_some() {
                start.get_or_insert(end);
                integer_digits += 1;
            }
            end += 1;
            // A grouping separator has digits on both sides and occurs only in the integer part.
            if !symbols.thousands.is_empty()
                && text[end..].strip_prefix(symbols.thousands)
                    .and_then(|tail| tail.first()).is_some_and(u8::is_ascii_digit)
            {
                end += symbols.thousands.len();
            }
        }
        let integer = &text[start.unwrap_or(end)..end];
        let fraction = text[end..].strip_prefix(&[symbols.radix]).unwrap_or_default();
        let digits = fraction.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let length = fraction[..digits].iter().rposition(|&byte| byte != b'0').map_or(0, |i| i + 1);
        let fraction = &fraction[..length];
        Self { negative: negative && (integer_digits != 0 || !fraction.is_empty()),
            integer, integer_digits, fraction }
    }

    fn cmp(self, other: Self, thousands: &[u8]) -> Ordering {
        let magnitude = || self.integer_digits.cmp(&other.integer_digits)
            .then_with(|| {
                if thousands.is_empty() {
                    self.integer.cmp(other.integer)
                } else {
                    digits(self.integer, thousands).cmp(digits(other.integer, thousands))
                }
            })
            .then_with(|| self.fraction.cmp(other.fraction));
        match (self.negative, other.negative) {
            (true, true) => magnitude().reverse(),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => magnitude(),
        }
    }
}

fn digits<'a>(mut text: &'a [u8], thousands: &'a [u8]) -> impl Iterator<Item = u8> + 'a {
    core::iter::from_fn(move || {
        let (&digit, rest) = text.split_first()?;
        text = rest.strip_prefix(thousands)
            .filter(|tail| tail.first().is_some_and(u8::is_ascii_digit)).unwrap_or(rest);
        Some(digit)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_compare_without_bounded_arithmetic() {
        let parse = |text| Decimal::parse(text, NumericSymbols::POSIX);
        let values: &[&[u8]] = &[b"-1000000000000000000000000000001", b"-1.01", b"-.3", b"-.01",
            b"-0.000", b".000001", b".12", b".1200001", b"10", b"99999999999999999999999999999"];
        for pair in values.windows(2) {
            assert_eq!(parse(pair[0]).cmp(parse(pair[1]), b""), Ordering::Less);
        }
        assert_eq!(parse(b"-000.00").cmp(parse(b"none"), b""), Ordering::Equal);
        assert_eq!(parse(b"1.300text").cmp(parse(b"001.3"), b""), Ordering::Equal);
    }

    #[test]
    fn grouped_digits_and_radix_are_exact() {
        let symbols = NumericSymbols { radix: b',', thousands: "\u{a0}".as_bytes() };
        let cmp = |left, right| Decimal::parse(left, symbols).cmp(Decimal::parse(right, symbols), symbols.thousands);
        assert_eq!(cmp("00\u{a0}012\u{a0}345,600suffix".as_bytes(), b"12345,6"), Ordering::Equal);
        assert_eq!(cmp("-999\u{a0}000,01".as_bytes(), "-999\u{a0}000,1".as_bytes()), Ordering::Greater);
        assert_eq!(cmp("1\u{a0}\u{a0}000".as_bytes(), b"1"), Ordering::Equal);
        assert_eq!(cmp("1,2\u{a0}345".as_bytes(), b"1,2"), Ordering::Equal);
    }

    #[test]
    fn field_blanks_and_local_overrides_are_independent() {
        let keys = [Key::parse(b"2.2b,2.2b").unwrap()];
        let codeset = LocaleCodeset::named(b"ISO-8859-1").unwrap();
        let decode = |bytes: &[u8]| Some(Character { blank: matches!(bytes[0], b' ' | b'\t'), ..Character::UNDECODED });
        let order = Order { keys: &keys, modifiers: Modifiers(REVERSE), separator: None, unique: true, collate: &<[u8]>::cmp, codeset, decode: &decode, numeric: NumericSymbols::POSIX, text: None };
        assert_eq!(order.compare(b"z    ax", b"a by"), Ordering::Less);
        assert_eq!(order.compare(b"z\tax", b"a ax"), Ordering::Equal);
        assert_eq!(order.field_range(b"word \t", 2), 4..6);
        assert_eq!(order.field_range(b"word \t", 3), 6..6);
        let keys = [Key::parse(b"2,2").unwrap()];
        let order = Order { keys: &keys, modifiers: Modifiers::default(), separator: Some(b":"), unique: true, collate: &<[u8]>::cmp, codeset, decode: &decode, numeric: NumericSymbols::POSIX, text: None };
        assert_eq!(order.compare(b"z::x", b"a:a:y"), Ordering::Less);
        assert_eq!(order.compare(b"z::x", b"a::y"), Ordering::Equal);
    }
}
