//! Assemble pipe I/O across register messages and retain blocked requests.
use super::read_reply;
use crate::{
    descriptors::{Descriptors, OpenFile, OpenFiles},
    pipe::{End, Pipes, PIPE_BUF},
    protocol::*,
    EBADF, EINVAL,
};

#[derive(Clone, Copy)]
pub(super) enum PipeIo {
    Read { index: usize, count: usize, wait: bool },
    Write { index: usize, count: usize, large: bool },
}

struct PipeWrite {
    bytes: [u8; PIPE_BUF],
    fd: u32,
    size: usize,
    received: usize,
    large: bool,
}

impl PipeWrite {
    const fn new() -> Self {
        Self { bytes: [0; PIPE_BUF], fd: 0, size: 0, received: 0, large: false }
    }

    fn begin(&mut self, fd: u32, size: usize, large: bool) {
        self.fd = fd;
        self.size = size;
        self.received = 0;
        self.large = large;
    }

    fn append(&mut self, offset: usize, count: usize, words: [u32; 2]) -> Result<bool, u32> {
        if count == 0 || count > INLINE || offset != self.received
            || count > self.size - self.received
        {
            self.begin(0, 0, false);
            return Err(EINVAL);
        }
        let bytes = words.map(u32::to_le_bytes);
        let end = offset + count;
        self.bytes[offset..end].copy_from_slice(&bytes.as_flattened()[..count]);
        self.received = end;
        Ok(end == self.size)
    }
}

pub(super) enum PipeRequest {
    Other,
    Io(PipeIo),
    Reply(Message),
}

pub(super) struct PipeState {
    write: PipeWrite,
    pending: Option<PipeIo>,
}

impl PipeState {
    pub(super) const fn new() -> Self {
        Self { write: PipeWrite::new(), pending: None }
    }

    pub(super) fn reset(&mut self) {
        self.write.begin(0, 0, false);
        self.pending = None;
    }

    pub(super) fn submit(&mut self, pipes: &mut Pipes, io: PipeIo) -> Option<Message> {
        // The kernel keeps this process asleep until the server sends a reply.
        // Its pending write therefore retains exclusive use of this buffer.
        let reply = self.try_pipe(pipes, io);
        if reply.is_none() {
            self.pending = Some(io);
        }
        reply
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.pending.take().is_some()
    }

    pub(super) fn resume(&mut self, pipes: &mut Pipes) -> Option<Message> {
        let reply = self.try_pipe(pipes, self.pending?)?;
        self.pending = None;
        Some(reply)
    }

    fn try_pipe(&mut self, pipes: &mut Pipes, io: PipeIo) -> Option<Message> {
        match io {
            PipeIo::Read { index, count, wait } => {
                let mut bytes = [0; INLINE];
                let result = pipes.get(index).read(&mut bytes[..count], wait)?;
                Some(match result {
                    Ok(n) => read_reply(n as u32 | READ_PIPE, bytes),
                    Err(errno) => [errno, 0, 0, 0],
                })
            }
            PipeIo::Write { index, count, large } => {
                let result = pipes.get(index).write(&self.write.bytes[..count], large)?;
                Some(match result {
                    Ok(n) => [0, n as u32, 0, 0],
                    Err(errno) => [errno, 0, 0, 0],
                })
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        request: Message,
        descriptors: &mut Descriptors,
        files: &mut OpenFiles,
    ) -> PipeRequest {
        let [header, fd, lo, hi] = request;
        let op = header & 0xffff;
        let count = (header >> 16) as usize;
        if op != PIPE_WRITE_CHUNK {
            self.write.begin(0, 0, false);
        }
        let file = descriptors.get(fd);
        let reply = match op {
            PIPE => return match descriptors.pipe(fd, files) {
                Ok((read, write)) => PipeRequest::Reply([0, read, write, 0]),
                Err(errno) => PipeRequest::Reply([errno, 0, 0, 0]),
            },
            READ | PIPE_READ_MORE => match file {
                Ok(OpenFile::Pipe(index, End::Read)) if count <= INLINE => {
                    return PipeRequest::Io(PipeIo::Read { index, count, wait: op == READ });
                }
                _ if op == READ => return PipeRequest::Other,
                _ => Err(EINVAL),
            },
            WRITE => match file {
                Ok(OpenFile::Pipe(index, End::Write)) if count <= INLINE => {
                    let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                    self.write.bytes[..INLINE].copy_from_slice(bytes.as_flattened());
                    return PipeRequest::Io(PipeIo::Write { index, count, large: false });
                }
                _ => return PipeRequest::Other,
            },
            PIPE_WRITE_BEGIN if (1..=PIPE_BUF).contains(&count) && lo <= 1 => match file {
                Ok(OpenFile::Pipe(_, End::Write)) => {
                    self.write.begin(fd, count, lo != 0);
                    Ok(1)
                }
                Ok(OpenFile::Console(_, End::Write)) => Ok(0),
                _ => Err(EBADF),
            },
            PIPE_WRITE_CHUNK => match self.write.append(fd as usize, count, [lo, hi]) {
                Ok(true) => {
                    let size = self.write.size;
                    let large = self.write.large;
                    let file = descriptors.get(self.write.fd);
                    self.write.begin(0, 0, false);
                    let Ok(OpenFile::Pipe(index, End::Write)) = file else {
                        return PipeRequest::Reply([EBADF, 0, 0, 0]);
                    };
                    return PipeRequest::Io(PipeIo::Write { index, count: size, large });
                }
                Ok(false) => Ok(0),
                Err(errno) => Err(errno),
            },
            PIPE_WRITE_BEGIN => Err(EINVAL),
            _ => return PipeRequest::Other,
        };
        PipeRequest::Reply(match reply {
            Ok(value) => [0, value, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}
