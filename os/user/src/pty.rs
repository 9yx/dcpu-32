//! Pseudo-terminal pair lifetime and byte transport.
use crate::{
    pipe::{Pipe, CAPACITY},
    terminal::Terminal,
    termios::{Termios, ECHO, ICANON, ISIG, NOFLSH, ONLCR, OPOST, TCSAFLUSH},
    EACCES, EAGAIN, EINVAL, EIO, ENOENT, ENOSPC,
};

const PAIRS: usize = 8;
const ID_MASK: u32 = 0x0fff_ffff;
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

    pub fn number(self) -> u32 { self.0 }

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
}

#[derive(Clone, Copy)]
pub(crate) enum End {
    Master,
    Slave,
}

pub(crate) struct Pair {
    pub(crate) id: PtyId,
    pub(crate) owner: Option<(u32, u32)>,
    pub(crate) master: bool,
    unlocked: bool,
    slaves: usize,
    opened_slave: bool,
    to_master: Pipe,
    to_slave: Pipe,
    terminal: Terminal,
}

impl Pair {
    fn new(id: PtyId) -> Self {
        let mut terminal = Terminal::new();
        terminal.set_attrs(Termios { c_iflag: 0, c_oflag: 0, c_lflag: 0, ..Termios::INITIAL });
        Self {
            id, owner: None, master: true, unlocked: false, slaves: 0, opened_slave: false,
            to_master: Pipe::device_stream(), to_slave: Pipe::device_stream(), terminal,
        }
    }

    pub(crate) fn grant(&mut self, uid: u32, gid: u32) {
        self.owner = Some((uid, gid));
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
        if action == TCSAFLUSH {
            self.terminal.flush_input();
            self.to_slave.consume(self.to_slave.queued_bytes());
        }
        self.terminal.set_pty_attrs(attrs);
        self.service_input();
        self.resume_echo();
        Ok(())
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

    fn receive_canonical(&mut self, byte: u8) -> bool {
        if !self.terminal.pty_receive(byte) {
            return false;
        }
        if self.terminal.take_signal().is_some() && self.terminal.attrs.c_lflag & NOFLSH == 0 {
            self.to_master.consume(self.to_master.queued_bytes());
        }
        true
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
            if !self.receive_canonical(input[0]) {
                break;
            }
            self.to_slave.consume(1);
            self.resume_echo();
        }
    }

    fn write_canonical(&mut self, input: &[u8]) -> Result<usize, u32> {
        self.service_input();
        if self.to_slave.queued_bytes() != 0 {
            return Err(EAGAIN);
        }
        let mut count = 0;
        for &byte in input {
            if !self.receive_canonical(byte) {
                break;
            }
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
                self.to_master.poll_events(PipeEnd::Read) | write
            }
            End::Slave => {
                let read = if self.canonical() {
                    if self.terminal.ready_line().is_some() { READ_EVENTS } else { 0 }
                } else if self.terminal.raw_available() != 0 {
                    READ_EVENTS
                } else {
                    self.to_slave.poll_events(PipeEnd::Read)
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
                let prefix = self.terminal.raw_prefix(output);
                if prefix != 0 {
                    return Ok(prefix);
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
        if let End::Slave = end {
            if self.canonical() || self.terminal.raw_available() != 0 {
                let available = match (self.canonical(), self.terminal.ready_line()) {
                    (true, Some(line)) => line.len(),
                    (true, None) if self.master => 0,
                    _ => self.terminal.raw_available(),
                };
                if count > available {
                    return Err(EINVAL);
                }
                if available != 0 || self.terminal.ready_line().is_some() {
                    if self.canonical() && self.terminal.ready_line().is_some() {
                        self.terminal.consume_line(count);
                    } else {
                        self.terminal.pty_consume_raw(count);
                    }
                    self.service_input();
                }
                return Ok(());
            }
        }
        let queue = match end {
            End::Master => &mut self.to_master,
            End::Slave => &mut self.to_slave,
        };
        if count > queue.queued_bytes() {
            return Err(crate::EINVAL);
        }
        queue.consume(count);
        if let End::Master = end {
            self.resume_echo();
            self.service_input();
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
            End::Master => {
                if self.canonical() {
                    return self.write_canonical(input);
                }
                let attrs = self.terminal.attrs;
                if attrs.c_iflag == 0 && attrs.c_lflag & (ECHO | ISIG) == 0 {
                    return self.to_slave.write(input, false, true, true).expect("nonblocking PTY queue");
                }
                let mut count = 0;
                for &byte in input {
                    if self.to_slave.queued_bytes() == CAPACITY
                        || CAPACITY - self.to_master.queued_bytes() < self.terminal.pty_echo_space(byte)
                    {
                        break;
                    }
                    let output = &mut self.to_master;
                    if let Some(byte) = self.terminal.pty_raw_input(byte, &mut |b| Self::echo_to(output, b)) {
                        Self::echo_to(&mut self.to_slave, byte);
                    }
                    if self.terminal.take_signal().is_some() && attrs.c_lflag & NOFLSH == 0 {
                        self.to_slave.consume(self.to_slave.queued_bytes());
                        output.consume(output.queued_bytes());
                    }
                    count += 1;
                }
                self.resume_echo();
                count
            }
            End::Slave => {
                self.resume_echo();
                let output = &mut self.to_master;
                if self.terminal.attrs.c_oflag & OPOST == 0
                    && !self.terminal.output_stopped() && !self.terminal.output_pending()
                {
                    return output.write(input, false, true, true).expect("nonblocking PTY queue");
                }
                self.terminal.pty_write(input, CAPACITY - output.queued_bytes(), |byte| Self::echo_to(output, byte))
            }
        };
        if written == 0 { Err(EAGAIN) } else { Ok(written) }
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
            End::Slave => pair.slaves = pair.slaves.saturating_sub(1),
        }
        if !pair.master && pair.slaves == 0 {
            *slot = None;
        }
    }
}
