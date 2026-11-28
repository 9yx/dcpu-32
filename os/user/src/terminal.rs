//! Terminal input discipline. The device adapter supplies available bytes.
use crate::termios::*;

const MAX_CANON: usize = 256;
const INPUT_BYTES: usize = 1024;

pub(crate) struct Terminal {
    pub attrs: Termios,
    line: [u8; MAX_CANON],
    length: usize,
    consumed: usize,
    ready: bool,
    queued: [u8; INPUT_BYTES],
    first: usize,
    count: usize,
    interrupted: bool,
}

impl Terminal {
    pub(crate) const fn new() -> Self {
        Self {
            attrs: Termios::INITIAL,
            line: [0; MAX_CANON],
            length: 0,
            consumed: 0,
            ready: false,
            queued: [0; INPUT_BYTES],
            first: 0,
            count: 0,
            interrupted: false,
        }
    }

    pub(crate) fn flush_input(&mut self) {
        self.discard_line();
        self.count = 0;
    }

    fn discard_line(&mut self) {
        self.length = 0;
        self.consumed = 0;
        self.ready = false;
    }

    #[inline]
    pub(crate) fn monitors_interrupts(&self) -> bool {
        self.attrs.c_lflag & ISIG != 0 && self.attrs.c_cc[VINTR] != 0
    }

    pub(crate) fn take_interrupt(&mut self) -> bool {
        core::mem::take(&mut self.interrupted)
    }

    fn is_interrupt(&mut self, byte: u8) -> bool {
        if !self.monitors_interrupts() || byte != self.attrs.c_cc[VINTR] {
            return false;
        }
        if self.attrs.c_lflag & NOFLSH == 0 {
            self.flush_input();
        }
        self.interrupted = true;
        true
    }

    /// Drain one hardware FIFO per iteration, leaving bytes after VINTR
    /// for the next pass so the signal can be posted first.
    pub(crate) fn poll_input(&mut self, mut get: impl FnMut() -> Result<Option<u8>, u32>) -> Result<(), u32> {
        for _ in 0..256 {
            let Some(byte) = get()? else { break; };
            if self.is_interrupt(byte) {
                break;
            }
            if self.count < INPUT_BYTES {
                self.queued[(self.first + self.count) % INPUT_BYTES] = byte;
                self.count += 1;
            }
        }
        Ok(())
    }

    fn read_byte(&mut self, get: &mut impl FnMut() -> Result<Option<u8>, u32>) -> Result<Option<u8>, u32> {
        if self.count != 0 {
            let byte = self.queued[self.first];
            self.first = (self.first + 1) % INPUT_BYTES;
            self.count -= 1;
            return Ok(Some(byte));
        }
        let Some(byte) = get()? else { return Ok(None); };
        if self.is_interrupt(byte) { Ok(None) } else { Ok(Some(byte)) }
    }

    pub(crate) fn read(
        &mut self,
        output: &mut [u8],
        mut put: impl FnMut(u8),
        mut get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Result<Option<usize>, u32> {
        if output.is_empty() {
            return Ok(Some(0));
        }
        if self.attrs.c_lflag & ICANON != 0 {
            while !self.ready {
                let Some(byte) = self.read_byte(&mut get)? else { return Ok(None); };
                self.canonical_byte(self.map_input(byte), &mut put);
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
                self.discard_line();
            }
            return Ok(Some(count));
        }
        for (i, dst) in output.iter_mut().enumerate() {
            match self.read_byte(&mut get) {
                Ok(Some(byte)) => {
                    *dst = self.map_input(byte);
                    self.echo(*dst, &mut put);
                }
                Ok(None) | Err(_) if i != 0 => return Ok(Some(i)),
                Ok(None) => return Ok(None),
                Err(errno) => return Err(errno),
            }
        }
        Ok(Some(output.len()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupt_discards_earlier_input_and_respects_noflsh() {
        for keep in [false, true] {
            let mut tty = Terminal::new();
            if keep {
                tty.attrs.c_lflag |= NOFLSH;
            }
            let mut bytes = b"old\n\x03new\n".iter().copied();
            tty.poll_input(|| Ok(bytes.next())).unwrap();
            assert!(tty.take_interrupt());
            tty.poll_input(|| Ok(bytes.next())).unwrap();
            let mut line = [0; 8];
            assert_eq!(tty.read(&mut line, |_| {}, || Ok(None)), Ok(Some(4)));
            assert_eq!(&line[..4], if keep { b"old\n" } else { b"new\n" });
            if keep {
                assert_eq!(tty.read(&mut line, |_| {}, || Ok(None)), Ok(Some(4)));
                assert_eq!(&line[..4], b"new\n");
            }
        }
    }

    #[test]
    fn raw_input_uses_the_configured_interrupt_character() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = ISIG;
        tty.attrs.c_cc[VINTR] = b'!';
        let mut bytes = [3, b'!'].into_iter();
        let mut data = [0; 2];
        assert_eq!(tty.read(&mut data, |_| {}, || Ok(bytes.next())), Ok(Some(1)));
        assert_eq!(data[0], 3);
        assert!(tty.take_interrupt());

        tty.attrs.c_lflag = 0;
        let mut bytes = [3, b'!'].into_iter();
        assert_eq!(tty.read(&mut data, |_| {}, || Ok(bytes.next())), Ok(Some(2)));
        assert_eq!(data, [3, b'!']);
        assert!(!tty.take_interrupt());
    }
}
