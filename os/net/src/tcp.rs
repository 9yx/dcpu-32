//! Bounded TCP sessions independent of the file protocol.

use core::net::{Ipv4Addr, Ipv6Addr};

use dcpu32_user::{EADDRINUSE, EADDRNOTAVAIL, EAFNOSUPPORT, EAGAIN, EALREADY, EBADF, ECONNREFUSED, ECONNRESET, EINPROGRESS, EINVAL, EISCONN,
    EMFILE, ENOTCONN, EOVERFLOW, EPERM, EPIPE, ETIMEDOUT};
use smoltcp::iface::{Context, SocketHandle, SocketSet, SocketStorage};
use smoltcp::socket::tcp::{Socket, SocketBuffer, State};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{IpAddress, IpEndpoint, IpListenEndpoint, IpVersion};
use crate::{address_family::{Family, wildcard}, ephemeral::find_port, Readiness};

pub const SESSIONS: usize = 4;
pub const BUFFER_BYTES: usize = 4096;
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
    family: Family,
    local: Option<IpListenEndpoint>,
    started: bool,
    receive_closed: bool,
    nodelay: bool,
    reuseaddr: bool,
    announcing: bool,
    extra_listener: bool,
    backlog: usize,
    queued_for: u32,
    outbound: Outbound,
    pending_error: u32,
}

pub(crate) struct Sessions<'a> {
    pub sockets: SocketSet<'a>,
    pub(crate) port_entropy: fn() -> Result<u16, u32>,
    entries: [Entry; SESSIONS],
    next: u32,
    listen_ipv4: Ipv4Addr,
    listen_ipv6: Ipv6Addr,
    additional_bindings: [Option<(IpAddress, [SocketHandle; SESSIONS])>; 2],
}

