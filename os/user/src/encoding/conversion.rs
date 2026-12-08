//! Character conversion shared by libc and guest programs.

use core::{mem::MaybeUninit, slice};

use crate::{E2BIG, EILSEQ, EINVAL};

pub(super) mod single_byte;
use super::Charmap;

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Utf16(ByteOrder),
    Utf32(ByteOrder),
    SingleByte(Charmap),
}

#[derive(Clone, Copy)]
enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    fn read(self, input: &[u8]) -> Result<u16, DecodeError> {
        let bytes = input.first_chunk().copied().ok_or(DecodeError::Incomplete)?;
        Ok(match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        })
    }

    fn bytes(self, unit: u16) -> [u8; 2] {
        match self {
            Self::Little => unit.to_le_bytes(),
            Self::Big => unit.to_be_bytes(),
        }
    }

    fn read_u32(self, input: &[u8]) -> Result<u32, DecodeError> {
        let bytes = input.first_chunk().copied().ok_or(DecodeError::Incomplete)?;
        Ok(match self {
            Self::Little => u32::from_le_bytes(bytes),
            Self::Big => u32::from_be_bytes(bytes),
        })
    }

    fn u32_bytes(self, unit: u32) -> [u8; 4] {
        match self {
            Self::Little => unit.to_le_bytes(),
            Self::Big => unit.to_be_bytes(),
        }
    }

    fn decode(self, input: &[u8]) -> Result<(char, usize), DecodeError> {
        let first = self.read(input)?;
        let (scalar, width) = match first {
            0xd800..=0xdbff => {
                let second = self.read(&input[2..])?;
                if !(0xdc00..=0xdfff).contains(&second) {
                    return Err(DecodeError::Illegal(2));
                }
                (0x1_0000 + (u32::from(first - 0xd800) << 10) + u32::from(second - 0xdc00), 4)
            }
            0xdc00..=0xdfff => return Err(DecodeError::Illegal(2)),
            _ => (u32::from(first), 2),
        };
        Ok((char::from_u32(scalar).ok_or(DecodeError::Illegal(width))?, width))
    }
}

const CODESETS: &[(&[&[u8]], Encoding)] = &[
    (&[b"UTF-8", b"UTF8"], Encoding::Utf8),
    (&[b"ISO-8859-1", b"ISO8859-1", b"LATIN1"], Encoding::SingleByte(Charmap::Latin1)),
    (&[b"ASCII", b"US-ASCII"], Encoding::SingleByte(Charmap::Ascii)),
    (&[b"UTF-16LE", b"UTF16LE"], Encoding::Utf16(ByteOrder::Little)),
    (&[b"UTF-16BE", b"UTF16BE"], Encoding::Utf16(ByteOrder::Big)),
    (&[b"UTF-32LE", b"UTF32LE"], Encoding::Utf32(ByteOrder::Little)),
    (&[b"UTF-32BE", b"UTF32BE"], Encoding::Utf32(ByteOrder::Big)),
    (&[b"WINDOWS-1251", b"CP1251"], Encoding::SingleByte(Charmap::Windows1251)),
    (&[b"KOI8-R", b"KOI8R", b"CSKOI8R"], Encoding::SingleByte(Charmap::Koi8R)),
    (&[b"CP866", b"IBM866", b"866", b"CSIBM866"], Encoding::SingleByte(Charmap::Cp866)),
    (&[b"ISO-8859-5", b"ISO8859-5", b"CYRILLIC", b"ISO-IR-144", b"CSISOLATINCYRILLIC"], Encoding::SingleByte(Charmap::Iso8859_5)),
    (&[b"WINDOWS-1252", b"CP1252", b"CSWINDOWS1252"], Encoding::SingleByte(Charmap::Windows1252)),
    (&[b"ISO-8859-15", b"ISO8859-15", b"ISO_8859-15", b"LATIN-9", b"LATIN9", b"CSISO885915"], Encoding::SingleByte(Charmap::Iso8859_15)),
];

