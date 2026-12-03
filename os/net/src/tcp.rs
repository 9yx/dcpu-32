//! Bounded TCP sessions independent of the file protocol.

use dcpu32_user::{EADDRINUSE, EAGAIN, EBADF, EINVAL, EMFILE, ENOTCONN, EOVERFLOW, EPERM, EPIPE};
use smoltcp::iface::{Context, SocketHandle, SocketSet, SocketStorage};
use smoltcp::socket::tcp::{Socket, SocketBuffer, State};
use smoltcp::time::Duration;
use smoltcp::wire::IpEndpoint;

pub const SESSIONS: usize = 4;
pub const BUFFER_BYTES: usize = 4096;
const EPHEMERAL: u16 = 49152;

#[derive(Clone, Copy)]
struct Entry {
    handle: SocketHandle,
    id: u32,
    owner: u32,
    opens: u16,
    port: Option<u16>,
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
            Entry { handle, id: 0, owner: 0, opens: 0, port: None }
        });
        Self { sockets, entries, next: 1 }
    }

    fn entry(&self, id: u32) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.id == id && entry.opens != 0).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.entry(id).is_ok()
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(|entry| entry.opens != 0).map(|entry| entry.id)
    }

    pub fn allocate(&mut self, owner: u32) -> Result<u32, u32> {
        let entry = self.entries.iter_mut().find(|entry| {
            entry.opens == 0 && self.sockets.get::<Socket>(entry.handle).state() == State::Closed
        }).ok_or(EMFILE)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        self.sockets.get_mut::<Socket>(entry.handle).set_timeout(None);
        *entry = Entry { id, owner, opens: 1, port: None, ..*entry };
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
            let entry = &mut self.entries[index];
            entry.opens -= 1;
            if entry.opens == 0 {
                let socket = self.sockets.get_mut::<Socket>(entry.handle);
                socket.set_timeout(Some(Duration::from_secs(30)));
                socket.close();
            }
        }
    }

    fn port_busy(&self, port: u16) -> bool {
        self.entries.iter().any(|entry| entry.port == Some(port)
            && self.sockets.get::<Socket>(entry.handle).state() != State::Closed)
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
        let socket = self.connected(id)?;
        socket.close();
        Ok(())
    }

    fn connected(&mut self, id: u32) -> Result<&mut Socket<'a>, u32> {
        let index = self.entry(id)?;
        let entry = &self.entries[index];
        if entry.port.is_none() {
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