impl<'a> Sessions<'a> {
    pub fn new(
        storage: &'a mut [SocketStorage<'a>],
        rx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        tx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        listen_ipv4: Ipv4Addr,
        listen_ipv6: Ipv6Addr,
        port_entropy: fn() -> Result<u16, u32>,
    ) -> Self {
        let mut sockets = SocketSet::new(storage);
        let mut buffers = rx.iter_mut().zip(tx.iter_mut());
        let entries = core::array::from_fn(|_| {
            let (rx, tx) = buffers.next().unwrap();
            let handle = sockets.add(Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..])));
            Entry { handle, id: 0, owner: 0, opens: 0, family: Family::new(IpVersion::Ipv4), local: None, started: false, receive_closed: false, nodelay: false, reuseaddr: false, announcing: false, extra_listener: false, backlog: 0, queued_for: 0, outbound: Outbound::Idle, pending_error: 0 }
        });
        Self { sockets, port_entropy, entries, next: 1, listen_ipv4, listen_ipv6, additional_bindings: [None; 2] }
    }

    pub fn add_listen_binding(
        &mut self,
        address: IpAddress,
        rx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        tx: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
    ) {
        assert!(address != IpAddress::Ipv6(self.listen_ipv6) && !address.is_unspecified());
        assert!(self.additional_bindings.iter().flatten().all(|(ip, _)| *ip != address));
        let binding = self.additional_bindings.iter_mut().find(|binding| binding.is_none())
            .expect("additional TCP binding capacity");
        let mut buffers = rx.iter_mut().zip(tx.iter_mut());
        let handles = core::array::from_fn(|_| {
            let (rx, tx) = buffers.next().unwrap();
            self.sockets.add(Socket::new(SocketBuffer::new(&mut rx[..]), SocketBuffer::new(&mut tx[..])))
        });
        *binding = Some((address, handles));
    }

    pub(crate) fn has_listeners(&self) -> bool {
        self.entries.iter().any(|entry| entry.announcing || entry.backlog != 0)
    }

    pub(crate) fn set_listen_addresses(&mut self, addresses: &[smoltcp::wire::IpCidr]) {
        self.listen_ipv4 = addresses.iter().find_map(|cidr| match cidr.address() {
            IpAddress::Ipv4(ip) => Some(ip), _ => None,
        }).unwrap_or(Ipv4Addr::UNSPECIFIED);
        self.listen_ipv6 = addresses.iter().find_map(|cidr| match cidr.address() {
            IpAddress::Ipv6(ip) => Some(ip), _ => None,
        }).unwrap_or(Ipv6Addr::UNSPECIFIED);
        let mut others = addresses.iter().map(|cidr| cidr.address()).filter(|ip| *ip != self.listen_ipv6.into());
        for (ip, _) in self.additional_bindings.iter_mut().flatten() {
            *ip = others.next().unwrap_or(Ipv6Addr::UNSPECIFIED.into());
        }
    }

    fn additional_listeners(&self, index: usize) -> [Option<(SocketHandle, IpListenEndpoint)>; 2] {
        let entry = self.entries[index];
        if !entry.extra_listener {
            return [None; 2];
        }
        let port = entry.local.expect("listener binding").port;
        core::array::from_fn(|slot| {
            let (address, handles) = self.additional_bindings[slot].as_ref()?;
            (!address.is_unspecified() && entry.family.binds(None, address.version()))
                .then_some((handles[index], IpListenEndpoint { addr: Some(*address), port }))
        })
    }

    fn stop_additional_listener(&mut self, index: usize) {
        for (handle, _) in self.additional_listeners(index).into_iter().flatten() {
            self.sockets.get_mut::<Socket>(handle).abort();
        }
        self.entries[index].extra_listener = false;
    }

    fn listen_binding(&self, family: Family, mut local: IpListenEndpoint) -> IpListenEndpoint {
        // Match only configured unicast addresses, even on a dual-stack port.
        let version = local.addr.map_or(family.version, |address| address.version());
        local.addr = Some(local.addr.filter(|address| !address.is_unspecified()).unwrap_or_else(|| {
            match version {
                IpVersion::Ipv4 => self.listen_ipv4.into(),
                IpVersion::Ipv6 => self.listen_ipv6.into(),
            }
        }));
        local
    }

    fn entry(&self, id: u32) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.id == id && entry.opens != 0 && entry.queued_for == 0).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.entry(id).is_ok()
    }

    pub fn version(&self, id: u32) -> Result<IpVersion, u32> {
        Ok(self.entries[self.entry(id)?].family.version)
    }

    pub fn native_address(&self, id: u32, address: IpAddress) -> Result<IpAddress, u32> {
        self.entries[self.entry(id)?].family.native_address(address)
    }

    pub fn v6only(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let index = self.entry(id)?;
        let entry = &mut self.entries[index];
        entry.family.v6only(value, entry.local.is_some() || entry.started)
    }

    pub fn ids(&self, version: IpVersion) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(move |entry| entry.opens != 0 && entry.queued_for == 0
            && entry.family.version == version).map(|entry| entry.id)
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
        *entry = Entry { id, owner, opens: 1, family: Family::new(version), local: None, started: false, receive_closed: false, nodelay: false, reuseaddr: false, announcing: false, extra_listener: false, backlog: 0, queued_for: 0, outbound: Outbound::Idle, pending_error: 0, ..*entry };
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
                    self.entries[index].announcing = false;
                    self.stop_additional_listener(index);
                    let socket = self.sockets.get_mut::<Socket>(self.entries[index].handle);
                    socket.set_timeout(Some(Duration::from_secs(30)));
                    socket.close();
                }
            }
        }
    }

    fn binding_busy(&self, id: u32, family: Family, local: IpListenEndpoint, reuseaddr: bool) -> bool {
        self.entries.iter().any(|entry| {
            if entry.id == id || !entry.local.is_some_and(|bound| {
                bound.port == local.port && family.overlaps(local.addr, entry.family, bound.addr)
            }) {
                return false;
            }
            let state = self.sockets.get::<Socket>(entry.handle).state();
            if entry.opens == 0 && state == State::Closed {
                return false;
            }
            entry.backlog != 0 || entry.announcing || !reuseaddr || !entry.reuseaddr
        })
    }

    fn tuple_busy(&self, current: SocketHandle, local: IpEndpoint, remote: IpEndpoint) -> bool {
        self.sockets.iter().any(|(handle, socket)| {
            handle != current && matches!(socket, smoltcp::socket::Socket::Tcp(socket)
                if socket.state() != State::Closed && socket.local_endpoint() == Some(local)
                    && socket.remote_endpoint() == Some(remote))
        })
    }

    fn start(&self, id: u32) -> Result<usize, u32> {
        let index = self.entry(id)?;
        if self.entries[index].started {
            return Err(EINVAL);
        }
        Ok(index)
    }

    fn ephemeral_port(&self, family: Family, address: Option<IpAddress>) -> Result<u16, u32> {
        find_port((self.port_entropy)()?, |port|
            self.binding_busy(0, family, IpListenEndpoint { addr: address, port }, false))
    }

    pub fn bind(&mut self, id: u32, address: Option<IpAddress>, port: u16) -> Result<(), u32> {
        let index = self.start(id)?;
        let family = self.entries[index].family;
        if address.is_some_and(|address| !family.binds(None, address.version())) {
            return Err(EAFNOSUPPORT);
        }
        if self.entries[index].local.is_some() {
            return Err(EINVAL);
        }
        let port = if port == 0 {
            self.ephemeral_port(family, address)?
        } else if self.binding_busy(id, family, IpListenEndpoint { addr: address, port }, self.entries[index].reuseaddr) {
            return Err(EADDRINUSE);
        } else {
            port
        };
        self.entries[index].local = Some(IpListenEndpoint { addr: address, port });
        Ok(())
    }

    pub fn listen(&mut self, id: u32, port: u16) -> Result<(), u32> {
        let index = self.start(id)?;
        let family = self.entries[index].family;
        if port == 0 {
            return Err(EINVAL);
        }
        let local = match self.entries[index].local {
            Some(local) if local.port == port => local,
            Some(_) => return Err(EINVAL),
            None => IpListenEndpoint::from(port),
        };
        if self.binding_busy(id, family, local, self.entries[index].reuseaddr) {
            return Err(EADDRINUSE);
        }
        if family.dual_stack() && local.addr.is_none() && !self.listen_ipv4.is_unspecified()
            && !self.additional_bindings.iter().flatten().any(|(address, _)| *address == self.listen_ipv4.into())
        {
            return Err(dcpu32_user::EOPNOTSUPP);
        }
        let binding = self.listen_binding(family, local);
        let entry = &mut self.entries[index];
        self.sockets.get_mut::<Socket>(entry.handle).listen(binding).map_err(|_| EINVAL)?;
        entry.local = Some(local);
        entry.started = true;
        entry.announcing = true;
        entry.extra_listener = family.version == IpVersion::Ipv6 && local.addr.is_none();
        let nodelay = entry.nodelay;
        for (handle, binding) in self.additional_listeners(index).into_iter().flatten() {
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
        entry.announcing = false;
        entry.backlog = backlog.clamp(1, SESSIONS - 1);
        self.sockets.get_mut::<Socket>(entry.handle).set_timeout(Some(HANDSHAKE_TIMEOUT));
        for (handle, _) in self.additional_listeners(index).into_iter().flatten() {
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

    /// Observe only validated ingress transitions. In these four states an incoming
    /// segment can close a socket immediately only if the TCP stack accepts a reset.
    pub fn observe_ingress(&mut self, previous: u8) -> u8 {
        let mut active = 0;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if entry.opens == 0 || !entry.started || entry.backlog != 0 {
                continue;
            }
            let bit = 1 << index;
            let state = self.sockets.get::<Socket>(entry.handle).state();
            if matches!(state, State::Established | State::CloseWait | State::FinWait1 | State::FinWait2) {
                active |= bit;
                if matches!(entry.outbound, Outbound::Waiting(_)) {
                    entry.outbound = Outbound::Done(0);
                }
            } else if state == State::Closed && previous & bit != 0 {
                entry.pending_error = ECONNRESET;
            }
        }
        active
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
                    entry.pending_error = ECONNREFUSED;
                } else if now >= deadline {
                    socket.abort();
                    entry.outbound = Outbound::Done(ETIMEDOUT);
                    entry.pending_error = ETIMEDOUT;
                }
            }
            if entry.queued_for != 0 && state == State::Closed {
                entry.opens = 0;
                entry.queued_for = 0;
            }
        }
        for index in 0..self.entries.len() {
            let listener = self.entries[index];
            if !listener.announcing && listener.backlog == 0 {
                continue;
            }
            let binding = self.listen_binding(listener.family, listener.local.expect("listener binding"));
            let additional = self.additional_listeners(index);
            if listener.announcing {
                self.maintain_announcement(index, binding, additional);
                continue;
            }
            self.maintain_listener(index, listener.handle, binding, None);
            for (slot, (handle, binding)) in additional.into_iter().enumerate()
                .filter_map(|(slot, binding)| binding.map(|binding| (slot, binding)))
            {
                self.maintain_listener(index, handle, binding, Some(slot));
            }
        }
    }

    fn maintain_announcement(
        &mut self, index: usize, binding: IpListenEndpoint, additional: [Option<(SocketHandle, IpListenEndpoint)>; 2],
    ) {
        let listener = self.entries[index];
        self.reject_duplicate(listener.handle, binding, listener.nodelay, None);
        if !self.accepted(listener.handle) {
            for (slot, (handle, binding)) in additional.into_iter().enumerate()
                .filter_map(|(slot, binding)| binding.map(|binding| (slot, binding)))
            {
                self.reject_duplicate(handle, binding, listener.nodelay, None);
                if self.accepted(handle) {
                    self.swap_listener_handle(index, Some(slot), listener.handle);
                    self.entries[index].handle = handle;
                    break;
                }
            }
        }
        if self.accepted(self.entries[index].handle) {
            self.entries[index].announcing = false;
            self.stop_additional_listener(index);
        }
    }

    fn accepted(&self, handle: SocketHandle) -> bool {
        matches!(self.sockets.get::<Socket>(handle).state(), State::Established | State::CloseWait)
    }

    fn swap_listener_handle(&mut self, index: usize, additional: Option<usize>, replacement: SocketHandle) {
        if let Some(slot) = additional {
            self.additional_bindings[slot].as_mut().expect("additional TCP sockets").1[index] = replacement;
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

    fn reject_duplicate(&mut self, handle: SocketHandle, binding: IpListenEndpoint, nodelay: bool, timeout: Option<Duration>) {
        let socket = self.sockets.get::<Socket>(handle);
        if let (Some(local), Some(remote)) = (socket.local_endpoint(), socket.remote_endpoint()) {
            if self.tuple_busy(handle, local, remote) {
                self.sockets.get_mut::<Socket>(handle).abort();
                self.arm_listener(handle, binding, nodelay, timeout);
            }
        }
    }

    fn maintain_listener(&mut self, index: usize, mut handle: SocketHandle, binding: IpListenEndpoint, additional: Option<usize>) {
        let listener = self.entries[index];
        self.reject_duplicate(handle, binding, listener.nodelay, Some(HANDSHAKE_TIMEOUT));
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
                handle, id, opens: 1, local, extra_listener: false, backlog: 0, queued_for: listener.id, ..listener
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

    pub fn connect(
        &mut self, id: u32, remote: IpEndpoint, source: Option<IpAddress>, context: &mut Context, now: Instant,
    ) -> Result<(), u32> {
        let index = self.entry(id)?;
        let entry = self.entries[index];
        if !entry.family.binds(entry.local.and_then(|local| local.addr), remote.addr.version()) {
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
        if remote.port == 0 || remote.addr.is_unspecified() {
            return Err(EINVAL);
        }
        let mut local = match entry.local {
            Some(local) => local,
            None => IpListenEndpoint::from(self.ephemeral_port(Family::new(remote.addr.version()), None)?),
        };
        let source = local.addr.filter(|address| !address.is_unspecified()).or(source).ok_or(EINVAL)?;
        if self.tuple_busy(entry.handle, IpEndpoint::new(source, local.port), remote) {
            return Err(EADDRNOTAVAIL);
        }
        local.addr = Some(source);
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

    pub fn take_socket_error(&mut self, id: u32) -> Result<u32, u32> {
        let index = self.entry(id)?;
        Ok(core::mem::take(&mut self.entries[index].pending_error))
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
            return Ok(Readiness { read: true, hangup: true, error: entry.pending_error != 0, ..Readiness::default() });
        }
        // Closing and LastAck await acknowledgement of our FIN with both halves closed.
        let hangup = matches!(socket.state(), State::Closing | State::LastAck | State::TimeWait | State::Closed)
            || (entry.receive_closed && !socket.may_send());
        Ok(Readiness {
            read_hangup: entry.receive_closed || matches!(socket.state(), State::CloseWait | State::LastAck | State::Closing | State::TimeWait | State::Closed),
            read: entry.receive_closed || socket.can_recv() || !socket.may_recv(),
            write: !hangup && (socket.can_send() || !socket.may_send()),
            hangup,
            error: entry.pending_error != 0,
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
            return socket.remote_endpoint().map(|endpoint| entry.family.wire_endpoint(endpoint)).ok_or(ENOTCONN);
        }
        if entry.started && entry.backlog == 0 {
            if let Some(local) = socket.local_endpoint() {
                return Ok(entry.family.wire_endpoint(local));
            }
        }
        let local = entry.local.unwrap_or_default();
        let address = local.addr.unwrap_or_else(|| wildcard(entry.family.version));
        Ok(entry.family.wire_endpoint(IpEndpoint::new(address, local.port)))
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
            for (handle, _) in self.additional_listeners(index).into_iter().flatten() {
                self.sockets.get_mut::<Socket>(handle).set_nagle_enabled(!value);
            }
        }
        Ok(self.entries[index].nodelay)
    }

    pub fn reuseaddr(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let index = self.entry(id)?;
        let entry = &mut self.entries[index];
        if let Some(value) = value {
            entry.reuseaddr = value;
        }
        Ok(entry.reuseaddr)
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
        self.entries[index].announcing = false;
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
            match self.take_socket_error(id)? {
                0 => Ok(0),
                error => Err(error),
            }
        }
    }

    pub fn write(&mut self, id: u32, input: &[u8]) -> Result<usize, u32> {
        let socket = self.connected(id)?;
        if input.is_empty() && socket.may_send() {
            Ok(0)
        } else if socket.can_send() {
            socket.send_slice(input).map_err(|_| EPIPE)
        } else if socket.may_send() || Self::pending(socket) {
            Err(EAGAIN)
        } else {
            match self.take_socket_error(id)? {
                0 => Err(EPIPE),
                error => Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ephemeral::FIRST_PORT;

    #[test]
    fn automatic_binding_uses_entropy_and_wraps_at_the_end_of_the_range() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(
            &mut storage, &mut rx, &mut tx, Ipv4Addr::LOCALHOST, Ipv6Addr::LOCALHOST, || Ok(u16::MAX),
        );
        let first = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        let second = sessions.allocate(IpVersion::Ipv4, 7).unwrap();
        let ipv6 = sessions.allocate(IpVersion::Ipv6, 7).unwrap();
        for id in [first, second, ipv6] {
            sessions.reuseaddr(id, Some(true)).unwrap();
            sessions.bind(id, None, 0).unwrap();
        }
        assert_eq!(sessions.endpoint(first, false).unwrap().port, u16::MAX);
        assert_eq!(sessions.endpoint(second, false).unwrap().port, FIRST_PORT);
        assert_eq!(sessions.endpoint(ipv6, false).unwrap().port, u16::MAX);
    }

    #[test]
    fn binding_reserves_a_port_before_connect_or_listen_and_releases_it_on_close() {
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED, || Ok(0));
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
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED, || Ok(0));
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
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED, || Ok(0));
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
        let mut sessions = Sessions::new(&mut storage, &mut rx, &mut tx, Ipv4Addr::new(10, 77, 0, 2), Ipv6Addr::UNSPECIFIED, || Ok(0));
        for id in 1..=SESSIONS as u32 {
            assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Ok(id));
        }
        assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Err(EMFILE));
        sessions.close(1);
        assert_eq!(sessions.allocate(IpVersion::Ipv4, 7), Ok(SESSIONS as u32 + 1));
        assert_eq!(sessions.open(1, 7), Err(EBADF));
    }
}
