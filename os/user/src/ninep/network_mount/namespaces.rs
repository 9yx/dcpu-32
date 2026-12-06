//! Select a 9P mount at socket creation. A descriptor keeps its owning mount
//! even when the calling task later enters another network namespace.
use super::*;

const GROUPS: usize = dcpu32_os_abi::NETWORK_NAMESPACES;
const _: () = assert!(GROUPS * CONNECTIONS <= 32);

pub struct NetworkNamespaces<'a> {
    mounts: [NetworkMount<'a>; GROUPS],
    selected: usize,
    renew: fn(usize),
}

impl<'a> NetworkNamespaces<'a> {
    pub const fn new(mounts: [NetworkMount<'a>; GROUPS], renew: fn(usize)) -> Self {
        Self { mounts, selected: 0, renew }
    }

    fn owner(&mut self, handle: u8) -> Result<(&mut NetworkMount<'a>, u8), u32> {
        let handle = usize::from(handle);
        let mount = self.mounts.get_mut(handle / CONNECTIONS).ok_or(EBADF)?;
        Ok((mount, (handle % CONNECTIONS) as u8))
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
        let local = self.mounts[self.selected].open(kind)?;
        Ok((self.selected * CONNECTIONS) as u8 + local)
    }

    fn kind(&self, handle: u8) -> Result<InternetSocket, u32> {
        let handle = usize::from(handle);
        self.mounts.get(handle / CONNECTIONS).ok_or(EBADF)?.kind((handle % CONNECTIONS) as u8)
    }

    fn close(&mut self, handle: u8) {
        if let Ok((mount, local)) = self.owner(handle) { mount.close(local); }
    }

    fn accept(&mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddr) -> Result<(), u32>) -> Result<u8, u32> {
        let (mount, local) = self.owner(listener)?;
        Ok(listener - local + mount.accept(local, deliver_peer)?)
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
