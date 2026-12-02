//! POSIX formatted input rules, independent of the source and C varargs ABI.

use crate::{EILSEQ, EINVAL, EOVERFLOW};
use crate::float_parse::{self, Format};
mod number;

const POSITION_LIMIT: usize = 64;

pub(crate) trait Scratch<T> {
    fn clear(&mut self);
    fn push(&mut self, byte: T) -> Result<(), u32>;
    fn data(&self) -> &[T];
}

pub(crate) struct Input<T, F> {
    pull: F,
    pending: Option<T>,
    eof: bool,
    consumed: u64,
}

impl<T: Copy + Into<i32>, F: FnMut() -> Result<Option<T>, u32>> Input<T, F> {
    pub(crate) fn new(pull: F) -> Self {
        Self { pull, pending: None, eof: false, consumed: 0 }
    }

    pub(crate) fn pending(&self) -> Option<T> {
        self.pending
    }

    fn peek(&mut self) -> Result<Option<T>, u32> {
        if self.pending.is_none() && !self.eof {
            self.pending = (self.pull)()?;
            self.eof = self.pending.is_none();
        }
        Ok(self.pending)
    }

    fn consume(&mut self) {
        self.pending = None;
        self.consumed += 1;
    }

    fn skip_whitespace(&mut self) -> Result<(), u32> {
        while self.peek()?.is_some_and(whitespace) {
            self.consume();
        }
        Ok(())
    }
}

fn ascii(value: impl Into<i32>) -> u8 {
    u8::try_from(value.into()).unwrap_or(u8::MAX)
}

fn whitespace(value: impl Into<i32>) -> bool {
    matches!(ascii(value), b' ' | b'\t'..=b'\r')
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    Signed8, Signed16, Signed32, Signed64,
    Unsigned8, Unsigned16, Unsigned32, Unsigned64,
    Float, Double, Pointer,
    Bytes, Wide, AllocBytes, AllocWide,
}

impl Target {
    fn integer(self) -> (u64, bool) {
        match self {
            Self::Signed8 => (i8::MAX as u64, true),
            Self::Signed16 => (i16::MAX as u64, true),
            Self::Signed32 => (i32::MAX as u64, true),
            Self::Signed64 => (i64::MAX as u64, true),
            Self::Unsigned8 => (u8::MAX as u64, false),
            Self::Unsigned16 => (u16::MAX as u64, false),
            Self::Unsigned64 => (u64::MAX, false),
            _ => (u32::MAX as u64, false),
        }
    }
}

pub(crate) enum Value<'a, T> {
    Bits(u64),
    Text(&'a [T], bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Length { Default, Byte, Short, Long, LongLong, Max, Size, Difference, LongDouble }

struct Spec<'a, T> {
    target: Target,
    position: Option<usize>,
    suppressed: bool,
    width: usize,
    kind: u8,
    set: &'a [T],
    inverted: bool,
}

