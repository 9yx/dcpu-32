//! POSIX byte format parsing and rendering. Argument acquisition is an ABI port.
use core::{ffi::{c_void, CStr}, slice};

use crate::{encoding::encode_wide, format::{Field, Output}, EILSEQ, EINVAL, EOVERFLOW};

mod float;

const INDEX_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    UInt,
    LongLong,
    ULongLong,
    Double,
    String,
    WideString,
    Pointer,
    Count8,
    Count16,
    Count32,
    Count64,
}

#[derive(Clone, Copy)]
pub(crate) enum Argument {
    Integer(u64),
    Address(*mut c_void),
}

impl Argument {
    fn integer(self) -> u64 {
        match self {
            Self::Integer(number) => number,
            _ => unreachable!("argument validated by its conversion"),
        }
    }

    fn address(self) -> *mut c_void {
        match self {
            Self::Address(pointer) => pointer,
            _ => unreachable!("argument validated by its conversion"),
        }
    }
}

#[derive(Clone, Copy, Default)]
enum Length {
    #[default]
    Int,
    Byte,
    Short,
    Long,
    LongLong,
    Max,
    Size,
    Difference,
    LongDouble,
}

impl Length {
    fn wide(self) -> bool {
        matches!(self, Self::LongLong | Self::Max)
    }
}

#[derive(Clone, Copy)]
enum Size {
    Literal(usize),
    Argument(Option<usize>),
}

struct Spec {
    index: Option<usize>,
    width: Size,
    precision: Option<Size>,
    field: Field,
    conversion: u8,
    length: Length,
}

impl Spec {
    fn parse(input: &mut &[u8]) -> Result<Self, u32> {
        let index = position(input)?;
        let mut field = Field::default();
        while let [flag, rest @ ..] = *input {
            match flag {
                b'-' => field.left = true,
                b'+' => field.plus = true,
                b' ' => field.space = true,
                b'#' => field.alternate = true,
                b'0' => field.zero = true,
                b'\'' => (), // The C locale has no grouping.
                _ => break,
            }
            *input = rest;
        }
        let width = size(input)?;
        let precision = if let Some(rest) = input.strip_prefix(b".") {
            *input = rest;
            Some(size(input)?)
        } else {
            None
        };
        let length = match *input {
            [b'h', b'h', rest @ ..] => (Length::Byte, rest),
            [b'h', rest @ ..] => (Length::Short, rest),
            [b'l', b'l', rest @ ..] => (Length::LongLong, rest),
            [b'l', rest @ ..] => (Length::Long, rest),
            [b'j', rest @ ..] => (Length::Max, rest),
            [b'z', rest @ ..] => (Length::Size, rest),
            [b't', rest @ ..] => (Length::Difference, rest),
            [b'L', rest @ ..] => (Length::LongDouble, rest),
            _ => (Length::Int, *input),
        };
        let (&conversion, rest) = length.1.split_first().ok_or(EINVAL)?;
        let (conversion, length) = match (conversion, length.0) {
            (b'C' | b'S', Length::Int) => (conversion.to_ascii_lowercase(), Length::Long),
            (conversion, length) => (conversion, length),
        };
        *input = rest;
        Ok(Self { index, width, precision, field, conversion, length })
    }

