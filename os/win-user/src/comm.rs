//! USER communications device names, configuration and byte-stream operations.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Native DCPU-32 device control block. Character codes and flags use 32-bit words.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceControlBlock {
    pub id: u32,
    pub baud_rate: u32,
    pub byte_size: u32,
    pub parity: u32,
    pub stop_bits: u32,
    pub rls_timeout: u32,
    pub cts_timeout: u32,
    pub dsr_timeout: u32,
    pub flags: u32,
    pub xon_char: u32,
    pub xoff_char: u32,
    pub xon_limit: u32,
    pub xoff_limit: u32,
    pub parity_replace_char: u32,
    pub eof_char: u32,
    pub event_char: u32,
    pub tx_delay: u32,
}

impl DeviceControlBlock {
    /// COREDRV compares incoming bytes with XoffChar and XonChar.
    pub fn recognizes_xon_xoff(&self) -> bool {
        self.flags & 1 != 0
    }

    /// Input throttling uses XOFF unless DTR or RTS handshaking is selected.
    pub fn sends_xon_xoff(&self) -> bool {
        self.flags & 0x0200 != 0 && self.flags & 0x6000 == 0
    }

    /// Bit 0 selects DTR, and bit 1 selects RTS for input throttling.
    pub fn input_handshake_lines(&self) -> u8 {
        if self.flags & 0x0200 == 0 { 0 } else { ((self.flags >> 13) & 3) as u8 }
    }

    pub fn discards_nul(&self) -> bool {
        self.flags & 0x0800 != 0
    }

    pub fn checks_parity(&self) -> bool {
        self.parity != 0 && self.flags & 4 != 0
    }

    /// Register image produced by COREDRV SETCOM, excluding BREAK and DLAB.
    pub fn uart_configuration(&self) -> u32 {
        let data = (self.byte_size as u8).wrapping_sub(5);
        let parity = self.parity as u8;
        let parity_bits = if parity == 0 { 0 } else { parity.wrapping_mul(2).wrapping_sub(1) << 3 };
        let stop = u8::from((self.stop_bits as u8).wrapping_sub(1) as i8 >= 0) << 2;
        let frame = (data | parity_bits | stop) & 0x3f;
        let divisor = 115_200_u32.checked_div(self.baud_rate).unwrap_or(0);
        (divisor << 8) | u32::from(frame)
    }

    /// COREDRV SETCOM validates its stored copy, including the parity flag change on error.
    pub fn validate_serial_state(&mut self) -> Result<(), i32> {
        if self.parity == 0 {
            self.flags &= !4;
            if self.byte_size == 4 {
                return Err(-11);
            }
        } else if self.byte_size == 8 {
            return Err(-11);
        }
        if !(50..=19200).contains(&self.baud_rate) {
            return Err(-12);
        }
        Ok(())
    }
}

/// Modem readiness for one OEM transmit attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModemWriteDecision {
    Ready,
    Wait,
    Refuse,
}

#[derive(Clone, Copy, Default)]
pub struct ModemWriteTimeouts([u32; 3]);

impl ModemWriteTimeouts {
    pub fn from_dcb(dcb: &DeviceControlBlock) -> Self {
        Self([dcb.cts_timeout, dcb.dsr_timeout, dcb.rls_timeout])
    }

    pub fn enabled(self) -> bool {
        self.0 != [0; 3]
    }

    pub fn begin(self, now_micros: u64) -> ModemWriteWait {
        ModemWriteWait { timeouts: self, started_at: now_micros, refused: false }
    }
}

pub struct ModemWriteWait {
    timeouts: ModemWriteTimeouts,
    started_at: u64,
    refused: bool,
}

impl ModemWriteWait {
    pub fn sample(&mut self, inputs: u32, now_micros: u64) -> ModemWriteDecision {
        let elapsed_ms = now_micros.saturating_sub(self.started_at) / 1000;
        let mut missing = false;
        for (line, timeout) in [0x10, 0x20, 0x80].into_iter().zip(self.timeouts.0) {
            if timeout == 0 || inputs & line != 0 {
                continue;
            }
            missing = true;
            if timeout == u32::MAX {
                self.started_at = now_micros;
                self.refused = false;
                break;
            }
            self.refused = true;
            if elapsed_ms >= u64::from(timeout) {
                return ModemWriteDecision::Refuse;
            }
        }
        if missing {
            ModemWriteDecision::Wait
        } else if self.refused {
            // OEM retains its finite-wait refusal in DH on the ready exit.
            ModemWriteDecision::Refuse
        } else {
            ModemWriteDecision::Ready
        }
    }
}

