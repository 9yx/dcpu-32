//! Connection attempts retained by the open socket descriptions.

use super::{LocalSocket, OpenFiles, SOCKETS};
use crate::{pipe::End, socket::{timeout_deadline, SocketKind}, EAGAIN, EALREADY, ECONNREFUSED, EINPROGRESS,
    EINVAL, EISCONN, ENFILE, ENOTCONN, EPROTOTYPE, ETIMEDOUT};

const TIMEOUT_MICROS: u64 = 5_000_000;

#[derive(Clone, Copy)]
struct Attempt {
    socket: usize,
    inode: (u32, u64),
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
        Self { attempts: [Attempt { socket: 0, inode: (0, 0), deadline: 0, timed: false }; SOCKETS], len: 0 }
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
        if socket.is_connected() {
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
        &mut self, index: usize, inode: (u32, u64), clock: fn() -> Result<u64, u32>,
    ) -> Result<bool, u32> {
        self.socket(index).connect_error = None;
        let result = self.connect_target(index, inode)
            .and_then(|(listener, accepted)| self.establish_connect(index, inode, listener, accepted));
        match result {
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

    /// Progress background attempts and return after completing one admitted IPC.
    /// The callback selects a waiting reply slot or allows asynchronous progress when no IPC is waiting.
    pub(crate) fn advance_connects(
        &mut self, clock: fn() -> Result<u64, u32>,
        mut admit: impl FnMut(usize) -> Result<Option<usize>, ()>,
    ) -> Option<usize> {
        if self.connects.len == 0 {
            return None;
        }
        let now = clock();
        let mut position = 0;
        while position < self.connects.len {
            let Attempt { socket, inode, deadline, timed } = self.connects.attempts[position];
            let due = now.is_ok_and(|now| now >= deadline);
            let target = now.and_then(|now| {
                if now >= deadline && !timed { Err(ETIMEDOUT) } else { self.connect_target(socket, inode) }
            });
            let target = match target {
                Err(EAGAIN | ENFILE) if now.is_ok() && !due => {
                    position += 1;
                    continue;
                }
                Err(EAGAIN | ENFILE) if due && timed => Err(EAGAIN),
                other => other,
            };
            let (waiter, target) = match admit(socket) {
                Ok(waiter) => (waiter, target),
                // The socket's deadline still expires while its caller cannot receive a reply.
                Err(()) if due => (None, Err(target.err().unwrap_or(EAGAIN))),
                Err(()) => {
                    position += 1;
                    continue;
                }
            };
            let result = target.and_then(|(listener, accepted)| self.establish_connect(socket, inode, listener, accepted));
            self.connects.remove(position);
            if let Err(errno) = result {
                self.socket(socket).connect_error = Some((errno, true));
            }
            if waiter.is_some() {
                return waiter;
            }
        }
        None
    }

    pub(crate) fn connect_result(&mut self, index: usize) -> Option<Result<(), u32>> {
        if self.connecting(index) {
            return None;
        }
        let socket = self.socket(index);
        if socket.is_connected() {
            return Some(Ok(()));
        }
        Some(Err(socket.connect_error.as_mut().map_or(ENOTCONN, |(errno, unread)| {
            // The blocking call itself reports the error. Keep the result
            // available for an IPC retry if an interruption was retracted.
            *unread = false;
            *errno
        })))
    }

    fn connect_target(&mut self, index: usize, inode: (u32, u64)) -> Result<(usize, usize), u32> {
        let listener = self.bound_socket_index(inode).ok_or(ECONNREFUSED)?;
        let kind = self.socket(index).kind;
        let acceptor = self.socket(listener);
        if acceptor.kind != kind {
            return Err(EPROTOTYPE);
        }
        if !acceptor.is_listening() {
            return Err(ECONNREFUSED);
        }
        if acceptor.count >= acceptor.backlog {
            return Err(EAGAIN);
        }
        let accepted = self.sockets.iter().position(Option::is_none).ok_or(ENFILE)?;
        let available = if kind == SocketKind::SeqPacket {
            self.packets.can_create_socket()
        } else {
            self.pipes.has_free_pair()
        };
        if !available {
            return Err(ENFILE);
        }
        Ok((listener, accepted))
    }

    fn establish_connect(
        &mut self, index: usize, inode: (u32, u64), listener: usize, accepted: usize,
    ) -> Result<(), u32> {
        let kind = self.socket(index).kind;
        let acceptor = self.socket(listener);
        let address = acceptor.address();
        let group = acceptor.network_group;
        let mut server = if kind == SocketKind::SeqPacket {
            self.connect_packet(index, accepted)?
        } else {
            let (input, output) = self.pipes.create_pair(false)?;
            let client = self.socket(index);
            client.queues = Some((input, output));
            let nonblocking = client.nonblocking;
            *self.pipes.get(input).nonblocking(End::Read) = nonblocking;
            *self.pipes.get(output).nonblocking(End::Write) = nonblocking;
            LocalSocket::new(false, Some((output, input)))
        };
        let client = self.socket(index);
        client.peer = address;
        server.network_group = group;
        server.binding = Some((inode, address));
        server.peer = client.address();
        server.accepted = true;
        self.sockets[accepted] = Some(server);
        let acceptor = self.socket(listener);
        acceptor.pending[usize::from(acceptor.count)] = accepted as u8;
        acceptor.count += 1;
        Ok(())
    }
}