#[derive(Clone, Copy)]
enum UnicodeUnit {
    Utf16,
    Utf32,
}

impl UnicodeUnit {
    fn encoding(self, order: ByteOrder) -> Encoding {
        match self {
            Self::Utf16 => Encoding::Utf16(order),
            Self::Utf32 => Encoding::Utf32(order),
        }
    }

    fn bom(self, order: ByteOrder) -> &'static [u8] {
        match (self, order) {
            (Self::Utf16, ByteOrder::Big) => b"\xfe\xff",
            (Self::Utf16, ByteOrder::Little) => b"\xff\xfe",
            (Self::Utf32, ByteOrder::Big) => b"\0\0\xfe\xff",
            (Self::Utf32, ByteOrder::Little) => b"\xff\xfe\0\0",
        }
    }
}

const MARKED_CODESETS: &[(&[&[u8]], UnicodeUnit)] = &[
    (&[b"UTF-16", b"UTF16"], UnicodeUnit::Utf16),
    (&[b"UTF-32", b"UTF32"], UnicodeUnit::Utf32),
];

pub fn supported_names() -> impl Iterator<Item = &'static [u8]> {
    CODESETS.iter().map(|(names, _)| *names)
        .chain(MARKED_CODESETS.iter().map(|(names, _)| *names))
        .flatten().copied()
}

fn stream_encoding(name: &[u8]) -> Option<(Encoding, Option<UnicodeUnit>)> {
    if let Some(&(_, unit)) = MARKED_CODESETS.iter()
        .find(|(names, _)| names.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
    {
        return Some((unit.encoding(ByteOrder::Big), Some(unit)));
    }
    Encoding::named(name).map(|encoding| (encoding, None))
}

/// An encoding suitable for NUL-terminated locale text and ASCII directives.
#[derive(Clone, Copy)]
pub struct LocaleCodeset(Encoding);

impl LocaleCodeset {
    pub const UTF8: Self = Self(Encoding::Utf8);

    pub(crate) const fn for_charmap(charmap: Charmap) -> Self {
        match charmap {
            Charmap::Utf8 => Self::UTF8,
            _ => Self(Encoding::SingleByte(charmap)),
        }
    }

    pub fn named(name: &[u8]) -> Option<Self> {
        let encoding = Encoding::named(name)?;
        (matches!(encoding, Encoding::Utf8 | Encoding::SingleByte(_))).then_some(Self(encoding))
    }

    pub fn name(self) -> &'static [u8] {
        self.charmap().name().to_bytes()
    }

    /// Input bytes for a Unicode consumer that handles malformed UTF-8 itself.
    pub fn collation_utf8<'a, T: FromIterator<char> + AsRef<[u8]>>(
        self, input: &'a [u8], scratch: &'a mut T,
    ) -> &'a [u8] {
        if matches!(self.0, Encoding::Utf8) || input.is_ascii() {
            return input;
        }
        let charmap = self.charmap();
        *scratch = input.iter().map(|&byte| charmap.decode_byte(byte).unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        T::as_ref(scratch)
    }

    pub(crate) fn charmap(self) -> Charmap {
        match self.0 {
            Encoding::Utf8 => Charmap::Utf8,
            Encoding::SingleByte(charmap) => charmap,
            Encoding::Utf16(_) | Encoding::Utf32(_) => unreachable!(),
        }
    }

    pub(crate) fn represents(self, text: &str) -> bool {
        matches!(self.0, Encoding::Utf8) || text.chars().all(|ch| self.0.encode(ch, &mut [0; 4]).is_some())
    }

    /// Count characters in a byte string, counting each undecodable byte separately.
    pub fn character_count(self, mut bytes: &[u8]) -> usize {
        if !matches!(self.0, Encoding::Utf8) {
            return bytes.len();
        }
        let mut count = 0;
        while !bytes.is_empty() {
            let width = self.first_character_width(bytes);
            bytes = &bytes[width..];
            count += 1;
        }
        count
    }

    /// Return zero for empty input and one for an undecodable leading byte.
    pub fn first_character_width(self, bytes: &[u8]) -> usize {
        self.decode_first(bytes).map_or_else(|| usize::from(!bytes.is_empty()), |(_, width)| width)
    }

    /// Return the byte offset after the given number of characters, bounded by the input length.
    pub fn byte_offset(self, input: &[u8], characters: usize) -> usize {
        if !matches!(self.0, Encoding::Utf8) || characters >= input.len() {
            return characters.min(input.len());
        }
        let mut offset = 0;
        for _ in 0..characters {
            if offset == input.len() { break; }
            offset += self.first_character_width(&input[offset..]);
        }
        offset
    }

    /// Decode the leading character and return the number of bytes consumed.
    pub fn decode_first(self, bytes: &[u8]) -> Option<(char, usize)> {
        bytes.first()?;
        self.0.decode(bytes).ok()
    }
}

