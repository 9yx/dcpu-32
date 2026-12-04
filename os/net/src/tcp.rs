//! Bounded TCP sessions independent of the file protocol.

use core::net::{Ipv4Addr, Ipv6Addr};

use dcpu32_user::{EADDRINUSE, EAFNOSUPPORT, EAGAIN, EALREADY, EBADF, ECONNREFUSED, EINPROGRESS, EINVAL, EISCONN,
    EMFILE, ENOTCONN, EOVERFLOW, EPERM, EPIPE, ETIMEDOUT};
use smoltcp::iface::{Context, SocketHandle, SocketSet, SocketStorage};
use smoltcp::socket::tcp::{Socket, SocketBuffer, State};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{IpAddress, IpEndpoint, IpListenEndpoint, IpVersion};
use crate::wildcard;

pub const SESSIONS: usize = 4;
pub const BUFFER_BYTES: usize = 4096;
const EPHEMERAL: u16 = 49152;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
enum Outbound {
    Idle,
    Waiting(Instant),
    Done(u32),
}

#[derive(Clone, Copy)]
struct Entry {
    handle: SocketHandle,
    id: u32,
    owner: u32,
    opens: u16,
    version: IpVersion,
    local: Option<IpListenEndpoint>,
    started: bool,
    receive_closed: bool,
    nodelay: bool,
    dual_listener: bool,
    backlog: usize,
    queued_for: u32,
    outbound: Outbound,
}

#[derive(Default)]
pub(crate) struct Readiness {
    pub read: bool,
    pub write: bool,
    pub hangup: bool,
    pub error: bool,
}

pub(crate) struct Sessions<'a> {
    pub sockets: SocketSet<'a>,
    entries: [Entry; SESSIONS],
    next: u32,
    listen_ipv4: Ipv4Addr,
    listen_ipv6: Ipv6Addr,
    additional_ipv6: Option<(Ipv6Addr, [SocketHandle; SESSIONS])>,
}