impl<'a, T: Copy + Into<i32>> Spec<'a, T> {
    fn parse(format: &mut &'a [T]) -> Result<Self, u32> {
        let first = *format;
        let digits = first.iter().take_while(|&&value| ascii(value).is_ascii_digit()).count();
        let position = if digits != 0 && first.get(digits).copied().map(ascii) == Some(b'$') {
            let position = decimal(&first[..digits])?;
            if !(1..=POSITION_LIMIT).contains(&position) {
                return Err(EINVAL);
            }
            *format = &first[digits + 1..];
            Some(position - 1)
        } else {
            None
        };
        let suppressed = take(format, b'*');
        let digits = format.iter().take_while(|&&value| ascii(value).is_ascii_digit()).count();
        let width = if digits == 0 { usize::MAX } else { decimal(&format[..digits])? };
        if width == 0 || suppressed && position.is_some() {
            return Err(EINVAL);
        }
        *format = &format[digits..];
        let allocate = take(format, b'm');
        let length = match format.first().copied().map(ascii) {
            Some(b'h') => {
                *format = &format[1..];
                if take(format, b'h') { Length::Byte } else { Length::Short }
            }
            Some(b'l') => {
                *format = &format[1..];
                if take(format, b'l') { Length::LongLong } else { Length::Long }
            }
            Some(modifier @ (b'j' | b'z' | b't' | b'L')) => {
                *format = &format[1..];
                match modifier {
                    b'j' => Length::Max,
                    b'z' => Length::Size,
                    b't' => Length::Difference,
                    _ => Length::LongDouble,
                }
            }
            _ => Length::Default,
        };
        let (&kind, tail) = format.split_first().ok_or(EINVAL)?;
        *format = tail;
        let kind = ascii(kind);
        let (kind, length) = match kind {
            b'C' | b'S' if length == Length::Default => (kind.to_ascii_lowercase(), Length::Long),
            _ => (kind, length),
        };
        let mut set = &[][..];
        let mut inverted = false;
        if kind == b'[' {
            inverted = take(format, b'^');
            let initial_close = usize::from(format.first().copied().map(ascii) == Some(b']'));
            let end = format.get(initial_close..).ok_or(EINVAL)?
                .iter().position(|&value| ascii(value) == b']').ok_or(EINVAL)? + initial_close;
            set = &format[..end];
            *format = &format[end + 1..];
        }
        let target = match kind {
            b'c' | b's' | b'[' => match (length, allocate) {
                (Length::Default, false) => Target::Bytes,
                (Length::Default, true) => Target::AllocBytes,
                (Length::Long, false) => Target::Wide,
                (Length::Long, true) => Target::AllocWide,
                _ => return Err(EINVAL),
            },
            _ if allocate => return Err(EINVAL),
            b'd' | b'i' | b'n' => integer_target(length, true)?,
            b'o' | b'u' | b'x' | b'X' => integer_target(length, false)?,
            b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => match length {
                Length::Default => Target::Float,
                Length::Long | Length::LongDouble => Target::Double,
                _ => return Err(EINVAL),
            },
            b'p' if length == Length::Default => Target::Pointer,
            _ => return Err(EINVAL),
        };
        let width = if kind == b'c' && width == usize::MAX { 1 } else { width };
        Ok(Self { target, position, suppressed, width, kind, set, inverted })
    }

    fn accepts(&self, value: T) -> bool {
        if self.kind != b'[' {
            return self.kind == b'c' || !whitespace(value);
        }
        let value = value.into();
        let mut set = self.set;
        let mut matched = false;
        while let [first, rest @ ..] = set {
            let first = (*first).into();
            if let [dash, last, tail @ ..] = rest {
                let last = (*last).into();
                if ascii(*dash) == b'-' && first <= last {
                    matched |= (first..=last).contains(&value);
                    set = tail;
                    continue;
                }
            }
            matched |= first == value;
            set = rest;
        }
        matched != self.inverted
    }
}

fn integer_target(length: Length, signed: bool) -> Result<Target, u32> {
    use Target::*;
    match (length, signed) {
        (Length::LongDouble, _) => Err(EINVAL),
        (Length::Byte, true) => Ok(Signed8),
        (Length::Byte, false) => Ok(Unsigned8),
        (Length::Short, true) => Ok(Signed16),
        (Length::Short, false) => Ok(Unsigned16),
        (Length::LongLong | Length::Max, true) => Ok(Signed64),
        (Length::LongLong | Length::Max, false) => Ok(Unsigned64),
        (_, true) => Ok(Signed32),
        (_, false) => Ok(Unsigned32),
    }
}

fn take<T: Copy + Into<i32>>(input: &mut &[T], byte: u8) -> bool {
    if input.first().copied().map(ascii) != Some(byte) {
        return false;
    }
    *input = &input[1..];
    true
}

fn decimal<T: Copy + Into<i32>>(input: &[T]) -> Result<usize, u32> {
    input.iter().try_fold(0usize, |n, &digit| {
        n.checked_mul(10).and_then(|n| n.checked_add(usize::from(ascii(digit) - b'0'))).ok_or(EOVERFLOW)
    })
}

