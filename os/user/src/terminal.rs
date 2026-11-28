//! Terminal input discipline. The UART and wait-for-interrupt adapter supply bytes.
use crate::{termios::*, EAGAIN, EIO};

const MAX_CANON: usize = 256;

pub(crate) struct Terminal {
    pub attrs: Termios,
    line: [u8; MAX_CANON],
    length: usize,
    consumed: usize,
    ready: bool,
}

impl Terminal {
    pub(crate) const fn new() -> Self {
        Self {
            attrs: Termios::INITIAL,
            line: [0; MAX_CANON],
            length: 0,
            consumed: 0,
            ready: false,
        }
    }

    pub(crate) fn discard(&mut self) {
        self.length = 0;
        self.consumed = 0;
        self.ready = false;
    }

    pub(crate) fn read(
        &mut self,
        output: &mut [u8],
        nonblocking: bool,
        mut put: impl FnMut(u8),
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Result<usize, u32> {
        if output.is_empty() {
            return Ok(0);
        }
        let no_input = if nonblocking { EAGAIN } else { EIO };
        if self.attrs.c_lflag & ICANON != 0 {
            while !self.ready {
                let byte = self.map_input(get(!nonblocking)?.ok_or(no_input)?);
                self.canonical_byte(byte, &mut put);
            }
        } else if self.length != 0 {
            // A mode change can leave an interrupted canonical line pending.
            self.ready = true;
        }
        if self.ready {
            let count = output.len().min(self.length - self.consumed);
            output[..count].copy_from_slice(&self.line[self.consumed..self.consumed + count]);
            self.consumed += count;
            if self.consumed == self.length {
                self.discard();
            }
            return Ok(count);
        }
        for (i, dst) in output.iter_mut().enumerate() {
            match get(i == 0 && !nonblocking) {
                Ok(Some(byte)) => {
                    *dst = self.map_input(byte);
                    self.echo(*dst, &mut put);
                }
                Ok(None) | Err(_) if i != 0 => return Ok(i),
                Ok(None) => return Err(no_input),
                Err(errno) => return Err(errno),
            }
        }
        Ok(output.len())
    }

    fn map_input(&self, byte: u8) -> u8 {
        if byte == b'\r' && self.attrs.c_iflag & ICRNL != 0 {
            b'\n'
        } else {
            byte
        }
    }

    fn echo(&self, byte: u8, put: &mut impl FnMut(u8)) {
        if self.attrs.c_lflag & ECHO != 0 {
            put(byte);
        }
    }

    fn canonical_byte(&mut self, byte: u8, put: &mut impl FnMut(u8)) {
        let is = |control: usize| byte != 0 && self.attrs.c_cc[control] == byte;
        if byte == b'\n' || is(VEOL) {
            self.line[self.length] = byte;
            self.length += 1;
            self.ready = true;
            self.echo(byte, put);
        } else if is(VEOF) {
            self.ready = true;
        } else if is(VERASE) {
            if self.length != 0 {
                self.length -= 1;
                if self.attrs.c_lflag & (ECHO | ECHOE) == (ECHO | ECHOE) {
                    for byte in b"\x08 \x08" {
                        put(*byte);
                    }
                } else {
                    self.echo(byte, put);
                }
            }
        } else if is(VKILL) {
            self.length = 0;
            self.echo(byte, put);
        } else if self.length < MAX_CANON - 1 {
            // Reserve space for the delimiter even when input fills the line.
            self.line[self.length] = byte;
            self.length += 1;
            self.echo(byte, put);
        }
    }
}
