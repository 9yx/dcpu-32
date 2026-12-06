//! POSIX byte queues. A would-block result leaves the queue untouched.
use crate::{poll::{POLLERR, POLLHUP, POLLOUT, READ_EVENTS}, EAGAIN, ENXIO, EPIPE};

pub const PIPE_BUF: usize = 512;
pub(crate) const CAPACITY: usize = 4096;
pub(crate) const PIPES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Read,
    Write,
}

impl End {
    fn other(self) -> Self {
        match self { Self::Read => Self::Write, Self::Write => Self::Read }
    }
}

pub(crate) type FifoId = (u32, u64);

#[derive(Clone, Copy)]
pub(crate) struct FifoEnd {
    pub(crate) queue: usize,
    pub(crate) end: End,
}

pub(crate) struct Pipe {
    data: [u8; CAPACITY],
    head: usize,
    len: usize,
    readers: usize,
    writers: usize,
    nonblocking: [bool; 2],
    shut: [bool; 2],
    fifo: Option<FifoId>,
    arrivals: [u64; 2],
}

impl Pipe {
    const EMPTY: Self = Self {
        data: [0; CAPACITY],
        head: 0,
        len: 0,
        readers: 0,
        writers: 0,
        nonblocking: [false; 2],
        shut: [false; 2],
        fifo: None,
        arrivals: [0; 2],
    };

    /// Byte storage for a device that owns its endpoint lifetime separately.
    pub(crate) const fn device_stream() -> Self {
        Self { readers: 1, writers: 1, ..Self::EMPTY }
    }

    fn unused(&self) -> bool {
        self.readers == 0 && self.writers == 0
    }

    fn refs(&mut self, end: End) -> &mut usize {
        match end {
            End::Read => &mut self.readers,
            End::Write => &mut self.writers,
        }
    }

    pub(crate) fn nonblocking(&mut self, end: End) -> &mut bool {
        &mut self.nonblocking[end as usize]
    }

    fn read_closed(&self) -> bool {
        self.readers == 0 || self.shut[End::Read as usize]
    }

    fn write_closed(&self) -> bool {
        self.writers == 0 || self.shut[End::Write as usize]
    }

    pub(crate) fn write_disconnected(&self) -> bool {
        self.read_closed() || self.write_closed()
    }

    pub(crate) fn local_write_shutdown(&self) -> bool {
        self.shut[End::Write as usize] && !self.read_closed()
    }

    pub(crate) fn shutdown(&mut self, end: End) {
        self.shut[end as usize] = true;
        if end == End::Read {
            self.len = 0;
        }
    }

    pub(crate) fn poll_events(&self, end: End) -> i16 {
        match end {
            End::Read if self.write_closed() => READ_EVENTS | POLLHUP,
            End::Read if self.len != 0 || self.shut[End::Read as usize] => READ_EVENTS,
            End::Write if self.read_closed() || self.write_closed() => POLLOUT | POLLERR,
            End::Write if self.len < CAPACITY => POLLOUT,
            _ => 0,
        }
    }

    pub(crate) fn fifo_events(&self, end: End) -> i16 {
        let events = self.poll_events(end);
        if self.arrivals[End::Write as usize] == 0 {
            // EOF is readable before the first writer, but no peer has hung up.
            return events & !POLLHUP;
        }
        events
    }

    pub(crate) fn read(&mut self, out: &mut [u8], wait: bool, nonblocking: bool) -> Option<Result<usize, u32>> {
        let result = self.peek(out, wait, nonblocking)?;
        if let Ok(count) = result {
            self.consume(count);
        }
        Some(result)
    }

    pub(crate) fn peek(&self, out: &mut [u8], wait: bool, nonblocking: bool) -> Option<Result<usize, u32>> {
        let n = match self.readable_count(out.len(), wait, nonblocking)? {
            Ok(0) => return Some(Ok(0)),
            Ok(count) => count,
            Err(errno) => return Some(Err(errno)),
        };
        let first = n.min(CAPACITY - self.head);
        out[..first].copy_from_slice(&self.data[self.head..self.head + first]);
        out[first..n].copy_from_slice(&self.data[..n - first]);
        Some(Ok(n))
    }