pub(crate) enum DecodeError {
    Illegal(usize),
    Incomplete,
}

pub(crate) fn decode_utf8(input: &[u8]) -> Result<(char, usize), DecodeError> {
    let first = *input.first().ok_or(DecodeError::Incomplete)?;
    let width = match first {
        0..=0x7f => return Ok((char::from(first), 1)),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Err(DecodeError::Illegal(1)),
    };
    match str::from_utf8(&input[..width.min(input.len())]) {
        Ok(text) => Ok((text.chars().next().unwrap(), width)),
        Err(error) => Err(match error.error_len() {
            Some(bytes) => DecodeError::Illegal(bytes),
            None => DecodeError::Incomplete,
        }),
    }
}

impl Encoding {
    fn named(name: &[u8]) -> Option<Self> {
        CODESETS
            .iter()
            .find(|(names, _)| names.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
            .map(|&(_, encoding)| encoding)
    }

    fn decode(self, input: &[u8]) -> Result<(char, usize), DecodeError> {
        let first = input[0];
        match self {
            Self::Utf16(order) => order.decode(input),
            Self::Utf32(order) => {
                let scalar = order.read_u32(input)?;
                char::from_u32(scalar).map(|ch| (ch, 4)).ok_or(DecodeError::Illegal(4))
            }
            Self::SingleByte(charmap) => charmap.decode_byte(first).map(|ch| (ch, 1)).ok_or(DecodeError::Illegal(1)),
            Self::Utf8 => decode_utf8(input),
        }
    }

    fn encode(self, ch: char, buffer: &mut [u8; 4]) -> Option<&[u8]> {
        match self {
            Self::Utf8 => return Some(ch.encode_utf8(buffer).as_bytes()),
            Self::Utf16(order) => {
                let mut units = [0; 2];
                let units = ch.encode_utf16(&mut units);
                for (unit, bytes) in units.iter().zip(buffer.chunks_exact_mut(2)) {
                    bytes.copy_from_slice(&order.bytes(*unit));
                }
                return Some(&buffer[..units.len() * 2]);
            }
            Self::Utf32(order) => {
                *buffer = order.u32_bytes(u32::from(ch));
                return Some(buffer);
            }
            Self::SingleByte(charmap) => buffer[0] = charmap.encode_byte(ch)?,
        }
        Some(&buffer[..1])
    }

    fn encode_ascii<'a>(self, ascii: &'static [u8], buffer: &'a mut [u8; REPLACEMENT_MAX]) -> &'a [u8] {
        let width = match self {
            Self::Utf16(order) => {
                for (&byte, output) in ascii.iter().zip(buffer.chunks_exact_mut(2)) {
                    output.copy_from_slice(&order.bytes(u16::from(byte)));
                }
                2
            }
            Self::Utf32(order) => {
                for (&byte, output) in ascii.iter().zip(buffer.chunks_exact_mut(4)) {
                    output.copy_from_slice(&order.u32_bytes(u32::from(byte)));
                }
                4
            }
            _ => return ascii,
        };
        &buffer[..ascii.len() * width]
    }
}

/// The longest transliteration is three characters, each at most four bytes.
pub const REPLACEMENT_MAX: usize = 3 * 4;

#[derive(Clone, Copy)]
enum Nonidentical {
    Replace,
    Discard,
    Ignore,
    Transliterate,
}

#[derive(Clone, Copy)]
pub struct Converter {
    source: Encoding,
    target: Encoding,
    source_mark: Option<UnicodeUnit>,
    target_mark: &'static [u8],
    nonidentical: Nonidentical,
    recover_invalid: bool,
}

/// Conversion state owned by one descriptor or input stream.
pub struct Stream {
    converter: Converter,
    source: Encoding,
    source_mark: Option<UnicodeUnit>,
    target_mark: &'static [u8],
}

pub struct Progress<'a> {
    pub consumed: usize,
    pub output: &'a [u8],
    /// Number of replaced or discarded characters before conversion stopped.
    pub nonidentical: usize,
    pub error: Option<u32>,
}

