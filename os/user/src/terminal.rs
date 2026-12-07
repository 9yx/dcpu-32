//! Terminal input discipline. The device adapter supplies available bytes.
use crate::termios::*;
use dcpu32_os_abi::signal::{SIGINT, SIGQUIT, SIGTSTP};

pub(crate) const MAX_CANON: usize = 256;
pub(crate) const INPUT_BYTES: usize = 1024;
pub(crate) const TTY_RDEV: u32 = 1;
pub(crate) const CONSOLE_RDEV: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum TerminalDevice {
    Controlling = TTY_RDEV,
    SystemConsole = CONSOLE_RDEV,
}

impl TerminalDevice {
    pub(crate) fn from_rdev(device: u32) -> Option<Self> {
        match device {
            TTY_RDEV => Some(Self::Controlling),
            CONSOLE_RDEV => Some(Self::SystemConsole),
            _ => None,
        }
    }
}
// Leave room for one full UART receive FIFO after sending STOP.
const INPUT_STOP_AT: usize = INPUT_BYTES - 256;
const INPUT_START_AT: usize = INPUT_BYTES / 4;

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

#[derive(Clone, Copy)]
struct InputByte {
    byte: u8,
    literal: bool,
}

enum Received {
    Data(InputByte),
    Ignored,
    Signal,
}

struct InputHandshake {
    lines: u8,
    resume_at: usize,
    stop_at: usize,
    stopped: bool,
}

impl InputHandshake {
    const OFF: Self = Self { lines: 0, resume_at: 0, stop_at: 0, stopped: false };

    fn drive(
        lines: u8,
        ready: bool,
        mut set: impl FnMut(TerminalOutputLine, bool) -> Result<(), u32>,
    ) -> Result<(), u32> {
        if lines & 1 != 0 {
            set(TerminalOutputLine::Dtr, ready)?;
        }
        if lines & 2 != 0 {
            set(TerminalOutputLine::Rts, ready)?;
        }
        Ok(())
    }
}

pub(crate) struct Terminal {
    pub attrs: Termios,
    pub window_size: WinSize,
    line: [u8; MAX_CANON],
    echo_widths: [u8; MAX_CANON],
    length: usize,
    consumed: usize,
    ready: bool,
    queued: [InputByte; INPUT_BYTES],
    first: usize,
    count: usize,
    received: u32,
    received_by_byte: [u32; 256],
    literal_next: bool,
    column: usize,
    software_stopped: bool,
    application_stopped: bool,
    input_restart: Option<u8>,
    handshake: InputHandshake,
    serial_discard_nul: Option<bool>,
    pending_echo: [u8; INPUT_BYTES],
    echo_len: usize,
    output_generation: u32,
    signal: Option<i32>,
    uart_errors: u32,
}

impl Terminal {
    pub(crate) const fn new() -> Self {
        Self {
            attrs: Termios::INITIAL,
            window_size: WinSize::INITIAL,
            line: [0; MAX_CANON],
            echo_widths: [0; MAX_CANON],
            length: 0,
            consumed: 0,
            ready: false,
            queued: [InputByte { byte: 0, literal: false }; INPUT_BYTES],
            first: 0,
            count: 0,
            received: 0,
            received_by_byte: [0; 256],
            literal_next: false,
            column: 0,
            software_stopped: false,
            application_stopped: false,
            input_restart: None,
            handshake: InputHandshake::OFF,
            serial_discard_nul: None,
            pending_echo: [0; INPUT_BYTES],
            echo_len: 0,
            output_generation: 0,
            signal: None,
            uart_errors: 0,
        }
    }

    pub(crate) fn flush_input(&mut self) {
        self.discard_line();
        self.count = 0;
        self.literal_next = false;
    }

    fn discard_line(&mut self) {
        self.length = 0;
        self.consumed = 0;
        self.ready = false;
    }

    #[inline]
    pub(crate) fn monitors_signals(&self) -> bool {
        self.attrs.c_lflag & ISIG != 0
            && (self.attrs.c_cc[VINTR] | self.attrs.c_cc[VQUIT] | self.attrs.c_cc[VSUSP]) != 0
    }

    pub(crate) fn monitors_flow(&self) -> bool {
        self.attrs.c_iflag & (IXON | IXOFF) != 0 || self.handshake.lines != 0
    }

    pub(crate) fn output_stopped(&self) -> bool {
        self.application_stopped || self.software_stopped
    }

    pub(crate) fn output_pending(&self) -> bool {
        self.echo_len != 0
    }

    pub(crate) fn record_uart_errors(&mut self, errors: u32) {
        let accepted = if self.attrs.c_iflag & INPCK != 0 {
            errors
        } else {
            errors & !UART_PARITY_ERROR
        };
        self.uart_errors |= accepted;
    }

    pub(crate) fn queue_status(&mut self, acknowledge_errors: bool) -> crate::termios::TerminalQueueStatus {
        let errors = self.uart_errors;
        if acknowledge_errors {
            self.uart_errors = 0;
        }
        crate::termios::TerminalQueueStatus {
            input_bytes: self.raw_available() as u32,
            output_bytes: self.echo_len as u32,
            output_stopped: self.output_stopped(),
            input_throttled: self.input_restart.is_some() || self.handshake.stopped,
            overrun: errors & crate::termios::UART_OVERRUN != 0,
            framing_error: errors & UART_FRAMING_ERROR != 0,
            parity_error: errors & UART_PARITY_ERROR != 0,
        }
    }

    pub(crate) fn discard_output(&mut self) {
        self.record_output(1);
        self.echo_len = 0;
    }

