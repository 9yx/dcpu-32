//! Exercise the public C socket interface and the live network service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use dcpu32_user::{close, netlink::*, setuid, socket::socket, write, EPERM};
    #[unsafe(no_mangle)]
    pub extern "C" fn _start() -> ! { dcpu32_user::exit(run()) }

    #[panic_handler]
    fn report_failure(info: &core::panic::PanicInfo<'_>) -> ! {
        use core::fmt::{self, Write};
        struct Console;
        impl Write for Console {
            fn write_str(&mut self, text: &str) -> fmt::Result {
                dcpu32_user::write(2, text.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
            }
        }
        let _ = writeln!(Console, "{info}");
        dcpu32_user::exit(127)
    }

    unsafe extern "C" {
        fn __dcpu_errno_location() -> *const i32;
        fn bind(fd: i32, a: *const u8, n: u32) -> i32;
        fn setsockopt(fd: i32, level: i32, option: i32, value: *const u32, length: u32) -> i32;
        fn getsockname(fd: i32, a: *mut u8, n: *mut u32) -> i32;
        fn sendto(fd: i32, b: *const u8, n: usize, flags: i32, a: *const u8, alen: u32) -> isize;
        fn recvfrom(fd: i32, b: *mut u8, n: usize, flags: i32, a: *mut u8, alen: *mut u32)
            -> isize;
    }

    #[track_caller]
    fn exchange(
        fd: i32,
        port: u32,
        kind: u16,
        flags: u16,
        body: &[u8],
        output: &mut [u8],
    ) -> usize {
        let mut req = [0u8; 96];
        let n = 16 + body.len();
        req[..4].copy_from_slice(&(n as u32).to_le_bytes());
        req[4..6].copy_from_slice(&kind.to_le_bytes());
        req[6..8].copy_from_slice(&(flags | NLM_F_REQUEST).to_le_bytes());
        req[8..12].copy_from_slice(&37u32.to_le_bytes());
        req[16..n].copy_from_slice(body);
        let kernel = Address::KERNEL.bytes();
        assert_eq!(
            unsafe { sendto(fd, req.as_ptr(), n, 0, kernel.as_ptr(), 12) },
            n as isize, "netlink fd={fd} kind={kind} errno={}", unsafe { *__dcpu_errno_location() }
        );
        let mut from = [0xff; 12];
        let mut len = 12;
        let got = unsafe {
            recvfrom(
                fd,
                output.as_mut_ptr(),
                output.len(),
                0,
                from.as_mut_ptr(),
                &mut len,
            )
        };
        assert!(got >= 16);
        assert_eq!(len, 12);
        assert_eq!(from, kernel);
        assert_eq!(&output[8..12], &37u32.to_le_bytes());
        assert_eq!(&output[12..16], &port.to_le_bytes());
        got as usize
    }
    fn namespaces(original: i32, port: u32, out: &mut [u8]) {
        use dcpu32_user::{linux_process::{setns, unshare, CLONE_NEWNET}, open, O_RDONLY};
        use dcpu32_user::socket::{bind_ipv4, recvfrom_ipv4, sendto_ipv4, AF_INET, SOCK_DGRAM};
        use core::net::{Ipv4Addr, SocketAddrV4};

        fn interface(fd: i32, expected: &[u8]) {
            let mut wire = [0; dcpu32_user::socket::INTERFACE_BYTES];
            assert_eq!(dcpu32_user::read(fd, &mut wire), Ok(wire.len()));
            assert_eq!(&wire[4..4 + expected.len()], expected);
            assert_eq!(wire[4 + expected.len()], 0);
            close(fd).unwrap();
        }
        let root = open(b"/proc/self/ns/net", O_RDONLY).unwrap();
        fn listed(directory: i32, name: &[u8]) -> bool {
            let mut item = [dcpu32_user::dirent::DirEntry::EMPTY];
            while dcpu32_user::read_dir(directory, &mut item, 0).unwrap() != 0 {
                if item[0].name() == name { return true; }
            }
            false
        }
        let top = open(b"/", O_RDONLY | dcpu32_user::O_DIRECTORY).unwrap();
        assert!(listed(top, b"net"));
        close(top).unwrap();
        let physical = open(b"/net/interfaces", O_RDONLY).unwrap();
        let physical_directory = open(b"/net", O_RDONLY | dcpu32_user::O_DIRECTORY).unwrap();
        assert!(listed(physical_directory, b"udp"));
        assert_eq!(dcpu32_user::fstatvfs(physical_directory).unwrap().f_namemax, 255);
        assert_eq!(open(b"/net/route", dcpu32_user::O_RDWR), Err(EPERM));
        let name = [1u8, 0, 0, b'n', 0, b's'];
        let original_unix = socket(dcpu32_user::socket::AF_UNIX, SOCK_DGRAM, 0).unwrap();
        assert_eq!(unsafe { bind(original_unix, name.as_ptr(), name.len() as u32) }, 0);
        unshare(CLONE_NEWNET).unwrap();
        dcpu32_user::dup2(physical, 20).unwrap();
        interface(open(b"/proc/self/fd/20", O_RDONLY).unwrap(), b"eth0");
        close(20).unwrap();
        interface(physical, b"eth0");
        interface(dcpu32_user::openat(physical_directory, b"interfaces", O_RDONLY, 0).unwrap(), b"eth0");
        close(physical_directory).unwrap();
        interface(open(b"/net/interfaces", O_RDONLY).unwrap(), b"lo");
        assert_eq!(open(b"/net/route", dcpu32_user::O_RDWR), Err(EPERM));
        let raw = open(b"/net/udp/clone", dcpu32_user::O_RDWR).unwrap();
        let mut id = [0; 11];
        let count = dcpu32_user::read(raw, &mut id).unwrap();
        assert!(count >= 2 && id[count-1] == b'\n');
        let mut path = *b"/net/udp/0000000000/ctl";
        let end = 9 + count - 1;
        path[9..end].copy_from_slice(&id[..count-1]);
        path[end..end + 4].copy_from_slice(b"/ctl");
        let control = &path[..end + 4];
        close(open(control, dcpu32_user::O_RDWR).unwrap()).unwrap();
        let child = dcpu32_user::fork().unwrap();
        if child == 0 {
            assert_eq!(open(control, dcpu32_user::O_RDWR), Err(EPERM));
            dcpu32_user::exit(0);
        }
        assert_eq!(dcpu32_user::waitpid(child, 0), Ok((child, 0)));
        close(raw).unwrap();
        let private_unix = socket(dcpu32_user::socket::AF_UNIX, SOCK_DGRAM, 0).unwrap();
        assert_eq!(unsafe { bind(private_unix, name.as_ptr(), name.len() as u32) }, 0);
        for (fd, byte) in [(original_unix, 41u8), (private_unix, 42)] {
            assert_eq!(unsafe { sendto(fd, &byte, 1, 0, name.as_ptr(), name.len() as u32) }, 1);
        }
        let mut byte = [0];
        for (fd, expected) in [(private_unix, 42), (original_unix, 41)] {
            assert_eq!(dcpu32_user::socket::recv(fd, &mut byte, 0), Ok(1));
            assert_eq!(byte[0], expected);
            close(fd).unwrap();
        }
        let private = open(b"/proc/self/ns/net", O_RDONLY).unwrap();
        let route = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
        let local = Address { port, groups: 0 }.bytes();
        assert_eq!(unsafe { bind(route, local.as_ptr(), 12) }, 0);
        exchange(original, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
        assert_eq!(&out[18..20], &1u16.to_le_bytes());
        exchange(route, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
        assert_eq!(&out[18..20], &772u16.to_le_bytes());
        assert_eq!(out[24] & 1, 0);
        let mut link = [0; 16];
        link[4] = 1;
        link[8] = 1;
        link[12] = 1;
        exchange(route, port, RTM_NEWLINK, NLM_F_ACK, &link, out);
        assert_eq!(&out[16..20], &[0; 4]);
        let endpoint = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 12345);
        let rx = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        let tx = socket(AF_INET, SOCK_DGRAM, 0).unwrap();
        bind_ipv4(rx, endpoint).unwrap();
        setns(root, CLONE_NEWNET).unwrap();
        assert_eq!(sendto_ipv4(tx, b"private", 0, endpoint), Ok(7));
        let mut packet = [0; 7];
        assert_eq!(recvfrom_ipv4(rx, &mut packet, 0).unwrap().0, packet.len());
        assert_eq!(&packet, b"private");
        setns(private, 0).unwrap();
        exchange(route, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
        assert_eq!(out[24] & 1, 1);
        setns(root, 0).unwrap();
        // Each pinned namespace has its own live loopback stack. Opening and
        // closing a route socket leaves only the namespace file holding it.
        close(private).unwrap();
        let mut pins = [0; 6];
        for (i, pin) in pins.iter_mut().enumerate() {
            unshare(CLONE_NEWNET).unwrap();
            *pin = open(b"/proc/self/ns/net", O_RDONLY).unwrap();
            let probe = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
            assert_eq!(unsafe { bind(probe, local.as_ptr(), 12) }, 0);
            exchange(probe, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
            assert_eq!(out[24] & 1, 0);
            if i % 2 == 0 {
                exchange(probe, port, RTM_NEWLINK, NLM_F_ACK, &link, out);
                assert_eq!(&out[16..20], &[0; 4]);
            }
            close(probe).unwrap();
        }
        let held = open(b"/net/interfaces", O_RDONLY).unwrap();
        for (i, &pin) in pins.iter().enumerate() {
            setns(pin, CLONE_NEWNET).unwrap();
            let probe = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
            assert_eq!(unsafe { bind(probe, local.as_ptr(), 12) }, 0);
            exchange(probe, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
            assert_eq!(out[24] & 1, u8::from(i % 2 == 0));
            close(probe).unwrap();
        }
        setns(root, CLONE_NEWNET).unwrap();
        interface(held, b"lo");
        for fd in [rx, tx, route] { close(fd).unwrap(); }
        unshare(CLONE_NEWNET).unwrap();
        let recycled = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
        assert_eq!(unsafe { bind(recycled, local.as_ptr(), 12) }, 0);
        exchange(recycled, port, RTM_GETLINK, NLM_F_DUMP, &[0], out);
        assert_eq!(out[24] & 1, 0);
        setns(root, 0).unwrap();
        for fd in pins { close(fd).unwrap(); }
        for fd in [recycled, root] { close(fd).unwrap(); }
    }

    #[track_caller]
    fn notification(fd: i32, kind: u16, group: u32) {
        let mut bytes = [0; 128];
        let mut from = [0; 12];
        let mut len = 12;
        let count = unsafe { recvfrom(fd, bytes.as_mut_ptr(), bytes.len(), dcpu32_user::socket::MSG_DONTWAIT,
            from.as_mut_ptr(), &mut len) };
        assert!(count >= 16);
        assert_eq!(u16::from_le_bytes(bytes[4..6].try_into().unwrap()), kind);
        assert_eq!(&bytes[8..16], &[0; 8]);
        assert_eq!(from, Address { port: 0, groups: group }.bytes());
    }

    fn run() -> i32 {
        let fd = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
        assert_eq!(unsafe { bind(fd, Address::KERNEL.bytes().as_ptr(), 12) }, 0);
        let mut local = [0; 12];
        let mut len = 12;
        assert_eq!(unsafe { getsockname(fd, local.as_mut_ptr(), &mut len) }, 0);
        let port = Address::decode(&local).unwrap().port;
        assert_ne!(port, 0);
        let mut out = [0; 1400];
        for (request, item) in [
            (RTM_GETLINK, RTM_NEWLINK),
            (RTM_GETADDR, RTM_NEWADDR),
            (RTM_GETROUTE, RTM_NEWROUTE),
        ] {
            let n = exchange(fd, port, request, NLM_F_DUMP, &[0], &mut out);
            assert_eq!(u16::from_le_bytes(out[4..6].try_into().unwrap()), item);
            assert_eq!(&out[n - 16..n - 14], &NLMSG_DONE.to_le_bytes());
        }
        let listener = socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE).unwrap();
        let subscribe = Address { port: 0, groups: RTMGRP_IPV4_ROUTE }.bytes();
        assert_eq!(unsafe { bind(listener, subscribe.as_ptr(), 12) }, 0);
        let mut route = [0; 28];
        route[0] = 2;
        route[1] = 24;
        route[4] = 254;
        route[5] = 4;
        route[7] = 1;
        route[12..20].copy_from_slice(&[8, 0, 1, 0, 192, 0, 2, 0]);
        route[20..].copy_from_slice(&[8, 0, 5, 0, 10, 77, 0, 1]);
        for (kind, flags) in [(RTM_NEWROUTE, 0x600), (RTM_DELROUTE, 0)] {
            exchange(fd, port, kind, flags | NLM_F_ACK, &route, &mut out);
            assert_eq!(&out[4..6], &NLMSG_ERROR.to_le_bytes());
            assert_eq!(&out[16..20], &[0; 4]);
            notification(listener, kind, RTMGRP_IPV4_ROUTE);
            let n = exchange(fd, port, RTM_GETROUTE, NLM_F_DUMP, &[2], &mut out);
            assert_eq!(
                out[..n].windows(8).any(|b| b == &route[12..20]),
                kind == RTM_NEWROUTE
            );
        }
        assert_eq!(unsafe { setsockopt(listener, SOL_NETLINK, NETLINK_DROP_MEMBERSHIP, &7, 4) }, 0);
        assert_eq!(unsafe { setsockopt(listener, SOL_NETLINK, NETLINK_ADD_MEMBERSHIP, &5, 4) }, 0);
        let mut address = [2, 24, 0, 0, 1, 0, 0, 0, 8, 0, 2, 0, 10, 77, 0, 2];
        for (kind, flags) in [(RTM_DELADDR, 0), (RTM_NEWADDR, 0x600)] {
            if kind == RTM_NEWADDR {
                address[15] = 3;
            }
            exchange(fd, port, kind, flags | NLM_F_ACK, &address, &mut out);
            assert_eq!(&out[16..20], &[0; 4]);
            notification(listener, kind, RTMGRP_IPV4_IFADDR);
            let n = exchange(fd, port, RTM_GETADDR, NLM_F_DUMP, &[2], &mut out);
            assert_eq!(
                out[..n].windows(4).any(|b| b == &address[12..]),
                kind == RTM_NEWADDR
            );
        }
        close(listener).unwrap();
        namespaces(fd, port, &mut out);
        setuid(1000).unwrap();
        let unprivileged = dcpu32_user::open(b"/net/udp/clone", dcpu32_user::O_RDWR).unwrap();
        close(unprivileged).unwrap();
        exchange(fd, port, RTM_NEWROUTE, 0x600 | NLM_F_ACK, &route, &mut out);
        assert_eq!(&out[16..20], &(-(EPERM as i32)).to_le_bytes());
        close(fd).unwrap();
        write(1, b"Linux route netlink ok\n").unwrap();
        0
    }
}
