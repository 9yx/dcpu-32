//! Transfer one bounded chunk while the POSIX server owns both descriptions.
use super::*;
use crate::linux_file::{SENDFILE, SPLICE_F_NONBLOCK};
use crate::poll::{ALWAYS_EVENTS, POLLOUT, READ_EVENTS};
use crate::{EAGAIN, ENOTCONN, EOPNOTSUPP, O_RSYNC};

#[derive(Clone, Copy)]
enum Endpoint {
    File(usize, FileDescription, u64),
    Queue(usize),
    Network(u8),
}

#[derive(Clone, Copy)]
pub(super) struct Pending {
    wire: [u8; 32],
    input: OpenFile,
    output: OpenFile,
}

impl Pending {
    fn network_handle(files: &mut OpenFiles, file: OpenFile) -> Option<u8> {
        match file {
            OpenFile::Socket(index) => files.socket(index).internet,
            _ => None,
        }
    }

    pub(super) fn network(self, files: &mut OpenFiles) -> bool {
        [self.input, self.output].into_iter().any(|file| Self::network_handle(files, file).is_some())
    }

    pub(super) fn ready(self, files: &mut OpenFiles, network: &mut Option<&mut dyn NetworkPort>) -> bool {
        let input_queue = files.queue(self.input, End::Read);
        let output_queue = files.queue(self.output, End::Write);
        let input_handle = Self::network_handle(files, self.input);
        let output_handle = Self::network_handle(files, self.output);
        let mut network_ready = |handle, events| network.as_mut().is_none_or(|network| {
            network.events(handle).map_or(true, |current| current & (events | ALWAYS_EVENTS) != 0)
        });

        if let Some(input) = input_queue.filter(|_| output_queue.is_some() || output_handle.is_some()) {
            let input_nb = files.is_nonblocking(self.input);
            return match files.pipes.get(input).readable_count(1, true, input_nb) {
                None => false,
                Some(Ok(0) | Err(_)) => true,
                Some(Ok(_)) => files.is_nonblocking(self.output) || match output_queue {
                    Some(output) => files.pipes.get(output).poll_events(End::Write) != 0,
                    None => network_ready(output_handle.unwrap(), POLLOUT),
                },
            };
        }
        if let (Some(input), Some(output)) = (input_handle, output_queue) {
            let output_nb = files.is_nonblocking(self.output);
            let pipe = files.pipes.get(output);
            if pipe.write_disconnected() {
                return true;
            }
            if pipe.queued_bytes() == crate::pipe::CAPACITY {
                return output_nb;
            }
            return files.is_nonblocking(self.input) || network_ready(input, READ_EVENTS);
        }

        // A regular file can return EOF or a backend error before its sink is examined.
        true
    }

    pub(super) fn release(self, files: &mut OpenFiles) {
        files.release_io(self.input);
        files.release_io(self.output);
    }
}

impl<D: BlockDevice> Request<'_, '_, D> {
    fn transfer_end(
        &mut self,
        file: OpenFile,
        end: End,
        offset: Option<i64>,
    ) -> Result<Endpoint, u32> {
        if let Some(queue) = self.files.queue(file, end) {
            return if offset.is_some() {
                Err(ESPIPE)
            } else {
                Ok(Endpoint::Queue(queue))
            };
        }
        if let OpenFile::Socket(index) = file {
            if offset.is_some() {
                return Err(ESPIPE);
            }
            let socket = self.files.socket(index);
            if socket.kind != SocketKind::Stream {
                return Err(EOPNOTSUPP);
            }
            return socket.internet.map(Endpoint::Network).ok_or(ENOTCONN);
        }
        let (index, description) = self.positioned_file(file, end == End::Write)?;
        if end == End::Write && description.flags & O_APPEND != 0 {
            return Err(EINVAL);
        }
        if self.fs.stat(description.node)?.st_mode & S_IFMT != crate::stat::S_IFREG {
            return Err(EINVAL);
        }
        let at = match offset {
            Some(off) => u64::try_from(off).map_err(|_| EINVAL)?,
            None => description.offset,
        };
        Ok(Endpoint::File(index, description, at))
    }

