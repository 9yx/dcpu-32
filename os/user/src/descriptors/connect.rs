//! Connection attempts retained by the open socket descriptions.

use super::{LocalSocket, OpenFiles, SOCKETS};
use crate::{pipe::End, socket::timeout_deadline, EAGAIN, EALREADY, ECONNREFUSED, EINPROGRESS, EINVAL, EISCONN,
    ENFILE, ENOTCONN, ETIMEDOUT};

const TIMEOUT_MICROS: u64 = 5_000_000;

#[derive(Clone, Copy)]
struct Attempt {
    socket: usize,
    inode: u64,
    deadline: u64,
    timed: bool,
}

/// One attempt per socket, in submission order. A full listener does not
/// hold up an attempt for a different listener.
pub(super) struct ConnectQueue {
    attempts: [Attempt; SOCKETS],
    len: usize,
}

impl ConnectQueue {
    pub(super) const fn new() -> Self {
        Self { attempts: [Attempt { socket: 0, inode: 0, deadline: 0, timed: false }; SOCKETS], len: 0 }
    }

    fn position(&self, socket: usize) -> Option<usize> {
        self.attempts[..self.len].iter().position(|attempt| attempt.socket == socket)
    }

    fn remove(&mut self, position: usize) {
        self.attempts.copy_within(position + 1..self.len, position);
        self.len -= 1;
    }

    pub(super) fn close(&mut self, socket: usize) {
        if let Some(position) = self.position(socket) {
            self.remove(position);
        }
    }
}

impl OpenFiles {
    pub(crate) fn connecting(&self, socket: usize) -> bool {
        self.connects.position(socket).is_some()
    }

    pub(crate) fn timed_connect(&self, socket: usize) -> bool {
        self.connects.position(socket).is_some_and(|position| self.connects.attempts[position].timed)
    }

    pub(crate) fn has_timed_connect_deadline(&self, deadline: u64) -> bool {
        self.connects.attempts[..self.connects.len].iter().any(|attempt| attempt.timed && attempt.deadline == deadline)
    }

    pub(crate) fn check_connect(&mut self, index: usize) -> Result<(), u32> {
        let socket = self.socket(index);
        if socket.queues.is_some() {
            return Err(EISCONN);
        }
        if socket.backlog != 0 {
            return Err(EINVAL);
        }
        if self.connecting(index) {
            return Err(EALREADY);
        }
        Ok(())
    }

    /// Returns true when the caller must wait for a queued attempt.
    pub(crate) fn start_connect(
        &mut self, index: usize, inode: u64, clock: fn() -> Result<u64, u32>,
    ) -> Result<bool, u32> {
        self.socket(index).connect_error = None;
        match self.try_connect(index, inode) {
            Ok(()) => Ok(false),
            Err(EAGAIN | ENFILE) => {
                let socket = self.socket(index);
                let nonblocking = socket.nonblocking;
                let timeout = if nonblocking { 0 } else { socket.timeout(End::Write) };
                let deadline = timeout_deadline(if timeout == 0 { TIMEOUT_MICROS } else { timeout }, clock)?.unwrap();
                let queue = &mut self.connects;
                queue.attempts[queue.len] = Attempt { socket: index, inode, deadline, timed: timeout != 0 };
                queue.len += 1;
                if nonblocking { Err(EINPROGRESS) } else { Ok(true) }
            }
            Err(errno) => Err(errno),
        }
    }

    pub(crate) fn connect_deadline(&self) -> Option<u64> {
        self.connects.attempts[..self.connects.len].iter().map(|attempt| attempt.deadline).min()
    }

    pub(crate) fn advance_connects(&mut self, clock: fn() -> Result<u64, u32>) {
        if self.connects.len == 0 {
            return;
        }
        let now = clock();
        let mut position = 0;
        while position < self.connects.len {
            let Attempt { socket, inode, deadline, timed } = self.connects.attempts[position];
            let due = now.is_ok_and(|now| now >= deadline);
            let result = now.and_then(|now| {
                if now >= deadline && !timed { Err(ETIMEDOUT) } else { self.try_connect(socket, inode) }
            });
            let result = match result {
                Err(EAGAIN | ENFILE) if now.is_ok() && !due => {
                    position += 1;
                    continue;
                }
                Err(EAGAIN | ENFILE) if due && timed => Err(EAGAIN),
                other => other,
            };
            self.connects.remove(position);
            if let Err(errno) = result {
                self.socket(socket).connect_error = Some((errno, true));
            }
        }
    }

    pub(crate) fn connect_result(&mut self, index: usize) -> Option<Result<(), u32>> {
        if self.connecting(index) {
            return None;
        }
        let socket = self.socket(index);
        if socket.queues.is_some() {
            return Some(Ok(()));
        }
        Some(Err(socket.connect_error.as_mut().map_or(ENOTCONN, |(errno, unread)| {
            // The blocking call itself reports the error. Keep the result
            // available for an IPC retry if an interruption was retracted.
            *unread = false;
            *errno
        })))
    }

    fn try_connect(&mut self, index: usize, inode: u64) -> Result<(), u32> {
        let listener = self.sockets.iter().position(|entry| entry.is_some_and(|socket| {
            (socket.backlog != 0 || socket.datagram.is_some()) && socket.binding.is_some_and(|(bound, _)| bound == inode)
        })).ok_or(ECONNREFUSED)?;
        let acceptor = self.socket(listener);
        if acceptor.datagram.is_some() {
            return Err(crate::EPROTOTYPE);
        }
        if acceptor.count >= acceptor.backlog {
            return Err(EAGAIN);
        }
        let address = acceptor.address();
        let accepted = self.sockets.iter().position(Option::is_none).ok_or(ENFILE)?;
        let (input, output) = self.pipes.create_pair(false)?;
        let client = self.socket(index);
        let nonblocking = client.nonblocking;
        let peer = client.address();
        client.queues = Some((input, output));
        client.peer = address;
        *self.pipes.get(input).nonblocking(End::Read) = nonblocking;
        *self.pipes.get(output).nonblocking(End::Write) = nonblocking;

        let mut server = LocalSocket::new(false, Some((output, input)));
        server.binding = Some((inode, address));
        server.peer = peer;
        self.sockets[accepted] = Some(server);
        let acceptor = self.socket(listener);
        acceptor.pending[usize::from(acceptor.count)] = accepted as u8;
        acceptor.count += 1;
        Ok(())
    }
}
