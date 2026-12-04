//! A USER communication device backed by an explicitly bound guest namespace path.
use dcpu32_user::{close, open, read, tcflow, tcflush, tcgetattr, terminal_priority_byte, terminal_queue_status, terminal_set_break, terminal_set_serial_attributes, terminal_set_modem_line, terminal_take_queue_status, terminal_event_snapshot_with_char, termios::{cfsetspeed, speed_for_baud, TerminalOutputLine, TerminalQueueStatus, Termios, INPCK, IXANY, IXOFF, IXON, VSTART, VSTOP, TCIFLUSH, TCOFLUSH, TCOOFF, TCOON, UART_BREAK_RECEIVED, SERIAL_DISCARD_NUL, SERIAL_SOFTWARE_FLOW_LIMITS}, write, EAGAIN, EINTR, ENOTTY, O_CLOEXEC, O_CLOFORK, O_NONBLOCK, O_RDWR, O_WRONLY};
use dcpu32_user::{stat::Timespec, time::{monotonic_micros, nanosleep}};
use dcpu32_user::ninep::{LPT1_CONTROL_PATH, LPT1_PATH};
use dcpu32_win_user::comm::{CommDevice, CommModemLine, CommQueue, CommStatus, DeviceControlBlock, ModemWriteDecision, ModemWriteTimeouts, CE_FRAME, CE_MODE, CE_OVERRUN, CE_RXPARITY, CE_TXFULL, EV_BREAK, EV_CTS, EV_DSR, EV_RING, EV_RLSD, EV_RXCHAR, EV_RXFLAG, EV_TXEMPTY};

pub struct PosixCommDevice {
    fd: i32,
    hgc_printer: bool,
    received: core::cell::Cell<Option<u32>>,
    event_character: u8,
    event_count: core::cell::Cell<Option<u32>>,
    event_pending: core::cell::Cell<bool>,
    transmit_empty: core::cell::Cell<bool>,
    priority_waiting: core::cell::Cell<bool>,
    modem_timeouts: ModemWriteTimeouts,
    input_queue: u32,
    dcb: Option<DeviceControlBlock>,
}

impl PosixCommDevice {
    pub fn open(path: &[u8]) -> Result<Self, u32> {
        Self::open_with_access(path, O_RDWR)
    }

    fn open_with_access(path: &[u8], access: u32) -> Result<Self, u32> {
        open(path, access | O_NONBLOCK | O_CLOEXEC | O_CLOFORK)
            .map(|fd| Self {
                fd,
                hgc_printer: false,
                received: core::cell::Cell::new(None),
                event_character: 0,
                event_count: core::cell::Cell::new(None),
                event_pending: core::cell::Cell::new(false),
                transmit_empty: core::cell::Cell::new(false),
                priority_waiting: core::cell::Cell::new(false),
                modem_timeouts: ModemWriteTimeouts::default(),
                input_queue: 0,
                dcb: None,
            })
    }

    pub fn open_port(path: &[u8], initial: &DeviceControlBlock) -> Result<Self, u32> {
        Self::open_port_with_input_queue(path, initial, 0)
    }

    pub fn open_port_with_input_queue(
        path: &[u8],
        initial: &DeviceControlBlock,
        input_queue: u32,
    ) -> Result<Self, u32> {
        let mut device = if matches!(initial.id, 128..=130) {
            Self::open_with_access(path, O_WRONLY)?
        } else {
            Self::open(path)?
        };
        device.input_queue = input_queue;
        device.hgc_printer = initial.id == 128 && path == LPT1_PATH;
        match initial.id {
            0 | 1 => match tcgetattr(device.fd) {
                Ok(mut attrs) => {
                    device.apply_serial_state(&mut attrs, initial)?;
                    device.event_character = initial.event_char as u8;
                    if let Ok((_, received, matching)) = device.event_snapshot(false) {
                        device.received.set(Some(received));
                        device.event_count.set(Some(matching));
                    }
                    device.modem_timeouts = ModemWriteTimeouts::from_dcb(initial);
                    device.dcb = Some(*initial);
                }
                Err(ENOTTY) => {}
                Err(error) => return Err(error),
            },
            128..=130 => device.dcb = Some(*initial),
            _ => {}
        }
        Ok(device)
    }

    fn event_snapshot(&self, take_modem: bool) -> Result<(u32, u32, u32), u32> {
        terminal_event_snapshot_with_char(self.fd, take_modem, Some(self.event_character))
    }

    fn record_event_character(&self, matching: u32) {
        if self.event_count.replace(Some(matching)).is_some_and(|old| old != matching) {
            self.event_pending.set(true);
        }
    }

