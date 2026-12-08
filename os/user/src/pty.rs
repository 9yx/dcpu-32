//! Pseudo-terminal pair lifetime and byte transport.
use core::ffi::CStr;
use dcpu32_os_abi::{signal::{SIGINT, SIGQUIT, SIGTSTP}, terminal::{INTERRUPT, QUIT, SUSPEND, WINDOW_CHANGE}};
use crate::{
    pipe::{Pipe, CAPACITY},
    terminal::Terminal,
    termios::{
        Termios, WinSize, ECHO, ICANON, ISIG, NOFLSH, ONLCR, OPOST, TCIFLUSH, TCIOFF, TCIOFLUSH,
        TCION, TCOFLUSH, TCOOFF, TCOON, TCSAFLUSH, VSTART, VSTOP,
    },
    EACCES, EAGAIN, EINVAL, EIO, ENOENT, ENOSPC, ERANGE,
};

const PAIRS: usize = 8;
const ID_MASK: u32 = 0x0fff_ffff;
const EVENT_SHIFT: u32 = 28;
pub(crate) const SLAVE_PREFIX: &[u8] = b"/dev/pts/";
pub(crate) const NAME_CAPACITY: usize = SLAVE_PREFIX.len() + ID_MASK.ilog10() as usize + 2;
pub(crate) const MASTER_DEVICE: u32 = 0x2000_0000;
const SLAVE_DEVICE: u32 = 0x3000_0000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PtyId(u32);

impl PtyId {
    pub fn from_master_device(device: u32) -> Option<Self> {
        let id = device & ID_MASK;
        (id != 0 && device & !ID_MASK == MASTER_DEVICE).then_some(Self(id))
    }

    pub(crate) fn from_slave_device(device: u32) -> Option<Self> {
        if !Self::is_slave_device(device) {
            return None;
        }
        Self::from_number(device & ID_MASK)
    }

    pub(crate) fn slave_path(self, output: &mut [u8]) -> Result<&CStr, u32> {
        let mut digits = [0; 10];
        let name = self.name(&mut digits);
        let len = SLAVE_PREFIX.len() + name.len() + 1;
        let output = output.get_mut(..len).ok_or(ERANGE)?;
        output[..SLAVE_PREFIX.len()].copy_from_slice(SLAVE_PREFIX);
        output[SLAVE_PREFIX.len()..len - 1].copy_from_slice(name);
        output[len - 1] = 0;
        CStr::from_bytes_with_nul(output).map_err(|_| EIO)
    }

    pub fn number(self) -> u32 { self.0 }

    pub(crate) fn decode_events(value: u32) -> Option<(Self, u32)> {
        let events = value >> EVENT_SHIFT;
        if events == 0 {
            return None;
        }
        Self::from_number(value & ID_MASK).map(|id| (id, events))
    }

    pub(crate) fn name(self, digits: &mut [u8; 10]) -> &[u8] {
        let mut value = self.0;
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 { return &digits[start..]; }
        }
    }

    pub(crate) fn from_number(number: u32) -> Option<Self> {
        (number != 0 && number <= ID_MASK).then_some(Self(number))
    }

    pub(crate) fn is_slave_device(device: u32) -> bool {
        device & !ID_MASK == SLAVE_DEVICE
    }

    pub(crate) fn is_pty_device(device: u32) -> bool {
        matches!(device & !ID_MASK, MASTER_DEVICE | SLAVE_DEVICE)
    }

    pub(crate) fn device(self, end: End) -> u32 {
        match end {
            End::Master => MASTER_DEVICE | self.0,
            End::Slave => SLAVE_DEVICE | self.0,
        }
    }
}

#[derive(Clone, Copy)]
pub enum PtyControl {
    Name,
    Grant { uid: u32, gid: u32 },
    Unlock,
    Events,
    Consume { count: u32 },
    WindowSize,
    SetWindowSize(WinSize),
    Flush { queue: u32 },
    Flow { action: u32 },
    Drain,
    SendBreak,
    TakeEvents,
    AttributesDrainReady,
    WriteReady { first: u8 },
    FlowReady { action: u32 },
    OutputGeneration,
}

