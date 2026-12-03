//! Evaluate POSIX csplit operands against the indexed input.
use alloc::vec::Vec;
use dcpu32_user::{
    regex::{CompileError, MatchOptions, Regex, Syntax},
    EINVAL, ENOMEM, EOVERFLOW,
};

pub(super) fn decimal(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0usize, |value, &byte| {
        let digit = byte.checked_sub(b'0').filter(|&digit| digit < 10)?;
        value.checked_mul(10)?.checked_add(usize::from(digit))
    })
}

pub(super) struct Sections<'a> {
    bytes: &'a [u8],
    offsets: Vec<usize>,
    current: usize,
    searched: bool,
}

impl<'a> Sections<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Result<Self, u32> {
        let mut offsets = Vec::new();
        // Keep the end offset of each line, including an unterminated last line.
        offsets.try_reserve(1).map_err(|_| ENOMEM)?;
        offsets.push(0);
        for (index, &byte) in bytes.iter().enumerate() {
            if byte == b'\n' || index == bytes.len() - 1 {
                offsets.try_reserve(1).map_err(|_| ENOMEM)?;
                offsets.push(index + 1);
            }
        }
        Ok(Self { bytes, offsets, current: 0, searched: false })
    }

    pub(super) fn split<'arg>(
        mut self, args: impl Iterator<Item = &'arg [u8]>,
        mut emit: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let mut args = args.peekable();
        while let Some(operand) = args.next() {
            let repeats = match args.next_if(|word| word.starts_with(b"{")) {
                Some(word) => decimal(word.strip_prefix(b"{").unwrap().strip_suffix(b"}").ok_or(EINVAL)?)
                    .ok_or(EINVAL)?,
                None => 0,
            };
            match operand.first() {
                Some(b'/' | b'%') => self.pattern(operand, repeats, &mut emit)?,
                _ => {
                    let step = decimal(operand).filter(|&step| step != 0).ok_or(EINVAL)?;
                    for repetition in 0..=repeats {
                        let end = if repetition == 0 { step - 1 }
                            else { self.current.checked_add(step).ok_or(EOVERFLOW)? };
                        if end >= self.offsets.len() - 1 {
                            return Err(EINVAL);
                        }
                        self.section(end, true, &mut emit)?;
                    }
                }
            }
        }
        emit(&self.bytes[self.offsets[self.current]..])
    }

    fn pattern(
        &mut self, operand: &[u8], repeats: usize,
        emit: &mut impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let (source, offset) = pattern_operand(operand)?;
        let regex = Regex::compile(&source, Syntax::Basic).map_err(|error| match error {
            CompileError::Syntax(_) => EINVAL,
            CompileError::Space => ENOMEM,
        })?;
        let mut matcher = regex.matcher()?;
        for _ in 0..=repeats {
            let skip = usize::from(self.searched || self.current != 0);
            let first = self.current.checked_add(skip).ok_or(EOVERFLOW)?;
            self.searched = true;
            let mut end = None;
            if let Some(lines) = self.offsets.get(first..) {
                for (index, pair) in lines.windows(2).enumerate() {
                    let line = &self.bytes[pair[0]..pair[1]];
                    let line = line.strip_suffix(b"\n").unwrap_or(line);
                    if matcher.is_match(line, MatchOptions::default())? {
                        end = (first + index).checked_add_signed(offset);
                        break;
                    }
                }
            }
            self.section(end.ok_or(EINVAL)?, operand[0] == b'/', emit)?;
        }
        Ok(())
    }

    fn section(
        &mut self, end: usize, emit_section: bool, emit: &mut impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        if end < self.current || end >= self.offsets.len() {
            return Err(EINVAL);
        }
        if emit_section {
            emit(&self.bytes[self.offsets[self.current]..self.offsets[end]])?;
        }
        self.current = end;
        Ok(())
    }
}

fn pattern_operand(operand: &[u8]) -> Result<(Vec<u8>, isize), u32> {
    let (&delimiter, mut tail) = operand.split_first().ok_or(EINVAL)?;
    let mut pattern = Vec::new();
    pattern.try_reserve_exact(tail.len()).map_err(|_| ENOMEM)?;
    while let Some((&byte, rest)) = tail.split_first() {
        tail = rest;
        if byte == delimiter {
            let offset = match tail {
                [] => 0,
                [b'-', rest @ ..] => decimal(rest).and_then(|n| isize::try_from(n).ok())
                    .and_then(isize::checked_neg).ok_or(EINVAL)?,
                rest => decimal(rest.strip_prefix(b"+").unwrap_or(rest))
                    .and_then(|n| isize::try_from(n).ok()).ok_or(EINVAL)?,
            };
            return Ok((pattern, offset));
        }
        if byte == b'\\' {
            let (&escaped, rest) = tail.split_first().ok_or(EINVAL)?;
            tail = rest;
            // Delimiters have no BRE meaning. Leave other escapes to the matcher.
            if escaped != delimiter {
                pattern.push(byte);
            }
            pattern.push(escaped);
        } else {
            pattern.push(byte);
        }
    }
    Err(EINVAL)
}
