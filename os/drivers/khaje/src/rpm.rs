//! Khaje's intentless GLINK channel. No cursor resets or generic regulator access.
//! The sole client is the trusted USB service, serialized on the boot CPU.
pub const QUEUES: [u32; 4] = [0x200, 0x6f8, 0x900, 0x6f8];
const TX: usize = QUEUES[0] as usize;
const RX: usize = QUEUES[2] as usize;
const SIZE: usize = QUEUES[1] as usize;
const LOCAL: u32 = 1 << 16;
const VERSION: u32 = 1 << 16;
const NAME: [u32; 4] = [
    u32::from_le_bytes(*b"rpm_"),
    u32::from_le_bytes(*b"requ"),
    u32::from_le_bytes(*b"ests"),
    0,
];
const REQUEST: u32 = u32::from_le_bytes(*b"req\0");
const MESSAGE: u32 = u32::from_le_bytes(*b"msg#");
const ERROR: u32 = u32::from_le_bytes(*b"err\0");

pub trait Pipe {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, word: u32);
    fn kick(&mut self);
    fn micros(&mut self) -> u64;
    fn header(&mut self, _first: u32, _second: u32) {}
}

#[repr(u64)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    Cursors = 3,
    Busy,
    Timeout,
    Protocol,
    Rejected,
    Stale,
    Stopped,
    NotOpen,
}

use Failure::*;
type Result<T> = core::result::Result<T, Failure>;

fn cursors(io: &mut impl Pipe, base: usize) -> Result<(usize, usize)> {
    let tail = io.read(base) as usize;
    let head = io.read(base + 4) as usize;
    if [tail, head].iter().any(|&v| v >= SIZE || v % 8 != 0) {
        return Err(Cursors);
    }
    Ok((tail, head))
}

fn send(io: &mut impl Pipe, words: &[u32]) -> Result<()> {
    let (tail, head) = cursors(io, TX)?;
    let len = words.len() * 4;
    // Leave room to distinguish a full FIFO from an empty one.
    if len + 16 > SIZE - (head + SIZE - tail) % SIZE {
        return Err(Busy);
    }
    for (i, &word) in words.iter().enumerate() {
        io.write(TX + 8 + (head + 4 * i) % SIZE, word);
    }
    io.write(TX + 4, ((head + len) % SIZE) as u32);
    io.kick();
    Ok(())
}

fn receive(io: &mut impl Pipe, start: u64, frame: &mut [u32; 68]) -> Result<usize> {
    loop {
        if io.micros().wrapping_sub(start) >= 100_000 {
            return Err(Timeout);
        }
        let (tail, head) = cursors(io, RX)?;
        let avail = (head + SIZE - tail) % SIZE;
        if avail == 0 {
            continue;
        }
        let mut word = |i: usize| io.read(RX + 8 + (tail + 4 * i) % SIZE);
        frame[0] = word(0);
        frame[1] = word(1);
        io.header(frame[0], frame[1]);
        // OPEN packs channel priority above the 16-bit NUL-inclusive length.
        let name_len = (frame[1] & 0xffff) as usize;
        let (header, len) = match frame[0] as u16 {
            0 | 1 | 4 | 13 | 15 => (2, 8),
            2 if (1..=32).contains(&name_len) => (2, 8 + name_len.next_multiple_of(8)),
            9 if avail >= 16 => {
                frame[2] = io.read(RX + 8 + (tail + 8) % SIZE);
                frame[3] = io.read(RX + 8 + (tail + 12) % SIZE);
                if frame[2] > 256 || frame[3] != 0 {
                    return Err(Protocol);
                }
                (4, 16 + (frame[2] as usize).next_multiple_of(8))
            }
            _ => return Err(Protocol),
        };
        if len > avail {
            return Err(Protocol);
        }
        for (i, dst) in frame[..len / 4].iter_mut().enumerate().skip(header) {
            *dst = io.read(RX + 8 + (tail + 4 * i) % SIZE);
        }
        io.write(RX, ((tail + len) % SIZE) as u32);
        if frame[0] as u16 == 15 {
            // Modem signals contain no data or acknowledgement.
            continue;
        }
        if frame[0] == 13 {
            io.kick();
            continue;
        }
        return Ok(len / 4);
    }
}