// A final separator makes the OEM scanner return a null continuation.
// The caller then skips that optional field, even when it contained text.
fn field<'a>(input: &mut &'a [u8]) -> (&'a [u8], bool) {
    let bytes = *input;
    if let Some(end) = bytes.iter().position(|c| matches!(c, b' ' | b':' | b',')) {
        let rest = &bytes[end + 1..];
        *input = &rest[rest.iter().position(|&c| c != b' ').unwrap_or(rest.len())..];
        (&bytes[..end], !input.is_empty())
    } else {
        *input = &[];
        (bytes, !bytes.is_empty())
    }
}

/// Returns the OEM success (0) or error (-1) and preserves fields already parsed on error.
pub fn build_comm_dcb(settings: &[u8], dcb: &mut DeviceControlBlock) -> i32 {
    *dcb = DeviceControlBlock::default();
    let mut input = settings.split(|&byte| byte == 0).next().unwrap_or_default();
    // The device and baud tokens are consumed even with a final separator.
    let (device, _) = field(&mut input);
    let Some(id) = device_id(device) else { return -1 };
    dcb.id = id;
    if id >= 128 {
        input = b"9600,N,8,1";
    }
    let (baud, _) = field(&mut input);
    dcb.baud_rate = match baud.get(..2) {
        Some(b"11") => 110,
        Some(b"15") => 150,
        Some(b"30") => 300,
        Some(b"50") => 600,
        Some(b"12") => 1200,
        Some(b"24") => 2400,
        Some(b"48") => 4800,
        Some(b"96") => 9600,
        _ => return -1,
    };
    dcb.xon_limit = 10;
    dcb.xoff_limit = 10;
    dcb.flags = 1;
    let (parity, true) = field(&mut input) else { return 0 };
    dcb.parity = match parity.first().map(u8::to_ascii_uppercase) {
        Some(b'N') => 0,
        Some(b'O') => 1,
        Some(b'E') | None => 2,
        _ => return -1,
    };
    let (size, true) = field(&mut input) else { return 0 };
    dcb.byte_size = match size.first() {
        Some(b'7') | None => 7,
        Some(b'8') => 8,
        _ => return -1,
    };
    let (stop, true) = field(&mut input) else { return 0 };
    dcb.stop_bits = match stop.first() {
        Some(b'1') => 1,
        Some(b'2') => 2,
        None if dcb.baud_rate == 110 => 2,
        None => 1,
        _ => return -1,
    };
    if let (retry, true) = field(&mut input) {
        if !matches!(retry.first(), Some(b'P' | b'p')) {
            return -1;
        }
        dcb.rls_timeout = u32::MAX;
        dcb.cts_timeout = u32::MAX;
        dcb.dsr_timeout = u32::MAX;
    }
    0
}

fn device_id(name: &[u8]) -> Option<u32> {
    match name {
        [a, b, c, n @ b'1'..=b':'] if [*a, *b, *c].eq_ignore_ascii_case(b"COM") => Some(u32::from(n - b'1')),
        [a, b, c, n @ b'1'..=b'3'] if [*a, *b, *c].eq_ignore_ascii_case(b"LPT") => Some(128 + u32::from(n - b'1')),
        name if name.eq_ignore_ascii_case(b"AUX") => Some(0),
        name if name.eq_ignore_ascii_case(b"PRN") => Some(128),
        _ => None,
    }
}

/// COMM.DRV reports CE_MODE when the device or operation is unavailable.
pub const CE_MODE: u32 = 0x8000;
pub const EV_RXCHAR: u32 = 0x0001;
pub const EV_RXFLAG: u32 = 0x0002;
pub const EV_TXEMPTY: u32 = 0x0004;
pub const EV_CTS: u32 = 0x0008;
pub const EV_DSR: u32 = 0x0010;
pub const EV_RLSD: u32 = 0x0020;
pub const EV_BREAK: u32 = 0x0040;
pub const EV_RING: u32 = 0x0100;
pub const CE_OVERRUN: u32 = 2;
pub const CE_RXPARITY: u32 = 4;
pub const CE_FRAME: u32 = 8;
pub const CE_TXFULL: u32 = 0x4000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommModemLine {
    Rts,
    Dtr,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommQueue {
    Input,
    Output,
}

/// The native 32-bit counterpart of the OEM COMSTAT record.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommStatus {
    pub flags: u32,
    pub input_bytes: u32,
    pub output_bytes: u32,
}

/// The OEM receive driver returns a signed byte: zero means empty, negative means error.
pub trait CommDevice {
    fn receive(&mut self) -> i8;
    fn transmit(&mut self, byte: u8) -> bool;

    fn set_state(&mut self, _state: &DeviceControlBlock) -> i32 {
        -1
    }

    fn state(&self) -> Option<&DeviceControlBlock> {
        None
    }

