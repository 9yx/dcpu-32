//! Shell input echoing and pre-execution diagnostics.
use super::{Shell, REDIRECT_FDS};
use crate::io::write_all;
use dcpu32_user::{allocator::Buffer, close, fcntl, F_DUPFD_CLOEXEC};

pub(super) struct Input {
    bytes: [u8; 128],
    used: usize,
}

impl Input {
    pub(super) fn new() -> Self {
        Self { bytes: [0; 128], used: 0 }
    }

    pub(super) fn push(&mut self, byte: u8) {
        self.bytes[self.used] = byte;
        self.used += 1;
        if self.used == self.bytes.len() {
            let _ = write_all(2, &self.bytes);
            self.used = 0;
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = write_all(2, &self.bytes[..self.used]);
    }
}

/// Keep diagnostics on the shell's stderr when this command redirects fd 2.
pub(super) struct Target {
    pub(super) fd: Option<i32>,
    copy: bool,
}

impl Target {
    pub(super) fn new(enabled: bool, redirects_stderr: impl FnOnce() -> bool) -> Self {
        if enabled && redirects_stderr() {
            return Self { fd: fcntl(2, F_DUPFD_CLOEXEC, REDIRECT_FDS as u32).ok(), copy: true };
        }
        Self { fd: enabled.then_some(2), copy: false }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(fd) = self.fd.filter(|_| self.copy) {
            let _ = close(fd);
        }
    }
}

impl Shell<'_> {
    pub(super) fn trace_words<'a>(&mut self, fd: Option<i32>, words: impl Iterator<Item = &'a [u8]>) {
        if let Some(fd) = fd {
            self.trace_line(fd, None, words);
        }
    }

    pub(super) fn trace_assignment(&mut self, fd: Option<i32>, name: &[u8], value: &[u8]) {
        if let Some(fd) = fd {
            self.trace_line(fd, Some(name), core::iter::once(value));
        }
    }

    #[inline(never)]
    fn trace_line<'a>(&mut self, fd: i32, name: Option<&[u8]>, words: impl Iterator<Item = &'a [u8]>) {
        self.with_prompt(b"PS4", b"+ ", None, |prefix| {
            let mut line = Buffer::new();
            let result = (|| {
                line.extend(prefix)?;
                if let Some(name) = name {
                    line.extend(name)?;
                    line.extend(b"=")?;
                }
                for (index, word) in words.enumerate() {
                    if index != 0 {
                        line.extend(b" ")?;
                    }
                    append_word(&mut line, word)?;
                }
                line.extend(b"\n")
            })();
            if result.is_ok() {
                let _ = write_all(fd, &line);
            }
        });
    }
}

fn append_word(line: &mut Buffer<u8>, word: &[u8]) -> Result<(), u32> {
    if !word.is_empty() && word.iter().all(|byte| {
        byte.is_ascii_alphanumeric() || b"_./=:,+%-@".contains(byte)
    }) {
        return line.extend(word);
    }
    line.extend(b"'")?;
    let mut parts = word.split(|&byte| byte == b'\'');
    line.extend(parts.next().unwrap())?;
    for part in parts {
        line.extend(b"'\\''")?;
        line.extend(part)?;
    }
    line.extend(b"'")
}