    fn kind(&self) -> Result<Kind, u32> {
        use Kind::*;
        Ok(match (self.conversion, self.length) {
            (b'd' | b'i' | b'o' | b'u' | b'x' | b'X', Length::LongDouble) => return Err(EINVAL),
            (b'd' | b'i', length) => if length.wide() { LongLong } else { Int },
            (b'o' | b'u' | b'x' | b'X', Length::Byte | Length::Short) => Int,
            (b'o' | b'u' | b'x' | b'X', length) => if length.wide() { ULongLong } else { UInt },
            (b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A', Length::Int | Length::Long | Length::LongDouble) => Double,
            (b'c', Length::Int | Length::Long) => Int,
            (b's', Length::Int) => String,
            (b's', Length::Long) => WideString,
            (b'p', Length::Int) => Pointer,
            (b'n', Length::Byte) => Count8,
            (b'n', Length::Short) => Count16,
            (b'n', Length::LongLong | Length::Max) => Count64,
            (b'n', Length::LongDouble) => return Err(EINVAL),
            (b'n', _) => Count32,
            _ => return Err(EINVAL),
        })
    }
}

fn decimal(digits: &[u8]) -> Result<usize, u32> {
    digits.iter().try_fold(0i32, |value, digit| {
        value.checked_mul(10).and_then(|value| value.checked_add(i32::from(digit - b'0')))
            .ok_or(EOVERFLOW)
    }).map(|value| value as usize)
}

fn digit_end(input: &[u8]) -> usize {
    input.iter().position(|byte| !byte.is_ascii_digit()).unwrap_or(input.len())
}

fn position(input: &mut &[u8]) -> Result<Option<usize>, u32> {
    let end = digit_end(input);
    if end == 0 || input.get(end) != Some(&b'$') {
        return Ok(None);
    }
    let index = decimal(&input[..end])?;
    if !(1..=INDEX_LIMIT).contains(&index) {
        return Err(EINVAL);
    }
    *input = &input[end + 1..];
    Ok(Some(index - 1))
}

fn size(input: &mut &[u8]) -> Result<Size, u32> {
    if let Some(rest) = input.strip_prefix(b"*") {
        *input = rest;
        return Ok(Size::Argument(position(input)?));
    }
    let end = digit_end(input);
    let value = decimal(&input[..end])?;
    *input = &input[end..];
    Ok(Size::Literal(value))
}

struct Counted<'a, O> {
    out: &'a mut O,
    count: usize,
}

impl<O> Counted<'_, O> {
    fn add(&mut self, length: usize) -> Result<(), u32> {
        self.count = self.count.checked_add(length)
            .filter(|&count| count <= i32::MAX as usize).ok_or(EOVERFLOW)?;
        Ok(())
    }
}

impl<O: Output<Error = u32>> Output for Counted<'_, O> {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        self.add(bytes.len())?;
        self.out.bytes(bytes)
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        self.add(count)?;
        self.out.repeat(byte, count)
    }
}

