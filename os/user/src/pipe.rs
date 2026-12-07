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
    data: crate::allocator::Buffer<u8>,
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
        data: crate::allocator::Buffer::new(),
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
        let mut pipe = Self::EMPTY;
        pipe.readers = 1;
        pipe.writers = 1;
        pipe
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
        let (first, second) = match self.readable_slices(out.len(), wait, nonblocking)? {
            Ok(slices) => slices,
            Err(error) => return Some(Err(error)),
        };
        let count = first.len() + second.len();
        out[..first.len()].copy_from_slice(first);
        out[first.len()..count].copy_from_slice(second);
        Some(Ok(count))
    }

    pub(crate) fn readable_slices(&self, limit: usize, wait: bool, nonblocking: bool)
        -> Option<Result<(&[u8], &[u8]), u32>>
    {
        let count = match self.readable_count(limit, wait, nonblocking)? {
            Ok(0) => return Some(Ok((&[], &[]))),
            Ok(count) => count,
            Err(errno) => return Some(Err(errno)),
        };
        let first = count.min(CAPACITY - self.head);
        Some(Ok((&self.data[self.head..self.head + first], &self.data[..count - first])))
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

    /// Reserve one contiguous span and publish only bytes returned by the reader.
    pub(crate) fn fill_from(&mut self, limit: usize, read: impl FnOnce(&mut [u8]) -> Result<usize, u32>)
        -> Result<usize, u32>
    {
        if self.data.is_empty() { self.data.resize(CAPACITY, 0)?; }
        let tail = (self.head + self.len) % CAPACITY;
        let space = limit.min(CAPACITY - self.len).min(CAPACITY - tail);
        let count = read(&mut self.data[tail..tail + space])?;
        if count > space { return Err(crate::EIO); }
        self.len += count;
        Ok(count)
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
        if self.data.is_empty() {
            if let Err(errno) = self.data.resize(CAPACITY, 0) { return Some(Err(errno)); }
        }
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
        let read = if read_closed { read | crate::poll::POLLRDHUP } else { read };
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

    /// Return the count and which endpoint should wake a blocking splice.
    /// A complete queue into an empty peer transfers the allocation itself.
    pub(crate) fn splice(&mut self, from: usize, to: usize, size: usize, input_nb: bool, output_nb: bool)
        -> Result<(usize, u32), u32>
    {
        let [src, dst] = self.0.get_disjoint_mut([from, to]).map_err(|_| crate::EINVAL)?;
        if size == 0 || src.shut[End::Read as usize] { return Ok((0, 0)); }
        if src.len == 0 {
            if src.write_closed() { return Ok((0, 0)); }
            return if input_nb { Err(EAGAIN) } else { Ok((0, 1)) };
        }
        if dst.write_disconnected() { return Err(EPIPE); }
        let count = size.min(src.len).min(CAPACITY - dst.len);
        if count == 0 {
            return if output_nb { Err(EAGAIN) } else { Ok((0, 2)) };
        }
        if count == src.len && dst.len == 0 {
            core::mem::swap(&mut src.data, &mut dst.data);
            dst.head = src.head;
            dst.len = count;
            src.head = 0;
            src.len = 0;
        } else {
            let first = count.min(CAPACITY - src.head);
            dst.write(&src.data[src.head..src.head + first], true, true, true).unwrap()?;
            if first < count {
                dst.write(&src.data[..count - first], true, true, true).unwrap()?;
            }
            src.consume(count);
        }
        Ok((count, 0))
    }

    pub(crate) fn retain(&mut self, index: usize, end: End) {
        *self.get(index).refs(end) += 1;
    }

    pub(crate) fn release(&mut self, index: usize, end: End) {
        let pipe = self.get(index);
        *pipe.refs(end) -= 1;
        if pipe.readers == 0 && pipe.writers == 0 {
            *pipe = Pipe::EMPTY;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filling_a_pipe_publishes_only_successfully_read_bytes() {
        let mut pipe = Pipe::device_stream();
        assert_eq!(pipe.fill_from(4, |out| {
            out.copy_from_slice(b"none");
            Err(crate::EIO)
        }), Err(crate::EIO));
        assert_eq!(pipe.queued_bytes(), 0);
        assert_eq!(pipe.fill_from(4, |_| Ok(5)), Err(crate::EIO));
        assert_eq!(pipe.fill_from(4, |out| {
            out[..2].copy_from_slice(b"ok");
            Ok(2)
        }), Ok(2));
        let mut bytes = [0; 4];
        assert_eq!(pipe.read(&mut bytes, false, false), Some(Ok(2)));
        assert_eq!(&bytes, b"ok\0\0");
    }

    #[test]
    fn splice_moves_a_wrapped_queue_and_preserves_partial_suffixes() {
        let mut pipes = Pipes::new();
        let a = pipes.create(true).unwrap();
        let b = pipes.create(true).unwrap();
        let pipe = pipes.get(a);
        pipe.write(&[7; CAPACITY - 1], true, true, true).unwrap().unwrap();
        pipe.consume(CAPACITY - 1);
        pipe.write(b"abcd", true, true, true).unwrap().unwrap();
        let allocation = pipe.data.as_ptr();
        assert_eq!(pipes.splice(a, b, 4, true, true), Ok((4, 0)));
        assert_eq!(pipes.get(b).data.as_ptr(), allocation);
        assert_eq!(pipes.splice(b, a, 3, true, true), Ok((3, 0)));
        let mut bytes = [0; 3];
        assert_eq!(pipes.get(a).peek(&mut bytes, true, true), Some(Ok(3)));
        assert_eq!(&bytes, b"abc");
        assert_eq!(pipes.get(b).peek(&mut bytes, true, true), Some(Ok(1)));
        assert_eq!(bytes[0], b'd');
    }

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
