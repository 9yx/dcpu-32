//! Buffered I/O shared by guest text utilities.
use alloc::vec::Vec;
use dcpu32_programs::io::write_all;
use dcpu32_user::{read, ENOMEM};

const BLOCK: usize = 4096;

/// Visit each input line without its trailing LF.
pub fn for_each_line(
    fd: i32,
    mut visit: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut block = [0; BLOCK];
    let mut pending = Vec::new();
    loop {
        let count = read(fd, &mut block)?;
        if count == 0 {
            break;
        }
        for chunk in block[..count].split_inclusive(|&byte| byte == b'\n') {
            let complete = chunk.strip_suffix(b"\n");
            if pending.is_empty() {
                if let Some(line) = complete {
                    visit(line)?;
                    continue;
                }
            }
            let bytes = complete.unwrap_or(chunk);
            pending.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
            pending.extend_from_slice(bytes);
            if complete.is_some() {
                visit(&pending)?;
                pending.clear();
            }
        }
    }
    if !pending.is_empty() {
        visit(&pending)?;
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
        Self { fd, bytes: [0; BLOCK], used: 0 }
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