#[derive(Clone, Copy)]
pub(crate) enum End {
    Master,
    Slave,
}

#[derive(Clone, Copy)]
pub struct PtyReadState {
    pub(crate) controls: u16,
    pub(crate) available: usize,
    pub(crate) received: u32,
}

pub(crate) struct Pair {
    pub(crate) id: PtyId,
    pub(crate) owner: Option<(u32, u32)>,
    pub(crate) master: bool,
    pub(crate) input_atime: crate::stat::Timespec,
    pub(crate) mode: u32,
    pub(crate) mode_ctime: crate::stat::Timespec,
    unlocked: bool,
    slaves: usize,
    opened_slave: bool,
    master_output_stopped: bool,
    events: u32,
    to_master: Pipe,
    to_slave: Pipe,
    terminal: Terminal,
    received: u32,
}

impl Pair {
    fn new(id: PtyId) -> Self {
        let mut terminal = Terminal::new();
        terminal.set_attrs(Termios { c_iflag: 0, c_oflag: 0, c_lflag: 0, ..Termios::INITIAL });
        Self {
            id, owner: None, master: true, unlocked: false, slaves: 0, opened_slave: false,
            input_atime: crate::stat::Timespec::new(0, 0),
            mode: 0, mode_ctime: crate::stat::Timespec::new(0, 0),
            master_output_stopped: false,
            events: 0, to_master: Pipe::device_stream(), to_slave: Pipe::device_stream(), terminal, received: 0,
        }
    }

    pub(crate) fn grant(&mut self, uid: u32, gid: u32) {
        self.owner = Some((uid, gid));
        self.mode = 0o600;
    }

    pub(crate) fn unlock(&mut self) {
        self.unlocked = true;
    }

    pub(crate) fn open_slave(&mut self) -> Result<(), u32> {
        if !self.master {
            return Err(ENOENT);
        }
        if !self.unlocked || self.owner.is_none() {
            return Err(EACCES);
        }
        self.slaves += 1;
        self.opened_slave = true;
        Ok(())
    }

    pub(crate) fn attrs(&self) -> Termios {
        self.terminal.attrs
    }

    pub(crate) fn set_attrs(&mut self, action: u32, attrs: Termios) -> Result<(), u32> {
        use crate::termios::{TCSADRAIN, TCSANOW};
        if !matches!(action, TCSANOW | TCSADRAIN | TCSAFLUSH) {
            return Err(EINVAL);
        }
        let attrs = attrs.apply_speeds()?;
        if action != TCSANOW {
            self.drain()?;
        }
        if action == TCSAFLUSH {
            self.flush_slave_input();
        }
        self.terminal.set_pty_attrs(attrs);
        self.service_input();
        self.resume_echo();
        Ok(())
    }

    pub(crate) fn terminal_control(&mut self, end: End, control: PtyControl) -> Result<u32, u32> {
        match control {
            PtyControl::WindowSize => return Ok(self.terminal.window_size.encode()),
            PtyControl::SetWindowSize(size) => {
                if self.terminal.window_size != size {
                    self.terminal.window_size = size;
                    self.terminal.record_output(1);
                    self.events |= WINDOW_CHANGE;
                }
            }
            PtyControl::Flush { queue } => self.flush(end, queue)?,
            PtyControl::Flow { action } => self.flow(end, action)?,
            PtyControl::Drain => {
                if matches!(end, End::Slave) {
                    self.drain()?;
                }
            }
            PtyControl::AttributesDrainReady => self.drain()?,
            PtyControl::OutputGeneration if matches!(end, End::Slave) => {
                return self.terminal.output_generation();
            }
            PtyControl::WriteReady { first } => self.check_write(end, first)?,
            PtyControl::FlowReady { action } => self.check_flow(end, action)?,
            // A byte stream has no serial line on which to transmit a break.
            PtyControl::SendBreak => (),
            PtyControl::TakeEvents => {
                let events = core::mem::take(&mut self.events);
                return Ok(if events == 0 { 0 } else { (events << EVENT_SHIFT) | self.id.number() });
            }
            _ => return Err(crate::ENOTTY),
        }
        Ok(0)
    }