    /// Submit a byte ahead of ordinary serial output.
    fn transmit_priority(&mut self, _byte: u8) -> u32 {
        CE_MODE
    }

    fn flush_queue(&mut self, _queue: CommQueue) -> u32 {
        CE_MODE
    }

    /// Suspend or resume local output (SETXOFF / SETXON).
    fn set_output_suspended(&mut self, _suspend: bool) -> u32 {
        CE_MODE
    }

    /// Snapshot queue state and acknowledge latched errors, as COMM.DRV STACOM does.
    fn take_status(&mut self, _id: u8, _status: &mut CommStatus) -> u32 {
        CE_MODE
    }

    /// Drive the serial break line and return outstanding errors without clearing them.
    fn set_break_line(&mut self, _asserted: bool) -> u32 {
        CE_MODE
    }

    fn set_modem_line(&mut self, _line: CommModemLine, _asserted: bool) -> u32 {
        CE_MODE
    }

    fn take_events(&self) -> u32 {
        0
    }

    fn reset_parallel(&mut self) -> u32 {
        CE_MODE
    }

    /// Current driver errors without acknowledging them.
    fn pending_errors(&self) -> u32 {
        0
    }
}

struct CommEvents {
    mask: AtomicU32,
    pending: AtomicU32,
}

/// USER port state for the ten serial indices and three parallel indices.
pub struct CommPorts<D> {
    devices: [Option<D>; 13],
    pushed: [Option<u8>; 10],
    events: [CommEvents; 5],
}

fn slot(id: u32) -> Option<usize> {
    match id & 0xff {
        n @ 0..=9 => Some(n as usize),
        n @ 128..=130 => Some((n - 128 + 10) as usize),
        _ => None,
    }
}

impl<D: CommDevice> CommPorts<D> {
    pub const fn new() -> Self {
        Self {
            devices: [const { None }; 13],
            pushed: [None; 10],
            events: [const { CommEvents { mask: AtomicU32::new(0), pending: AtomicU32::new(0) } }; 5],
        }
    }

    pub fn open_comm(
        &mut self,
        name: &[u8],
        input_queue: u32,
        output_queue: u32,
        open: impl FnOnce(&DeviceControlBlock, u32, u32) -> Result<D, i32>,
    ) -> i32 {
        let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
        let Some(id) = device_id(name).or_else(|| device_id(name.strip_suffix(b":")?)) else {
            return -1;
        };
        let entry = &mut self.devices[slot(id).unwrap()];
        if entry.is_some() {
            return -2;
        }
        let mut dcb = DeviceControlBlock::default();
        build_comm_dcb(if id < 128 { b"COM1:9600,E,7,1" } else { b"LPT1" }, &mut dcb);
        dcb.id = id;
        match open(&dcb, input_queue, output_queue) {
            Ok(device) => { *entry = Some(device); id as i32 }
            Err(code) => code,
        }
    }

    pub fn close_comm(&mut self, id: u32) -> i32 {
        let Some(i) = slot(id) else { return -1 };
        // CloseComm clears only the open flag; an unread pushed byte survives reopen.
        if self.devices[i].take().is_some() { 0 } else { -1 }
    }

    pub fn set_comm_state(&mut self, state: &DeviceControlBlock) -> i32 {
        let Some(device) = slot(state.id).and_then(|i| self.devices[i].as_mut()) else {
            return -3;
        };
        device.set_state(state)
    }

    pub fn get_comm_state(&self, id: u32, output: &mut DeviceControlBlock) -> i32 {
        let Some(device) = slot(id).and_then(|i| self.devices[i].as_ref()) else {
            return -3;
        };
        let Some(state) = device.state() else { return -1 };
        *output = *state;
        0
    }

    pub fn get_comm_error(&mut self, id: u32, status: &mut CommStatus) -> u32 {
        let Some(i) = slot(id) else { return CE_MODE };
        let Some(device) = &mut self.devices[i] else { return CE_MODE };
        let errors = device.take_status(id as u8, status);
        if errors != CE_MODE && self.pushed.get(i).is_some_and(Option::is_some) {
            status.input_bytes = status.input_bytes.wrapping_add(1);
        }
        errors
    }

    pub fn flush_comm(&mut self, id: u32, selector: u32) -> u32 {
        let Some(i) = slot(id) else { return CE_MODE };
        let Some(device) = &mut self.devices[i] else { return CE_MODE };
        if i >= self.pushed.len() {
            return device.pending_errors();
        }
        let queue = if selector as u8 == 1 { CommQueue::Input } else { CommQueue::Output };
        device.flush_queue(queue)
    }

