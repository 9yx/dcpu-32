//! Assemble pipe and socket I/O and retain requests while a stream is blocked.
use super::read_reply;
use crate::{
    descriptors::{Descriptors, OpenFile, OpenFiles},
    pipe::{End, Pipes, PIPE_BUF},
    protocol::*,
    socket::{stream_flags, MSG_NOSIGNAL, MSG_PEEK},
    EAGAIN, EBADF, EINVAL, ENOTCONN, ENOTSOCK, EOPNOTSUPP, EPIPE,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

const ENOSYS: u32 = 38;

#[derive(Clone, Copy)]
pub(super) enum PipeIo {
    Read { index: usize, count: usize, wait: bool, nonblocking: bool },
    ReadBuffer { index: usize, count: usize, peek: bool, vector: bool, nonblocking: bool },
    Write {
        index: usize, count: usize, large: bool, stream: bool, no_signal: bool,
        remaining: usize, nonblocking: bool,
    },
}

struct PipeWrite {
    bytes: [u8; IO_BUFFER_MAX],
    fd: u32,
    size: usize,
    received: usize,
    large: bool,
}

impl PipeWrite {
    const fn new() -> Self {
        Self { bytes: [0; IO_BUFFER_MAX], fd: 0, size: 0, received: 0, large: false }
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

    pub(super) fn submit(
        &mut self, pipes: &mut Pipes, io: PipeIo, scratch: &mut [u8],
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        // The kernel keeps this process asleep until the server sends a reply.
        // Its pending write therefore retains exclusive use of this buffer.
        let reply = self.try_pipe(pipes, io, scratch, copy);
        if reply.is_none() {
            self.pending = Some(io);
        }
        reply
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.pending.take().is_some()
    }

    pub(super) fn resume(
        &mut self, pipes: &mut Pipes, scratch: &mut [u8],
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let reply = self.try_pipe(pipes, self.pending?, scratch, copy)?;
        self.pending = None;
        Some(reply)
    }

    fn try_pipe(
        &mut self, pipes: &mut Pipes, io: PipeIo, scratch: &mut [u8],
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        match io {
            PipeIo::Read { index, count, wait, nonblocking } => {
                let mut bytes = [0; INLINE];
                let result = pipes.get(index).read(&mut bytes[..count], wait, nonblocking)?;
                Some(match result {
                    Ok(n) => read_reply(n as u32 | READ_PIPE, bytes),
                    Err(errno) => [errno, 0, 0, 0],
                })
            }
            PipeIo::ReadBuffer { index, count, peek, vector, nonblocking } => {
                let Some(buffer) = scratch.get_mut(..count) else {
                    return Some([ENOSYS, 0, 0, 0]);
                };
                let pipe = pipes.get(index);
                let n = match pipe.peek(buffer, true, nonblocking)? {
                    Ok(n) => n,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                };
                if n != 0 {
                    match copy(&buffer[..n]) {
                        Ok(()) if !peek => pipe.consume(n),
                        Ok(()) => (),
                        Err(EAGAIN) => return None,
                        Err(errno) => return Some([errno, 0, 0, 0]),
                    }
                }
                Some([0, n as u32 | if vector { 0 } else { READ_PIPE }, 0, 0])
            }
            PipeIo::Write { index, count, large, stream, no_signal, remaining, nonblocking } => {
                let pipe = pipes.get(index);
                let result = pipe.write(&self.write.bytes[..count], large, stream, nonblocking)?;
                Some(match result {
                    Ok(n) => [
                        0, n as u32,
                        if n < remaining { WRITE_VECTOR_MORE } else { 0 }, 0,
                    ],
                    Err(EPIPE) if no_signal || (stream && pipe.local_write_shutdown()) => {
                        [EPIPE, 0, NO_SIGPIPE, 0]
                    }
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
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        let [header, fd, lo, hi] = request;
        let op = header & 0xffff;
        let count = (header >> 16) as usize;
        let socket_vector = header & SOCKET_VECTOR != 0;
        let socket_flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
        if op != PIPE_WRITE_CHUNK {
            self.write.begin(0, 0, false);
        }
        let file = descriptors.get(fd);
        let stream = matches!(file, Ok(OpenFile::Socket(_)));
        let nonblocking = |files: &mut OpenFiles| file.is_ok_and(|file| files.is_nonblocking(file));
        let queues = match file {
            Ok(OpenFile::Socket(index)) if matches!(
                op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR | SOCKET_RECV | SOCKET_SEND
            ) => match files.socket(index).queues {
                Some(queues) => Some(queues),
                None => return PipeRequest::Reply([ENOTCONN, 0, 0, 0]),
            },
            _ => None,
        };
        let reply = match op {
            PIPE => return match descriptors.pipe(fd, files) {
                Ok((read, write)) => PipeRequest::Reply([0, read, write, 0]),
                Err(errno) => PipeRequest::Reply([errno, 0, 0, 0]),
            },
            SOCKETPAIR if header == SOCKETPAIR => return match stream_flags(fd as i32, lo as i32, hi as i32)
                .and_then(|flags| descriptors.socket_pair(flags, files))
            {
                Ok((first, second)) => PipeRequest::Reply([0, first, second, 0]),
                Err(errno) => PipeRequest::Reply([errno, 0, 0, 0]),
            },
            READ_VECTOR | WRITE_VECTOR if header == op => {
                let Some(file) = file.ok() else {
                    return PipeRequest::Other;
                };
                let direction = if op == READ_VECTOR { End::Read } else { End::Write };
                let Some(index) = files.queue(file, direction) else {
                    return PipeRequest::Other;
                };
                if hi == 0 {
                    return PipeRequest::Reply([0; 4]);
                }
                let size = hi as usize;
                let count = size.min(IO_BUFFER_MAX);
                let nonblocking = files.is_nonblocking(file);
                if direction == End::Read {
                    return PipeRequest::Io(PipeIo::ReadBuffer {
                        index, count, peek: false, vector: true, nonblocking,
                    });
                }
                if let Err(errno) = copy_input(&mut self.write.bytes[..count]) {
                    return PipeRequest::Reply([errno, 0, 0, 0]);
                }
                let large = size > PIPE_BUF;
                let blocking_pipe = !stream && large && !nonblocking;
                return PipeRequest::Io(PipeIo::Write {
                    index, count, large, stream, no_signal: false, nonblocking,
                    remaining: if blocking_pipe { size } else { 0 },
                });
            }
            READ_BUFFER | SOCKET_RECV if header == READ_BUFFER || op == SOCKET_RECV => {
                let Some((input, _)) = queues else {
                    return if op == SOCKET_RECV { not_socket(file) } else { PipeRequest::Other };
                };
                if socket_flags & !MSG_PEEK != 0 {
                    return PipeRequest::Reply([EOPNOTSUPP, 0, 0, 0]);
                }
                if hi == 0 && op == SOCKET_RECV {
                    return PipeRequest::Reply([0; 4]);
                }
                if !socket_vector && !(1..=IO_BUFFER_MAX).contains(&(hi as usize)) {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                let peek = socket_flags & MSG_PEEK != 0;
                return PipeRequest::Io(PipeIo::ReadBuffer {
                    index: input, count: (hi as usize).min(IO_BUFFER_MAX), peek, vector: socket_vector,
                    nonblocking: nonblocking(files),
                });
            }
            WRITE_FILE_BUFFER | SOCKET_SEND if header == WRITE_FILE_BUFFER || op == SOCKET_SEND => {
                let Some((_, output)) = queues else {
                    return if op == SOCKET_SEND { not_socket(file) } else { PipeRequest::Other };
                };
                if socket_flags & !MSG_NOSIGNAL != 0 {
                    return PipeRequest::Reply([EOPNOTSUPP, 0, 0, 0]);
                }
                let size = hi as usize;
                if (!socket_vector && size > IO_BUFFER_MAX) || (size == 0 && op != SOCKET_SEND) {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                let size = size.min(IO_BUFFER_MAX);
                if size != 0 {
                    if let Err(errno) = copy_input(&mut self.write.bytes[..size]) {
                        return PipeRequest::Reply([errno, 0, 0, 0]);
                    }
                }
                let no_signal = socket_flags & MSG_NOSIGNAL != 0;
                return PipeRequest::Io(PipeIo::Write {
                    index: output, count: size, large: false, stream, no_signal, remaining: 0,
                    nonblocking: nonblocking(files),
                });
            }
            READ | PIPE_READ_MORE => match file.ok().and_then(|file| files.queue(file, End::Read)) {
                Some(index) if count <= INLINE => {
                    return PipeRequest::Io(PipeIo::Read {
                        index, count, wait: op == READ, nonblocking: nonblocking(files),
                    });
                }
                _ if op == READ => return PipeRequest::Other,
                _ => Err(EINVAL),
            },
            WRITE => match file.ok().and_then(|file| files.queue(file, End::Write)) {
                Some(index) if count <= INLINE => {
                    let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                    self.write.bytes[..INLINE].copy_from_slice(bytes.as_flattened());
                    return PipeRequest::Io(PipeIo::Write {
                        index, count, large: false, stream, no_signal: false, remaining: 0,
                        nonblocking: nonblocking(files),
                    });
                }
                _ => return PipeRequest::Other,
            },
            PIPE_WRITE_BEGIN if (1..=PIPE_BUF).contains(&count) && lo <= 1 => match file {
                Ok(file) if !stream && files.queue(file, End::Write).is_some() => {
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
                    let Some(index) = file.ok().and_then(|file| files.queue(file, End::Write)) else {
                        return PipeRequest::Reply([EBADF, 0, 0, 0]);
                    };
                    return PipeRequest::Io(PipeIo::Write {
                        index, count: size, large, stream: false, no_signal: false, remaining: 0,
                        nonblocking: file.is_ok_and(|file| files.is_nonblocking(file)),
                    });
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

fn not_socket(file: Result<OpenFile, u32>) -> PipeRequest {
    PipeRequest::Reply([file.err().unwrap_or(ENOTSOCK), 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_buffer_read_keeps_bytes_when_output_copy_fails() {
        const EFAULT: u32 = 14;
        let mut pipes = Pipes::new();
        let index = pipes.create(false).unwrap();
        let mut state = PipeState::new();
        let mut scratch = [0; 32];
        let message = b"socket queue";
        let io = PipeIo::ReadBuffer { index, count: scratch.len(), peek: false, vector: false, nonblocking: false };

        assert_eq!(state.submit(&mut pipes, io, &mut scratch, |_| unreachable!()), None);
        assert_eq!(pipes.get(index).write(message, false, true, false), Some(Ok(message.len())));
        assert_eq!(state.resume(&mut pipes, &mut scratch, |_| Err(EAGAIN)), None);
        assert_eq!(state.resume(&mut pipes, &mut scratch, |_| Err(EFAULT)), Some([EFAULT, 0, 0, 0]));
        assert_eq!(state.submit(&mut pipes, io, &mut scratch, |data| {
            assert_eq!(data, message);
            Ok(())
        }), Some([0, READ_PIPE | message.len() as u32, 0, 0]));
        assert_eq!(state.submit(&mut pipes, io, &mut scratch, |_| unreachable!()), None);
    }

    #[test]
    fn socket_vectors_use_the_queue_limit_and_preserve_unconsumed_bytes() {
        let mut descriptors = Descriptors::new();
        let mut files = OpenFiles::new();
        let (sender, receiver) = descriptors.socket_pair(0, &mut files).unwrap();
        let mut state = PipeState::new();
        let mut scratch = [0; IO_BUFFER_MAX];
        let request = [SOCKET_SEND | SOCKET_VECTOR, sender, 0, (IO_BUFFER_MAX + 1) as u32];
        let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |data| {
            assert_eq!(data.len(), IO_BUFFER_MAX);
            data.fill(b'x');
            Ok(())
        }) else { panic!("expected vector write") };
        assert_eq!(state.submit(&mut files.pipes, io, &mut scratch, |_| unreachable!()),
            Some([0, IO_BUFFER_MAX as u32, 0, 0]));

        for peek in [0, MSG_PEEK, 0] {
            let request = [SOCKET_RECV | SOCKET_VECTOR | ((peek as u32) << 16), receiver, 0, 2];
            let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |_| unreachable!())
                else { panic!("expected vector read") };
            assert_eq!(state.submit(&mut files.pipes, io, &mut scratch, |data| {
                assert_eq!(data, b"xx");
                Ok(())
            }), Some([0, 2, 0, 0]));
        }
        let request = [SOCKET_RECV | SOCKET_VECTOR, receiver, 0, IO_BUFFER_MAX as u32];
        let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |_| unreachable!())
            else { panic!("expected remaining vector data") };
        assert_eq!(state.submit(&mut files.pipes, io, &mut scratch, |data| {
            assert_eq!(data.len(), IO_BUFFER_MAX - 4);
            Ok(())
        }), Some([0, (IO_BUFFER_MAX - 4) as u32, 0, 0]));
    }
}