    fn drain(&self) -> Result<(), u32> {
        // Bytes in to_master are already delivered. Echo can still be held
        // upstream by output flow control or lack of space in that queue.
        if self.terminal.output_pending() {
            Err(EAGAIN)
        } else {
            Ok(())
        }
    }

    fn flush_slave_input(&mut self) {
        self.terminal.flush_input();
        self.to_slave.consume(self.to_slave.queued_bytes());
    }

    fn flush(&mut self, end: End, queue: u32) -> Result<(), u32> {
        let (input, output) = match queue {
            TCIFLUSH => (true, false),
            TCOFLUSH => (false, true),
            TCIOFLUSH => (true, true),
            _ => return Err(EINVAL),
        };
        let (slave_input, slave_output) = match end {
            End::Master => (output, input),
            End::Slave => (input, output),
        };
        if slave_input {
            self.flush_slave_input();
        }
        if slave_output {
            self.to_master.consume(self.to_master.queued_bytes());
            self.terminal.discard_output();
            self.service_input();
        }
        Ok(())
    }

    fn flow(&mut self, end: End, action: u32) -> Result<(), u32> {
        match action {
            TCOOFF | TCOON => match end {
                End::Master => self.master_output_stopped = action == TCOOFF,
                End::Slave => {
                    self.terminal.flow(action, |_| unreachable!("output flow emits no byte"));
                    self.resume_echo();
                    self.service_input();
                }
            },
            TCIOFF | TCION => {
                if let Some(byte) = self.flow_byte(end, action)? {
                    match end {
                        End::Master => self.write_master(&[byte])?,
                        End::Slave => {
                            let written = self.to_master.write(&[byte], false, true, true)
                                .expect("nonblocking PTY queue")?;
                            self.terminal.record_output(written);
                            written
                        }
                    };
                }
            }
            _ => return Err(EINVAL),
        }
        Ok(())
    }

    fn flow_byte(&self, end: End, action: u32) -> Result<Option<u8>, u32> {
        let cc = match action {
            TCIOFF => VSTOP,
            TCION => VSTART,
            TCOOFF | TCOON => return Ok(None),
            _ => return Err(EINVAL),
        };
        let byte = self.terminal.attrs.c_cc[cc];
        if byte == 0 {
            Ok(None)
        } else if self.peer_hung_up(end) {
            Err(EIO)
        } else {
            Ok(Some(byte))
        }
    }

    fn check_flow(&mut self, end: End, action: u32) -> Result<(), u32> {
        let Some(byte) = self.flow_byte(end, action)? else {
            return Ok(());
        };
        match end {
            End::Master => self.check_master_byte(byte),
            End::Slave if self.to_master.queued_bytes() == CAPACITY => Err(EAGAIN),
            End::Slave => Ok(()),
        }
    }

    fn check_write(&mut self, end: End, byte: u8) -> Result<(), u32> {
        if self.peer_hung_up(end) {
            return Err(EIO);
        }
        match end {
            End::Master if self.master_output_stopped => Err(EAGAIN),
            End::Master => self.check_master_byte(byte),
            End::Slave => {
                self.resume_echo();
                let space = CAPACITY - self.to_master.queued_bytes();
                if self.terminal.pty_write_fits(byte, space) { Ok(()) } else { Err(EAGAIN) }
            }
        }
    }

    fn check_master_byte(&mut self, byte: u8) -> Result<(), u32> {
        if self.canonical() {
            self.service_input();
        }
        if self.master_accepts(byte) { Ok(()) } else { Err(EAGAIN) }
    }

