//! Pseudo-terminal pair lifetime and byte transport.
use crate::{pipe::Pipe, EACCES, EAGAIN, EIO, ENOENT, ENOSPC};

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
}

impl Pair {
    fn new(id: PtyId) -> Self {
        Self {
            id, owner: None, master: true, unlocked: false, slaves: 0, opened_slave: false,
            to_master: Pipe::device_stream(), to_slave: Pipe::device_stream(),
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
        let (input, output) = match end {
            End::Master => (&self.to_master, &self.to_slave),
            End::Slave => (&self.to_slave, &self.to_master),
        };
        input.poll_events(PipeEnd::Read) | output.poll_events(PipeEnd::Write)
    }

    pub(crate) fn read(&mut self, end: End, output: &mut [u8]) -> Result<usize, u32> {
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
            End::Slave => &self.to_slave,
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
        let queue = match end {
            End::Master => &mut self.to_master,
            End::Slave => &mut self.to_slave,
        };
        if count > queue.queued_bytes() {
            return Err(crate::EINVAL);
        }
        queue.consume(count);
        Ok(())
    }

    pub(crate) fn write(&mut self, end: End, input: &[u8]) -> Result<usize, u32> {
        if input.is_empty() {
            return Ok(0);
        }
        if self.peer_hung_up(end) {
            return Err(EIO);
        }
        let queue = match end {
            End::Master => &mut self.to_slave,
            End::Slave => &mut self.to_master,
        };
        queue.write(input, false, true, true).expect("nonblocking PTY queue")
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
            End::Master => pair.master = false,
            End::Slave => pair.slaves = pair.slaves.saturating_sub(1),
        }
        if !pair.master && pair.slaves == 0 {
            *slot = None;
        }
    }
}