    pub(crate) fn readable_count(&self, limit: usize, wait: bool, nonblocking: bool) -> Option<Result<usize, u32>> {
        if self.shut[End::Read as usize] || limit == 0 {
            return Some(Ok(0));
        }
        if wait && self.len == 0 && !self.write_closed() {
            return nonblocking.then_some(Err(EAGAIN));
        }
        Some(Ok(self.len.min(limit)))
    }

    pub(crate) fn consume(&mut self, count: usize) {
        self.head = (self.head + count) % CAPACITY;
        self.len -= count;
    }

    pub(crate) fn queued_bytes(&self) -> usize {
        self.len
    }

    pub(crate) fn writable_count(&self, len: usize, large: bool, stream: bool, nonblocking: bool)
        -> Option<Result<usize, u32>> {
        if len == 0 && !stream {
            return Some(Ok(0));
        }
        if self.write_disconnected() {
            return Some(Err(EPIPE));
        }
        if len == 0 {
            return Some(Ok(0));
        }
        let space = CAPACITY - self.len;
        let minimum = if stream || (large && nonblocking) { 1 } else { len };
        if space < minimum {
            return nonblocking.then_some(Err(EAGAIN));
        }
        Some(Ok(len.min(space)))
    }

    pub(crate) fn write(&mut self, data: &[u8], large: bool, stream: bool, nonblocking: bool)
        -> Option<Result<usize, u32>> {
        let count = match self.writable_count(data.len(), large, stream, nonblocking)? {
            Ok(0) => return Some(Ok(0)),
            Ok(count) => count,
            Err(errno) => return Some(Err(errno)),
        };
        let data = &data[..count];
        let tail = (self.head + self.len) % CAPACITY;
        let first = data.len().min(CAPACITY - tail);
        self.data[tail..tail + first].copy_from_slice(&data[..first]);
        self.data[..data.len() - first].copy_from_slice(&data[first..]);
        self.len += data.len();
        Some(Ok(data.len()))
    }
}

pub(crate) struct Pipes([Pipe; PIPES]);

impl Pipes {
    pub(crate) const fn new() -> Self {
        Self([const { Pipe::EMPTY }; PIPES])
    }

    fn allocate(&mut self) -> Result<usize, u32> {
        let index = self.0.iter().position(Pipe::unused).ok_or(crate::ENFILE)?;
        let pipe = &mut self.0[index];
        pipe.head = 0;
        pipe.len = 0;
        pipe.shut = [false; 2];
        pipe.fifo = None;
        pipe.arrivals = [0; 2];
        Ok(index)
    }

    pub(crate) fn create(&mut self, nonblocking: bool) -> Result<usize, u32> {
        let index = self.allocate()?;
        let pipe = &mut self.0[index];
        pipe.readers = 1;
        pipe.writers = 1;
        pipe.nonblocking = [nonblocking; 2];
        Ok(index)
    }

    pub(crate) fn open_fifo(&mut self, id: FifoId, end: End, nonblocking: bool)
        -> Result<(FifoEnd, Option<u64>), u32> {
        let existing = self.0.iter().position(|pipe| pipe.fifo == Some(id));
        if end == End::Write && nonblocking && existing.is_none_or(|i| self.0[i].readers == 0) {
            return Err(ENXIO);
        }
        let queue = match existing { Some(queue) => queue, None => self.allocate()? };
        let pipe = &mut self.0[queue];
        pipe.fifo = Some(id);
        self.reopen(queue,end,nonblocking)
    }