pub(crate) fn positions<T: Copy + Into<i32>>(mut format: &[T]) -> Result<[Option<Target>; POSITION_LIMIT], u32> {
    let mut result = [None; POSITION_LIMIT];
    let mut sequential = false;
    let mut numbered = false;
    while let Some(percent) = format.iter().position(|&value| ascii(value) == b'%') {
        format = &format[percent + 1..];
        if take(&mut format, b'%') {
            continue;
        }
        let spec = Spec::parse(&mut format)?;
        if spec.suppressed {
            continue;
        }
        if let Some(position) = spec.position {
            numbered = true;
            if result[position].is_some_and(|target| target != spec.target) {
                return Err(EINVAL);
            }
            result[position] = Some(spec.target);
        } else {
            sequential = true;
        }
    }
    if sequential && numbered {
        return Err(EINVAL);
    }
    Ok(result)
}

pub(crate) struct ResultCount {
    pub assigned: i32,
    pub completed: bool,
    pub failure: Option<u32>,
}

enum Stop { Match, Input, Error(u32) }

impl From<u32> for Stop {
    fn from(error: u32) -> Self {
        Self::Error(error)
    }
}

pub(crate) fn scan<T: Copy + Into<i32>, F: FnMut() -> Result<Option<T>, u32>>(
    input: &mut Input<T, F>,
    mut format: &[T],
    scratch: &mut impl Scratch<T>,
    mut decimal: impl FnMut(Format, &[T]) -> Result<Option<u64>, u32>,
    mut assign: impl FnMut(Option<usize>, Target, Value<'_, T>) -> Result<(), u32>,
) -> ResultCount {
    let mut result = ResultCount { assigned: 0, completed: false, failure: None };
    let stopped = (|| {
        while let Some((&value, rest)) = format.split_first() {
            format = rest;
            let byte = ascii(value);
            if whitespace(value) {
                input.skip_whitespace()?;
                continue;
            }
            if byte != b'%' || take(&mut format, b'%') {
                if byte == b'%' {
                    input.skip_whitespace()?;
                }
                match input.peek()? {
                    Some(next) if next.into() == value.into() => input.consume(),
                    Some(_) => return Err(Stop::Match),
                    None => return Err(Stop::Input),
                }
                continue;
            }
            let spec = Spec::parse(&mut format)?;
            if spec.kind == b'n' {
                if !spec.suppressed {
                    assign(spec.position, spec.target, Value::Bits(input.consumed))?;
                }
                result.completed = true;
                continue;
            }
            if !matches!(spec.kind, b'c' | b'[') {
                input.skip_whitespace()?;
            }
            if input.peek()?.is_none() {
                return Err(Stop::Input);
            }

            scratch.clear();
            let mut field = number::Field { input, scratch, remaining: spec.width };
            let value = match spec.kind {
                b'c' | b's' | b'[' => {
                    field.take_while(|byte| spec.accepts(byte))?;
                    let bytes = field.scratch.data();
                    if bytes.is_empty() {
                        return Err(Stop::Match);
                    }
                    if spec.kind == b'c' && bytes.len() < spec.width {
                        return Err(Stop::Match);
                    }
                    if matches!(spec.target, Target::Bytes | Target::AllocBytes)
                        && bytes.iter().any(|&value| u8::try_from(value.into()).is_err())
                    {
                        return Err(Stop::Error(EILSEQ));
                    }
                    Value::Text(bytes, spec.kind != b'c')
                }
                b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
                    field.floating()?;
                    let bytes = field.scratch.data();
                    let subject = float_parse::subject(bytes).filter(|token| token.end == bytes.len())
                        .ok_or(Stop::Match)?;
                    let format = if spec.target == Target::Float { Format::Single } else { Format::Double };
                    let start = subject.start;
                    let parsed = if subject.is_decimal() { decimal(format, &bytes[start..])? } else { None };
                    let (bits, _) = format.bits(subject, || parsed).ok_or(Stop::Match)?;
                    Value::Bits(bits)
                }
                _ => {
                    let base = match spec.kind {
                        b'i' => 0,
                        b'o' => 8,
                        b'p' | b'x' | b'X' => 16,
                        _ => 10,
                    };
                    field.integer(base)?;
                    let bytes = field.scratch.data();
                    let (max, signed) = spec.target.integer();
                    let converted = crate::integer::scan(|index| bytes.get(index).copied().map_or(0, ascii), base, max, signed)
                        .filter(|value| value.consumed > 0 && value.consumed == bytes.len())
                        .ok_or(Stop::Match)?;
                    Value::Bits(converted.value)
                }
            };
            if !spec.suppressed {
                assign(spec.position, spec.target, value)?;
                result.assigned = result.assigned.checked_add(1).ok_or(EOVERFLOW)?;
            }
            result.completed = true;
        }
        Ok(())
    })();
    match stopped {
        Err(Stop::Input) if !result.completed => result.assigned = -1,
        Err(Stop::Error(error)) => {
            result.failure = Some(error);
            if !result.completed {
                result.assigned = -1;
            }
        }
        _ => {}
    }
    result
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use self::std::vec::Vec;

    impl<T> Scratch<T> for Vec<T> {
        fn clear(&mut self) { Vec::clear(self); }
        fn push(&mut self, byte: T) -> Result<(), u32> {
            Vec::push(self, byte);
            Ok(())
        }
        fn data(&self) -> &[T] { self }
    }

    fn input(bytes: &[u8]) -> Input<u8, impl FnMut() -> Result<Option<u8>, u32> + '_> {
        let mut bytes = bytes.iter().copied();
        Input::new(move || Ok(bytes.next()))
    }

    #[test]
    fn incomplete_numeric_prefixes_leave_only_the_conflicting_byte_unread() {
        for (text, format, count, pending) in [
            (b"100er".as_slice(), b"%f".as_slice(), 4, Some(b'r')),
            (b"0xg", b"%i", 2, Some(b'g')),
            (b"INFINx", b"%lf", 5, Some(b'x')),
            (b"NAN(a!x", b"%f", 5, Some(b'!')),
            (b"+", b"%u", 1, None),
            (b"ab", b"%3c", 2, None),
        ] {
            let mut input = input(text);
            let result = scan(&mut input, format, &mut Vec::new(), |fmt, data| Ok(fmt.decimal(data)), |_, _, _| panic!("no assignment"));
            assert_eq!(result.assigned, 0, "{text:?}");
            assert_eq!(result.failure, None);
            assert_eq!(input.consumed, count);
            assert_eq!(input.pending(), pending);
        }
    }

    #[test]
    fn whitespace_width_and_text_count_track_consumed_input() {
        let mut input = input(b"  9:abc!");
        let mut values = 0;
        let result = scan(&mut input, b"%*d:%3[a-c]%n", &mut Vec::new(), |fmt, data| Ok(fmt.decimal(data)), |pos, target, value| {
            assert_eq!(pos, None);
            match (target, value) {
                (Target::Bytes, Value::Text(b"abc", true)) |
                (Target::Signed32, Value::Bits(7)) => values += 1,
                _ => panic!("unexpected assignment"),
            }
            Ok(())
        });
        assert_eq!(values, 2);
        assert_eq!(result.assigned, 1);
        assert_eq!(input.consumed, 7);
        assert_eq!(input.peek(), Ok(Some(b'!')));
    }

    #[test]
    fn wide_literals_and_scansets_use_whole_codes() {
        let data = [0x1025i32, 0x401, 0x402, 0x23];
        let mut source = data.into_iter();
        let mut input = Input::new(|| Ok(source.next()));
        let mut format = b"_%2l[_-_]%n".map(i32::from);
        format[0] = 0x1025;
        format[5] = 0x401;
        format[7] = 0x402;
        let mut assignments = 0;
        let result = scan(&mut input, &format, &mut Vec::new(), |_, _| unreachable!(), |_, target, value| {
            match (target, value) {
                (Target::Wide, Value::Text([0x401, 0x402], true)) |
                (Target::Signed32, Value::Bits(3)) => assignments += 1,
                _ => panic!("unexpected assignment"),
            }
            Ok(())
        });
        assert_eq!(assignments, 2);
        assert_eq!(result.assigned, 1);
        assert_eq!(input.peek(), Ok(Some(0x23)));
    }

    #[test]
    fn numbered_arguments_keep_their_types_and_reject_mixing() {
        let positions = positions(b"%2$lf %*s %1$hhu").unwrap();
        assert_eq!(positions[..2], [Some(Target::Unsigned8), Some(Target::Double)]);
        assert!(super::positions(b"%1$d %d").is_err());
        assert!(super::positions(b"%1$d %1$Lf").is_err());
    }
}