    pub(super) fn file_transfer(&mut self, caller: u32) -> Message {
        let request = match *self.file_wait {
            Some(request) => request,
            None => {
                let mut wire = [0; 32];
                if let Err(e) = (self.copy_input)(caller, &mut wire) {
                    return [e, 0, 0, 0];
                }
                let fd = |start| {
                    self.descriptors.get(u32::from_le_bytes(
                        wire[start..start + 4].try_into().unwrap(),
                    ))
                };
                match (fd(0), fd(4)) {
                    (Ok(input), Ok(output)) => Pending {
                        wire,
                        input,
                        output,
                    },
                    _ => return [EBADF, 0, 0, 0],
                }
            }
        };
        let result = self.transfer_chunk(request);
        if matches!(result, Ok((_, 1 | 2))) {
            if self.file_wait.is_none() {
                self.files.retain(request.input);
                self.files.retain(request.output);
                *self.file_wait = Some(request);
            }
        } else if let Some(wait) = self.file_wait.take() {
            wait.release(self.files);
        }
        match result {
            Ok((n, wait)) => [0, n as u32, wait, 0],
            Err(crate::EFBIG) if self.size_limit.exceeded => [crate::EFBIG, 0, FILE_SIZE_SIGNAL, 0],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn transfer_chunk(&mut self, request: Pending) -> Result<(usize, u32), u32> {
        let Pending {
            wire,
            input,
            output,
        } = request;
        let word = |i| u32::from_le_bytes(wire[i..i + 4].try_into().unwrap());
        let flags = word(12);
        if flags & !0x31f != 0 {
            return Err(EINVAL);
        }
        let offset = |bit, at| {
            (flags & bit != 0).then(|| i64::from_le_bytes(wire[at..at + 8].try_into().unwrap()))
        };
        let in_off = offset(0x100u32, 16);
        let out_off = offset(0x200u32, 24);
        let source = self.transfer_end(input, End::Read, in_off)?;
        let sink = self.transfer_end(output, End::Write, out_off)?;
        let is_pipe =
            |file, end| matches!(end, Endpoint::Queue(_)) && !matches!(file, OpenFile::Socket(_));
        let input_pipe = is_pipe(input, source);
        let output_pipe = is_pipe(output, sink);
        if flags & SENDFILE != 0 {
            if !matches!(source, Endpoint::File(..)) && !(input_pipe && output_pipe) {
                return Err(EINVAL);
            }
        } else if !input_pipe && !output_pipe {
            return Err(EINVAL);
        }
        if matches!((source, sink), (Endpoint::Queue(a), Endpoint::Queue(b)) if a == b) {
            return Err(EINVAL);
        }
        let nonblocking = flags & SPLICE_F_NONBLOCK != 0;
        let input_nb = nonblocking || self.files.is_nonblocking(input);
        let output_nb = nonblocking || self.files.is_nonblocking(output);
        if let (Endpoint::Queue(from), Endpoint::Queue(to)) = (source, sink) {
            let (count, wait) = self.files.pipes.splice(from, to, word(8) as usize, input_nb, output_nb)?;
            self.files.consume_rights(from, count);
            return Ok((count, wait));
        }
        let chunk =
            if matches!(source, Endpoint::Network(_)) || matches!(sink, Endpoint::Network(_)) {
                STREAM_BYTES
            } else {
                dcpu32_os_abi::IO_BUFFER_MAX
            };
        let mut len = (word(8) as usize).min(self.scratch.len()).min(chunk);
        if len == 0 {
            return Ok((0, 0));
        }
        for endpoint in [source, sink] {
            if let Endpoint::File(_, _, at) = endpoint {
                if at >= i64::MAX as u64 {
                    if matches!(source, Endpoint::File(_, _, start) if start == at) {
                        let Endpoint::File(_, file, _) = source else {
                            unreachable!()
                        };
                        if self.fs.stat(file.node)?.st_size as u64 <= at {
                            return Ok((0, 0));
                        }
                    }
                    return Err(EOVERFLOW);
                }
                len = len.min((i64::MAX as u64 - at).min(usize::MAX as u64) as usize);
            }
        }
        if let (Endpoint::File(index, file, at), Endpoint::Queue(q)) = (source, sink) {
            let pipe = self.files.pipes.get(q);
            // Synchronized reads use the mapping writeback path below. When the
            // pipe cannot accept bytes, still report EOF before waiting for room.
            if file.flags & O_RSYNC == 0 && !pipe.write_disconnected()
                && pipe.queued_bytes() < crate::pipe::CAPACITY
            {
                let count = pipe.fill_from(len, |dest| self.fs.read(file.node, at, dest))?;
                if in_off.is_none() { self.files.file(index).offset = at + count as u64; }
                return Ok((count, 0));
            }
        }
        let buf = &mut self.scratch[..len];
        let bytes = match source {
            Endpoint::File(_, file, at) => {
                let count = self.mapping_writes.read(self.files, self.fs, file, at, buf)?;
                &buf[..count]
            }
            // A wrapped ring can produce a short splice. The unconsumed suffix
            // remains available at the next call, including after a short write.
            Endpoint::Queue(q) => match self.files.pipes.get(q).readable_slices(len, true, input_nb) {
                Some(result) => result?.0,
                None => return Ok((0, 1)),
            },
            Endpoint::Network(handle) => {
                let Endpoint::Queue(q) = sink else {
                    return Err(EINVAL);
                };
                let pipe = self.files.pipes.get(q);
                if pipe.write_disconnected() {
                    return Err(crate::EPIPE);
                }
                let space = crate::pipe::CAPACITY - pipe.queued_bytes();
                if space == 0 {
                    return if output_nb { Err(EAGAIN) } else { Ok((0, 2)) };
                }
                let capacity = space.min(len);
                let result = self.network.as_mut().ok_or(ENOTCONN)?.receive(
                    handle,
                    capacity,
                    false,
                    &mut |bytes| {
                        if bytes.len() > capacity {
                            return Err(EIO);
                        }
                        pipe.write(bytes, true, true, true).ok_or(EIO)??;
                        Ok(())
                    },
                );
                return match result {
                    Err(EAGAIN) if !input_nb => Ok((0, 1)),
                    result => result.map(|n| (n, 0)),
                };
            }
        };
        if bytes.is_empty() {
            return Ok((0, 0));
        }
        let count = bytes.len();
        let written = match sink {
            Endpoint::File(index, file, at) => {
                let (written, next) =
                    self.fs
                        .write(file.node, at, file.flags, bytes, &mut self.size_limit)?;
                self.fs.finish_write(file.node, file.flags, written)?;
                if out_off.is_none() {
                    self.files.file(index).offset = next;
                }
                written
            }
            Endpoint::Queue(q) => match self.files.pipes.get(q).write(&buf[..count], true, true, output_nb)
            {
                Some(result) => result?,
                None => return Ok((0, 2)),
            },
            Endpoint::Network(handle) => {
                match self.network.as_mut().ok_or(ENOTCONN)?.send(handle, bytes) {
                    Err(EAGAIN) if !output_nb => return Ok((0, 2)),
                    result => result?,
                }
            }
        };
        match source {
            Endpoint::File(index, _, at) if in_off.is_none() => {
                self.files.file(index).offset = at + written as u64
            }
            Endpoint::Queue(q) => {
                self.files.pipes.get(q).consume(written);
                self.files.consume_rights(q, written);
            }
            _ => (),
        }
        Ok((written, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_splice_keeps_both_descriptions_after_sibling_reuses_numbers() {
        use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

        static ADMITTED: AtomicBool = AtomicBool::new(false);
        static SELECTIONS: AtomicU32 = AtomicU32::new(0);
        let mut scratch = [0; 64];
        let mut server =
            Server::with_process_ops(NoDisk, |_, _| panic!(), |_, _, _| panic!(), &mut scratch)
                .with_input_copy(|_, bytes| {
                    for (field, value) in bytes.chunks_exact_mut(4).zip([3u32, 6, 1, 0, 0, 0, 0, 0])
                    {
                        field.copy_from_slice(&value.to_le_bytes());
                    }
                    Ok(())
                })
                .with_poll_clock(|| Ok(100))
                .with_deferred_cpu_client(|pid| {
                    assert_eq!(pid, 3);
                    SELECTIONS.fetch_add(1, Relaxed);
                    ADMITTED.load(Relaxed)
                });
        let call = |s: &mut Server<'_>, tid, msg| {
            s.request_for_process(tid, 1, msg, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 5, 6, 0]));
        assert_eq!(call(&mut server, 3, [FILE_TRANSFER, 0, 0, 32]), None);
        assert_eq!(server.next_pipe_reply(), None);
        // Model the expired poll timer attached to a network-backed wait.
        server.transfers[task_slot(3).unwrap()].stream_deadline = Some(100);
        assert_eq!(server.next_pipe_deadline_reply(), None);
        assert_eq!(server.io_deadline(), Some(100 + INTERNET_POLL_US));
        assert_eq!(SELECTIONS.load(Relaxed), 0);
        for fd in [3, 6] {
            assert_eq!(call(&mut server, 1, [CLOSE, fd, 0, 0]), Some([0; 4]));
        }
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 6, 0]));
        assert_eq!(
            call(&mut server, 1, [WRITE | 1 << 16, 4, 42, 0]),
            Some([0, 1, 0, 0])
        );
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 1);
        ADMITTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [0, 1, 0, 0])));
        assert_eq!(
            call(&mut server, 1, [READ | 1 << 16, 5, 0, 0]),
            Some([0, READ_PIPE | 1, 42, 0])
        );
    }

    #[test]
    fn sleeping_splice_observes_source_eof_with_full_sink() {
        let mut scratch = [0; 64];
        let mut server =
            Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
                .with_input_copy(|_, bytes| {
                    for (field, value) in bytes.chunks_exact_mut(4).zip([3u32, 6, 1, 0, 0, 0, 0, 0]) {
                        field.copy_from_slice(&value.to_le_bytes());
                    }
                    Ok(())
                });
        let call = |s: &mut Server<'_>, tid, msg| {
            s.request_for_process(tid, 1, msg, |_| unreachable!(), |_| unreachable!())
        };
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 5, 6, 0]));
        let output = server.processes[task_slot(1).unwrap()].descriptors.get(6).unwrap();
        let queue = server.files.queue(output, End::Write).unwrap();
        let padding = [0; crate::pipe::CAPACITY];
        assert_eq!(server.files.pipes.get(queue).write(&padding, true, true, true), Some(Ok(padding.len())));
        assert_eq!(call(&mut server, 1, [WRITE | 1 << 16, 4, 42, 0]), Some([0, 1, 0, 0]));
        assert_eq!(call(&mut server, 3, [FILE_TRANSFER, 0, 0, 32]), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(call(&mut server, 1, [READ | 1 << 16, 3, 0, 0]), Some([0, READ_PIPE | 1, 42, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(call(&mut server, 1, [CLOSE, 4, 0, 0]), Some([0; 4]));
        assert_eq!(server.next_pipe_reply(), Some((3, [0; 4])));
        assert_eq!(server.files.pipes.get(queue).queued_bytes(), padding.len());
    }
}
