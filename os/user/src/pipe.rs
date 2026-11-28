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
}

impl Pipe {
    const EMPTY: Self = Self {
        data: [0; CAPACITY],
        head: 0,
        len: 0,
        readers: 0,
        writers: 0,
        nonblocking: [false; 2],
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

    pub(crate) fn poll_events(&self, end: End) -> i16 {
        match end {
            End::Read if self.writers == 0 => READ_EVENTS | POLLHUP,
            End::Read if self.len != 0 => READ_EVENTS,
            End::Write if self.readers == 0 => POLLOUT | POLLERR,
            End::Write if self.len < CAPACITY => POLLOUT,
            _ => 0,
        }
    }

    pub(crate) fn read(&mut self, out: &mut [u8], wait: bool) -> Option<Result<usize, u32>> {
        if wait && !out.is_empty() && self.len == 0 && self.writers != 0 {
            return self.nonblocking[End::Read as usize].then_some(Err(EAGAIN));
        }
        let n = out.len().min(self.len);
        let first = n.min(CAPACITY - self.head);
        out[..first].copy_from_slice(&self.data[self.head..self.head + first]);
        out[first..n].copy_from_slice(&self.data[..n - first]);
        self.head = (self.head + n) % CAPACITY;
        self.len -= n;
        Some(Ok(n))
    }

    pub(crate) fn write(&mut self, data: &[u8], large: bool) -> Option<Result<usize, u32>> {
        if data.is_empty() {
            return Some(Ok(0));
        }
        if self.readers == 0 {
            return Some(Err(EPIPE));
        }
        let space = CAPACITY - self.len;
        let data = if data.len() > space {
            if !self.nonblocking[End::Write as usize] {
                return None;
            }
            if !large || space == 0 {
                return Some(Err(EAGAIN));
            }
            &data[..space]
        } else {
            data
        };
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
        Ok(index)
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