    /// Valid for the lifetime of this line discipline. A saturated generation
    /// cannot be used to establish that subsequent output stayed unchanged.
    pub(crate) fn output_generation(&self) -> Result<u32, u32> {
        if self.output_generation == u32::MAX {
            Err(crate::EOVERFLOW)
        } else {
            Ok(self.output_generation)
        }
    }

    pub(crate) fn record_output(&mut self, count: usize) {
        self.output_generation = self.output_generation.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
    }

    pub(crate) fn set_serial_attrs(&mut self, attrs: Termios, discard_nul: bool) {
        self.set_attrs(attrs);
        self.serial_discard_nul = Some(discard_nul);
    }

    pub(crate) fn set_attrs(&mut self, attrs: Termios) {
        self.serial_discard_nul = None;
        if attrs.c_cc[VLNEXT] != self.attrs.c_cc[VLNEXT]
            || attrs.c_lflag & (ICANON | IEXTEN) != (ICANON | IEXTEN)
        {
            self.literal_next = false;
        }
        self.attrs = attrs.supported();
        if self.attrs.c_iflag & IXON == 0 {
            self.software_stopped = false;
        }
    }

    fn receive_byte(&mut self, byte: u8) -> Received {
        let byte = self.strip_input(byte);
        if byte == 0 && self.serial_discard_nul == Some(true) {
            return Received::Ignored;
        }
        if core::mem::take(&mut self.literal_next) {
            return Received::Data(InputByte { byte, literal: true });
        }
        if self.process_flow(byte) {
            return Received::Ignored;
        }
        if self.process_signal(byte) {
            return Received::Signal;
        }
        let Some(byte) = self.map_input(byte) else { return Received::Ignored; };
        if byte != 0 && byte == self.attrs.c_cc[VLNEXT]
            && self.attrs.c_lflag & (ICANON | IEXTEN) == (ICANON | IEXTEN)
        {
            self.literal_next = true;
            return Received::Ignored;
        }
        Received::Data(InputByte { byte, literal: false })
    }

    pub(crate) fn flow(&mut self, action: u32, mut put: impl FnMut(u8)) {
        match action {
            TCOOFF => self.application_stopped = true,
            TCOON => {
                self.application_stopped = false;
                self.software_stopped = false;
            }
            TCIOFF | TCION => {
                let byte = self.attrs.c_cc[if action == TCIOFF { VSTOP } else { VSTART }];
                if byte != 0 {
                    self.record_output(1);
                    put(byte);
                }
            }
            _ => unreachable!("validated tcflow action"),
        }
    }

    pub(crate) fn take_signal(&mut self) -> Option<i32> {
        self.signal.take()
    }

    fn input_signal(&self, byte: u8) -> Option<i32> {
        if byte == 0 || self.attrs.c_lflag & ISIG == 0 {
            return None;
        }
        if byte == self.attrs.c_cc[VINTR] {
            Some(SIGINT)
        } else if byte == self.attrs.c_cc[VQUIT] {
            Some(SIGQUIT)
        } else if byte == self.attrs.c_cc[VSUSP] {
            Some(SIGTSTP)
        } else {
            None
        }
    }

    fn process_signal(&mut self, byte: u8) -> bool {
        let Some(signal) = self.input_signal(byte) else { return false; };
        if self.attrs.c_lflag & NOFLSH == 0 {
            self.flush_input();
            self.discard_output();
        }
        self.signal = Some(signal);
        true
    }

    fn process_flow(&mut self, byte: u8) -> bool {
        if self.attrs.c_iflag & IXON == 0 {
            return false;
        }
        let serial = self.serial_discard_nul.is_some();
        if serial && byte == self.attrs.c_cc[VSTOP] {
            self.software_stopped = true;
            return true;
        }
        if (serial || byte != 0) && byte == self.attrs.c_cc[VSTART] {
            self.software_stopped = false;
            return true;
        }
        if !serial && byte != 0 && byte == self.attrs.c_cc[VSTOP] {
            self.software_stopped = true;
            return true;
        }
        if self.attrs.c_iflag & IXANY != 0 {
            self.software_stopped = false;
        }
        false
    }

    /// Drain one hardware FIFO per iteration. Leave bytes after a signal
    /// character for the next pass so the signal can be posted first.
    pub(crate) fn poll_input(&mut self, mut get: impl FnMut() -> Result<Option<u8>, u32>) -> Result<(), u32> {
        let report_pressure = self.input_restart.is_none() && self.input_flow_enabled();
        let (_, stop_at) = self.software_flow_limits();
        for _ in 0..256 {
            let Some(byte) = get()? else { break; };
            let byte = match self.receive_byte(byte) {
                Received::Data(byte) => byte,
                Received::Ignored => continue,
                Received::Signal => break,
            };
            if self.count < INPUT_BYTES {
                self.queued[(self.first + self.count) % INPUT_BYTES] = byte;
                self.count += 1;
                self.received = self.received.wrapping_add(1);
                self.record_received_byte(byte);
                if report_pressure && self.software_flow_depth() == stop_at {
                    break;
                }
            }
        }
        Ok(())
    }

