//! Stateless decoding and encoding over bounded byte slices.

use core::mem::MaybeUninit;

use crate::{encoding::encode_wide, E2BIG, EILSEQ, EINVAL};

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Latin1,
    Ascii,
}

enum DecodeError {
    Illegal(usize),
    Incomplete,
}

impl Encoding {
    fn named(name: &[u8]) -> Option<Self> {
        let aliases: &[(&[&[u8]], Self)] = &[
            (&[b"UTF-8", b"UTF8"], Self::Utf8),
            (&[b"ISO-8859-1", b"ISO8859-1", b"LATIN1"], Self::Latin1),
            (&[b"ASCII", b"US-ASCII"], Self::Ascii),
        ];
        aliases
            .iter()
            .find(|(names, _)| names.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
            .map(|&(_, encoding)| encoding)
    }

    fn decode(self, input: &[u8]) -> Result<(char, usize), DecodeError> {
        let first = input[0];
        match self {
            Self::Ascii if !first.is_ascii() => Err(DecodeError::Illegal(1)),
            Self::Latin1 | Self::Ascii => Ok((char::from(first), 1)),
            Self::Utf8 => {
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
        }
    }

    fn encode(self, ch: char, buffer: &mut [u8; 4]) -> Option<&[u8]> {
        match self {
            Self::Utf8 => return Some(ch.encode_utf8(buffer).as_bytes()),
            Self::Latin1 => buffer[0] = encode_wide(ch as i32)?,
            Self::Ascii if ch.is_ascii() => buffer[0] = ch as u8,
            Self::Ascii => return None,
        }
        Some(&buffer[..1])
    }
}

#[derive(Clone, Copy)]
enum Nonidentical {
    Replace,
    Discard,
    Ignore,
    Transliterate,
}

#[derive(Clone, Copy)]
pub(super) struct Converter {
    source: Encoding,
    target: Encoding,
    nonidentical: Nonidentical,
}

pub(super) struct Progress {
    pub consumed: usize,
    pub written: usize,
    pub result: Result<usize, u32>,
}

impl Converter {
    pub(super) fn new(target: &[u8], source: &[u8]) -> Option<Self> {
        let (target, nonidentical) = if let Some(name) = target.strip_suffix(b"//IGNORE") {
            (name, Nonidentical::Ignore)
        } else if let Some(name) = target.strip_suffix(b"//NON_IDENTICAL_DISCARD") {
            (name, Nonidentical::Discard)
        } else if let Some(name) = target.strip_suffix(b"//TRANSLIT") {
            (name, Nonidentical::Transliterate)
        } else {
            (target, Nonidentical::Replace)
        };
        Some(Self {
            source: Encoding::named(source)?,
            target: Encoding::named(target)?,
            nonidentical,
        })
    }

    pub(super) fn convert(self, input: &[u8], output: &mut [MaybeUninit<u8>]) -> Progress {
        let mut consumed = 0;
        let mut written = 0;
        let mut nonidentical = 0;
        let result = loop {
            let remaining = &input[consumed..];
            if remaining.is_empty() {
                break Ok(nonidentical);
            }
            let (ch, length) = match self.source.decode(remaining) {
                Ok(character) => character,
                Err(DecodeError::Incomplete) => break Err(EINVAL),
                Err(DecodeError::Illegal(length)) => {
                    if !matches!(self.nonidentical, Nonidentical::Ignore) {
                        break Err(EILSEQ);
                    }
                    let Some(skipped) = self.next_valid(remaining, length) else {
                        break Err(EILSEQ);
                    };
                    consumed += skipped;
                    continue;
                }
            };
            let mut buffer = [0; 4];
            let encoded = self.target.encode(ch, &mut buffer);
            let bytes = encoded.unwrap_or_else(|| match self.nonidentical {
                Nonidentical::Discard | Nonidentical::Ignore => b"",
                Nonidentical::Replace => b"?",
                Nonidentical::Transliterate => transliterate(ch),
            });
            let available = &mut output[written..];
            if bytes.len() > available.len() {
                break Err(E2BIG);
            }
            for (slot, &byte) in available.iter_mut().zip(bytes) {
                slot.write(byte);
            }
            consumed += length;
            written += bytes.len();
            nonidentical += usize::from(encoded.is_none());
        };
        Progress {
            consumed,
            written,
            result,
        }
    }

    fn next_valid(self, input: &[u8], mut offset: usize) -> Option<usize> {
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
