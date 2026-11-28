//! POSIX byte queues. A would-block result leaves the queue untouched.
use crate::{poll::{POLLERR, POLLHUP, POLLOUT, READ_EVENTS}, EAGAIN, EPIPE};

pub const PIPE_BUF: usize = 512;
const CAPACITY: usize = 4096;
const PIPES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Read,
    Write,
}

pub(crate) struct Pipe {
    data: [u8; CAPACITY],
    head: usize,
    len: usize,
    readers: usize,
    writers: usize,
    nonblocking: [bool; 2],
    shut: [bool; 2],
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
    };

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

    pub(crate) fn read(&mut self, out: &mut [u8], wait: bool) -> Option<Result<usize, u32>> {
        let result = self.peek(out, wait)?;
        if let Ok(count) = result {
            self.consume(count);
        }
        Some(result)
    }

    pub(crate) fn peek(&self, out: &mut [u8], wait: bool) -> Option<Result<usize, u32>> {
        if self.shut[End::Read as usize] {
            return Some(Ok(0));
        }
        if wait && !out.is_empty() && self.len == 0 && !self.write_closed() {
            return self.nonblocking[End::Read as usize].then_some(Err(EAGAIN));
        }
        let n = out.len().min(self.len);
        let first = n.min(CAPACITY - self.head);
        out[..first].copy_from_slice(&self.data[self.head..self.head + first]);
        out[first..n].copy_from_slice(&self.data[..n - first]);
        Some(Ok(n))
    }

    pub(crate) fn consume(&mut self, count: usize) {
        self.head = (self.head + count) % CAPACITY;
        self.len -= count;
    }

    pub(crate) fn write(&mut self, data: &[u8], large: bool, stream: bool) -> Option<Result<usize, u32>> {
        if data.is_empty() && !stream {
            return Some(Ok(0));
        }
        if self.read_closed() || self.write_closed() {
            return Some(Err(EPIPE));
        }
        if data.is_empty() {
            return Some(Ok(0));
        }
        let space = CAPACITY - self.len;
        let nonblocking = self.nonblocking[End::Write as usize];
        let minimum = if stream || (large && nonblocking) { 1 } else { data.len() };
        if space < minimum {
            return nonblocking.then_some(Err(EAGAIN));
        }
        let data = &data[..data.len().min(space)];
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

    pub(crate) fn create(&mut self, nonblocking: bool) -> Result<usize, u32> {
        let index = self.0.iter().position(|p| p.readers == 0 && p.writers == 0).ok_or(crate::ENFILE)?;
        let pipe = &mut self.0[index];
        pipe.head = 0;
        pipe.len = 0;
        pipe.readers = 1;
        pipe.writers = 1;
        pipe.nonblocking = [nonblocking; 2];
        pipe.shut = [false; 2];
        Ok(index)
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

    pub(crate) fn get(&mut self, index: usize) -> &mut Pipe {
        &mut self.0[index]
    }

    pub(crate) fn retain(&mut self, index: usize, end: End) {
        *self.get(index).refs(end) += 1;
    }

    pub(crate) fn release(&mut self, index: usize, end: End) {
        *self.get(index).refs(end) -= 1;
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
}
