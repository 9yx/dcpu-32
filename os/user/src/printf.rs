//! POSIX format parsing and rendering. Argument acquisition is an ABI port.
use core::{ffi::{c_void, CStr}, slice};

use crate::{encoding::{multibyte::{decode, encode}, Charmap}, format::{DigitGroups, Field, NumericLocale, Output}, EILSEQ, EINVAL, EOVERFLOW};

mod float;
pub(crate) use float::with_fixed_decimal;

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
    grouped: bool,
    length: Length,
}

impl Spec {
    fn parse<T: Copy + Into<i32>>(input: &mut &[T]) -> Result<Self, u32> {
        let index = position(input)?;
        let mut field = Field::default();
        let mut grouped = false;
        while let [flag, rest @ ..] = *input {
            match ascii(*flag) {
                b'-' => field.left = true,
                b'+' => field.plus = true,
                b' ' => field.space = true,
                b'#' => field.alternate = true,
                b'0' => field.zero = true,
                b'\'' => grouped = true,
                _ => break,
            }
            *input = rest;
        }
        let width = size(input)?;
        let precision = if take(input, b'.') {
            Some(size(input)?)
        } else {
            None
        };
        let length = match input.first().copied().map(ascii) {
            Some(b'h') => {
                *input = &input[1..];
                if take(input, b'h') { Length::Byte } else { Length::Short }
            }
            Some(b'l') => {
                *input = &input[1..];
                if take(input, b'l') { Length::LongLong } else { Length::Long }
            }
            Some(b'j' | b'z' | b't' | b'L') => {
                let modifier = ascii(input[0]);
                *input = &input[1..];
                match modifier {
                    b'j' => Length::Max,
                    b'z' => Length::Size,
                    b't' => Length::Difference,
                    _ => Length::LongDouble,
                }
            }
            _ => Length::Int,
        };
        let (&conversion, rest) = input.split_first().ok_or(EINVAL)?;
        let conversion = ascii(conversion);
        let (conversion, length) = match (conversion, length) {
            (b'C' | b'S', Length::Int) => (conversion.to_ascii_lowercase(), Length::Long),
            (conversion, length) => (conversion, length),
        };
        *input = rest;
        Ok(Self { index, width, precision, field, conversion, grouped, length })
    }

    fn kind(&self) -> Result<Kind, u32> {
        use Kind::*;
        Ok(match (self.conversion, self.length) {
            (b'd' | b'i' | b'o' | b'u' | b'x' | b'X', Length::LongDouble) => return Err(EINVAL),
            (b'd' | b'i', length) => if length.wide() { LongLong } else { Int },
            (b'o' | b'u' | b'x' | b'X', Length::Byte | Length::Short) => Int,
            (b'o' | b'u' | b'x' | b'X', length) => if length.wide() { ULongLong } else { UInt },
            (b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A', Length::Int | Length::Long | Length::LongDouble) => Double,
            (b'c', Length::Int) => Int,
            (b'c', Length::Long) => UInt,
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

fn ascii(value: impl Into<i32>) -> u8 {
    u8::try_from(value.into()).unwrap_or(u8::MAX)
}

fn take<T: Copy + Into<i32>>(input: &mut &[T], expected: u8) -> bool {
    if input.first().copied().map(ascii) != Some(expected) {
        return false;
    }
    *input = &input[1..];
    true
}

fn decimal<T: Copy + Into<i32>>(digits: &[T]) -> Result<usize, u32> {
    digits.iter().try_fold(0i32, |value, &digit| {
        value.checked_mul(10).and_then(|value| value.checked_add(i32::from(ascii(digit) - b'0')))
            .ok_or(EOVERFLOW)
    }).map(|value| value as usize)
}

fn digit_end<T: Copy + Into<i32>>(input: &[T]) -> usize {
    input.iter().position(|&value| !ascii(value).is_ascii_digit()).unwrap_or(input.len())
}

fn position<T: Copy + Into<i32>>(input: &mut &[T]) -> Result<Option<usize>, u32> {
    let end = digit_end(input);
    if end == 0 || input.get(end).copied().map(ascii) != Some(b'$') {
        return Ok(None);
    }
    let index = decimal(&input[..end])?;
    if !(1..=INDEX_LIMIT).contains(&index) {
        return Err(EINVAL);
    }
    *input = &input[end + 1..];
    Ok(Some(index - 1))
}

fn size<T: Copy + Into<i32>>(input: &mut &[T]) -> Result<Size, u32> {
    if take(input, b'*') {
        return Ok(Size::Argument(position(input)?));
    }
    let end = digit_end(input);
    let value = decimal(&input[..end])?;
    *input = &input[end..];
    Ok(Size::Literal(value))
}

trait PrintOutput: Output<Error = u32> {
    const WIDE: bool;

    fn wide(&mut self, data: &[i32]) -> Result<(), u32>;
}

struct ByteOutput<'a, O>(&'a mut O, Charmap);

impl<O: Output<Error = u32>> Output for ByteOutput<'_, O> {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        self.0.bytes(bytes)
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        self.0.repeat(byte, count)
    }
}

impl<O: Output<Error = u32>> PrintOutput for ByteOutput<'_, O> {
    const WIDE: bool = false;

    fn wide(&mut self, data: &[i32]) -> Result<(), u32> {
        let mut buffer = [0; 128];
        let mut scalar = [0; 4];
        for chunk in data.chunks(buffer.len() / scalar.len()) {
            let mut used = 0;
            for &value in chunk {
                let bytes = encode(self.1, value, &mut scalar).ok_or(EILSEQ)?;
                buffer[used..used + bytes.len()].copy_from_slice(bytes);
                used += bytes.len();
            }
            self.bytes(&buffer[..used])?;
        }
        Ok(())
    }
}

struct WideOutput<F>(F);

impl<F: FnMut(&[i32]) -> Result<(), u32>> Output for WideOutput<F> {
    type Error = u32;