    fn set_event_character(&mut self, character: u8) {
        if character == self.event_character {
            return;
        }
        if let Ok((_, _, matching)) = self.event_snapshot(false) {
            self.record_event_character(matching);
        }
        self.event_character = character;
        self.event_count.set(self.event_snapshot(false).ok().map(|(_, _, matching)| matching));
    }

    fn complete_priority_if_running(&self) {
        // The OEM transmitter handles the empty interrupt after output resumes.
        if self.priority_waiting.get()
            && terminal_queue_status(self.fd).is_ok_and(|status| !status.output_stopped)
        {
            self.priority_waiting.set(false);
            self.transmit_empty.set(true);
        }
    }

    fn modem_ready_for_write(&self) -> Result<bool, u32> {
        if !self.modem_timeouts.enabled() {
            return Ok(true);
        }
        let mut wait = self.modem_timeouts.begin(monotonic_micros()?);
        loop {
            let (inputs, _) = dcpu32_user::terminal_event_snapshot(self.fd, false)?;
            match wait.sample(inputs, monotonic_micros()?) {
                ModemWriteDecision::Ready => return Ok(true),
                ModemWriteDecision::Refuse => return Ok(false),
                ModemWriteDecision::Wait => nanosleep(Timespec::new(0, 1_000_000), None)?,
            }
        }
    }

    fn apply_serial_state(&self, attrs: &mut Termios, state: &DeviceControlBlock) -> Result<(), u32> {
        let speed = speed_for_baud(state.baud_rate).ok_or(dcpu32_user::EINVAL)?;
        cfsetspeed(attrs, speed)?;
        attrs.c_iflag &= !(INPCK | IXON | IXOFF | IXANY);
        if state.checks_parity() {
            attrs.c_iflag |= INPCK;
        }
        if state.recognizes_xon_xoff() {
            attrs.c_iflag |= IXON;
        }
        if state.sends_xon_xoff() {
            attrs.c_iflag |= IXOFF;
        }
        attrs.c_cc[VSTART] = state.xon_char as u8;
        attrs.c_cc[VSTOP] = state.xoff_char as u8;
        let mode = if state.sends_xon_xoff() {
            SERIAL_SOFTWARE_FLOW_LIMITS
        } else {
            state.input_handshake_lines()
        };
        let handshake = if mode == 0 {
            (0, 0, 0)
        } else {
            let stop_at = if self.input_queue == 0 {
                u32::MAX
            } else {
                self.input_queue.saturating_sub(state.xoff_limit).saturating_add(1)
            };
            (mode, state.xon_limit, stop_at)
        };
        let discard_nul = if state.discards_nul() { SERIAL_DISCARD_NUL } else { 0 };
        terminal_set_serial_attributes(
            self.fd, attrs, handshake.0 | discard_nul, handshake.1, handshake.2,
            state.uart_configuration(),
        )
    }
}

fn serial_errors(status: TerminalQueueStatus) -> u32 {
    u32::from(status.overrun) * CE_OVERRUN
        | u32::from(status.framing_error) * CE_FRAME
        | u32::from(status.parity_error) * CE_RXPARITY
}

impl CommDevice for PosixCommDevice {
    fn set_state(&mut self, state: &DeviceControlBlock) -> i32 {
        let Some(current) = &mut self.dcb else { return -1 };
        *current = *state;
        if current.id & 0x80 != 0 {
            return 0;
        }
        if let Err(code) = current.validate_serial_state() {
            return code;
        }
        let Ok(mut attrs) = tcgetattr(self.fd) else { return -1 };
        match self.apply_serial_state(&mut attrs, state) {
            Ok(()) => {
                self.modem_timeouts = ModemWriteTimeouts::from_dcb(state);
                self.set_event_character(state.event_char as u8);
                0
            }
            Err(dcpu32_user::EINVAL) => -12,
            Err(_) => -1,
        }
    }

    fn state(&self) -> Option<&DeviceControlBlock> {
        self.dcb.as_ref()
    }

    fn receive(&mut self) -> i8 {
        // OEM RECCOM checks latched errors before fetching a queued byte.
        if self.pending_errors() != 0 {
            return 0;
        }
        let mut byte = [0];
        loop {
            match read(self.fd, &mut byte) {
                Ok(1) => return byte[0] as i8,
                Ok(0) | Err(EAGAIN) => return 0,
                Err(EINTR) => continue,
                _ => return -1,
            }
        }
    }