    fn read_byte(&mut self, get: &mut impl FnMut() -> Result<Option<u8>, u32>) -> Result<Option<InputByte>, u32> {
        if self.count != 0 {
            let byte = self.queued[self.first];
            self.first = (self.first + 1) % INPUT_BYTES;
            self.count -= 1;
            return Ok(Some(byte));
        }
        while let Some(byte) = get()? {
            match self.receive_byte(byte) {
                Received::Data(byte) => {
                    self.record_received_byte(byte);
                    return Ok(Some(byte));
                }
                Received::Ignored => (),
                Received::Signal => break,
            }
        }
        Ok(None)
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

    pub(crate) fn set_pty_attrs(&mut self, attrs: Termios) {
        if self.consumed != 0 {
            self.line.copy_within(self.consumed..self.length, 0);
            self.echo_widths.copy_within(self.consumed..self.length, 0);
            self.length -= self.consumed;
            self.consumed = 0;
        }
        self.set_attrs(attrs);
    }

    pub(crate) fn ready_line(&self) -> Option<&[u8]> {
        self.ready.then(|| &self.line[self.consumed..self.length])
    }

    fn is_pty_flow_byte(&self, byte: u8) -> bool {
        !self.literal_next && self.attrs.c_iflag & IXON != 0
            && byte != 0 && (byte == self.attrs.c_cc[VSTART] || byte == self.attrs.c_cc[VSTOP])
    }

    pub(crate) fn pty_input_room(&self) -> bool {
        self.count < INPUT_BYTES
    }

    pub(crate) fn is_pty_control_byte(&self, byte: u8) -> bool {
        let byte = self.strip_input(byte);
        !self.literal_next && (self.is_pty_flow_byte(byte) || self.input_signal(byte).is_some())
    }

    /// Accept flow and signal controls even when the input queue is full.
    pub(crate) fn pty_receive(&mut self, byte: u8) -> bool {
        if !self.pty_input_room() && !self.is_pty_control_byte(byte) {
            return false;
        }
        let mut input = Some(byte);
        self.poll_input(|| Ok(input.take())).expect("in-memory PTY input");
        true
    }

    /// Raw input is echoed as it arrives, with room reserved for its expansion.
    pub(crate) fn pty_echo_space(&self, byte: u8) -> usize {
        let byte = self.strip_input(byte);
        if self.is_pty_flow_byte(byte) {
            return 0;
        }
        let byte = self.map_input(byte).unwrap_or(0);
        self.pty_cooked_echo_space(InputByte { byte, literal: self.literal_next })
    }

    fn pty_cooked_echo_space(&self, input: InputByte) -> usize {
        let InputByte { byte, literal } = input;
        let queued = 2 * self.echo_len;
        if self.attrs.c_lflag & ECHO == 0 {
            return queued + usize::from(self.attrs.c_lflag & ECHONL != 0) * 2;
        }
        if !literal && self.attrs.c_lflag & (ICANON | ECHOE) == ICANON | ECHOE
            && byte != 0 && (byte == self.attrs.c_cc[VWERASE] || byte == self.attrs.c_cc[VERASE])
        {
            let erase = 3 * self.echo_widths[..self.length].iter().map(|&n| usize::from(n)).sum::<usize>();
            queued + erase.max(4)
        } else {
            queued + 4
        }
    }

    pub(crate) fn pty_cook(&mut self, space: usize, mut put: impl FnMut(u8)) -> bool {
        if self.ready || self.count == 0 {
            return false;
        }
        let input = self.queued[self.first];
        let queued_echo = 2 * self.echo_len;
        let space = if self.output_stopped() {
            INPUT_BYTES - self.echo_len
        } else {
            space.saturating_sub(queued_echo)
        };
        if space < self.pty_cooked_echo_space(input) - queued_echo {
            return false;
        }
        self.first = (self.first + 1) % INPUT_BYTES;
        self.count -= 1;
        self.cook_byte(input, &mut put);
        true
    }

    /// Retire the bytes exposed by raw_prefix after switching out of canonical mode.
    pub(crate) fn pty_consume_raw(&mut self, count: usize) {
        let line = count.min(self.length - self.consumed);
        self.consume_line(line);
        self.first = (self.first + count - line) % INPUT_BYTES;
        self.count -= count - line;
    }

    pub(crate) fn pty_raw_input(&mut self, byte: u8, put: &mut impl FnMut(u8)) -> Option<u8> {
        let Received::Data(input) = self.receive_byte(byte) else { return None };
        self.echo(input.byte, input.literal, put);
        Some(input.byte)
    }

    /// Write as many source bytes as fit after output processing.
    pub(crate) fn pty_write(
        &mut self, input: &[u8], mut space: usize, mut put: impl FnMut(u8),
    ) -> usize {
        if self.output_stopped() || self.output_pending() {
            return 0;
        }
        // The caller flushes pending echo before supplying the remaining space.
        let mut written = 0;
        for &byte in input {
            let (bytes, len, column) = self.pty_output_byte(byte);
            if len > space {
                break;
            }
            bytes[..len].iter().copied().for_each(&mut put);
            self.record_output(len);
            space -= len;
            self.column = column;
            written += 1;
        }
        written
    }

    pub(crate) fn pty_write_fits(&self, byte: u8, space: usize) -> bool {
        !self.output_stopped() && !self.output_pending() && self.pty_output_byte(byte).1 <= space
    }

    fn pty_output_byte(&self, byte: u8) -> ([u8; 2], usize, usize) {
        let mut column = self.column;
        let mut bytes = [0; 2];
        let mut len = 0;
        Self::write_processed(self.attrs.c_oflag, &mut column, &[byte], &mut |out| {
            bytes[len] = out;
            len += 1;
        });
        (bytes, len, column)
    }

    pub(crate) fn pty_resume_echo(&mut self, space: usize, put: &mut impl FnMut(u8)) -> bool {
        if space < 2 * self.echo_len {
            return false;
        }
        self.flush_output(put);
        !self.output_pending()
    }

    pub(crate) fn raw_available(&self) -> usize {
        self.length - self.consumed + self.count
    }

    fn record_received_byte(&mut self, byte: InputByte) {
        let count = &mut self.received_by_byte[usize::from(byte.byte)];
        *count = count.wrapping_add(1);
    }

    pub(crate) fn received_byte_count(&self, byte: u8) -> u32 {
        self.received_by_byte[usize::from(byte)]
    }

    pub(crate) fn received(&self) -> u32 {
        self.received
    }

    pub(crate) fn raw_prefix(&self, output: &mut [u8]) -> usize {
        let line = output.len().min(self.length - self.consumed);
        output[..line].copy_from_slice(&self.line[self.consumed..self.consumed + line]);
        let queued = (output.len() - line).min(self.count);
        for (index, byte) in output[line..line + queued].iter_mut().enumerate() {
            *byte = self.queued[(self.first + index) % INPUT_BYTES].byte;
        }
        line + queued
    }

    pub(crate) fn consume_raw(&mut self, count: usize, mut put: impl FnMut(u8)) {
        let line = count.min(self.length - self.consumed);
        self.consume_line(line);
        for _ in line..count {
            let input = self.queued[self.first];
            self.echo(input.byte, input.literal, &mut put);
            self.first = (self.first + 1) % INPUT_BYTES;
            self.count -= 1;
        }
    }

    fn prepare_line(
        &mut self, put: &mut impl FnMut(u8), get: &mut impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Result<(), u32> {
        while !self.ready {
            let Some(byte) = self.read_byte(get)? else { break; };
            self.cook_byte(byte, put);
        }
        Ok(())
    }

    fn cook_byte(&mut self, input: InputByte, put: &mut impl FnMut(u8)) {
        if input.literal {
            self.append_line(input.byte, true, put);
        } else {
            self.canonical_byte(input.byte, put);
        }
    }

    pub(crate) fn canonical_line(
        &mut self,
        capacity: usize,
        mut put: impl FnMut(u8),
        mut get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Result<Option<&[u8]>, u32> {
        self.prepare_line(&mut put, &mut get)?;
        let input = &self.line[self.consumed..self.length];
        Ok(self.ready.then(|| &input[..input.len().min(capacity)]))
    }

    pub(crate) fn consume_line(&mut self, count: usize) {
        self.consumed += count;
        if self.consumed == self.length {
            self.discard_line();
        }
    }

    fn strip_input(&self, byte: u8) -> u8 {
        if self.attrs.c_iflag & ISTRIP != 0 { byte & 0x7f } else { byte }
    }

    fn map_input(&self, byte: u8) -> Option<u8> {
        let flags = self.attrs.c_iflag;
        match byte {
            b'\r' if flags & IGNCR != 0 => None,
            b'\r' if flags & ICRNL != 0 => Some(b'\n'),
            b'\n' if flags & INLCR != 0 => Some(b'\r'),
            _ => Some(byte),
        }
    }

    pub(crate) fn write(&mut self, input: &[u8], put: &mut impl FnMut(u8)) {
        if self.output_stopped() {
            // Only line echoes reach this path while writes are stopped.
            let count = input.len().min(self.pending_echo.len() - self.echo_len);
            self.pending_echo[self.echo_len..self.echo_len + count].copy_from_slice(&input[..count]);
            self.echo_len += count;
        } else {
            self.flush_output(put);
            let count = Self::emit(self.attrs.c_oflag, &mut self.column, input, put);
            self.record_output(count);
        }
    }

    pub(crate) fn set_input_handshake(
        &mut self,
        lines: u8,
        resume_at: u32,
        stop_at: u32,
        mut set: impl FnMut(TerminalOutputLine, bool) -> Result<(), u32>,
    ) -> Result<(), u32> {
        if lines == 0 && self.handshake.lines == 0 {
            return Ok(());
        }
        let stop_at = (stop_at as usize).clamp(1, INPUT_BYTES);
        let resume_at = (resume_at as usize).min(stop_at - 1);
        if lines == self.handshake.lines
            && stop_at == self.handshake.stop_at
            && resume_at == self.handshake.resume_at
        {
            return Ok(());
        }
        let stopped = lines & 3 != 0 && self.raw_available() >= stop_at;
        InputHandshake::drive(self.handshake.lines & !lines, true, &mut set)?;
        InputHandshake::drive(lines, !stopped, set)?;
        self.handshake = InputHandshake { lines, resume_at, stop_at, stopped };
        Ok(())
    }

    pub(crate) fn service_input_handshake(
        &mut self,
        set: impl FnMut(TerminalOutputLine, bool) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let count = self.raw_available();
        let handshake = &mut self.handshake;
        if handshake.lines & 3 == 0 {
            return Ok(());
        }
        let stopped = if handshake.stopped {
            count > handshake.resume_at
        } else {
            count >= handshake.stop_at
        };
        if stopped != handshake.stopped {
            InputHandshake::drive(handshake.lines, !stopped, set)?;
            handshake.stopped = stopped;
        }
        Ok(())
    }

    pub(crate) fn service_output(&mut self, put: &mut impl FnMut(u8)) {
        self.report_input_pressure(put);
        self.flush_output(put);
    }

    fn report_input_pressure(&mut self, put: &mut impl FnMut(u8)) {
        let enabled = self.attrs.c_iflag & IXOFF != 0;
        if !enabled && self.input_restart.is_none() {
            return;
        }
        let start = self.attrs.c_cc[VSTART];
        let stop = self.attrs.c_cc[VSTOP];
        let active = self.input_flow_enabled();
        let (resume_at, stop_at) = self.software_flow_limits();
        let mut can_throttle = true;
        if active && self.attrs.c_lflag & ICANON != 0
            && (self.software_flow_depth() >= stop_at || self.input_restart.is_some())
        {
            // Keep accepting the delimiter when the queue only contains
            // an incomplete record.
            let line_ready = self.readable(put);
            can_throttle = line_ready || !self.has_software_flow_limits();
        }
        let count = self.software_flow_depth();
        if let Some(restart) = self.input_restart {
            if !active || !can_throttle || count <= resume_at {
                self.input_restart = None;
                self.record_output(1);
                put(restart);
            }
        } else if active && can_throttle && count >= stop_at {
            self.input_restart = Some(start);
            self.record_output(1);
            put(stop);
        }
    }

    fn has_software_flow_limits(&self) -> bool {
        self.handshake.lines == SERIAL_SOFTWARE_FLOW_LIMITS
    }

    fn software_flow_limits(&self) -> (usize, usize) {
        if self.has_software_flow_limits() {
            (self.handshake.resume_at, self.handshake.stop_at)
        } else {
            (INPUT_START_AT, INPUT_STOP_AT)
        }
    }

    fn software_flow_depth(&self) -> usize {
        if self.has_software_flow_limits() { self.raw_available() } else { self.count }
    }

    fn input_flow_enabled(&self) -> bool {
        self.attrs.c_iflag & IXOFF != 0
            && (self.serial_discard_nul.is_some()
                || (self.attrs.c_cc[VSTART] != 0 && self.attrs.c_cc[VSTOP] != 0))
    }

    fn flush_output(&mut self, put: &mut impl FnMut(u8)) {
        if self.output_pending() && !self.output_stopped() {
            let input = &self.pending_echo[..self.echo_len];
            let count = Self::emit(self.attrs.c_oflag, &mut self.column, input, put);
            self.record_output(count);
            self.echo_len = 0;
        }
    }

    fn emit(flags: u32, column: &mut usize, input: &[u8], put: &mut impl FnMut(u8)) -> usize {
        let mut count = 0;
        Self::write_processed(flags, column, input, &mut |byte| {
            put(byte);
            count += 1;
        });
        count
    }

    fn write_processed(flags: u32, column: &mut usize, input: &[u8], put: &mut impl FnMut(u8)) {
        if flags & OPOST == 0 {
            input.iter().copied().for_each(put);
            return;
        }
        for &byte in input {
            let output = match byte {
                b'\n' => {
                    if flags & ONLCR != 0 {
                        put(b'\r');
                        *column = 0;
                    }
                    if flags & ONLRET != 0 {
                        *column = 0;
                    }
                    b'\n'
                }
                b'\r' if flags & ONOCR != 0 && *column == 0 => continue,
                b'\r' if flags & OCRNL != 0 => {
                    if flags & ONLRET != 0 {
                        *column = 0;
                    }
                    b'\n'
                }
                b'\r' => {
                    *column = 0;
                    b'\r'
                }
                b'\t' => {
                    *column = (*column | 7).saturating_add(1);
                    b'\t'
                }
                8 => {
                    *column = column.saturating_sub(1);
                    8
                }
                _ => {
                    if !byte.is_ascii_control() {
                        *column = column.saturating_add(1);
                    }
                    byte
                }
            };
            put(output);
        }
    }

    fn echo(&mut self, byte: u8, literal: bool, put: &mut impl FnMut(u8)) -> u8 {
        if self.attrs.c_lflag & ECHO == 0 {
            return 0;
        }
        let caret = [b'^', byte ^ 0x40];
        let shown = if self.attrs.c_lflag & ECHOCTL != 0
            && byte.is_ascii_control() && byte != b'\t' && (byte != b'\n' || literal)
        {
            caret.as_slice()
        } else {
            core::slice::from_ref(&byte)
        };
        if self.output_stopped() && shown.len() > self.pending_echo.len() - self.echo_len {
            return 0;
        }
        self.write(shown, put);
        shown.len() as u8
    }

    fn canonical_byte(&mut self, byte: u8, put: &mut impl FnMut(u8)) {
        let is = |control: usize| byte != 0 && self.attrs.c_cc[control] == byte;
        let extended = self.attrs.c_lflag & IEXTEN != 0;
        if byte == b'\n' || is(VEOL) {
            self.line[self.length] = byte;
            self.length += 1;
            self.ready = true;
            if byte == b'\n' && self.attrs.c_lflag & ECHONL != 0 {
                self.write(b"\n", put);
            } else {
                self.echo(byte, false, put);
            }
        } else if extended && (is(VERASE) || is(VKILL) || is(VEOF))
            && self.line[..self.length].last() == Some(&b'\\')
        {
            let index = self.length - 1;
            self.line[index] = byte;
            self.echo_widths[index] = self.echo_widths[index].saturating_add(self.echo(byte, true, put));
        } else if is(VEOF) {
            self.ready = true;
        } else if is(VERASE) {
            self.erase_to(self.length.saturating_sub(1), byte, put);
        } else if is(VKILL) {
            self.length = 0;
            self.echo(byte, false, put);
            if self.attrs.c_lflag & (ECHO | ECHOK) == (ECHO | ECHOK) {
                self.write(b"\n", put);
            }
        } else if extended && is(VWERASE) {
            let line = &self.line[..self.length];
            let blank = |byte| matches!(byte, b' ' | b'\t');
            let word_end = line.iter().rposition(|&byte| !blank(byte));
            let word_start = word_end.and_then(|end| line[..end].iter().rposition(|&byte| blank(byte)));
            self.erase_to(word_start.map_or(0, |index| index + 1), byte, put);
        } else {
            self.append_line(byte, false, put);
        }
    }

    fn append_line(&mut self, byte: u8, literal: bool, put: &mut impl FnMut(u8)) {
        if self.length < MAX_CANON - 1 {
            // Reserve space for the delimiter even when input fills the line.
            self.line[self.length] = byte;
            self.echo_widths[self.length] = self.echo(byte, literal, put);
            self.length += 1;
        }
    }

    fn erase_to(&mut self, length: usize, byte: u8, put: &mut impl FnMut(u8)) {
        if self.length == length {
            return;
        }
        let erased = length..self.length;
        self.length = length;
        if self.attrs.c_lflag & (ECHO | ECHOE) == (ECHO | ECHOE) {
            let columns: usize = self.echo_widths[erased].iter().map(|&width| usize::from(width)).sum();
            for _ in 0..columns {
                self.write(b"\x08 \x08", put);
            }
        } else {
            self.echo(byte, false, put);
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn pty_flow_can_resume_with_full_input_and_respects_literal_next() {
        let mut tty = Terminal::new();
        tty.attrs.c_iflag |= IXON;
        let [start, stop, literal_next] = [tty.attrs.c_cc[VSTART], tty.attrs.c_cc[VSTOP], tty.attrs.c_cc[VLNEXT]];
        assert!(tty.pty_receive(stop));
        assert!(tty.output_stopped());
        for _ in 0..INPUT_BYTES {
            assert!(tty.pty_receive(b'a'));
        }
        assert!(!tty.pty_receive(b'b'));
        assert!(tty.pty_receive(start));
        assert!(!tty.output_stopped());
        assert_eq!(tty.raw_available(), INPUT_BYTES);

        tty.flush_input();
        assert!(tty.pty_receive(stop));
        assert!(tty.pty_receive(literal_next));
        assert!(tty.pty_receive(start));
        assert!(tty.output_stopped());
        let mut quoted = [0];
        assert_eq!(tty.raw_prefix(&mut quoted), 1);
        assert_eq!(quoted, [start]);
        assert!(tty.pty_receive(start));
        assert!(!tty.output_stopped());
    }

    #[test]
    fn control_echo_stays_visible_and_erases_both_columns_after_resume() {
        let mut tty = Terminal::new();
        tty.flow(TCOOFF, |_| unreachable!());
        let mut input = b"a\x16\x1b\x7fb\x16\n\x16\x03\n".iter().copied();
        assert_eq!(tty.canonical_line(16, |_| unreachable!(), || Ok(input.next())),
            Ok(Some(b"ab\n\x03\n".as_slice())));
        assert!(tty.output_pending());
        assert_eq!(tty.output_generation(), Ok(0));
        assert_eq!(tty.take_signal(), None);

        tty.flow(TCOON, |_| unreachable!());
        let mut output = std::vec::Vec::new();
        tty.service_output(&mut |byte| output.push(byte));
        assert_eq!(&output, b"a^[\x08 \x08\x08 \x08b^J^C\n");
        assert_eq!(tty.output_generation(), Ok(output.len() as u32));
    }

    #[test]
    fn output_generation_counts_processed_bytes_and_never_wraps() {
        let mut tty = Terminal::new();
        tty.attrs.c_oflag = OPOST | ONLCR;
        let mut output = std::vec::Vec::new();
        tty.write(b"x\n", &mut |byte| output.push(byte));
        assert_eq!(&output, b"x\r\n");
        assert_eq!(tty.output_generation(), Ok(3));
        tty.record_output(u32::MAX as usize);
        tty.write(b"x", &mut |_| {});
        assert_eq!(tty.output_generation(), Err(crate::EOVERFLOW));
    }

    #[test]
    fn erasing_uses_the_echo_width_before_terminal_settings_changed() {
        let mut tty = Terminal::new();
        let mut input = b"a\x16\x7f".iter().copied();
        let mut output = std::vec::Vec::new();
        assert_eq!(tty.canonical_line(16, |byte| output.push(byte), || Ok(input.next())), Ok(None));
        assert_eq!(&output, b"a^?");

        tty.set_attrs(Termios { c_lflag: tty.attrs.c_lflag & !ECHOCTL, ..tty.attrs });
        let mut input = b"\x7f\x16\x1b\n".iter().copied();
        assert_eq!(tty.canonical_line(16, |byte| output.push(byte), || Ok(input.next())),
            Ok(Some(b"a\x1b\n".as_slice())));
        assert_eq!(&output, b"a^?\x08 \x08\x08 \x08\x1b\n");
    }

    #[test]
    fn literal_next_survives_polling_and_quotes_controls_in_both_input_paths() {
        let mut tty = Terminal::new();
        tty.attrs.c_iflag |= IXON | ISTRIP;
        let mut prefix = b"a\x16".iter().copied();
        tty.poll_input(|| Ok(prefix.next())).unwrap();
        assert_eq!(tty.raw_available(), 1);
        assert!(!tty.readable(&mut |_| {}));

        let mut queued = b"\x83\x16\x13".iter().copied();
        tty.poll_input(|| Ok(queued.next())).unwrap();
        let mut direct = b"\x16\r\x16\n\x16\x04b\n".iter().copied();
        assert_eq!(tty.canonical_line(16, |_| {}, || Ok(direct.next())),
            Ok(Some(b"a\x03\x13\r\n\x04b\n".as_slice())));
        assert_eq!(tty.take_signal(), None);
        assert!(!tty.output_stopped());
        tty.consume_line(8);

        let mut controls = b"\x13\x03z".iter().copied();
        tty.poll_input(|| Ok(controls.next())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGINT));
        assert!(tty.output_stopped());
        assert_eq!(controls.next(), Some(b'z'));
    }

    #[test]
    fn flushing_or_disabling_literal_next_releases_the_following_byte() {
        let mut tty = Terminal::new();
        let mut prefix = Some(0x16);
        tty.poll_input(|| Ok(prefix.take())).unwrap();
        tty.flush_input();
        let mut eof = Some(4);
        assert_eq!(tty.canonical_line(8, |_| {}, || Ok(eof.take())), Ok(Some(b"".as_slice())));
        tty.consume_line(0);

        let mut prefix = Some(0x16);
        tty.poll_input(|| Ok(prefix.take())).unwrap();
        tty.set_attrs(Termios { c_lflag: IEXTEN | ISIG, ..Termios::INITIAL });
        let mut interrupt = Some(3);
        tty.poll_input(|| Ok(interrupt.take())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGINT));
        let mut bytes = b"\x16!".iter().copied();
        tty.poll_input(|| Ok(bytes.next())).unwrap();
        let mut raw = [0; 2];
        assert_eq!(tty.raw_prefix(&mut raw), 2);
        assert_eq!(&raw, b"\x16!");
        tty.flush_input();

        let mut attrs = Termios::INITIAL;
        attrs.c_cc[VLNEXT] = 0;
        tty.set_attrs(attrs);
        let mut bytes = b"\0\x16\n".iter().copied();
        assert_eq!(tty.canonical_line(8, |_| {}, || Ok(bytes.next())), Ok(Some(b"\0\x16\n".as_slice())));
    }

    #[test]
    fn word_erase_removes_trailing_blanks_and_last_word_with_erase_echo() {
        let mut tty = Terminal::new();
        let mut input = b"\x17keep drop  \x17ok\n".iter().copied();
        let mut echo = std::vec::Vec::new();
        tty.poll_input(|| Ok(input.next())).unwrap();
        let line = tty.canonical_line(16, |byte| echo.push(byte), || Ok(None)).unwrap();
        assert_eq!(line, Some(b"keep ok\n".as_slice()));
        assert_eq!(&echo[..11], b"keep drop  ");
        assert_eq!(&echo[11..29], b"\x08 \x08".repeat(6));
        assert_eq!(&echo[29..], b"ok\n");
    }

    #[test]
    fn disabled_word_erase_passes_its_byte_in_canonical_and_raw_mode() {
        let mut tty = Terminal::new();
        tty.attrs.c_cc[VWERASE] = 0;
        let mut bytes = b"\x17\0\n".iter().copied();
        assert_eq!(tty.canonical_line(8, |_| {}, || Ok(bytes.next())), Ok(Some(b"\x17\0\n".as_slice())));
        tty.consume_line(3);

        tty.attrs.c_cc[VWERASE] = 0x17;
        tty.attrs.c_lflag = IEXTEN;
        let mut bytes = b"a\x17".iter().copied();
        tty.poll_input(|| Ok(bytes.next())).unwrap();
        let mut output = [0; 2];
        assert_eq!(tty.raw_prefix(&mut output), output.len());
        assert_eq!(&output, b"a\x17");
    }

    #[test]
    fn custom_ixoff_waits_for_the_canonical_delimiter() {
        let mut tty = Terminal::new();
        tty.attrs.c_iflag |= IXOFF;
        tty.set_input_handshake(SERIAL_SOFTWARE_FLOW_LIMITS, 2, 5, |_, _| unreachable!()).unwrap();
        let mut control = std::vec::Vec::new();
        let mut put = |byte| {
            if matches!(byte, 0x11 | 0x13) {
                control.push(byte);
            }
        };
        let mut input = b"abcde".iter().copied();
        tty.poll_input(|| Ok(input.next())).unwrap();
        tty.service_output(&mut put);
        assert!(tty.input_restart.is_none());
        let mut delimiter = Some(b'\n');
        tty.poll_input(|| Ok(delimiter.take())).unwrap();
        tty.service_output(&mut put);
        assert_eq!(tty.input_restart, Some(0x11));
        assert_eq!(control, [0x13]);
    }

    #[test]
    fn ixoff_uses_hysteresis_and_restarts_the_peer_with_the_original_byte() {
        let mut tty = Terminal::new();
        let mut attrs = Termios::INITIAL;
        attrs.c_iflag = IXOFF;
        attrs.c_lflag = 0;
        attrs.c_cc[VSTART] = b'>';
        attrs.c_cc[VSTOP] = b'<';
        tty.set_attrs(attrs);
        tty.flow(TCOOFF, |_| unreachable!());
        let mut wire = std::vec::Vec::new();
        for _ in 0..2 {
            tty.poll_input(|| Ok(Some(b'a'))).unwrap();
            tty.service_output(&mut |byte| wire.push(byte));
        }
        let mut uneven_batch = [b'a'; 100].into_iter();
        tty.poll_input(|| Ok(uneven_batch.next())).unwrap();
        tty.poll_input(|| Ok(Some(b'a'))).unwrap();
        assert_eq!(tty.raw_available(), INPUT_STOP_AT);
        tty.service_output(&mut |byte| wire.push(byte));
        assert_eq!(&wire, b"<");
        tty.consume_raw(INPUT_STOP_AT - INPUT_START_AT - 1, |_| unreachable!());
        tty.service_output(&mut |byte| wire.push(byte));
        assert_eq!(&wire, b"<");
        tty.consume_raw(1, |_| unreachable!());
        tty.service_output(&mut |byte| wire.push(byte));
        assert_eq!(&wire, b"<>");
        for _ in 0..2 {
            tty.poll_input(|| Ok(Some(b'a'))).unwrap();
        }
        tty.service_output(&mut |byte| wire.push(byte));
        assert_eq!(&wire, b"<><");
        attrs.c_iflag = 0;
        attrs.c_cc[VSTART] = b'#';
        tty.set_attrs(attrs);
        tty.service_output(&mut |byte| wire.push(byte));
        assert_eq!(&wire, b"<><>");
    }

    #[test]
    fn quit_character_is_configurable_and_obeys_noflsh_and_isig() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = ISIG;
        tty.attrs.c_cc[VINTR] = 0;
        tty.attrs.c_cc[VSUSP] = 0;
        tty.attrs.c_cc[VQUIT] = b'!';
        assert!(tty.monitors_signals());
        let mut input = b"old!new!".iter().copied();
        tty.poll_input(|| Ok(input.next())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGQUIT));
        assert_eq!(tty.raw_available(), 0);
        tty.attrs.c_lflag |= NOFLSH;
        tty.poll_input(|| Ok(input.next())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGQUIT));
        let mut preserved = [0; 3];
        assert_eq!(tty.raw_prefix(&mut preserved), 3);
        assert_eq!(&preserved, b"new");

        tty.flush_input();
        tty.attrs.c_cc[VQUIT] = 0;
        assert!(!tty.monitors_signals());
        let mut input = [0].into_iter();
        tty.poll_input(|| Ok(input.next())).unwrap();
        assert_eq!(tty.take_signal(), None);
        tty.attrs.c_cc[VQUIT] = b'!';
        tty.attrs.c_lflag = 0;
        assert!(!tty.monitors_signals());
        let mut input = Some(b'!');
        tty.poll_input(|| Ok(input.take())).unwrap();
        assert_eq!(tty.take_signal(), None);
        assert_eq!(tty.raw_prefix(&mut preserved), 2);
        assert_eq!(&preserved[..2], b"\0!");
    }

