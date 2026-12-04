//! Exercise the public C socket interface and the live network service.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use dcpu32_user::{close, netlink::*, setuid, socket::socket, write, EPERM};
    dcpu32_user::entry!(run);

    unsafe extern "C" {
        fn bind(fd: i32, a: *const u8, n: u32) -> i32;
        fn getsockname(fd: i32, a: *mut u8, n: *mut u32) -> i32;
        fn sendto(fd: i32, b: *const u8, n: usize, flags: i32, a: *const u8, alen: u32) -> isize;
        fn recvfrom(fd: i32, b: *mut u8, n: usize, flags: i32, a: *mut u8, alen: *mut u32)
            -> isize;
    }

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
            n as isize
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
            let n = exchange(fd, port, RTM_GETROUTE, NLM_F_DUMP, &[2], &mut out);
            assert_eq!(
                out[..n].windows(8).any(|b| b == &route[12..20]),
                kind == RTM_NEWROUTE
            );
        }
        let mut address = [2, 24, 0, 0, 1, 0, 0, 0, 8, 0, 2, 0, 10, 77, 0, 2];
        for (kind, flags) in [(RTM_DELADDR, 0), (RTM_NEWADDR, 0x600)] {
            if kind == RTM_NEWADDR {
                address[15] = 3;
            }
            exchange(fd, port, kind, flags | NLM_F_ACK, &address, &mut out);
            assert_eq!(&out[16..20], &[0; 4]);
            let n = exchange(fd, port, RTM_GETADDR, NLM_F_DUMP, &[2], &mut out);
            assert_eq!(
                out[..n].windows(4).any(|b| b == &address[12..]),
                kind == RTM_NEWADDR
            );
        }
        setuid(1000).unwrap();
        exchange(fd, port, RTM_NEWROUTE, 0x600 | NLM_F_ACK, &route, &mut out);
        assert_eq!(&out[16..20], &(-(EPERM as i32)).to_le_bytes());
        close(fd).unwrap();
        write(1, b"Linux route netlink ok\n").unwrap();
        0
    }
}