fn open(io: &mut impl Pipe) -> Result<u32> {
    let (tail, head) = cursors(io, TX)?;
    if tail != head {
        return Err(Busy);
    }
    let (tail, head) = cursors(io, RX)?;
    // The remote can offer VERSION before us. Never adopt another session.
    if tail != head && io.read(RX + 8 + tail) != VERSION {
        return Err(Busy);
    }
    let start = io.micros();
    send(io, &[VERSION, 0])?;
    let mut frame = [0; 68];
    let mut version_ack = false;
    let mut open_ack = false;
    let mut remote = None;
    while !open_ack || remote.is_none() {
        let n = receive(io, start, &mut frame)?;
        match frame[0] as u16 {
            0 if frame[0] == VERSION => send(io, &[VERSION | 1, 0])?,
            1 if frame[0] == VERSION | 1 && frame[1] != 0 && !version_ack => {
                send(io, &[VERSION, 0])?;
            }
            1 if frame[0] == VERSION | 1 && frame[1] == 0 && !version_ack => {
                version_ack = true;
                send(io, &[LOCAL | 2, 13, NAME[0], NAME[1], NAME[2], 0])?;
            }
            2 if frame[1] as u16 != 13
                || n != 6
                || frame[2..5] != NAME[..3]
                || frame[5] & 255 != 0 =>
            {
                // Leave other services unacknowledged, e.g. glink_ssr.
                continue;
            }
            2 if remote.is_none() => {
                let id = frame[0] & 0xffff0000;
                remote = Some(id);
                send(io, &[id | 4, 0])?;
            }
            4 if version_ack && frame[0] == LOCAL | 4 => open_ack = true,
            _ => return Err(Protocol),
        }
    }
    remote.ok_or(Protocol)
}

