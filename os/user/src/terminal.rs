//! Terminal input discipline. The device adapter supplies available bytes.
use crate::termios::*;
use dcpu32_os_abi::signal::{SIGINT, SIGTSTP};

pub(crate) const MAX_CANON: usize = 256;
pub(crate) const INPUT_BYTES: usize = 1024;

#[derive(Clone, Copy)]
pub(crate) struct ReadTimer {
    controls: u16,
    observed: u32,
    pub(crate) deadline: Option<u64>,
}

impl ReadTimer {
    pub(crate) const IDLE: Self = Self { controls: 0, observed: 0, deadline: None };

    pub(crate) fn ready(
        &mut self, controls: u16, capacity: usize, available: usize, received: u32,
        clock: impl FnOnce() -> Result<u64, u32>,
    ) -> Result<bool, u32> {
        if self.controls != controls {
            *self = Self { controls, ..Self::IDLE };
        }
        let [min, time] = controls.to_le_bytes();
        let minimum = capacity.min(usize::from(min));
        if available >= minimum && (min != 0 || time == 0 || available != 0) {
            return Ok(true);
        }
        if time == 0 || (min != 0 && available == 0) {
            self.deadline = None;
            self.observed = received;
            return Ok(false);
        }
        let now = clock()?;
        if self.deadline.is_none() || (min != 0 && received != self.observed) {
            self.deadline = Some(now.saturating_add(u64::from(time) * 100_000));
        }
        self.observed = received;
        Ok(self.deadline.is_some_and(|deadline| now >= deadline))
    }
}

pub(crate) struct Terminal {
    pub attrs: Termios,
    line: [u8; MAX_CANON],
    length: usize,
    consumed: usize,
    ready: bool,
    queued: [u8; INPUT_BYTES],
    first: usize,
    count: usize,
    received: u32,
    signal: Option<i32>,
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
            received: 0,
            signal: None,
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
    pub(crate) fn monitors_signals(&self) -> bool {
        self.attrs.c_lflag & ISIG != 0 && (self.attrs.c_cc[VINTR] | self.attrs.c_cc[VSUSP]) != 0
    }

    pub(crate) fn take_signal(&mut self) -> Option<i32> {
        self.signal.take()
    }

    fn process_signal(&mut self, byte: u8) -> bool {
        if byte == 0 || self.attrs.c_lflag & ISIG == 0 {
            return false;
        }
        let signal = if byte == self.attrs.c_cc[VINTR] {
            SIGINT
        } else if byte == self.attrs.c_cc[VSUSP] {
            SIGTSTP
        } else {
            return false;
        };
        if self.attrs.c_lflag & NOFLSH == 0 {
            self.flush_input();
        }
        self.signal = Some(signal);
        true
    }

