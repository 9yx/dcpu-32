#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    extern crate alloc;
    use alloc::{alloc::{alloc, dealloc, Layout}, vec::Vec};
    use core::ptr::NonNull;
    #[global_allocator]
    static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;
    use dcpu32_net::{ethernet::{virtio::VirtioEthernet, PioEthernet}, ninep::{TcpExport, UdpBuffers, BUFFER_BYTES, SESSIONS, UDP_SESSIONS}};
    use dcpu32_user::{
        copy_from_caller, copy_to_caller,
        ninep::{Connection, Session, MIN_MSIZE}, receive_event_until, reply,
        socket::InterfaceInfo,
        time::monotonic_micros, ServerEvent, EAGAIN, EINVAL, EIO,
    };
    use smoltcp::{
        iface::{Config, Interface, SocketStorage}, time::Instant,
        wire::{EthernetAddress, IpCidr, Ipv4Address, Ipv6Address},
    };

    dcpu32_user::entry!(run);

    const FRAME_BYTES: usize = 1536;
    const POLL_INTERVAL_US: u64 = 1000;
    const ENTROPY_DATA: *const u32 = 0xffff_6000 as *const u32;

    static mut RX: [[u8; BUFFER_BYTES]; SESSIONS] = [[0; BUFFER_BYTES]; SESSIONS];
    static mut TX: [[u8; BUFFER_BYTES]; SESSIONS] = [[0; BUFFER_BYTES]; SESSIONS];
    static mut ADDITIONAL_RX: [[[u8; BUFFER_BYTES]; SESSIONS]; 2] = [[[0; BUFFER_BYTES]; SESSIONS]; 2];
    static mut ADDITIONAL_TX: [[[u8; BUFFER_BYTES]; SESSIONS]; 2] = [[[0; BUFFER_BYTES]; SESSIONS]; 2];

    static mut UDP: UdpBuffers = UdpBuffers::new();

    const PRIVATE: usize = dcpu32_os_abi::NETWORK_NAMESPACES - 1;
    struct PrivateStorage {
        rx: [[u8; BUFFER_BYTES]; SESSIONS],
        tx: [[u8; BUFFER_BYTES]; SESSIONS],
        udp: UdpBuffers,
        sockets: [SocketStorage<'static>; SESSIONS + UDP_SESSIONS],
    }

    impl PrivateStorage {
        const NEW: Self = Self {
            rx: [[0; BUFFER_BYTES]; SESSIONS], tx: [[0; BUFFER_BYTES]; SESSIONS],
            udp: UdpBuffers::new(), sockets: [SocketStorage::EMPTY; SESSIONS + UDP_SESSIONS],
        };
    }

    type FileConnection = Connection<dcpu32_net::ninep::Node>;
    const fn file_connection() -> FileConnection { FileConnection::new(FRAME_BYTES as u32, 96).with_held_fids() }
    static mut ROOT_FILES: FileConnection = file_connection();
    type PrivateSession = Session<TcpExport<'static, dcpu32_net::loopback::Loopback>>;

    // The empty template contains only packet buffers and unused socket slots.
    // Copy it directly into the allocation to avoid a large temporary on the
    // service stack. No code ever borrows this template mutably.
    static mut EMPTY_STORAGE: PrivateStorage = PrivateStorage::NEW;
    struct SocketMemory(NonNull<PrivateStorage>);
    impl SocketMemory {
        fn allocate() -> Result<Self, u32> {
            let raw = unsafe { alloc(Layout::new::<PrivateStorage>()) };
            let ptr = NonNull::new(raw.cast::<PrivateStorage>()).ok_or(dcpu32_user::ENOMEM)?;
            unsafe { ptr.as_ptr().copy_from_nonoverlapping(core::ptr::addr_of!(EMPTY_STORAGE), 1); }
            Ok(Self(ptr))
        }
    }
    impl Drop for SocketMemory {
        fn drop(&mut self) {
            unsafe {
                self.0.as_ptr().drop_in_place();
                dealloc(self.0.as_ptr().cast(), Layout::new::<PrivateStorage>());
            }
        }
    }

    struct PrivateStack {
        origin: u32,
        session: PrivateSession,
        files: FileConnection,
        // The session borrows heap storage at a stable address. Rust drops
        // fields in declaration order, so its borrows end before deallocation.
        _storage: SocketMemory,
    }
    impl PrivateStack {
        fn create(origin: u32, now: u64) -> Result<Self, u32> {
            let storage = SocketMemory::allocate()?;
            let session = new_namespace(unsafe { &mut *storage.0.as_ptr() }, now)?;
            Ok(Self { origin, session, files: file_connection(), _storage: storage })
        }
    }

    fn new_namespace(storage: &'static mut PrivateStorage, now: u64) -> Result<PrivateSession, u32> {
        let mut link = dcpu32_net::loopback::Loopback::new();
        let mut config = Config::new(smoltcp::wire::HardwareAddress::Ip);
        config.random_seed = seed().ok_or(EAGAIN)?;
        storage.sockets.fill_with(|| SocketStorage::EMPTY);
        let iface = Interface::new(config, &mut link, instant(now));
        let export = TcpExport::new(iface, link, &mut storage.sockets, &mut storage.rx, &mut storage.tx, port_entropy)
            .with_udp(&mut storage.udp).with_loopback();
        Ok(Session::new(export, FRAME_BYTES as u32))
    }

    fn entropy_word() -> Option<u32> {
        // os-image --network-service grants a read-only mapping of the entropy page.
        let word = unsafe { ENTROPY_DATA.read_volatile() };
        (word & (1 << 31) != 0).then_some(word)
    }

    fn seed() -> Option<u64> {
        let mut bytes = [0; 8];
        for chunk in bytes.chunks_mut(3) {
            chunk.copy_from_slice(&entropy_word()?.to_le_bytes()[..chunk.len()]);
        }
        Some(u64::from_le_bytes(bytes))
    }

    fn port_entropy() -> Result<u16, u32> {
        entropy_word().map(|word| word as u16).ok_or(EAGAIN)
    }

    fn instant(micros: u64) -> Instant {
        Instant::from_micros(i64::try_from(micros).unwrap_or(i64::MAX))
    }

    fn run() -> i32 {
        match unsafe { VirtioEthernet::new() } {
            Ok((link, mac)) => serve_link(link, mac),
            Err(dcpu32_user::ENODEV) => serve_link(unsafe { PioEthernet::new() }, [2, 0, 0, 0, 0, 2]),
            Err(errno) => errno as i32,
        }
    }

    fn serve_link(mut device: impl smoltcp::phy::Device, mac: [u8; 6]) -> i32 {
        let (Some(seed), Ok(now)) = (seed(), monotonic_micros()) else {
            return 1;
        };
        let mut config = Config::new(EthernetAddress(mac).into());
        config.random_seed = seed;
        let mut interface = Interface::new(config, &mut device, instant(now));
        let ipv4 = Ipv4Address::new(10, 77, 0, 2);
        let link_local = Ipv6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);
        interface.update_ip_addrs(|addresses| {
            addresses.push(IpCidr::new(ipv4.into(), 24)).unwrap();
            addresses.push(IpCidr::new(Ipv6Address::new(0xfd77, 0, 0, 0, 0, 0, 0, 2).into(), 64)).unwrap();
            addresses.push(IpCidr::new(link_local.into(), 64)).unwrap();
        });

        // This guest task owns the Ethernet mapping and all transport buffers.
        let rx = unsafe { &mut *core::ptr::addr_of_mut!(RX) };
        let tx = unsafe { &mut *core::ptr::addr_of_mut!(TX) };
        let [link_local_rx, ipv4_rx] = unsafe { &mut *core::ptr::addr_of_mut!(ADDITIONAL_RX) };
        let [link_local_tx, ipv4_tx] = unsafe { &mut *core::ptr::addr_of_mut!(ADDITIONAL_TX) };
        let udp = unsafe { &mut *core::ptr::addr_of_mut!(UDP) };
        let mut storage = [SocketStorage::EMPTY; 3 * SESSIONS + UDP_SESSIONS];
        let identity = InterfaceInfo::new(1, b"eth0").unwrap();
        let export = TcpExport::new(interface, device, &mut storage, rx, tx, port_entropy)
            .with_additional_tcp_binding(link_local.into(), link_local_rx, link_local_tx)
            .with_additional_tcp_binding(ipv4.into(), ipv4_rx, ipv4_tx)
            .with_udp(udp)
            .with_identity(identity);
        let mut session = Session::new(export, FRAME_BYTES as u32);
        let mut private: [Vec<PrivateStack>; PRIVATE] = [const { Vec::new() }; PRIVATE];
        let files = unsafe { &mut *core::ptr::addr_of_mut!(ROOT_FILES) };
        let mut input = [0; FRAME_BYTES];
        let mut output = [0; FRAME_BYTES];
        loop {
            let Ok(now) = monotonic_micros() else { return 1; };
            session.tree_mut().poll(instant(now));
            for ns in private.iter_mut().flatten() { ns.session.tree_mut().poll(instant(now)); }
            let (caller, request, origin, process, capacity) = match receive_event_until(
                false, Some(now.saturating_add(POLL_INTERVAL_US)),
            ) {
                Some(ServerEvent::Call(caller, [request, origin, process, capacity])) =>
                    (caller, request as usize, origin, process, capacity as usize),
                Some(ServerEvent::Deadline) => continue,
                Some(_) => return 1,
                None => return 0,
            };
            if request == 1 && capacity == 1 && caller == dcpu32_os_abi::SERVER_PID {
                if let Some(group) = dcpu32_os_abi::network_namespace_group(origin) {
                    let mut frame = [0xff];
                    let result = copy_from_caller(caller, &mut frame).and_then(|_| {
                        if frame[0] != dcpu32_os_abi::NETWORK_RELEASE_FRAME { return Err(EINVAL); }
                        let slot = &mut private[group - 1];
                        if slot.first().is_some_and(|ns| ns.origin == origin) { *slot = Vec::new(); }
                        copy_to_caller(caller, &frame)?;
                        Ok(1)
                    });
                    if !reply(caller, result.map_or_else(|e| [e, 0, 0, 0], |n| [0, n, 0, 0])) { return 1; }
                    continue;
                }
            }
            let result = input.get_mut(..request)
                .filter(|_| capacity >= MIN_MSIZE && request <= capacity)
                .ok_or(EINVAL)
                .and_then(|frame| {
                    copy_from_caller(caller, frame)?;
                    let file = dcpu32_os_abi::is_network_file_origin(origin);
                    let stack = if file { origin & !0x4000_0000 } else { origin };
                    let length = if let Some(group) = dcpu32_os_abi::network_namespace_group(stack) {
                        let slot = &mut private[group - 1];
                        if !slot.first().is_some_and(|ns| ns.origin == stack) {
                            slot.clear();
                            slot.try_reserve(1).map_err(|_| dcpu32_user::ENOMEM)?;
                            slot.push(PrivateStack::create(stack, now)?);
                        }
                        let ns = &mut slot[0];
                        if file { ns.files.handle(ns.session.tree_mut(), frame, &mut output, process) }
                        else { ns.session.handle_for_process(frame, &mut output, dcpu32_os_abi::SERVER_PID) }
                    } else if file {
                        files.handle(session.tree_mut(), frame, &mut output, process)
                    } else { session.handle_for_process(frame, &mut output, origin) }.map_err(|_| EIO)?;
                    let response = output.get(..length).filter(|_| length <= capacity).ok_or(EIO)?;
                    copy_to_caller(caller, response)?;
                    Ok(length as u32)
                });
            let words = match result {
                Ok(length) => [0, length, 0, 0],
                Err(error) => [error, 0, 0, 0],
            };
            if !reply(caller, words) {
                return 1;
            }
        }
    }
}