impl<'a> Sessions<'a> {
    pub fn new(
        storage: &'a mut [SocketStorage<'a>],
        rx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        tx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        listen_ipv4: Ipv4Addr,
        listen_ipv6: Ipv6Addr,
    ) -> Self {
        let mut sockets = SocketSet::new(storage);
        let mut buffers = rx.iter_mut().zip(tx.iter_mut());
        let entries = core::array::from_fn(|_| {
            let (rx, tx) = buffers.next().unwrap();
            let handle = sockets.add(Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..])));
            Entry { handle, id: 0, owner: 0, opens: 0, version: IpVersion::Ipv4, local: None, started: false, receive_closed: false, nodelay: false, dual_listener: false, backlog: 0, queued_for: 0, outbound: Outbound::Idle }
        });
        Self { sockets, entries, next: 1, listen_ipv4, listen_ipv6, additional_ipv6: None }
    }

    pub fn add_ipv6_binding(
        &mut self,
        address: Ipv6Addr,
        rx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        tx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
    ) {
        assert!(self.additional_ipv6.is_none() && address != self.listen_ipv6);
        let mut buffers = rx.iter_mut().zip(tx.iter_mut());
        let handles = core::array::from_fn(|_| {
            let (rx, tx) = buffers.next().unwrap();
            self.sockets.add(Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..])))
        });
        self.additional_ipv6 = Some((address, handles));
    }

    fn additional_listener(&self, index: usize) -> Option<(SocketHandle, IpListenEndpoint)> {
        if !self.entries[index].dual_listener {
            return None;
        }
        self.additional_ipv6.as_ref().map(|(address, handles)| {
            let port = self.entries[index].local.expect("listener binding").port;
            (handles[index], IpListenEndpoint { addr: Some((*address).into()), port })
        })
    }

    fn stop_additional_listener(&mut self, index: usize) {
        if let Some((handle, _)) = self.additional_listener(index) {
            self.sockets.get_mut::<Socket>(handle).abort();
            self.entries[index].dual_listener = false;
        }
    }

    fn listen_binding(&self, version: IpVersion, mut local: IpListenEndpoint) -> IpListenEndpoint {
        // The stack's wildcard matches both families. Bind each socket to a concrete address.
        local.addr.get_or_insert(match version {
            IpVersion::Ipv4 => self.listen_ipv4.into(),
            IpVersion::Ipv6 => self.listen_ipv6.into(),
        });
        local
    }

    fn entry(&self, id: u32) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.id == id && entry.opens != 0 && entry.queued_for == 0).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.entry(id).is_ok()
    }

    pub fn version(&self, id: u32) -> Result<IpVersion, u32> {
        Ok(self.entries[self.entry(id)?].version)
    }

    pub fn ids(&self, version: IpVersion) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(move |entry| entry.opens != 0 && entry.queued_for == 0
            && entry.version == version).map(|entry| entry.id)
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

    pub fn allocate(&mut self, version: IpVersion, owner: u32) -> Result<u32, u32> {
        let index = self.free_entry().ok_or(EMFILE)?;
        let id = self.next_id()?;
        let entry = &mut self.entries[index];
        let socket = self.sockets.get_mut::<Socket>(entry.handle);
        socket.set_timeout(None);
        socket.set_nagle_enabled(true);
        *entry = Entry { id, owner, opens: 1, version, local: None, started: false, receive_closed: false, nodelay: false, dual_listener: false, backlog: 0, queued_for: 0, outbound: Outbound::Idle, ..*entry };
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
                    self.stop_additional_listener(index);
                    let socket = self.sockets.get_mut::<Socket>(self.entries[index].handle);
                    socket.set_timeout(Some(Duration::from_secs(30)));
                    socket.close();
                }
            }
        }
    }

    fn binding_busy(&self, version: IpVersion, address: Option<IpAddress>, port: u16) -> bool {
        self.entries.iter().any(|entry| {
            entry.version == version && entry.local.is_some_and(|local| local.port == port
                && (local.addr.is_none() || address.is_none() || local.addr == address))
                && (entry.opens != 0 || self.sockets.get::<Socket>(entry.handle).state() != State::Closed)
        })
    }

    fn start(&self, id: u32) -> Result<usize, u32> {
        let index = self.entry(id)?;
        if self.entries[index].started {
            return Err(EINVAL);
        }
        Ok(index)
    }

    fn ephemeral_port(&self, version: IpVersion, address: Option<IpAddress>) -> Result<u16, u32> {
        (EPHEMERAL..EPHEMERAL + SESSIONS as u16)
            .find(|&port| !self.binding_busy(version, address, port)).ok_or(EADDRINUSE)
    }

    pub fn bind(&mut self, id: u32, address: Option<IpAddress>, port: u16) -> Result<(), u32> {
        let index = self.start(id)?;
        let version = self.entries[index].version;
        if address.is_some_and(|address| address.version() != version) {
            return Err(EAFNOSUPPORT);
        }
        if self.entries[index].local.is_some() {
            return Err(EINVAL);
        }
        let port = if port == 0 {
            self.ephemeral_port(version, address)?
        } else if self.binding_busy(version, address, port) {
            return Err(EADDRINUSE);
        } else {
            port
        };
        self.entries[index].local = Some(IpListenEndpoint { addr: address, port });
        Ok(())
    }

    pub fn listen(&mut self, id: u32, port: u16) -> Result<(), u32> {
        let index = self.start(id)?;
        let version = self.entries[index].version;
        if port == 0 {
            return Err(EINVAL);
        }
        let local = match self.entries[index].local {
            Some(local) if local.port == port => local,
            Some(_) => return Err(EINVAL),
            None if self.binding_busy(version, None, port) => return Err(EADDRINUSE),
            None => IpListenEndpoint::from(port),
        };
        let binding = self.listen_binding(version, local);
        let entry = &mut self.entries[index];
        self.sockets.get_mut::<Socket>(entry.handle).listen(binding).map_err(|_| EINVAL)?;
        entry.local = Some(local);
        entry.started = true;
        entry.dual_listener = version == IpVersion::Ipv6 && local.addr.is_none() && self.additional_ipv6.is_some();
        let nodelay = entry.nodelay;
        if let Some((handle, binding)) = self.additional_listener(index) {
            self.arm_listener(handle, binding, nodelay, None);
        }
        Ok(())
    }

    pub fn listen_queue(&mut self, id: u32, port: u16, backlog: usize) -> Result<(), u32> {
        let index = self.entry(id)?;
        if self.entries[index].backlog == 0 {
            self.listen(id, port)?;
        } else if self.entries[index].local.is_none_or(|local| local.port != port) {
            return Err(EINVAL);
        }
        let entry = &mut self.entries[index];
        entry.backlog = backlog.clamp(1, SESSIONS - 1);
        self.sockets.get_mut::<Socket>(entry.handle).set_timeout(Some(HANDSHAKE_TIMEOUT));
        if let Some((handle, _)) = self.additional_listener(index) {
            self.sockets.get_mut::<Socket>(handle).set_timeout(Some(HANDSHAKE_TIMEOUT));
        }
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

    pub fn maintain(&mut self, now: Instant) {
        for entry in &mut self.entries {
            let socket = self.sockets.get_mut::<Socket>(entry.handle);
            let state = socket.state();
            if entry.receive_closed {
                Self::discard_received(socket);
            }
            if let Outbound::Waiting(deadline) = entry.outbound {
                if matches!(state, State::Established | State::CloseWait) {
                    entry.outbound = Outbound::Done(0);
                } else if state == State::Closed {
                    entry.outbound = Outbound::Done(ECONNREFUSED);
                } else if now >= deadline {
                    socket.abort();
                    entry.outbound = Outbound::Done(ETIMEDOUT);
                }
            }
            if entry.queued_for != 0 && state == State::Closed {
                entry.opens = 0;
                entry.queued_for = 0;
            }
        }
        for index in 0..self.entries.len() {
            let listener = self.entries[index];
            let additional = self.additional_listener(index);
            if listener.backlog == 0 {
                if let Some((handle, _)) = additional {
                    // Direct 9P announce uses the first connected socket as its data stream.
                    if self.accepted(listener.handle) {
                        self.stop_additional_listener(index);
                    } else if self.accepted(handle) {
                        self.swap_listener_handle(index, true, listener.handle);
                        self.entries[index].handle = handle;
                        self.stop_additional_listener(index);
                    }
                }
                continue;
            }
            let binding = self.listen_binding(listener.version, listener.local.expect("listener binding"));
            self.maintain_listener(index, listener.handle, binding, false);
            if let Some((handle, binding)) = additional {
                self.maintain_listener(index, handle, binding, true);
            }
        }
    }

    fn accepted(&self, handle: SocketHandle) -> bool {
        matches!(self.sockets.get::<Socket>(handle).state(), State::Established | State::CloseWait)
    }

    fn swap_listener_handle(&mut self, index: usize, additional: bool, replacement: SocketHandle) {
        if additional {
            self.additional_ipv6.as_mut().expect("additional IPv6 sockets").1[index] = replacement;
        } else {
            self.entries[index].handle = replacement;
        }
    }

    fn arm_listener(&mut self, handle: SocketHandle, binding: IpListenEndpoint, nodelay: bool, timeout: Option<Duration>) {
        let socket = self.sockets.get_mut::<Socket>(handle);
        socket.set_timeout(timeout);
        socket.set_nagle_enabled(!nodelay);
        socket.listen(binding).expect("closed listener socket");
    }

    fn maintain_listener(&mut self, index: usize, mut handle: SocketHandle, binding: IpListenEndpoint, additional: bool) {
        let listener = self.entries[index];
        if self.pending_count(listener.id) >= listener.backlog {
            return;
        }
        let Some(free) = self.free_entry() else { return; };
        if self.accepted(handle) {
            let Ok(id) = self.next_id() else { return; };
            // Transfer the connection with its TCP state and buffers.
            let socket = self.sockets.get_mut::<Socket>(handle);
            socket.set_timeout(None);
            let local = socket.local_endpoint().map(Into::into);
            let replacement = self.entries[free].handle;
            self.swap_listener_handle(index, additional, replacement);
            self.entries[free] = Entry {
                handle, id, opens: 1, local, dual_listener: false, backlog: 0, queued_for: listener.id, ..listener
            };
            handle = replacement;
            if self.pending_count(listener.id) >= listener.backlog || self.free_entry().is_none() {
                return;
            }
        }
        if self.sockets.get::<Socket>(handle).state() == State::Closed {
            self.arm_listener(handle, binding, listener.nodelay, Some(HANDSHAKE_TIMEOUT));
        }
    }

    fn stop_listener(&mut self, index: usize) {
        self.stop_additional_listener(index);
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

    pub fn connect(&mut self, id: u32, remote: IpEndpoint, context: &mut Context, now: Instant) -> Result<(), u32> {
        let index = self.entry(id)?;
        let version = self.entries[index].version;
        if remote.addr.version() != version {
            return Err(EAFNOSUPPORT);
        }
        match self.entries[index].outbound {
            Outbound::Waiting(_) => return Err(EALREADY),
            Outbound::Done(0) => return Err(EISCONN),
            Outbound::Done(errno) => return Err(errno),
            Outbound::Idle => (),
        }
        let socket = self.sockets.get::<Socket>(self.entries[index].handle);
        if matches!(socket.state(), State::Established | State::CloseWait) {
            return Err(EISCONN);
        }
        self.start(id)?;
        let local = match self.entries[index].local {
            Some(local) => local,
            None => IpListenEndpoint::from(self.ephemeral_port(version, None)?),
        };
        let entry = &mut self.entries[index];
        let socket = self.sockets.get_mut::<Socket>(entry.handle);
        socket.connect(context, remote, local).map_err(|_| EINVAL)?;
        entry.local = Some(socket.local_endpoint().map_or(local, Into::into));
        entry.started = true;
        entry.outbound = Outbound::Waiting(now + HANDSHAKE_TIMEOUT);
        Ok(())
    }

    pub fn connect_status(&self, id: u32) -> Result<u32, u32> {
        let entry = self.entries[self.entry(id)?];
        Ok(match entry.outbound {
            Outbound::Idle => ENOTCONN,
            Outbound::Waiting(_) => EINPROGRESS,
            Outbound::Done(errno) => errno,
        })
    }

    pub fn readiness(&self, id: u32) -> Result<Readiness, u32> {
        let entry = self.entries[self.entry(id)?];
        if entry.backlog != 0 {
            return Ok(Readiness { read: self.pending_count(id) != 0, ..Readiness::default() });
        }
        let socket = self.sockets.get::<Socket>(entry.handle);
        if !entry.started || Self::pending(socket) {
            return Ok(Readiness::default());
        }
        if matches!(entry.outbound, Outbound::Done(errno) if errno != 0) {
            return Ok(Readiness { read: true, hangup: true, error: true, ..Readiness::default() });
        }
        let hangup = matches!(socket.state(), State::Closed | State::TimeWait)
            || (entry.receive_closed && !socket.may_send());
        Ok(Readiness {
            read: entry.receive_closed || socket.can_recv() || !socket.may_recv(),
            write: !hangup && (socket.can_send() || !socket.may_send()),
            hangup,
            error: false,
        })
    }

    pub fn endpoint(&self, id: u32, peer: bool) -> Result<IpEndpoint, u32> {
        let entry = &self.entries[self.entry(id)?];
        let socket = self.sockets.get::<Socket>(entry.handle);
        if peer {
            if entry.backlog != 0
                || matches!(socket.state(), State::Closed | State::Listen | State::SynSent | State::SynReceived)
            {
                return Err(ENOTCONN);
            }
            return socket.remote_endpoint().ok_or(ENOTCONN);
        }
        if entry.started && entry.backlog == 0 {
            if let Some(local) = socket.local_endpoint() {
                return Ok(local);
            }
        }
        let local = entry.local.unwrap_or_default();
        let address = local.addr.unwrap_or_else(|| wildcard(entry.version));
        Ok(IpEndpoint::new(address, local.port))
    }

    pub fn state(&self, id: u32) -> Result<State, u32> {
        let index = self.entry(id)?;
        Ok(self.sockets.get::<Socket>(self.entries[index].handle).state())
    }

    pub fn nodelay(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let index = self.entry(id)?;
        if let Some(value) = value {
            self.entries[index].nodelay = value;
            self.sockets.get_mut::<Socket>(self.entries[index].handle).set_nagle_enabled(!value);
            if let Some((handle, _)) = self.additional_listener(index) {
                self.sockets.get_mut::<Socket>(handle).set_nagle_enabled(!value);
            }
        }
        Ok(self.entries[index].nodelay)
    }

    pub fn shutdown(&mut self, id: u32, receive: bool, send: bool) -> Result<(), u32> {
        let index = self.entry(id)?;
        let entry = &mut self.entries[index];
        let socket = self.sockets.get_mut::<Socket>(entry.handle);
        if !entry.started || entry.backlog != 0 || Self::pending(socket) || socket.state() == State::Closed {
            return Err(ENOTCONN);
        }
        if receive {
            entry.receive_closed = true;
            Self::discard_received(socket);
        }
        if send {
            socket.close();
        }
        Ok(())
    }

    fn discard_received(socket: &mut Socket<'_>) {
        // Dequeue using the TCP API so the receive window can reopen for the peer.
        while socket.can_recv() {
            if socket.recv(|bytes| (bytes.len(), bytes.len())).unwrap_or(0) == 0 {
                break;
            }
        }
    }

    pub fn hangup(&mut self, id: u32) -> Result<(), u32> {
        let index = self.entry(id)?;
        if self.entries[index].backlog != 0 {
            self.stop_listener(index);
            return Ok(());
        }
        self.stop_additional_listener(index);
        let socket = self.connected(id)?;
        socket.close();
        Ok(())
    }

    fn connected(&mut self, id: u32) -> Result<&mut Socket<'a>, u32> {
        let index = self.entry(id)?;
        let entry = &self.entries[index];
        if !entry.started || entry.backlog != 0 {
            return Err(ENOTCONN);
        }
        if let Outbound::Done(errno) = entry.outbound {
            if errno != 0 {
                return Err(errno);
            }
        }
        Ok(self.sockets.get_mut::<Socket>(entry.handle))
    }

    fn pending(socket: &Socket<'_>) -> bool {
        matches!(socket.state(), State::Listen | State::SynSent | State::SynReceived)
    }

    pub fn read(&mut self, id: u32, output: &mut [u8]) -> Result<usize, u32> {
        if self.entries[self.entry(id)?].receive_closed {
            return Ok(0);
        }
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
    fn binding_reserves_a_port_before_connect_or_listen_and_releases_it_on_close() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED);
        let first = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        let other = sessions.allocate(IpVersion::Ipv4, 8).unwrap();
        assert_eq!(sessions.endpoint(first, false).unwrap().port, 0);
        sessions.bind(first, None, 8080).unwrap();
        assert_eq!(sessions.bind(other, None, 8080), Err(EADDRINUSE));
        assert_eq!(sessions.listen(first, 8081), Err(EINVAL));
        assert_eq!(sessions.read(first, &mut [0; 1]), Err(ENOTCONN));
        assert_eq!(sessions.endpoint(first, true), Err(ENOTCONN));
        assert_eq!(sessions.endpoint(first, false), Ok(IpEndpoint::new(Ipv4Addr::UNSPECIFIED.into(), 8080)));
        sessions.close(first);
        sessions.bind(other, Some(IpAddress::v4(10, 77, 0, 2)), 8080).unwrap();
        sessions.listen_queue(other, 8080, 1).unwrap();
        assert_eq!(sessions.endpoint(other, false), Ok(IpEndpoint::new(IpAddress::v4(10, 77, 0, 2), 8080)));
        let distinct = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        assert_eq!(sessions.bind(distinct, None, 8080), Err(EADDRINUSE));
        assert_eq!(sessions.bind(distinct, Some(IpAddress::v4(10, 77, 0, 3)), 8080), Ok(()));
    }

    #[test]
    fn open_handles_keep_the_listener_and_last_close_allows_port_reuse() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED);
        let listener = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        let other = sessions.allocate(IpVersion::Ipv4, 8).unwrap();
        sessions.listen(listener, 8080).unwrap();
        assert_eq!(sessions.listen(other, 8080), Err(EADDRINUSE));
        assert_eq!(sessions.open(listener, 8), Err(EPERM));
        sessions.open(listener, 7).unwrap();
        sessions.close(listener);
        assert_eq!(sessions.state(listener), Ok(State::Listen));
        sessions.close(listener);
        assert_eq!(sessions.state(listener), Err(EBADF));
        sessions.listen(other, 8080).unwrap();
        assert_ne!(sessions.allocate(IpVersion::Ipv4, 7).unwrap(), listener);
    }

    #[test]
    fn accept_claims_in_fifo_order_and_listener_close_discards_only_pending_entries() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED);
        let occupied = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        let listener = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        sessions.listen_queue(listener, 8080, 2).unwrap();
        assert_eq!(sessions.accept(listener, 7), Err(EAGAIN));
        let first = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        sessions.close(occupied);
        let second = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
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
        assert!(sessions.allocate(IpVersion::Ipv4, 7).is_ok());
    }

    #[test]
    fn clone_stops_at_capacity_without_replacing_live_sessions() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED);
        for id in 1..=SESSIONS as u32 {
            assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Ok(id));
        }
        assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Err(EMFILE));
        sessions.close(1);
        assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Ok(SESSIONS as u32 + 1));
        assert_eq!(sessions.open(1, 7), Err(EBADF));
    }
}