    fn bytes(&mut self, data: &[u8]) -> Result<(), u32> {
        let mut buffer = [0; 128];
        for chunk in data.chunks(buffer.len()) {
            for (dst, &src) in buffer.iter_mut().zip(chunk) {
                *dst = i32::from(src);
            }
            self.wide(&buffer[..chunk.len()])?;
        }
        Ok(())
    }
}

impl<F: FnMut(&[i32]) -> Result<(), u32>> PrintOutput for WideOutput<F> {
    const WIDE: bool = true;

    fn wide(&mut self, data: &[i32]) -> Result<(), u32> {
        (self.0)(data)
    }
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

impl<O: PrintOutput> Counted<'_, O> {
    fn wide(&mut self, data: &[i32]) -> Result<(), u32> {
        self.add(data.len())?;
        self.out.wide(data)
    }
}

#[derive(Clone, Copy)]
struct Grouping {
    separator: &'static [u8],
    wide: i32,
    pattern: &'static [u8],
}

impl Grouping {
    fn new(locale: &NumericLocale) -> Option<Self> {
        let separator = locale.thousands.to_bytes();
        let wide = locale.separator? as i32;
        let pattern = locale.grouping.to_bytes();
        (!pattern.is_empty()).then_some(Self { separator, wide, pattern })
    }

    fn extra<O: PrintOutput>(self, length: usize) -> usize {
        let units = if O::WIDE { 1 } else { self.separator.len() };
        DigitGroups::new(length, self.pattern, core::ffi::c_char::MAX as u8).separators() * units
    }

