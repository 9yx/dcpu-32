//! Select a 9P mount at socket creation. A descriptor keeps its owning mount
//! even when the calling task later enters another network namespace.
use super::*;

const GROUPS: usize = dcpu32_os_abi::NETWORK_NAMESPACES;
// The broker readiness and close masks name open sockets, independently of namespace.
const HANDLES: usize = u32::BITS as usize;

pub struct NetworkNamespaces<'a> {
    mounts: &'a mut [NetworkMount<'a>; GROUPS],
    handles: [Option<(usize, u8)>; HANDLES],
    selected: usize,
    renew: fn(usize),
    release: fn(usize),
}

impl<'a> NetworkNamespaces<'a> {
    pub const fn new(mounts: &'a mut [NetworkMount<'a>; GROUPS], renew: fn(usize), release: fn(usize)) -> Self {
        Self { mounts, handles: [None; HANDLES], selected: 0, renew, release }
    }

    fn owner(&mut self, handle: u8) -> Result<(&mut NetworkMount<'a>, u8), u32> {
        let (group, local) = self.handles.get(handle as usize).copied().flatten().ok_or(EBADF)?;
        Ok((&mut self.mounts[group], local))
    }
}

impl NetworkPort for NetworkNamespaces<'_> {
    fn select_namespace(&mut self, group: usize) {
        self.selected = group;
    }

    fn namespace_in_use(&self, group: usize) -> bool {
        self.mounts[group].connections.iter().any(Option::is_some)
    }

    fn reset_namespace(&mut self, group: usize) {
        debug_assert!(group != 0 && !self.namespace_in_use(group));
        self.mounts[group].root = None;
        self.mounts[group].identity = None;
        (self.renew)(group);
    }

    fn release_namespace(&mut self, group: usize) { (self.release)(group); }

    fn route_in_namespace(&mut self, group: usize, request: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
        self.mounts.get_mut(group).ok_or(ENODEV)?.route(request, reply)
    }

    fn route(&mut self, request: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
        self.route_in_namespace(self.selected, request, reply)
    }

    fn interface(&mut self) -> Result<Option<InterfaceInfo>, u32> {
        self.mounts[self.selected].interface()
    }

    fn open(&mut self, kind: InternetSocket) -> Result<u8, u32> {
        let handle = self.handles.iter().position(Option::is_none).ok_or(crate::EMFILE)?;
        let local = self.mounts[self.selected].open(kind)?;
        self.handles[handle] = Some((self.selected, local));
        Ok(handle as u8)
    }

    fn kind(&self, handle: u8) -> Result<InternetSocket, u32> {
        let (group, local) = self.handles.get(handle as usize).copied().flatten().ok_or(EBADF)?;
        self.mounts[group].kind(local)
    }

    fn close(&mut self, handle: u8) {
        if let Some((group, local)) = self.handles.get_mut(handle as usize).and_then(Option::take) {
            self.mounts[group].close(local);
        }
    }

    fn accept(&mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddr) -> Result<(), u32>) -> Result<u8, u32> {
        let (group, listener) = self.handles.get(listener as usize).copied().flatten().ok_or(EBADF)?;
        let handle = self.handles.iter().position(Option::is_none).ok_or(crate::EMFILE)?;
        let local = self.mounts[group].accept(listener, deliver_peer)?;
        self.handles[handle] = Some((group, local));
        Ok(handle as u8)
    }

    fn receive(
        &mut self, handle: u8, count: usize, peek: bool,
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.receive(local, count, peek, deliver)
    }

    fn send(&mut self, handle: u8, bytes: &[u8]) -> Result<usize, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.send(local, bytes)
    }

    fn datagram_send_ready(&mut self, handle: u8, peer: SocketAddr, count: usize) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.datagram_send_ready(local, peer, count)
    }

    fn send_datagram(&mut self, handle: u8, peer: SocketAddr, bytes: &[u8]) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.send_datagram(local, peer, bytes)
    }

    fn receive_datagram(
        &mut self, handle: u8, peek: bool, deliver: &mut dyn FnMut(SocketAddr, &[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.receive_datagram(local, peek, deliver)
    }

    fn connect(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.connect(local, address)
    }

    fn disconnect_datagram(&mut self, handle: u8) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.disconnect_datagram(local)
    }

    fn connect_status(&mut self, handle: u8) -> Result<u32, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.connect_status(local)
    }

    fn socket_error(&mut self, handle: u8) -> Result<u32, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.socket_error(local)
    }

    fn tcp_nodelay(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.tcp_nodelay(local, value)
    }

    fn v6only(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.v6only(local, value)
    }

    fn udp_broadcast(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.udp_broadcast(local, value)
    }

    fn multicast_membership(&mut self, handle: u8, group: MulticastGroup, join: bool) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.multicast_membership(local, group, join)
    }

    fn reuseaddr(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.reuseaddr(local, value)
    }

    fn events(&mut self, handle: u8) -> Result<i16, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.events(local)
    }

    fn shutdown(&mut self, handle: u8, receive: bool, send: bool) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.shutdown(local, receive, send)
    }

    fn bind(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.bind(local, address)
    }

    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32> {
        let (mount, local) = self.owner(handle)?;
        mount.listen(local, backlog)
    }

    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddr, u32> {
        let (mount, local) = self.owner(handle)?;
        mount.endpoint(local, peer)
    }
}