    fn master_accepts(&self, byte: u8) -> bool {
        if self.terminal.is_pty_control_byte(byte) {
            return true;
        }
        if self.canonical() {
            return self.to_slave.queued_bytes() == 0 && self.terminal.pty_input_room();
        }
        let attrs = self.terminal.attrs;
        self.to_slave.queued_bytes() < CAPACITY
            && ((attrs.c_iflag == 0 && attrs.c_lflag & (ECHO | ISIG) == 0)
                || CAPACITY - self.to_master.queued_bytes() >= self.terminal.pty_echo_space(byte))
    }

    fn canonical(&self) -> bool {
        self.terminal.attrs.c_lflag & ICANON != 0
    }

    fn echo_to(output: &mut Pipe, byte: u8) {
        let written = output.write(&[byte], false, true, true);
        debug_assert_eq!(written, Some(Ok(1)));
    }

    fn resume_echo(&mut self) {
        let output = &mut self.to_master;
        self.terminal.pty_resume_echo(CAPACITY - output.queued_bytes(), &mut |byte| Self::echo_to(output, byte));
    }

    fn capture_signal(&mut self) {
        let event = match self.terminal.take_signal() {
            Some(SIGINT) => INTERRUPT,
            Some(SIGQUIT) => QUIT,
            Some(SIGTSTP) => SUSPEND,
            _ => return,
        };
        self.events |= event;
        if self.terminal.attrs.c_lflag & NOFLSH == 0 {
            self.to_master.consume(self.to_master.queued_bytes());
            self.to_slave.consume(self.to_slave.queued_bytes());
        }
    }

    fn service_input(&mut self) {
        if !self.canonical() {
            return;
        }
        self.resume_echo();
        loop {
            let live = self.master;
            let output = &mut self.to_master;
            let space = if live { CAPACITY - output.queued_bytes() } else { usize::MAX };
            if self.terminal.pty_cook(space, |byte| {
                if live { Self::echo_to(output, byte); }
            }) {
                continue;
            }

            // Only a switch from raw mode can leave bytes in this queue.
            // Admit them before accepting any new bytes from the master.
            let mut input = [0];
            if self.to_slave.queued_bytes() == 0 {
                break;
            }
            self.to_slave.peek(&mut input, false, true).expect("PTY input queue").expect("queued byte");
            if !self.terminal.pty_receive(input[0]) {
                break;
            }
            self.to_slave.consume(1);
            self.capture_signal();
            self.resume_echo();
        }
    }

    fn write_canonical(&mut self, input: &[u8]) -> Result<usize, u32> {
        self.service_input();
        let mut count = 0;
        for &byte in input {
            if !self.master_accepts(byte) || !self.terminal.pty_receive(byte) {
                break;
            }
            self.capture_signal();
            self.service_input();
            count += 1;
        }
        if count == 0 { Err(EAGAIN) } else { Ok(count) }
    }

    fn peer_hung_up(&self, end: End) -> bool {
        match end {
            End::Master => self.opened_slave && self.slaves == 0,
            End::Slave => !self.master,
        }
    }

    fn raw_available(&self) -> usize {
        self.terminal.raw_available() + self.to_slave.queued_bytes()
    }

    pub(crate) fn read_state(&self, end: End) -> Option<PtyReadState> {
        (matches!(end, End::Slave) && !self.canonical() && self.master)
            .then(|| PtyReadState {
                controls: self.terminal.attrs.read_controls(),
                available: self.raw_available(),
                received: self.received,
            })
    }

