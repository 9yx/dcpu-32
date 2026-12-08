use alloc::{boxed::Box, collections::BTreeMap, vec, vec::Vec};
use core::ops::Bound::{Included, Unbounded};
use dcpu32_programs::io::input;
use dcpu32_user::{EINTR, PIPE_BUF, read};

use super::charmap_syntax::{Header, encoded_bytes, expand_range, header, increment, symbolic_prefix, words};

type Error = &'static [u8];
type Symbols = BTreeMap<Box<[u8]>, Box<[u8]>>;
const MAP_BYTES_MAX: usize = 256 * 1024;

pub(super) fn load(path: &[u8]) -> Result<Symbols, Error> {
    let source = input(path, |fd| {
        let mut source = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            let count = match read(fd, &mut buffer) {
                Err(EINTR) => continue,
                result => result?,
            };
            if count == 0 {
                return Ok(source);
            }
            if source.len() + count > MAP_BYTES_MAX {
                return Err(dcpu32_user::EFBIG);
            }
            source.try_reserve(count).map_err(|_| dcpu32_user::ENOMEM)?;
            source.extend_from_slice(&buffer[..count]);
        }
    }).map_err(|_| b"cannot read charmap".as_slice())?;
    parse(&source)
}

fn parse(source: &[u8]) -> Result<Symbols, Error> {
    let mut lines = source.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii);
    let Header { codeset: _codeset, minimum, maximum, escape, comment } = header(&mut lines)?;
    let minimum = minimum.unwrap_or(1);
    let maximum = maximum.unwrap_or(1);
    if minimum > maximum || maximum > PIPE_BUF {
        return Err(b"invalid charmap byte limits");
    }

    let mut buffer = vec![0; maximum];
    let mut symbols = Symbols::new();
    let mut remaining = MAP_BYTES_MAX;
    for line in lines.filter(|line| !line.is_empty() && line[0] != comment) {
        let mut words = words(line);
        let key = words.next().unwrap();
        let value = words.next().ok_or(b"missing charmap mapping".as_slice())?;
        if key == b"END" && value == b"CHARMAP" && !symbols.is_empty() {
            return Ok(symbols);
        }
        let length = encoded_bytes(value, escape, &mut buffer)?.len();
        if !(minimum..=maximum).contains(&length) {
            return Err(b"charmap byte sequence outside declared limits");
        }
        let bytes = &mut buffer[..length];
        let mut insert = |symbol: &[u8], offset| {
            remaining = remaining.checked_sub(symbol.len() + length + 48)
                .ok_or(b"charmap expands beyond symbol limit".as_slice())?;
            if offset != 0 {
                increment(bytes)?;
            }
            if symbols.insert(symbol.into(), (&*bytes).into()).is_some() {
                return Err(b"duplicate charmap symbolic name".as_slice());
            }
            Ok(())
        };
        let (symbol, suffix) = symbolic_prefix(key, escape)?;
        if suffix.is_empty() {
            insert(&symbol, 0)?;
        } else {
            expand_range(&symbol, suffix, escape, insert)?;
        }
    }
    Err(b"incomplete CHARMAP section")
}

pub(super) struct Conversion<'a> {
    entries: BTreeMap<&'a [u8], Option<&'a [u8]>>,
    replacement: &'a [u8],
}

impl<'a> Conversion<'a> {
    pub(super) fn new(from: &'a Symbols, to: &'a Symbols, omit: bool) -> Self {
        let mut entries = BTreeMap::new();
        for (name, bytes) in from {
            let replacement = to.get(name).map(Box::as_ref);
            let mapping = entries.entry(bytes.as_ref()).or_insert(None);
            if mapping.is_none() {
                *mapping = replacement;
            }
        }
        let replacement = if omit { None } else { to.get(b"question-mark".as_slice()) };
        Self { entries, replacement: replacement.map_or(&[], Box::as_ref) }
    }

    pub(super) fn stream(
        &self, fd: i32, mut emit: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<bool, u32> {
        let mut input = [0; PIPE_BUF];
        let mut output_buffer = [0; PIPE_BUF];
        let mut pending = 0;
        let mut altered = false;
        loop {
            let count = match read(fd, &mut input[pending..]) {
                Err(EINTR) => continue,
                result => result?,
            };
            let end = pending + count;
            let mut start = 0;
            let mut used = 0;
            while start < end {
                let Some((length, output)) = self.next(&input[start..end], count == 0) else { break };
                let bytes = output.unwrap_or(self.replacement);
                if used + bytes.len() > output_buffer.len() {
                    emit(&output_buffer[..used])?;
                    used = 0;
                }
                output_buffer[used..used + bytes.len()].copy_from_slice(bytes);
                used += bytes.len();
                altered |= output.is_none();
                start += length;
            }
            if used != 0 {
                emit(&output_buffer[..used])?;
            }
            if count == 0 {
                return Ok(altered);
            }
            input.copy_within(start..end, 0);
            pending = end - start;
        }
    }

    fn next(&self, input: &[u8], eof: bool) -> Option<(usize, Option<&'a [u8]>)> {
        let mut matched = None;
        for length in 1..=input.len() {
            let prefix = &input[..length];
            let mut possible = self.entries.range::<[u8], _>((Included(prefix), Unbounded));
            let Some((&encoded, &output)) = possible.next().filter(|(key, _)| key.starts_with(prefix))
            else { return Some(matched.unwrap_or((1, None))) };
            if encoded == prefix {
                matched = Some((length, output));
                if !possible.next().is_some_and(|(key, _)| key.starts_with(prefix)) {
                    return matched;
                }
            }
        }
        eof.then(|| matched.unwrap_or((input.len(), None)))
    }
}