    #[test]
    fn input_mappings_apply_once_and_ignored_characters_do_not_enter_the_queue() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = 0;
        tty.attrs.c_iflag = IGNCR | ICRNL | INLCR | ISTRIP;
        let mut bytes = [b'\r', 0x8d, 0x8a, 0xff, b'\n'].into_iter();
        tty.poll_input(|| Ok(bytes.next())).unwrap();
        assert_eq!(tty.raw_available(), 3);
        assert_eq!(tty.received(), 3);
        tty.attrs.c_iflag = 0;
        let mut output = [0; 3];
        assert_eq!(tty.raw_prefix(&mut output), 3);
        assert_eq!(&output, b"\r\x7f\r");
    }

    #[test]
    fn output_mappings_share_a_column_pointer() {
        let mut tty = Terminal::new();
        let mut output = std::vec::Vec::new();
        tty.attrs.c_oflag = OPOST | ONLCR | OCRNL;
        tty.write(b"\n\r", &mut |byte| output.push(byte));
        assert_eq!(&output, b"\r\n\n");
        output.clear();
        tty.attrs.c_oflag = OPOST | ONOCR | ONLRET;
        tty.write(b"\rA\n\rB", &mut |byte| output.push(byte));
        tty.write(b"\r\r\t\r", &mut |byte| output.push(byte));
        assert_eq!(&output, b"A\nB\r\t\r");
        output.clear();
        tty.attrs.c_oflag = ONLCR | OCRNL;
        tty.write(b"\n\r", &mut |byte| output.push(byte));
        assert_eq!(&output, b"\n\r");
    }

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
            let expected = if keep { b"old\n" } else { b"new\n" };
            assert_eq!(tty.canonical_line(8, |_| {}, || Ok(None)), Ok(Some(&expected[..])));
            tty.consume_line(4);
            if keep {
                assert_eq!(tty.canonical_line(8, |_| {}, || Ok(None)), Ok(Some(&b"new\n"[..])));
            }
        }
    }

    #[test]
    fn suspend_character_can_be_configured_or_disabled_without_icanon() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = ISIG;
        tty.attrs.c_cc[VINTR] = 0;
        tty.attrs.c_cc[VQUIT] = 0;
        tty.attrs.c_cc[VSUSP] = b'!';
        assert!(tty.monitors_signals());
        let mut input = Some(0x1a);
        let mut output = [0; 2];
        tty.poll_input(|| Ok(input.take())).unwrap();
        assert_eq!(tty.raw_prefix(&mut output), 1);
        assert_eq!(output[0], 0x1a);
        tty.consume_raw(1, |_| {});
        let mut input = Some(b'!');
        tty.poll_input(|| Ok(input.take())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGTSTP));

        tty.attrs.c_cc[VSUSP] = 0;
        assert!(!tty.monitors_signals());
        let mut input = [0, b'!'].into_iter();
        tty.poll_input(|| Ok(input.next())).unwrap();
        assert_eq!(tty.raw_prefix(&mut output), 2);
        assert_eq!(output, [0, b'!']);
        assert_eq!(tty.take_signal(), None);
    }

    #[test]
    fn raw_input_uses_the_configured_interrupt_character() {
        let mut tty = Terminal::new();
        tty.attrs.c_lflag = ISIG;
        tty.attrs.c_cc[VINTR] = b'!';
        let mut bytes = Some(3);
        let mut data = [0; 2];
        tty.poll_input(|| Ok(bytes.take())).unwrap();
        assert_eq!(tty.raw_prefix(&mut data), 1);
        assert_eq!(data[0], 3);
        tty.consume_raw(1, |_| {});
        let mut bytes = Some(b'!');
        tty.poll_input(|| Ok(bytes.take())).unwrap();
        assert_eq!(tty.take_signal(), Some(SIGINT));

        tty.attrs.c_lflag = 0;
        let mut bytes = [3, b'!'].into_iter();
        tty.poll_input(|| Ok(bytes.next())).unwrap();
        assert_eq!(tty.raw_prefix(&mut data), 2);
        assert_eq!(data, [3, b'!']);
        assert_eq!(tty.take_signal(), None);
    }
}