impl Converter {
    pub fn new(target: &[u8], source: &[u8]) -> Option<Self> {
        let (target, nonidentical) = if let Some(name) = target.strip_suffix(b"//IGNORE") {
            (name, Nonidentical::Ignore)
        } else if let Some(name) = target.strip_suffix(b"//NON_IDENTICAL_DISCARD") {
            (name, Nonidentical::Discard)
        } else if let Some(name) = target.strip_suffix(b"//TRANSLIT") {
            (name, Nonidentical::Transliterate)
        } else {
            (target, Nonidentical::Replace)
        };
        let (source, source_mark) = stream_encoding(source)?;
        let (target, target_mark) = stream_encoding(target)?;
        Some(Self {
            source,
            target,
            source_mark,
            target_mark: target_mark.map_or(b"".as_slice(), |unit| unit.bom(ByteOrder::Big)),
            nonidentical,
            recover_invalid: false,
        })
    }

    /// Recover from malformed input and inexact output using the same policy.
    /// An incomplete trailing character is still left for a subsequent read.
    pub fn recover_invalid(mut self, omit: bool) -> Self {
        self.recover_invalid = true;
        self.nonidentical = if omit { Nonidentical::Discard } else { Nonidentical::Replace };
        self
    }

    fn replacement(self, character: Option<char>, buffer: &mut [u8; REPLACEMENT_MAX]) -> &[u8] {
        let ascii: &[u8] = match self.nonidentical {
            Nonidentical::Discard | Nonidentical::Ignore => b"",
            Nonidentical::Replace => b"?",
            Nonidentical::Transliterate => transliterate(character.unwrap_or('?')),
        };
        self.target.encode_ascii(ascii, buffer)
    }

    pub fn stream(self) -> Stream {
        Stream {
            converter: self,
            source: self.source,
            source_mark: self.source_mark,
            target_mark: self.target_mark,
        }
    }

    /// Convert a complete value. Use a stream when input or output is split.
    pub fn convert<'a>(self, input: &[u8], output: &'a mut [MaybeUninit<u8>]) -> Progress<'a> {
        self.stream().convert(input, output)
    }

    /// Output when the entire input value consists of an incomplete character.
    pub fn incomplete_replacement(self, buffer: &mut [u8; REPLACEMENT_MAX]) -> &[u8] {
        self.stream().incomplete_replacement(buffer)
    }
}

impl Stream {
    pub fn reset(&mut self) {
        *self = self.converter.stream();
    }

