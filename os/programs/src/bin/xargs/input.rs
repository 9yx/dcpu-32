//! Buffered input and POSIX xargs quoting rules.
use alloc::vec::Vec;
use dcpu32_user::{encoding::case::CaseMapping, ffi::iswblank, lseek, read, ESPIPE, SEEK_CUR};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Words,
    Insert,
    Lines,
    Null,
}

pub(super) struct Input {
    buffer: [u8; 4096],
    from: usize,
    end: usize,
    ctype: CaseMapping,
    multibyte: bool,
}

impl Input {
    pub(super) const fn new(ctype: CaseMapping, multibyte: bool) -> Self {
        Self { buffer: [0; 4096], from: 0, end: 0, ctype, multibyte }
    }

    pub(super) fn rewind_unread(&self) -> Result<(), &'static [u8]> {
        let unread = self.end - self.from;
        if unread == 0 {
            return Ok(());
        }
        match lseek(0, -(unread as i64), SEEK_CUR) {
            Ok(_) | Err(ESPIPE) => Ok(()),
            Err(_) => Err(b"cannot restore stdin position"),
        }
    }

    fn fill(&mut self, minimum: usize) -> Result<(), &'static [u8]> {
        if self.end - self.from < minimum {
            self.buffer.copy_within(self.from..self.end, 0);
            self.end -= self.from;
            self.from = 0;
            while self.end < minimum {
                let count = read(0, &mut self.buffer[self.end..]).map_err(|_| b"cannot read stdin".as_slice())?;
                if count == 0 { break; }
                self.end += count;
            }
        }
        Ok(())
    }

    fn character(&mut self, mode: Mode) -> Result<Option<(&[u8], bool)>, &'static [u8]> {
        self.fill(1)?;
        let Some(&first) = self.buffer[..self.end].get(self.from) else { return Ok(None); };
        if mode == Mode::Null {
            self.from += 1;
            return Ok(Some((&self.buffer[self.from - 1..self.from], false)));
        }
        if self.multibyte {
            let width = match first {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 1,
            };
            self.fill(width)?;
        }
        let start = self.from;
        let (width, blank) = self.ctype.decode(&self.buffer[start..self.end])
            .map_or((1, false), |(ch, width)| (width, iswblank(ch as u32) != 0));
        self.from += width;
        Ok(Some((&self.buffer[start..self.from], blank)))
    }

    pub(super) fn argument(
        &mut self, output: &mut Vec<u8>, limit: usize, mode: Mode,
    ) -> Result<bool, &'static [u8]> {
        output.clear();
        let mut quote = None;
        let mut started = false;
        let mut physical_line = false;
        let mut trailing = None;
        let mut trailing_too_long = false;

        while let Some((bytes, blank)) = self.character(mode)? {
            if mode == Mode::Null {
                if bytes == b"\0" { return Ok(true); }
                append(output, bytes, limit)?;
                started = true;
                continue;
            }

            if bytes == b"\0" { return Err(b"NUL byte in text input"); }
            if let Some(delimiter) = quote {
                if bytes == [delimiter] {
                    quote = None;
                } else if bytes == b"\n" {
                    return Err(b"unmatched quote");
                } else {
                    append(output, bytes, limit)?;
                }
                continue;
            }

            if bytes == b"\n" {
                if let Some(end) = trailing.take() {
                    output.truncate(end);
                    trailing_too_long = false;
                    physical_line = false;
                    continue;
                }
                if started && physical_line { return Ok(true); }
                continue;
            }

            if blank && !matches!(bytes, b"'" | b"\"" | b"\\") {
                match mode {
                    Mode::Words => {
                        if started { return Ok(true); }
                        continue;
                    }
                    Mode::Insert if !started => continue,
                    Mode::Lines => {
                        trailing.get_or_insert(output.len());
                        if bytes.len() <= limit - output.len() && !trailing_too_long {
                            append(output, bytes, limit)?;
                        } else {
                            trailing_too_long = true;
                        }
                        continue;
                    }
                    Mode::Insert | Mode::Null => (),
                }
            }

            if trailing_too_long { return Err(b"an input argument is too large"); }
            trailing = None;
            match bytes {
                [delimiter @ (b'\'' | b'"')] => quote = Some(*delimiter),
                b"\\" => {
                    let (escaped, _) = self.character(mode)?.ok_or(b"trailing backslash".as_slice())?;
                    if escaped == b"\0" { return Err(b"NUL byte in text input"); }
                    append(output, escaped, limit)?;
                }
                _ => append(output, bytes, limit)?,
            }
            started = true;
            physical_line = true;
        }

        if quote.is_some() { return Err(b"unmatched quote"); }
        if trailing_too_long { return Err(b"an input argument is too large"); }
        Ok(started)
    }
}

fn append(output: &mut Vec<u8>, bytes: &[u8], limit: usize) -> Result<(), &'static [u8]> {
    if bytes.len() > limit - output.len() {
        return Err(b"an input argument is too large");
    }
    output.try_reserve(bytes.len()).map_err(|_| b"out of memory".as_slice())?;
    output.extend_from_slice(bytes);
    Ok(())
}