    pub(crate) fn poll_events(&self, end: End) -> i16 {
        use crate::{pipe::End as PipeEnd, poll::{POLLHUP, READ_EVENTS}};
        if self.peer_hung_up(end) {
            // A read can drain pending bytes or immediately return EOF or EIO.
            return READ_EVENTS | POLLHUP;
        }
        match end {
            End::Master => {
                let room = CAPACITY - self.to_master.queued_bytes();
                let write = if self.canonical() {
                    if self.to_slave.queued_bytes() == 0 && self.terminal.pty_input_room() {
                        crate::poll::POLLOUT
                    } else {
                        0
                    }
                } else if room >= self.terminal.pty_echo_space(0) {
                    self.to_slave.poll_events(PipeEnd::Write)
                } else {
                    0
                };
                let write = if self.master_output_stopped { 0 } else { write };
                self.to_master.poll_events(PipeEnd::Read) | write
            }
            End::Slave => {
                let read = if self.canonical() {
                    if self.terminal.ready_line().is_some() { READ_EVENTS } else { 0 }
                } else {
                    let [min, time] = self.terminal.attrs.read_controls().to_le_bytes();
                    let minimum = if time == 0 { usize::from(min).max(1) } else { 1 };
                    if self.raw_available() >= minimum { READ_EVENTS } else { 0 }
                };
                let room = CAPACITY - self.to_master.queued_bytes();
                let minimum = if self.terminal.attrs.c_oflag & (OPOST | ONLCR) == OPOST | ONLCR { 2 } else { 1 };
                let write = if !self.terminal.output_stopped() && !self.terminal.output_pending() && room >= minimum {
                    crate::poll::POLLOUT
                } else {
                    0
                };
                read | write
            }
        }
    }

    pub(crate) fn read(&mut self, end: End, output: &mut [u8]) -> Result<usize, u32> {
        if output.is_empty() {
            return Ok(0);
        }
        let count = self.peek(end, output)?;
        self.consume(end, count)?;
        Ok(count)
    }

    pub(crate) fn peek(&self, end: End, output: &mut [u8]) -> Result<usize, u32> {
        if output.is_empty() {
            return Ok(0);
        }
        let hung_up = self.peer_hung_up(end);
        let queue = match end {
            End::Master => &self.to_master,
            End::Slave => {
                if self.canonical() {
                    if let Some(line) = self.terminal.ready_line() {
                        let count = output.len().min(line.len());
                        output[..count].copy_from_slice(&line[..count]);
                        return Ok(count);
                    }
                    return if hung_up { Ok(self.terminal.raw_prefix(output)) } else { Err(EAGAIN) };
                }
                if self.raw_available() != 0 {
                    let prefix = self.terminal.raw_prefix(output);
                    let rest = self.to_slave.peek(&mut output[prefix..], false, true)
                        .expect("nonblocking PTY queue")?;
                    return Ok(prefix + rest);
                }
                &self.to_slave
            }
        };
        if queue.queued_bytes() == 0 {
            return match (hung_up, end) {
                (true, End::Master) => Err(EIO),
                (true, End::Slave) => Ok(0),
                (false, _) => Err(EAGAIN),
            };
        }
        queue.peek(output, true, true).expect("nonblocking PTY queue")
    }

    pub(crate) fn consume(&mut self, end: End, count: usize) -> Result<(), u32> {
        match end {
            End::Master => {
                if count > self.to_master.queued_bytes() {
                    return Err(EINVAL);
                }
                self.to_master.consume(count);
                self.resume_echo();
                self.service_input();
            }
            End::Slave if self.canonical() => {
                if let Some(line) = self.terminal.ready_line() {
                    if count > line.len() {
                        return Err(EINVAL);
                    }
                    self.terminal.consume_line(count);
                    self.service_input();
                } else {
                    let available = if self.master { 0 } else { self.terminal.raw_available() };
                    if count > available {
                        return Err(EINVAL);
                    }
                    self.terminal.pty_consume_raw(count);
                    self.service_input();
                }
            }
            End::Slave => {
                if count > self.raw_available() {
                    return Err(EINVAL);
                }
                let prefix = count.min(self.terminal.raw_available());
                self.terminal.pty_consume_raw(prefix);
                self.to_slave.consume(count - prefix);
            }
        }
        Ok(())
    }