    /// Output for an incomplete character at the end of a recovered stream.
    pub fn incomplete_replacement<'a>(&self, buffer: &'a mut [u8; REPLACEMENT_MAX]) -> &'a [u8] {
        // Recovery at EOF can emit only "?" or nothing, so even with a
        // pending UTF-32 mark the result occupies at most eight bytes.
        let mut scratch = [0; REPLACEMENT_MAX];
        let bytes = self.converter.replacement(None, &mut scratch);
        if bytes.is_empty() {
            return &[];
        }
        let prefix = self.target_mark;
        let length = prefix.len() + bytes.len();
        buffer[..prefix.len()].copy_from_slice(prefix);
        buffer[prefix.len()..length].copy_from_slice(bytes);
        &buffer[..length]
    }

    pub fn convert<'a>(&mut self, input: &[u8], output: &'a mut [MaybeUninit<u8>]) -> Progress<'a> {
        let mut consumed = 0;
        if let Some(unit) = self.source_mark.filter(|_| !input.is_empty()) {
            let big = unit.bom(ByteOrder::Big);
            let little = unit.bom(ByteOrder::Little);
            let Some(first) = input.get(..big.len()) else {
                return Progress { consumed: 0, output: &[], nonidentical: 0, error: Some(EINVAL) };
            };
            if first == big || first == little {
                consumed = first.len();
                if first == little {
                    self.source = unit.encoding(ByteOrder::Little);
                }
                self.source_mark = None;
            }
        }
        let mut written = 0;
        let mut nonidentical = 0;
        let error = loop {
            let remaining = &input[consumed..];
            if remaining.is_empty() {
                break None;
            }
            let (ch, length) = match self.source.decode(remaining) {
                Ok((character, length)) => (Some(character), length),
                Err(DecodeError::Incomplete) => break Some(EINVAL),
                Err(DecodeError::Illegal(length)) if self.converter.recover_invalid => (None, length),
                Err(DecodeError::Illegal(length)) => {
                    if !matches!(self.converter.nonidentical, Nonidentical::Ignore) {
                        break Some(EILSEQ);
                    }
                    let Some(skipped) = self.next_valid(remaining, length) else {
                        break Some(EILSEQ);
                    };
                    consumed += skipped;
                    self.source_mark = None;
                    continue;
                }
            };
            let mut buffer = [0; 4];
            let encoded = match ch {
                Some(ch) => self.converter.target.encode(ch, &mut buffer),
                None => None,
            };
            let mut fallback = [0; REPLACEMENT_MAX];
            let bytes = encoded.unwrap_or_else(|| self.converter.replacement(ch, &mut fallback));
            let prefix = if bytes.is_empty() { &[] } else { self.target_mark };
            let length_out = prefix.len() + bytes.len();
            let available = &mut output[written..];
            if length_out > available.len() {
                break Some(E2BIG);
            }
            for (slot, &byte) in available.iter_mut().zip(prefix.iter().chain(bytes)) {
                slot.write(byte);
            }
            if !bytes.is_empty() {
                self.target_mark = &[];
            }
            consumed += length;
            self.source_mark = None;
            written += length_out;
            nonidentical += usize::from(encoded.is_none());
        };
        Progress {
            consumed,
            // Only the prefix initialized above is exposed to the caller.
            output: unsafe { slice::from_raw_parts(output.as_ptr().cast(), written) },
            nonidentical,
            error,
        }
    }

    fn next_valid(&self, input: &[u8], mut offset: usize) -> Option<usize> {
        while offset < input.len() {
            match self.source.decode(&input[offset..]) {
                Ok(_) => return Some(offset),
                Err(DecodeError::Illegal(bytes)) => offset += bytes,
                Err(DecodeError::Incomplete) => return None,
            }
        }
        None
    }
}