    pub(crate) fn reopen(&mut self,queue:usize,end:End,nonblocking:bool)->Result<(FifoEnd,Option<u64>),u32>{
        let pipe=&mut self.0[queue];
        if end==End::Write && nonblocking && pipe.readers==0{return Err(ENXIO)}
        let wait = (!nonblocking && *pipe.refs(end.other()) == 0)
            .then_some(pipe.arrivals[end.other() as usize]);
        *pipe.refs(end) += 1;
        pipe.arrivals[end as usize] = pipe.arrivals[end as usize].wrapping_add(1);
        Ok((FifoEnd { queue, end }, wait))
    }

    pub(crate) fn fifo_opened(&self, fifo: FifoEnd, before: u64) -> bool {
        // An arriving peer can close again before the waiting IPC is resumed.
        self.0[fifo.queue].arrivals[fifo.end.other() as usize] != before
    }

    pub(crate) fn has_free_pair(&self) -> bool {
        self.0.iter().filter(|pipe| pipe.unused()).nth(1).is_some()
    }

    pub(crate) fn create_pair(&mut self, nonblocking: bool) -> Result<(usize, usize), u32> {
        let first = self.create(nonblocking)?;
        match self.create(nonblocking) {
            Ok(second) => Ok((first, second)),
            Err(errno) => {
                self.release(first, End::Read);
                self.release(first, End::Write);
                Err(errno)
            }
        }
    }

    pub(crate) fn peer_connected(&self, input: usize, output: usize) -> bool {
        self.0[input].writers != 0 && self.0[output].readers != 0
    }

    pub(crate) fn socket_events(&self, input: usize, output: usize) -> i16 {
        let input = &self.0[input];
        let output = &self.0[output];
        let read = input.poll_events(End::Read) & READ_EVENTS;
        let write = output.poll_events(End::Write);
        let read_closed = input.read_closed() || input.write_closed();
        let write_closed = output.read_closed() || output.write_closed();
        if read_closed && write_closed {
            read | (write & !POLLOUT) | POLLHUP
        } else {
            read | write
        }
    }

    pub(crate) fn has_reference(&self,index:usize,end:End)->bool {
        let pipe=&self.0[index];
        match end {End::Read=>pipe.readers!=0,End::Write=>pipe.writers!=0}
    }

    pub(crate) fn get(&mut self, index: usize) -> &mut Pipe {
        &mut self.0[index]
    }

    pub(crate) fn retain(&mut self, index: usize, end: End) {
        *self.get(index).refs(end) += 1;
    }

    pub(crate) fn release(&mut self, index: usize, end: End) {
        let pipe = self.get(index);
        *pipe.refs(end) -= 1;
        if pipe.readers == 0 && pipe.writers == 0 {
            pipe.fifo = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_pair_allocation_returns_the_first_queue_when_the_second_is_unavailable() {
        let mut pipes = Pipes::new();
        for index in 0..PIPES - 1 {
            assert_eq!(pipes.create(false), Ok(index));
        }
        assert_eq!(pipes.create_pair(false), Err(crate::ENFILE));
        assert_eq!(pipes.create(false), Ok(PIPES - 1));
    }

    #[test]
    fn fifo_open_remembers_a_peer_that_has_already_closed() {
        let mut pipes = Pipes::new();
        let id = (1, 42);
        let (reader, wait) = pipes.open_fifo(id, End::Read, false).unwrap();
        let before = wait.unwrap();
        assert!(!pipes.fifo_opened(reader, before));
        let (writer, wait) = pipes.open_fifo(id, End::Write, false).unwrap();
        assert_eq!(writer.queue, reader.queue);
        assert_eq!(wait, None);
        pipes.release(writer.queue, writer.end);
        assert!(pipes.fifo_opened(reader, before));
        assert_eq!(pipes.get(reader.queue).fifo_events(End::Read), READ_EVENTS | POLLHUP);
        pipes.release(reader.queue, reader.end);
        let (reader, _) = pipes.open_fifo(id, End::Read, true).unwrap();
        assert_eq!(pipes.get(reader.queue).fifo_events(End::Read), READ_EVENTS);
    }
}