fn floor(io: &mut impl Pipe, remote: u32) -> Result<()> {
    let (tail, head) = cursors(io, RX)?;
    if tail != head {
        return Err(Busy);
    }
    let start = io.micros();
    let id = (start as u32) | 1;
    // Active set only. The floor is distinct from the ordinary vlvl key.
    send(
        io,
        &[
            LOCAL | 9,
            0,
            40,
            0,
            REQUEST,
            32,
            id,
            0,
            u32::from_le_bytes(*b"rwcx"),
            0,
            12,
            u32::from_le_bytes(*b"vfl\0"),
            4,
            64,
        ],
    )?;
    let mut frame = [0; 68];
    let n = receive(io, start, &mut frame)?;
    if n < 10
        || frame[0] != remote | 9
        || frame[1] != 0
        || frame[4] != REQUEST
        || frame[2] != frame[5].checked_add(8).ok_or(Protocol)?
        || frame[6] != MESSAGE
        || frame[7] != 4
    {
        return Err(Protocol);
    }
    if frame[8] != id {
        return Err(Stale);
    }
    if frame[2] != 20 {
        return Err(if frame[2] >= 28 && frame[9] == ERROR {
            Rejected
        } else {
            Protocol
        });
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Link {
    Cold,
    Open(u32),
    Accepted,
    Failed,
}

impl Link {
    pub fn run(&mut self, io: &mut impl Pipe, vote: bool) -> u64 {
        // Never replay a possibly delivered request after a timeout.
        let result = match (*self, vote) {
            (Self::Failed, _) => return Stopped as u64,
            (Self::Cold, true) => return NotOpen as u64,
            (Self::Cold, false) => open(io).map(Self::Open),
            (Self::Open(remote), true) => floor(io, remote).map(|_| Self::Accepted),
            _ => Ok(*self),
        };
        match result {
            Ok(next) => {
                *self = next;
                if matches!(next, Self::Accepted) {
                    2
                } else {
                    1
                }
            }
            Err(e) => {
                *self = Self::Failed;
                e as u64
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const PEER: u32 = 2 << 16;

    struct Device {
        ram: [u32; 1024],
        now: u64,
        reply: u32,
        packets: Vec<Vec<u32>>,
    }
    impl Device {
        fn new(reply: u32) -> Self {
            let mut d = Self {
                ram: [0; 1024],
                now: 0,
                reply,
                packets: Vec::new(),
            };
            // Both the OPEN name and the reply can straddle the ring end.
            for base in [TX, RX] {
                d.ram[base / 4..base / 4 + 2].fill((SIZE - 24) as u32);
            }
            d
        }
        fn push(&mut self, words: &[u32]) {
            let mut head = self.ram[RX / 4 + 1] as usize;
            for &word in words {
                self.ram[(RX + 8 + head) / 4] = word;
                head = (head + 4) % SIZE;
            }
            self.ram[RX / 4 + 1] = head as u32;
        }
    }
    impl Pipe for Device {
        fn micros(&mut self) -> u64 {
            self.now += 1000;
            self.now
        }
        fn read(&mut self, offset: usize) -> u32 {
            self.ram[offset / 4]
        }
        fn write(&mut self, offset: usize, value: u32) {
            assert!(offset == RX || (TX + 4..TX + 8 + SIZE).contains(&offset));
            self.ram[offset / 4] = value;
        }
        fn kick(&mut self) {
            let mut packet = Vec::new();
            let (mut tail, head) = cursors(self, TX).unwrap();
            while tail != head {
                packet.push(self.read(TX + 8 + tail));
                tail = (tail + 4) % SIZE;
            }
            self.ram[TX / 4] = head as u32;
            match packet.as_slice() {
                [0x10000, 0] => self.push(&[0x10000, 0, 0x10001, 0]),
                [0x10001, 0] | [0x20004, 0] => (),
                [0x10002, 13, 0x5f6d7072, 0x75716572, 0x73747365, 0] => {
                    if self.reply == 0 {
                        // TB128FU header trace. Channel 3's body is synthetic.
                        self.push(&[0x20002, 13, NAME[0], NAME[1], NAME[2], 0]);
                        self.push(&[0x30002, 10, 0x64636261, 0x68676665, 0x69, 0]);
                        self.push(&[0x10004, 0]);
                    } else {
                        self.push(&[0x80002, 4, 0x00636261, 0]);
                        self.push(&[0x20002, 0x1000d, NAME[0], NAME[1], NAME[2], 0, 0x10004, 0]);
                    }
                }
                [0x10009, 0, 40, 0, 0x716572, 32, id, 0, 0x78637772, 0, 12, 0x6c6676, 4, 64] => {
                    match self.reply {
                        0 => self.push(&[PEER | 9, 0, 20, 0, REQUEST, 12, MESSAGE, 4, *id, 0]),
                        1 => self.push(&[PEER | 9, 0, 20, 0, REQUEST, 12, MESSAGE, 4, id + 1, 0]),
                        2 => self.push(&[
                            PEER | 9,
                            0,
                            32,
                            0,
                            REQUEST,
                            24,
                            MESSAGE,
                            4,
                            *id,
                            ERROR,
                            4,
                            1,
                        ]),
                        3 => self.push(&[PEER | 9, 0, 20, 0, REQUEST, 12]),
                        4 => self.push(&[9, 0, 20, 0, REQUEST, 12, MESSAGE, 4, *id, 0]),
                        _ => (),
                    }
                }
                _ => panic!("invalid outgoing GLINK frame {packet:x?}"),
            }
            self.packets.push(packet);
        }
    }
    #[test]
    fn separate_open_and_floor_with_wrapping_fifos() {
        let mut d = Device::new(0);
        let mut link = Link::Cold;
        assert_eq!(link.run(&mut d, true), NotOpen as u64);
        assert!(d.packets.is_empty());
        assert_eq!(link.run(&mut d, false), 1);
        assert_eq!(d.packets.len(), 4);
        for _ in 0..2 {
            assert_eq!(link.run(&mut d, true), 2);
        }
        assert_eq!(d.packets.len(), 5);
    }
    #[test]
    fn never_replay_after_unconfirmed_delivery() {
        for (i, error) in [Stale, Rejected, Protocol, Protocol, Timeout]
            .into_iter()
            .enumerate()
        {
            let mut d = Device::new(i as u32 + 1);
            let mut link = Link::Cold;
            assert_eq!(link.run(&mut d, false), 1);
            assert_eq!(link.run(&mut d, true), error as u64);
            assert_eq!(link.run(&mut d, true), Stopped as u64);
            assert_eq!(d.packets.len(), 5);
        }
    }
    #[test]
    fn preserve_foreign_sessions_and_invalid_cursors() {
        for (offset, value, expected) in [
            (TX, 1, Cursors),
            (RX + 4, SIZE as u32, Cursors),
            (TX, 0, Busy),
            (RX + 4, 0, Busy),
        ] {
            let mut d = Device::new(0);
            d.ram[offset / 4] = value;
            let original = d.ram;
            assert_eq!(open(&mut d), Err(expected));
            assert_eq!(d.ram, original);
        }
    }
}