    /// Drain one hardware FIFO per iteration. Leave bytes after a signal
    /// character for the next pass so the signal can be posted first.
    pub(crate) fn poll_input(&mut self, mut get: impl FnMut() -> Result<Option<u8>, u32>) -> Result<(), u32> {
        for _ in 0..256 {
            let Some(byte) = get()? else { break; };
            if self.process_signal(byte) {
                break;
            }
            if self.count < INPUT_BYTES {
                self.queued[(self.first + self.count) % INPUT_BYTES] = byte;
                self.count += 1;
                self.received = self.received.wrapping_add(1);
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
        if self.process_signal(byte) { Ok(None) } else { Ok(Some(byte)) }
    }

    pub(crate) fn readable(&mut self, put: &mut impl FnMut(u8)) -> bool {
        if self.attrs.c_lflag & ICANON != 0 {
            self.prepare_line(put, &mut || Ok(None)).expect("in-memory terminal");
            self.ready
        } else {
            let min = self.attrs.c_cc[VMIN];
            let threshold = if self.attrs.c_cc[VTIME] == 0 { usize::from(min).max(1) } else { 1 };
            self.raw_available() >= threshold
        }
    }

    pub(crate) fn raw_available(&self) -> usize {
        self.length - self.consumed + self.count
    }

    pub(crate) fn received(&self) -> u32 {
        self.received
    }

    pub(crate) fn raw_prefix(&self, output: &mut [u8]) -> usize {
        let line = output.len().min(self.length - self.consumed);
        output[..line].copy_from_slice(&self.line[self.consumed..self.consumed + line]);
        let queued = (output.len() - line).min(self.count);
        for (index, byte) in output[line..line + queued].iter_mut().enumerate() {
            *byte = self.map_input(self.queued[(self.first + index) % INPUT_BYTES]);
        }
        line + queued
    }

    pub(crate) fn consume_raw(&mut self, count: usize, mut put: impl FnMut(u8)) {
        let line = count.min(self.length - self.consumed);
        self.consumed += line;
        if self.consumed == self.length {
            self.discard_line();
        }
        for _ in line..count {
            self.echo(self.map_input(self.queued[self.first]), &mut put);
            self.first = (self.first + 1) % INPUT_BYTES;
            self.count -= 1;
        }
    }

    fn prepare_line(
        &mut self, put: &mut impl FnMut(u8), get: &mut impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Result<(), u32> {
        while !self.ready {
            let Some(byte) = self.read_byte(get)? else { break; };
            self.canonical_byte(self.map_input(byte), put);
        }
        Ok(())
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
            self.prepare_line(&mut put, &mut get)?;
            if !self.ready {
                return Ok(None);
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
    fn interbyte_timer_starts_after_input_and_restarts_on_more_input() {
        let controls = u16::from_le_bytes([4, 1]);
        let mut timer = ReadTimer::IDLE;
        assert_eq!(timer.ready(controls, 16, 0, 0, || panic!()), Ok(false));
        assert_eq!(timer.deadline, None);
        assert_eq!(timer.ready(controls, 16, 1, 1, || Ok(20)), Ok(false));
        assert_eq!(timer.deadline, Some(100_020));
        assert_eq!(timer.ready(controls, 16, 3, 3, || Ok(80_000)), Ok(false));
        assert_eq!(timer.deadline, Some(180_000));
        assert_eq!(timer.ready(controls, 16, 3, 3, || Ok(179_999)), Ok(false));
        assert_eq!(timer.ready(controls, 16, 3, 3, || Ok(180_000)), Ok(true));
        assert_eq!(timer.ready(controls, 16, 0, 3, || panic!()), Ok(false));
        assert_eq!(timer.deadline, None);
        assert_eq!(timer.ready(controls, 2, 2, 5, || panic!()), Ok(true));
    }

    #[test]
    fn minimum_only_immediate_and_relative_timeout_modes() {
        let mut timer = ReadTimer::IDLE;
        assert_eq!(timer.ready(0, 16, 0, 0, || panic!()), Ok(true));
        assert_eq!(timer.ready(3, 16, 2, 2, || panic!()), Ok(false));
        assert_eq!(timer.ready(3, 16, 3, 3, || panic!()), Ok(true));
        let controls = u16::from_le_bytes([0, 2]);
        assert_eq!(timer.ready(controls, 16, 0, 3, || Ok(100)), Ok(false));
        assert_eq!(timer.deadline, Some(200_100));
        assert_eq!(timer.ready(controls, 16, 0, 3, || Ok(200_100)), Ok(true));
        assert_eq!(timer.ready(controls, 16, 1, 4, || panic!()), Ok(true));
    }

    #[test]
    fn interrupt_discards_earlier_input_and_respects_noflsh() {
        for keep in [false, true] {
            let mut tty = Terminal::new();
            if keep {
                tty.attrs.c_lflag |= NOFLSH;
            }
            let mut bytes = b"old\n\x03new\n".iter().copied();
            tty.poll_input(|| Ok(bytes.next())).unwrap();
            assert_eq!(tty.take_signal(), Some(SIGINT));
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
    fn suspend_character_can_be_configured_or_disabled_without_icanon() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = ISIG;
        tty.attrs.c_cc[VINTR] = 0;
        tty.attrs.c_cc[VSUSP] = b'!';
        assert!(tty.monitors_signals());
        let mut input = [0x1a, b'!'].into_iter();
        let mut output = [0; 2];
        assert_eq!(tty.read(&mut output, |_| {}, || Ok(input.next())), Ok(Some(1)));
        assert_eq!(output[0], 0x1a);
        assert_eq!(tty.take_signal(), Some(SIGTSTP));

        tty.attrs.c_cc[VSUSP] = 0;
        assert!(!tty.monitors_signals());
        let mut input = [0, b'!'].into_iter();
        assert_eq!(tty.read(&mut output, |_| {}, || Ok(input.next())), Ok(Some(2)));
        assert_eq!(output, [0, b'!']);
        assert_eq!(tty.take_signal(), None);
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
        assert_eq!(tty.take_signal(), Some(SIGINT));

        tty.attrs.c_lflag = 0;
        let mut bytes = [3, b'!'].into_iter();
        assert_eq!(tty.read(&mut data, |_| {}, || Ok(bytes.next())), Ok(Some(2)));
        assert_eq!(data, [3, b'!']);
        assert_eq!(tty.take_signal(), None);
    }
}
