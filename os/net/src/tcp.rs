//! Bounded TCP sessions independent of the file protocol.

use dcpu32_user::{EADDRINUSE, EAGAIN, EBADF, EINVAL, EMFILE, ENOTCONN, EOVERFLOW, EPERM, EPIPE};
use smoltcp::iface::{Context, SocketHandle, SocketSet, SocketStorage};
use smoltcp::socket::tcp::{Socket, SocketBuffer, State};
use smoltcp::time::Duration;
use smoltcp::wire::IpEndpoint;

pub const SESSIONS: usize = 4;
pub const BUFFER_BYTES: usize = 4096;
const EPHEMERAL: u16 = 49152;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
struct Entry {
    handle: SocketHandle,
    id: u32,
    owner: u32,
    opens: u16,
    port: Option<u16>,
    backlog: usize,
    queued_for: u32,
}

pub(crate) struct Sessions<'a> {
    pub sockets: SocketSet<'a>,
    entries: [Entry; SESSIONS],
    next: u32,
}

impl<'a> Sessions<'a> {
    pub fn new(
        storage: &'a mut [SocketStorage<'a>; SESSIONS],
        rx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        tx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
    ) -> Self {
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut buffers = rx.iter_mut().zip(tx.iter_mut());
        let entries = core::array::from_fn(|_| {
            let (rx, tx) = buffers.next().unwrap();
            let handle = sockets.add(Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..])));
            Entry { handle, id: 0, owner: 0, opens: 0, port: None, backlog: 0, queued_for: 0 }
        });
        Self { sockets, entries, next: 1 }
    }

    fn entry(&self, id: u32) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.id == id && entry.opens != 0 && entry.queued_for == 0).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.entry(id).is_ok()
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(|entry| entry.opens != 0 && entry.queued_for == 0).map(|entry| entry.id)
    }

    fn free_entry(&self) -> Option<usize> {
        self.entries.iter().position(|entry| {
            entry.opens == 0 && self.sockets.get::<Socket>(entry.handle).state() == State::Closed
        })
    }

    fn next_id(&mut self) -> Result<u32, u32> {
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        Ok(id)
    }

    pub fn allocate(&mut self, owner: u32) -> Result<u32, u32> {
        let index = self.free_entry().ok_or(EMFILE)?;
        let id = self.next_id()?;
        let entry = &mut self.entries[index];
        self.sockets.get_mut::<Socket>(entry.handle).set_timeout(None);
        *entry = Entry { id, owner, opens: 1, port: None, backlog: 0, queued_for: 0, ..*entry };
        Ok(id)
    }

    pub fn open(&mut self, id: u32, owner: u32) -> Result<(), u32> {
        let index = self.entry(id)?;
        let entry = &mut self.entries[index];
        if entry.owner != owner {
            return Err(EPERM);
        }
        entry.opens = entry.opens.checked_add(1).ok_or(EOVERFLOW)?;
        Ok(())
    }

    pub fn close(&mut self, id: u32) {
        if let Ok(index) = self.entry(id) {
            self.entries[index].opens -= 1;
            if self.entries[index].opens == 0 {
                if self.entries[index].backlog != 0 {
                    self.stop_listener(index);
                } else {
                    let socket = self.sockets.get_mut::<Socket>(self.entries[index].handle);
                    socket.set_timeout(Some(Duration::from_secs(30)));
                    socket.close();
                }
            }
        }
    }

    fn port_busy(&self, port: u16) -> bool {
        self.entries.iter().any(|entry| entry.port == Some(port)
            && ((entry.opens != 0 && entry.backlog != 0)
                || self.sockets.get::<Socket>(entry.handle).state() != State::Closed))
    }

    fn start(&self, id: u32) -> Result<usize, u32> {
        let index = self.entry(id)?;
        if self.entries[index].port.is_some() {
            return Err(EINVAL);
        }
        Ok(index)
    }

    pub fn listen(&mut self, id: u32, port: u16) -> Result<(), u32> {
        let index = self.start(id)?;
        if port == 0 {
            return Err(EINVAL);
        }
        if self.port_busy(port) {
            return Err(EADDRINUSE);
        }
        self.sockets.get_mut::<Socket>(self.entries[index].handle).listen(port).map_err(|_| EINVAL)?;
        self.entries[index].port = Some(port);
        Ok(())
    }

    pub fn listen_queue(&mut self, id: u32, port: u16, backlog: usize) -> Result<(), u32> {
        self.listen(id, port)?;
        let index = self.entry(id)?;
        let entry = &mut self.entries[index];
        entry.backlog = backlog.clamp(1, SESSIONS - 1);
        self.sockets.get_mut::<Socket>(entry.handle).set_timeout(Some(HANDSHAKE_TIMEOUT));
        Ok(())
    }

    fn pending_count(&self, listener: u32) -> usize {
        self.entries.iter().filter(|entry| entry.queued_for == listener).count()
    }

    pub fn listener_status(&self, id: u32) -> Option<&'static [u8]> {
        let index = self.entry(id).ok()?;
        (self.entries[index].backlog != 0).then(|| {
            if self.pending_count(id) == 0 { b"listen\n".as_slice() } else { b"listen-ready\n".as_slice() }
        })
    }

    pub fn accept(&mut self, listener: u32, owner: u32) -> Result<u32, u32> {
        let entry = self.entries[self.entry(listener)?];
        if entry.owner != owner {
            return Err(EPERM);
        }
        if entry.backlog == 0 {
            return Err(EINVAL);
        }
        let pending = self.entries.iter_mut().filter(|entry| entry.queued_for == listener)
            .min_by_key(|entry| entry.id).ok_or(EAGAIN)?;
        pending.queued_for = 0;
        Ok(pending.id)
    }

    pub fn maintain_listeners(&mut self) {
        for entry in &mut self.entries {
            if entry.queued_for != 0 && self.sockets.get::<Socket>(entry.handle).state() == State::Closed {
                entry.opens = 0;
                entry.queued_for = 0;
            }
        }
        for index in 0..self.entries.len() {
            let listener = self.entries[index];
            if listener.backlog == 0 || self.pending_count(listener.id) >= listener.backlog {
                continue;
            }
            let state = self.sockets.get::<Socket>(listener.handle).state();
            let Some(free) = self.free_entry() else { continue; };
            if matches!(state, State::Established | State::CloseWait) {
                let Ok(id) = self.next_id() else { continue; };
                // Move the handle, leaving the connection's TCP state and buffers in place.
                self.sockets.get_mut::<Socket>(listener.handle).set_timeout(None);
                self.entries[index].handle = self.entries[free].handle;
                self.entries[free] = Entry {
                    id, opens: 1, backlog: 0, queued_for: listener.id, ..listener
                };
                if self.pending_count(listener.id) >= listener.backlog || self.free_entry().is_none() {
                    continue;
                }
            } else if state != State::Closed {
                continue;
            }
            let handle = self.entries[index].handle;
            let socket = self.sockets.get_mut::<Socket>(handle);
            socket.set_timeout(Some(HANDSHAKE_TIMEOUT));
            socket.listen(listener.port.expect("listener port")).expect("closed listener socket");
        }
    }

    fn stop_listener(&mut self, index: usize) {
        let listener = self.entries[index];
        self.sockets.get_mut::<Socket>(listener.handle).abort();
        self.entries[index].backlog = 0;
        for entry in &mut self.entries {
            if entry.queued_for == listener.id {
                self.sockets.get_mut::<Socket>(entry.handle).abort();
                entry.opens = 0;
                entry.queued_for = 0;
            }
        }
    }

    pub fn connect(&mut self, id: u32, remote: IpEndpoint, context: &mut Context) -> Result<(), u32> {
        let index = self.start(id)?;
        let port = (EPHEMERAL..=EPHEMERAL + SESSIONS as u16)
            .find(|&port| !self.port_busy(port))
            .ok_or(EADDRINUSE)?;
        self.sockets.get_mut::<Socket>(self.entries[index].handle)
            .connect(context, remote, port).map_err(|_| EINVAL)?;
        self.entries[index].port = Some(port);
        Ok(())
    }

    pub fn state(&self, id: u32) -> Result<State, u32> {
        let index = self.entry(id)?;
        Ok(self.sockets.get::<Socket>(self.entries[index].handle).state())
    }

    pub fn hangup(&mut self, id: u32) -> Result<(), u32> {
        let index = self.entry(id)?;
        if self.entries[index].backlog != 0 {
            self.stop_listener(index);
            return Ok(());
        }
        let socket = self.connected(id)?;
        socket.close();
        Ok(())
    }

    fn connected(&mut self, id: u32) -> Result<&mut Socket<'a>, u32> {
        let index = self.entry(id)?;
        let entry = &self.entries[index];
        if entry.port.is_none() || entry.backlog != 0 {
            return Err(ENOTCONN);
        }
        Ok(self.sockets.get_mut::<Socket>(entry.handle))
    }

    fn pending(socket: &Socket<'_>) -> bool {
        matches!(socket.state(), State::Listen | State::SynSent | State::SynReceived)
    }

    pub fn read(&mut self, id: u32, output: &mut [u8]) -> Result<usize, u32> {
        let socket = self.connected(id)?;
        if output.is_empty() {
            Ok(0)
        } else if socket.can_recv() {
            socket.recv_slice(output).map_err(|_| ENOTCONN)
        } else if socket.may_recv() || Self::pending(socket) {
            Err(EAGAIN)
        } else {
            Ok(0)
        }
    }

    pub fn write(&mut self, id: u32, input: &[u8]) -> Result<usize, u32> {
        let socket = self.connected(id)?;
        if input.is_empty() {
            Ok(0)
        } else if socket.can_send() {
            socket.send_slice(input).map_err(|_| EPIPE)
        } else if socket.may_send() || Self::pending(socket) {
            Err(EAGAIN)
        } else {
            Err(EPIPE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_handles_keep_the_listener_and_last_close_allows_port_reuse() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx);
        let listener = sessions.allocate(7).unwrap();
        let other = sessions.allocate(8).unwrap();
        sessions.listen(listener, 8080).unwrap();
        assert_eq!(sessions.listen(other, 8080), Err(EADDRINUSE));
        assert_eq!(sessions.open(listener, 8), Err(EPERM));
        sessions.open(listener, 7).unwrap();
        sessions.close(listener);
        assert_eq!(sessions.state(listener), Ok(State::Listen));
        sessions.close(listener);
        assert_eq!(sessions.state(listener), Err(EBADF));
        sessions.listen(other, 8080).unwrap();
        assert_ne!(sessions.allocate(7).unwrap(), listener);
    }

    #[test]
    fn accept_claims_in_fifo_order_and_listener_close_discards_only_pending_entries() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx);
        let occupied = sessions.allocate(7).unwrap();
        let listener = sessions.allocate(7).unwrap();
        sessions.listen_queue(listener, 8080, 2).unwrap();
        assert_eq!(sessions.accept(listener, 7), Err(EAGAIN));
        let first = sessions.allocate(7).unwrap();
        sessions.close(occupied);
        let second = sessions.allocate(7).unwrap();
        // Queue in generation order across reversed storage indexes.
        for id in [first, second] {
            let index = sessions.entry(id).unwrap();
            sessions.entries[index].queued_for = listener;
            assert!(!sessions.exists(id));
        }
        assert_eq!(sessions.listener_status(listener), Some(b"listen-ready\n".as_slice()));
        assert_eq!(sessions.accept(listener, 8), Err(EPERM));
        assert_eq!(sessions.accept(listener, 7), Ok(first));
        sessions.close(listener);
        assert!(sessions.exists(first));
        assert!(!sessions.exists(second));
        assert_eq!(sessions.accept(listener, 7), Err(EBADF));
        assert!(sessions.allocate(7).is_ok());
    }

    #[test]
    fn clone_stops_at_capacity_without_replacing_live_sessions() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx);
        for id in 1..=SESSIONS as u32 {
            assert_eq!(sessions.allocate(7), Ok(id));
        }
        assert_eq!(sessions.allocate(7), Err(EMFILE));
        sessions.close(1);
        assert_eq!(sessions.allocate(7), Ok(SESSIONS as u32 + 1));
        assert_eq!(sessions.open(1, 7), Err(EBADF));
    }
}