fn each_spec(
    mut format: &[u8], mut bytes: impl FnMut(Item<'_>) -> Result<(), u32>,
) -> Result<(), u32> {
    while !format.is_empty() {
        let end = format.iter().position(|&byte| byte == b'%').unwrap_or(format.len());
        if end != 0 {
            bytes(Item::Bytes(&format[..end]))?;
            format = &format[end..];
        }
        if let Some(rest) = format.strip_prefix(b"%%") {
            bytes(Item::Bytes(b"%"))?;
            format = rest;
        } else if let Some(rest) = format.strip_prefix(b"%") {
            format = rest;
            bytes(Item::Conversion(Spec::parse(&mut format)?))?;
        }
    }
    Ok(())
}

enum Item<'a> {
    Bytes(&'a [u8]),
    Conversion(Spec),
}

fn kinds(format: &[u8]) -> Result<[Option<Kind>; INDEX_LIMIT], u32> {
    let mut kinds = [None; INDEX_LIMIT];
    let mut highest = 0;
    let mut sequential = false;
    let mut record = |index: Option<usize>, kind| {
        let Some(index) = index else {
            sequential = true;
            return Ok(());
        };
        if kinds[index].is_some_and(|previous| previous != kind) {
            return Err(EINVAL);
        }
        kinds[index] = Some(kind);
        highest = highest.max(index + 1);
        Ok(())
    };
    each_spec(format, |item| {
        if let Item::Conversion(spec) = item {
            if let Size::Argument(index) = spec.width {
                record(index, Kind::Int)?;
            }
            if let Some(Size::Argument(index)) = spec.precision {
                record(index, Kind::Int)?;
            }
            record(spec.index, spec.kind()?)?;
        }
        Ok(())
    })?;
    if highest != 0 && (sequential || kinds[..highest].iter().any(Option::is_none)) {
        return Err(EINVAL);
    }
    Ok(kinds)
}

/// Render byte formats. Pointers supplied by the argument port must be valid
/// for the corresponding C conversion and its precision.
pub(crate) unsafe fn format(
    format: &[u8], mut next: impl FnMut(Kind) -> Argument, out: &mut impl Output<Error = u32>,
) -> Result<i32, u32> {
    let mut positional = [Argument::Integer(0); INDEX_LIMIT];
    if format.contains(&b'$') {
        for (slot, kind) in positional.iter_mut().zip(kinds(format)?) {
            if let Some(kind) = kind {
                *slot = next(kind);
            }
        }
    }
    let mut arg = |index: Option<usize>, kind| index.map_or_else(|| next(kind), |index| positional[index]);
    let mut out = Counted { out, count: 0 };
    each_spec(format, |item| match item {
        Item::Bytes(bytes) => out.bytes(bytes),
        Item::Conversion(mut spec) => {
            let kind = spec.kind()?;
            spec.field.width = match spec.width {
                Size::Literal(value) => value,
                Size::Argument(index) => {
                    let value = arg(index, Kind::Int).integer() as i32;
                    spec.field.left |= value < 0;
                    value.unsigned_abs() as usize
                }
            };
            spec.field.precision = match spec.precision {
                Some(Size::Argument(index)) => usize::try_from(arg(index, Kind::Int).integer() as i32).ok(),
                Some(Size::Literal(value)) => Some(value),
                None => None,
            };
            let value = arg(spec.index, kind);
            unsafe { render(spec, value, kind, &mut out) }
        }
    })?;
    Ok(out.count as i32)
}

unsafe fn render(
    spec: Spec, value: Argument, kind: Kind, out: &mut Counted<'_, impl Output<Error = u32>>,
) -> Result<(), u32> {
    let field = spec.field;
    match spec.conversion {
        b'd' | b'i' => {
            let value = value.integer();
            let signed = match spec.length {
                Length::Byte => i64::from(value as i8),
                Length::Short => i64::from(value as i16),
                length if length.wide() => value as i64,
                _ => i64::from(value as i32),
            };
            field.integer(spec.conversion, signed.unsigned_abs(), signed < 0, out)
        }
        b'o' | b'u' | b'x' | b'X' => {
            let value = value.integer();
            let number = match spec.length {
                Length::Byte => u64::from(value as u8),
                Length::Short => u64::from(value as u16),
                length if length.wide() => value,
                _ => u64::from(value as u32),
            };
            field.integer(spec.conversion, number, false, out)
        }
        b'p' => field.integer(b'p', value.address() as usize as u64, false, out),
        b'c' => {
            let value = value.integer() as i32;
            let byte = if matches!(spec.length, Length::Long) {
                encode_wide(value).ok_or(EILSEQ)?
            } else {
                value as u8
            };
            field.text(&[byte], out)
        }
        b's' if kind == Kind::WideString => unsafe { wide_text(field, value.address().cast(), out) },
        b's' => field.text(unsafe { string(value.address().cast(), field.precision) }, out),
        b'n' => unsafe { store_count(value.address(), kind, out.count) },
        _ => float::write_float(field, spec.conversion, value.integer(), out),
    }
}

unsafe fn string<'a>(pointer: *const u8, precision: Option<usize>) -> &'a [u8] {
    if pointer.is_null() {
        let value = b"(null)";
        return &value[..value.len().min(precision.unwrap_or(value.len()))];
    }
    if let Some(limit) = precision {
        let mut length = 0;
        while length < limit && unsafe { pointer.add(length).read() } != 0 {
            length += 1;
        }
        unsafe { slice::from_raw_parts(pointer, length) }
    } else {
        unsafe { CStr::from_ptr(pointer.cast()) }.to_bytes()
    }
}

unsafe fn wide_text(field: Field, pointer: *const i32, out: &mut impl Output<Error = u32>) -> Result<(), u32> {
    if pointer.is_null() {
        return field.text(unsafe { string(core::ptr::null(), field.precision) }, out);
    }
    let mut length = 0;
    let limit = field.precision.unwrap_or(i32::MAX as usize);
    while length < limit {
        let value = unsafe { pointer.add(length).read() };
        if value == 0 {
            break;
        }
        encode_wide(value).ok_or(EILSEQ)?;
        length += 1;
    }
    field.render(b"", length, false, out, |out| {
        let mut buffer = [0; 128];
        let mut done = 0;
        while done < length {
            let count = buffer.len().min(length - done);
            for (index, value) in buffer[..count].iter_mut().enumerate() {
                *value = unsafe { pointer.add(done + index).read() } as u8;
            }
            out.bytes(&buffer[..count])?;
            done += count;
        }
        Ok(())
    })
}

unsafe fn store_count(pointer: *mut c_void, kind: Kind, count: usize) -> Result<(), u32> {
    if pointer.is_null() {
        return Err(EINVAL);
    }
    match kind {
        Kind::Count8 => unsafe { pointer.cast::<i8>().write(i8::try_from(count).map_err(|_| EOVERFLOW)?) },
        Kind::Count16 => unsafe { pointer.cast::<i16>().write(i16::try_from(count).map_err(|_| EOVERFLOW)?) },
        Kind::Count32 => unsafe { pointer.cast::<i32>().write(count as i32) },
        Kind::Count64 => unsafe { pointer.cast::<i64>().write(count as i64) },
        _ => unreachable!("count argument"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expect(format_string: &[u8], arguments: &[Argument], expected: &[u8]) {
        let mut arguments = arguments.iter().copied();
        let mut count = 0;
        let result = unsafe { format(format_string, |_| arguments.next().unwrap(), &mut |bytes: &[u8]| {
            assert_eq!(bytes, &expected[count..count + bytes.len()]);
            count += bytes.len();
            Ok(())
        }) };
        assert_eq!(result, Ok(expected.len() as i32));
        assert_eq!(count, expected.len());
    }

    #[test]
    fn positions_and_star_arguments_have_their_abi_order() {
        let text = b"word";
        expect(
            b"%2$0*1$.*3$x|%4$.2s|%2$#x",
            &[Argument::Integer(6), Argument::Integer(42), Argument::Integer(4),
              Argument::Address(text.as_ptr().cast_mut().cast())],
            b"  002a|wo|0x2a",
        );
        for invalid in [b"%2$d".as_slice(), b"%1$d%d", b"%1$d%1$llx", b"%1$*d"] {
            let result = unsafe { format(invalid, |_| panic!("unvalidated argument"), &mut |_: &[u8]| Ok(())) };
            assert_eq!(result, Err(EINVAL));
        }
    }

    #[test]
    fn decimal_selection_and_hexadecimal_rounding_follow_binary64() {
        for (format_string, value, bytes) in [
            (b"%+07.1f".as_slice(), -0.0f64, b"-0000.0".as_slice()),
            (b"%#.0E", 8.0, b"8.E+00"),
            (b"%.3g", 999.99, b"1e+03"),
            (b"%.4g", 0.00009998, b"9.998e-05"),
            (b"%.2g", 0.000099999, b"0.0001"),
            (b"%#.4g", 12.0, b"12.00"),
            (b"%.2a", 1.999, b"0x2.00p+0"),
            (b"%A", f64::from_bits(1), b"0X0.0000000000001P-1022"),
            (b"%08F", f64::INFINITY, b"     INF"),
        ] {
            expect(format_string, &[Argument::Integer(value.to_bits())], bytes);
        }
    }
}