    // COMM.DRV owns static event words for COM1, COM2 and LPT1 through LPT3.
    fn event_words(&self, id: u32) -> Option<&CommEvents> {
        let index = match id as u8 {
            port @ 0..=1 => port,
            port @ 128..=130 => port - 128 + 2,
            _ => return None,
        };
        Some(&self.events[index as usize])
    }

    pub fn set_comm_event_mask(&self, id: u32, enabled: u32) -> Option<&AtomicU32> {
        let events = self.event_words(id)?;
        self.update_driver_events(id);
        events.mask.store(enabled, Relaxed);
        Some(&events.pending)
    }

    pub fn get_comm_event_mask(&self, id: u32, clear: u32) -> u32 {
        self.update_driver_events(id);
        self.event_words(id).map_or(CE_MODE, |events| events.pending.fetch_and(!clear, Relaxed))
    }

    fn update_driver_events(&self, id: u32) {
        if let Some(device) = slot(id).and_then(|i| self.devices[i].as_ref()) {
            let bits = device.take_events();
            if bits != 0 {
                self.record_comm_events(id, bits);
            }
        }
    }

    /// The OEM interrupt handler applies the current mask to the entire updated word.
    pub fn record_comm_events(&self, id: u32, bits: u32) {
        if let Some(events) = self.event_words(id) {
            let _ = events.pending.fetch_update(Relaxed, Relaxed, |old| {
                Some((old | bits) & events.mask.load(Relaxed))
            });
        }
    }

    pub fn transmit_comm_char(&mut self, id: u32, value: u32) -> u32 {
        let Some(device) = slot(id).and_then(|i| self.devices[i].as_mut()) else {
            return CE_MODE;
        };
        match id as u8 {
            0 | 1 => device.transmit_priority(value as u8),
            128..=130 => {
                let sent = device.transmit(value as u8);
                let errors = device.pending_errors();
                if !sent && errors == 0 { CE_MODE } else { errors }
            }
            _ => CE_MODE,
        }
    }

    pub fn set_comm_break(&mut self, id: u32) -> u32 {
        self.comm_break(id as u8, true)
    }

    pub fn clear_comm_break(&mut self, id: u32) -> u32 {
        self.comm_break(id as u8, false)
    }

    fn comm_break(&mut self, id: u8, asserted: bool) -> u32 {
        let Some(device) = slot(u32::from(id)).and_then(|i| self.devices[i].as_mut()) else {
            return CE_MODE;
        };
        match id {
            0 => device.set_break_line(asserted),
            1 if asserted => device.set_break_line(true),
            // CCLRBRK skips the line register for COM2. Neither call drives LPT.
            1 | 128..=130 => device.pending_errors(),
            _ => CE_MODE,
        }
    }

    pub fn escape_comm_function(&mut self, id: u32, function: u32) -> u32 {
        let Some(i) = slot(id) else { return CE_MODE };
        let Some(device) = &mut self.devices[i] else { return CE_MODE };
        match (i < self.pushed.len(), function as u8) {
            (true, code @ (1 | 2)) => device.set_output_suspended(code == 1),
            (false, 7) => device.reset_parallel(),
            (true, code @ (3 | 4)) if i < 2 => device.set_modem_line(CommModemLine::Rts, code == 3),
            (true, code @ (5 | 6)) if i < 2 => device.set_modem_line(CommModemLine::Dtr, code == 5),
            (true, 3..=6) => CE_MODE,
            _ => device.pending_errors(),
        }
    }

    pub fn unget_comm_char(&mut self, id: u32, value: u32) -> i32 {
        let Some(i) = slot(id) else { return -1 };
        let Some(byte) = self.pushed.get_mut(i) else { return -1 };
        if self.devices[i].is_none() || byte.is_some() {
            return -1;
        }
        *byte = Some(value as u8);
        0
    }

    pub fn read_comm(&mut self, id: u32, output: &mut [u8]) -> i32 {
        let Some(i) = slot(id) else { return 0 };
        let Some(byte) = self.pushed.get_mut(i) else { return 0 };
        let Some(device) = &mut self.devices[i] else { return 0 };
        let mut count = 0;
        for out in output.iter_mut().take(i32::MAX as usize) {
            if let Some(value) = byte.take() {
                *out = value;
            } else {
                let value = device.receive();
                if value < 0 { return -count; }
                if value == 0 { break; }
                *out = value as u8;
            }
            count += 1;
        }
        count
    }

    pub fn write_comm(&mut self, id: u32, input: &[u8]) -> i32 {
        let Some(i) = slot(id) else { return 0 };
        let Some(device) = &mut self.devices[i] else { return -1 };
        let mut count = 0;
        for &byte in input.iter().take(i32::MAX as usize) {
            if !device.transmit(byte) { return -count; }
            count += 1;
        }
        count
    }
}