    fn take_status(&mut self, id: u8, status: &mut CommStatus) -> u32 {
        if id & 0x80 != 0 {
            // OEM parallel devices report status flags and zero queue lengths.
            *status = CommStatus::default();
            return self.pending_errors();
        }
        let Ok(terminal) = terminal_take_queue_status(self.fd) else { return CE_MODE };
        *status = CommStatus {
            flags: (u32::from(terminal.output_stopped) << 3) | (u32::from(terminal.input_throttled) << 4),
            input_bytes: terminal.input_bytes,
            output_bytes: terminal.output_bytes,
        };
        serial_errors(terminal)
    }

    fn pending_errors(&self) -> u32 {
        if self.dcb.is_some_and(|state| state.id >= 128) {
            return 0;
        }
        match terminal_queue_status(self.fd) {
            Ok(status) => serial_errors(status),
            _ => 0,
        }
    }

    fn flush_queue(&mut self, queue: CommQueue) -> u32 {
        let selector = match queue {
            CommQueue::Input => TCIFLUSH,
            CommQueue::Output => TCOFLUSH,
        };
        loop {
            match tcflush(self.fd, selector) {
                Ok(()) => return self.pending_errors(),
                Err(EINTR) => continue,
                Err(_) => return CE_MODE,
            }
        }
    }

    fn set_output_suspended(&mut self, suspend: bool) -> u32 {
        let action = if suspend { TCOOFF } else { TCOON };
        loop {
            match tcflow(self.fd, action) {
                Ok(()) => {
                    if !suspend {
                        self.complete_priority_if_running();
                    }
                    return self.pending_errors();
                }
                Err(EINTR) => continue,
                Err(_) => return CE_MODE,
            }
        }
    }

    fn set_break_line(&mut self, asserted: bool) -> u32 {
        match terminal_set_break(self.fd, asserted) {
            Ok(()) => self.pending_errors(),
            Err(_) => CE_MODE,
        }
    }

    fn set_modem_line(&mut self, line: CommModemLine, asserted: bool) -> u32 {
        let line = match line {
            CommModemLine::Rts => TerminalOutputLine::Rts,
            CommModemLine::Dtr => TerminalOutputLine::Dtr,
        };
        match terminal_set_modem_line(self.fd, line, asserted) {
            Ok(()) => self.pending_errors(),
            Err(_) => CE_MODE,
        }
    }

    fn take_events(&self) -> u32 {
        if !self.dcb.is_some_and(|state| state.id <= 1) {
            return 0;
        }
        let Ok((status, received, matching)) = self.event_snapshot(true) else { return 0 };
        self.record_event_character(matching);
        let flag_event = if self.event_pending.replace(false) { EV_RXFLAG } else { 0 };
        let rx_event = if self.received.replace(Some(received)).is_some_and(|old| old != received) {
            EV_RXCHAR
        } else {
            0
        };
        self.complete_priority_if_running();
        let tx_event = if self.transmit_empty.replace(false) { EV_TXEMPTY } else { 0 };
        [
            (1, EV_CTS),
            (2, EV_DSR),
            (4, EV_RING),
            (8, EV_RLSD),
            (UART_BREAK_RECEIVED, EV_BREAK),
        ].into_iter().filter(|(bit, _)| status & bit != 0)
            .fold(rx_event | flag_event | tx_event, |events, (_, event)| events | event)
    }

    fn reset_parallel(&mut self) -> u32 {
        if !self.hgc_printer {
            return CE_MODE;
        }
        let Ok(control) = Self::open_with_access(LPT1_CONTROL_PATH, O_WRONLY) else {
            return CE_MODE;
        };
        loop {
            match write(control.fd, b"reset") {
                Ok(5) => return self.pending_errors(),
                Err(EINTR) => continue,
                _ => return CE_MODE,
            }
        }
    }

    fn transmit_priority(&mut self, byte: u8) -> u32 {
        loop {
            match terminal_priority_byte(self.fd, byte) {
                Ok(()) => {
                    if terminal_queue_status(self.fd).is_ok_and(|status| status.output_stopped) {
                        self.priority_waiting.set(true);
                    } else {
                        self.priority_waiting.set(false);
                        self.transmit_empty.set(true);
                    }
                    return 0;
                }
                Err(EINTR) => continue,
                Err(EAGAIN) => return CE_TXFULL,
                Err(_) => return CE_MODE,
            }
        }
    }

    fn transmit(&mut self, byte: u8) -> bool {
        if self.modem_ready_for_write() != Ok(true) {
            return false;
        }
        loop {
            match write(self.fd, &[byte]) {
                Ok(1) => {
                    if self.received.get().is_some() {
                        self.priority_waiting.set(false);
                        self.transmit_empty.set(true);
                    }
                    return true;
                }
                Err(EINTR) => continue,
                _ => return false,
            }
        }
    }
}

impl Drop for PosixCommDevice {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}