    fn write<O: PrintOutput>(self, out: &mut Counted<'_, O>, mut digits: &[u8]) -> Result<(), u32> {
        let groups = DigitGroups::new(digits.len(), self.pattern, core::ffi::c_char::MAX as u8);
        for (index, width) in groups.widths().enumerate() {
            if index != 0 {
                if O::WIDE {
                    out.wide(&[self.wide])?;
                } else {
                    out.bytes(self.separator)?;
                }
            }
            out.bytes(&digits[..width])?;
            digits = &digits[width..];
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct NumericStyle {
    radix: &'static [u8],
    radix_character: char,
    grouping: Option<Grouping>,
}

fn decimal_integer<O: PrintOutput>(
    field: Field, kind: u8, value: u64, negative: bool, out: &mut Counted<'_, O>,
    grouping: Option<Grouping>,
) -> Result<(), u32> {
    let Some(grouping) = grouping else {
        return field.integer(kind, value, negative, out);
    };
    field.integer_with(kind, value, negative, out, |field, prefix, digits, zeros, out| {
        let length = digits.len() + zeros + grouping.extra::<O>(digits.len());
        field.render(prefix, length, field.zero && field.precision.is_none(), out, |out| {
            out.repeat(b'0', zeros)?;
            grouping.write(out, digits)
        })
    })
}

fn each_spec<T: Copy + Into<i32>>(
    mut format: &[T], mut item: impl FnMut(Item<'_, T>) -> Result<(), u32>,
) -> Result<(), u32> {
    while !format.is_empty() {
        let end = format.iter().position(|&value| ascii(value) == b'%').unwrap_or(format.len());
        if end != 0 {
            item(Item::Literal(&format[..end]))?;
            format = &format[end..];
        }
        if take(&mut format, b'%') {
            if take(&mut format, b'%') {
                item(Item::Percent)?;
            } else if take(&mut format, b'm') {
                item(Item::Errno)?;
            } else {
                item(Item::Conversion(Spec::parse(&mut format)?))?;
            }
        }
    }
    Ok(())
}

enum Item<'a, T> {
    Literal(&'a [T]),
    Percent,
    Errno,
    Conversion(Spec),
}

fn kinds<T: Copy + Into<i32>>(format: &[T]) -> Result<[Option<Kind>; INDEX_LIMIT], u32> {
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
    format: &[u8], charmap: Charmap, numeric: &NumericLocale, next: impl FnMut(Kind) -> Argument, out: &mut impl Output<Error = u32>,
) -> Result<i32, u32> {
    unsafe { format_with(format, next, &mut ByteOutput(out, charmap), charmap, numeric, None, |out, data| out.bytes(data)) }
}

/// Render the POSIX syslog extension using the caller's saved error text.
pub(crate) unsafe fn format_syslog(
    format: &[u8], charmap: Charmap, numeric: &NumericLocale, next: impl FnMut(Kind) -> Argument, error: &[u8],
    out: &mut impl Output<Error = u32>,
) -> Result<i32, u32> {
    unsafe { format_with(format, next, &mut ByteOutput(out, charmap), charmap, numeric, Some(error), |out, data| out.bytes(data)) }
}

/// Render wide formats. Argument pointers must satisfy the C conversion contract.
pub(crate) unsafe fn format_wide(
    format: &[i32], charmap: Charmap, numeric: &NumericLocale, next: impl FnMut(Kind) -> Argument, out: impl FnMut(&[i32]) -> Result<(), u32>,
) -> Result<i32, u32> {
    unsafe { format_with(format, next, &mut WideOutput(out), charmap, numeric, None, |out, data| out.wide(data)) }
}

unsafe fn format_with<T: Copy + Into<i32>, O: PrintOutput>(
    format: &[T], mut next: impl FnMut(Kind) -> Argument, out: &mut O, charmap: Charmap,
    numeric: &NumericLocale, error: Option<&[u8]>,
    literal: impl Fn(&mut Counted<'_, O>, &[T]) -> Result<(), u32>,
) -> Result<i32, u32> {
    let mut positional = [Argument::Integer(0); INDEX_LIMIT];
    if format.iter().any(|&value| ascii(value) == b'$') {
        for (slot, kind) in positional.iter_mut().zip(kinds(format)?) {
            if let Some(kind) = kind {
                *slot = next(kind);
            }
        }
    }
    let mut arg = |index: Option<usize>, kind| index.map_or_else(|| next(kind), |index| positional[index]);
    let mut out = Counted { out, count: 0 };
    each_spec(format, |item| match item {
        Item::Literal(data) => literal(&mut out, data),
        Item::Percent => out.bytes(b"%"),
        Item::Errno => out.bytes(error.ok_or(EINVAL)?),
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
            unsafe { render(spec, value, kind, &mut out, charmap, numeric) }
        }
    })?;
    Ok(out.count as i32)
}

unsafe fn render<O: PrintOutput>(
    spec: Spec, value: Argument, kind: Kind, out: &mut Counted<'_, O>, charmap: Charmap, numeric: &NumericLocale,
) -> Result<(), u32> {
    let field = spec.field;
    let grouping = spec.grouped.then(|| Grouping::new(numeric)).flatten();
    match spec.conversion {
        b'd' | b'i' => {
            let value = value.integer();
            let signed = match spec.length {
                Length::Byte => i64::from(value as i8),
                Length::Short => i64::from(value as i16),
                length if length.wide() => value as i64,
                _ => i64::from(value as i32),
            };
            decimal_integer(field, spec.conversion, signed.unsigned_abs(), signed < 0, out, grouping)
        }
        b'o' | b'u' | b'x' | b'X' => {
            let value = value.integer();
            let number = match spec.length {
                Length::Byte => u64::from(value as u8),
                Length::Short => u64::from(value as u16),
                length if length.wide() => value,
                _ => u64::from(value as u32),
            };
            if spec.conversion == b'u' {
                decimal_integer(field, b'u', number, false, out, grouping)
            } else {
                field.integer(spec.conversion, number, false, out)
            }
        }
        b'p' => field.integer(b'p', value.address() as usize as u64, false, out),
        b'c' => {
            let value = value.integer() as i32;
            let wide = matches!(spec.length, Length::Long);
            if O::WIDE {
                let value = if wide { value } else {
                    u8::try_from(value).ok().and_then(|byte| charmap.decode_byte(byte)).ok_or(EILSEQ)? as i32
                };
                field.render(b"", 1, false, out, |out| out.wide(&[value]))
            } else if wide {
                field.text(encode(charmap, value, &mut [0; 4]).ok_or(EILSEQ)?, out)
            } else {
                field.text(&[value as u8], out)
            }
        }
        b's' if kind == Kind::WideString => unsafe { wide_text(field, value.address().cast(), out, charmap) },
        b's' if O::WIDE && charmap != Charmap::Latin1 && !value.address().is_null() => unsafe {
            multibyte_text(field, value.address().cast(), out, charmap)
        },
        b's' => field.text(unsafe { string(value.address().cast(), field.precision) }, out),
        b'n' => unsafe { store_count(value.address(), kind, out.count) },
        _ => float::write_float(field, spec.conversion, value.integer(), NumericStyle {
            radix: numeric.radix.to_bytes(), radix_character: numeric.radix_character, grouping,
        }, out),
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

unsafe fn wide_text<O: PrintOutput>(
    field: Field, pointer: *const i32, out: &mut Counted<'_, O>, charmap: Charmap,
) -> Result<(), u32> {
    if pointer.is_null() {
        return field.text(unsafe { string(core::ptr::null(), field.precision) }, out);
    }
    let limit = field.precision.unwrap_or(usize::MAX);
    let mut units = 0;
    let mut length = 0;
    while length < limit {
        let value = unsafe { pointer.add(units).read() };
        if value == 0 {
            break;
        }
        let size = if O::WIDE { 1 } else { encode(charmap, value, &mut [0; 4]).ok_or(EILSEQ)?.len() };
        if size > limit - length {
            break;
        }
        length += size;
        units += 1;
    }
    let data = unsafe { slice::from_raw_parts(pointer, units) };
    field.render(b"", length, false, out, |out| {
        out.add(length)?;
        out.out.wide(data)
    })
}

unsafe fn multibyte_text<O: PrintOutput>(
    field: Field, pointer: *const u8, out: &mut Counted<'_, O>, charmap: Charmap,
) -> Result<(), u32> {
    let mut length = 0;
    let mut bytes = 0;
    let limit = field.precision.unwrap_or(usize::MAX);
    while length < limit {
        let mut state = 0;
        let next = decode(charmap, &mut state, || {
            let byte = unsafe { pointer.add(bytes).read() };
            if byte == 0 {
                return Ok(None);
            }
            bytes += 1;
            Ok(Some(byte))
        })?;
        if state != 0 {
            return Err(EILSEQ);
        }
        if next.is_none() {
            break;
        }
        length += 1;
    }
    let data = unsafe { slice::from_raw_parts(pointer, bytes) };
    field.render(b"", length, false, out, |out| {
        let mut block = [0; 32];
        let mut input = data.iter().copied();
        loop {
            let mut used = 0;
            for slot in &mut block {
                let mut state = 0;
                let Some(character) = decode(charmap, &mut state, || Ok(input.next()))? else { break };
                *slot = character as i32;
                used += 1;
            }
            if used == 0 {
                break;
            }
            out.wide(&block[..used])?;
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
        let result = unsafe { format(format_string, Charmap::Latin1, &crate::format::POSIX_NUMERIC, |_| arguments.next().unwrap(), &mut |bytes: &[u8]| {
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
            let result = unsafe { format(invalid, Charmap::Latin1, &crate::format::POSIX_NUMERIC, |_| panic!("unvalidated argument"), &mut |_: &[u8]| Ok(())) };
            assert_eq!(result, Err(EINVAL));
        }
    }

    #[test]
    fn wide_literals_and_strings_are_counted_in_wide_characters() {
        let mut pattern = b"_%2$04d:%1$4.2ls%3$n".map(i32::from);
        pattern[0] = 0x1025;
        let text = [0x401i32, 0x10348];
        let mut count = -1;
        let mut args = [
            Argument::Address(text.as_ptr().cast_mut().cast()),
            Argument::Integer(42),
            Argument::Address((&mut count as *mut i32).cast()),
        ].into_iter();
        let mut output = [0; 10];
        let mut used = 0;
        let result = unsafe { format_wide(&pattern, Charmap::Latin1, &crate::format::POSIX_NUMERIC, |kind| {
            assert!(matches!(kind, Kind::WideString | Kind::Int | Kind::Count32));
            args.next().unwrap()
        }, |data| {
            output[used..used + data.len()].copy_from_slice(data);
            used += data.len();
            Ok(())
        }) };
        let mut expected = b"_0042:  __".map(i32::from);
        expected[0] = 0x1025;
        expected[8..].copy_from_slice(&text);
        assert_eq!(result, Ok(10));
        assert_eq!(count, 10);
        assert_eq!(output, expected);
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