    pub(crate) fn write(&mut self, end: End, input: &[u8]) -> Result<usize, u32> {
        if input.is_empty() {
            return Ok(0);
        }
        if self.peer_hung_up(end) {
            return Err(EIO);
        }
        let written = match end {
            End::Master if self.master_output_stopped => return Err(EAGAIN),
            End::Master => return self.write_master(input),
            End::Slave => {
                self.resume_echo();
                let output = &mut self.to_master;
                if self.terminal.attrs.c_oflag & OPOST == 0
                    && !self.terminal.output_stopped() && !self.terminal.output_pending()
                {
                    let written = output.write(input, false, true, true).expect("nonblocking PTY queue")?;
                    self.terminal.record_output(written);
                    return Ok(written);
                }
                self.terminal.pty_write(input, CAPACITY - output.queued_bytes(), |byte| Self::echo_to(output, byte))
            }
        };
        if written == 0 { Err(EAGAIN) } else { Ok(written) }
    }

    fn write_master(&mut self, input: &[u8]) -> Result<usize, u32> {
        if self.canonical() {
            return self.write_canonical(input);
        }
        let attrs = self.terminal.attrs;
        if attrs.c_iflag == 0 && attrs.c_lflag & (ECHO | ISIG) == 0 {
            let count = self.to_slave.write(input, false, true, true).expect("nonblocking PTY queue")?;
            self.received = self.received.wrapping_add(count as u32);
            return Ok(count);
        }
        let mut count = 0;
        for &byte in input {
            if !self.master_accepts(byte) {
                break;
            }
            let output = &mut self.to_master;
            if let Some(byte) = self.terminal.pty_raw_input(byte, &mut |b| Self::echo_to(output, b)) {
                Self::echo_to(&mut self.to_slave, byte);
                self.received = self.received.wrapping_add(1);
            }
            self.capture_signal();
            count += 1;
        }
        self.resume_echo();
        if count == 0 { Err(EAGAIN) } else { Ok(count) }
    }
}

pub(crate) struct Ptys {
    slots: [Option<Pair>; PAIRS],
    last_id: u32,
}

impl Ptys {
    pub(crate) const fn new() -> Self {
        Self { slots: [const { None }; PAIRS], last_id: 0 }
    }

    pub(crate) fn allocate(&mut self) -> Result<PtyId, u32> {
        let free = self.slots.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = PtyId::from_number(self.last_id + 1).ok_or(ENOSPC)?;
        self.last_id = id.number();
        *free = Some(Pair::new(id));
        Ok(id)
    }

    pub(crate) fn get(&self, id: PtyId) -> Result<&Pair, u32> {
        self.slots.iter().flatten().find(|pair| pair.id == id).ok_or(ENOENT)
    }

    pub(crate) fn get_mut(&mut self, id: PtyId) -> Result<&mut Pair, u32> {
        self.slots.iter_mut().flatten().find(|pair| pair.id == id).ok_or(ENOENT)
    }

    pub(crate) fn master_mut(&mut self, id: PtyId) -> Result<&mut Pair, u32> {
        let pair = self.get_mut(id)?;
        if pair.master { Ok(pair) } else { Err(ENOENT) }
    }

    pub(crate) fn visible_after(&self, after: u64) -> Option<PtyId> {
        self.slots.iter().flatten().filter(|pair| pair.master && u64::from(pair.id.number()) > after)
            .map(|pair| pair.id).min()
    }

    pub(crate) fn close(&mut self, id: PtyId, end: End) {
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.as_ref().is_some_and(|pair| pair.id == id))
            else { return; };
        let pair = slot.as_mut().unwrap();
        match end {
            End::Master => {
                pair.master = false;
                pair.terminal.discard_output();
                pair.terminal.flow(crate::termios::TCOON, |_| {});
                pair.service_input();
            }
            End::Slave => {
                pair.slaves = pair.slaves.saturating_sub(1);
                if pair.slaves == 0 && pair.master {
                    // Set the default for the next slave session. The master
                    // can choose another size before opening the slave again.
                    pair.terminal.window_size = WinSize::INITIAL;
                }
            }
        }
        if !pair.master && pair.slaves == 0 {
            *slot = None;
        }
    }
}
