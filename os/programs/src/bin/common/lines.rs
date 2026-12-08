//! Buffered I/O shared by guest text utilities.
use alloc::vec::Vec;
use dcpu32_programs::io::write_all;
use dcpu32_user::{ENOMEM, ESPIPE, SEEK_CUR, lseek, read};

const BLOCK: usize = 4096;

/// Read successive lines without allocating for lines contained in one block.
pub struct LineReader {
    block: [u8; BLOCK],
    start: usize,
    end: usize,
    pending: Vec<u8>,
}

impl LineReader {
    pub fn new() -> Self {
        Self {
            block: [0; BLOCK],
            start: 0,
            end: 0,
            pending: Vec::new(),
        }
    }

    pub fn next(&mut self, fd: i32) -> Result<Option<&[u8]>, u32> {
        self.next_record(fd)
            .map(|record| record.map(|(line, _)| line))
    }

    /// Return the line bytes and whether the input contained a trailing LF.
    pub fn next_record(&mut self, fd: i32) -> Result<Option<(&[u8], bool)>, u32> {
        self.pending.clear();
        loop {
            if self.start == self.end {
                self.end = read(fd, &mut self.block)?;
                self.start = 0;
                if self.end == 0 {
                    return Ok(
                        (!self.pending.is_empty()).then_some((self.pending.as_slice(), false))
                    );
                }
            }

            let bytes = &self.block[self.start..self.end];
            if let Some(newline) = bytes.iter().position(|&byte| byte == b'\n') {
                self.start += newline + 1;
                if self.pending.is_empty() {
                    return Ok(Some((&bytes[..newline], true)));
                }
                self.pending.try_reserve(newline).map_err(|_| ENOMEM)?;
                self.pending.extend_from_slice(&bytes[..newline]);
                return Ok(Some((&self.pending, true)));
            }
            self.pending.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
            self.pending.extend_from_slice(bytes);
            self.start = self.end;
        }
    }

    /// Return buffered bytes and any lookahead record to a seekable input.
    pub fn rewind_unread(&mut self, fd: i32, lookahead: usize) -> Result<(), u32> {
        let unread = self.end - self.start + lookahead;
        if unread != 0 {
            match lseek(fd, -(unread as i64), SEEK_CUR) {
                Ok(_) | Err(ESPIPE) => self.start = self.end,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// Visit each input line without its trailing LF.
pub fn for_each_line(fd: i32, mut visit: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    let mut reader = LineReader::new();
    while let Some(line) = reader.next(fd)? {
        visit(line)?;
    }
    Ok(())
}

pub struct BufferedOutput {
    fd: i32,
    bytes: [u8; BLOCK],
    used: usize,
}

impl BufferedOutput {
    pub fn new(fd: i32) -> Self {
        Self {
            fd,
            bytes: [0; BLOCK],
            used: 0,
        }
    }

    pub fn append(&mut self, mut bytes: &[u8]) -> Result<(), u32> {
        while !bytes.is_empty() {
            let count = bytes.len().min(self.bytes.len() - self.used);
            self.bytes[self.used..self.used + count].copy_from_slice(&bytes[..count]);
            self.used += count;
            bytes = &bytes[count..];
            if self.used == self.bytes.len() {
                self.flush()?;
            }
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), u32> {
        write_all(self.fd, &self.bytes[..self.used])?;
        self.used = 0;
        Ok(())
    }
}