fn transliterate(ch: char) -> &'static [u8] {
    match ch {
        'À'..='Å' => b"A",
        'à'..='å' => b"a",
        'È'..='Ë' => b"E",
        'è'..='ë' => b"e",
        'Ì'..='Ï' => b"I",
        'ì'..='ï' => b"i",
        'Ò'..='Ö' | 'Ø' => b"O",
        'ò'..='ö' | 'ø' => b"o",
        'Ù'..='Ü' => b"U",
        'ù'..='ü' => b"u",
        'Ç' => b"C",
        'ç' => b"c",
        'Ñ' => b"N",
        'ñ' => b"n",
        'Ý' | 'Ÿ' => b"Y",
        'ý' | 'ÿ' => b"y",
        'Æ' => b"AE",
        'æ' => b"ae",
        'Œ' => b"OE",
        'œ' => b"oe",
        'ß' => b"ss",
        '‘' | '’' => b"'",
        '“' | '”' => b"\"",
        '–' | '—' => b"-",
        '…' => b"...",
        '€' => b"EUR",
        _ => b"?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_preserves_scalars_and_explicit_byte_order() {
        let text = "А\0\u{feff}🦀";
        let mut output = [MaybeUninit::uninit(); 16];
        for (name, bytes) in [
            (b"UTF-16LE", &[0x10, 4, 0, 0, 0xff, 0xfe, 0x3e, 0xd8, 0x80, 0xdd]),
            (b"UTF-16BE", &[4, 0x10, 0, 0, 0xfe, 0xff, 0xd8, 0x3e, 0xdd, 0x80]),
        ] {
            let encode = Converter::new(name, b"UTF-8").unwrap();
            let decode = Converter::new(b"UTF-8", name).unwrap();
            let result = encode.convert(text.as_bytes(), &mut output);
            assert_eq!(result.error, None);
            assert_eq!(result.output, bytes);
            let result = decode.convert(bytes, &mut output);
            assert_eq!(result.error, None);
            assert_eq!(result.output, text.as_bytes());
        }
    }

    #[test]
    fn utf16_stops_at_the_first_unconverted_character() {
        let decode = Converter::new(b"UTF-8", b"UTF-16LE").unwrap();
        let mut output = [MaybeUninit::uninit(); 8];
        for (input, error) in [
            (b"A\0\x00\xd8".as_slice(), EINVAL),
            (b"A\0\x00\xd8B\0".as_slice(), EILSEQ),
            (b"A\0\x00\xdc".as_slice(), EILSEQ),
            (b"A\0B".as_slice(), EINVAL),
        ] {
            let result = decode.convert(input, &mut output);
            assert_eq!((result.consumed, result.output, result.error), (2, b"A".as_slice(), Some(error)));
        }
        let encode = Converter::new(b"UTF-16BE", b"UTF-8").unwrap();
        let result = encode.convert("A🦀".as_bytes(), &mut output[..5]);
        assert_eq!((result.consumed, result.output, result.error), (1, b"\0A".as_slice(), Some(E2BIG)));
        let mut replacement = [0; REPLACEMENT_MAX];
        assert_eq!(encode.recover_invalid(false).incomplete_replacement(&mut replacement), b"\0?");
        let result = encode.recover_invalid(false).convert(b"\xff", &mut output);
        assert_eq!((result.output, result.nonidentical, result.error), (b"\0?".as_slice(), 1, None));
    }

    #[test]
    fn utf32_reports_errors_without_consuming_the_failed_scalar() {
        let decode = Converter::new(b"UTF-8", b"UTF-32BE").unwrap();
        let mut output = [MaybeUninit::uninit(); 12];
        for (input, error) in [
            (b"\0\0\0A\0\0\xd8\0".as_slice(), EILSEQ),
            (b"\0\0\0A\0\x11\0\0".as_slice(), EILSEQ),
            (b"\0\0\0A\0\x01\xf9".as_slice(), EINVAL),
        ] {
            let result = decode.convert(input, &mut output);
            assert_eq!((result.consumed, result.output, result.error), (4, b"A".as_slice(), Some(error)));
        }
        let encode = Converter::new(b"UTF-32LE", b"UTF-8").unwrap();
        let result = encode.convert("A🦀".as_bytes(), &mut output[..7]);
        assert_eq!((result.consumed, result.output, result.error), (1, b"A\0\0\0".as_slice(), Some(E2BIG)));
        let result = encode.convert("🦀".as_bytes(), &mut output);
        assert_eq!((result.consumed, result.output, result.error), (4, b"\x80\xf9\x01\0".as_slice(), None));
        assert!(LocaleCodeset::named(b"UTF-32LE").is_none());
    }
}
