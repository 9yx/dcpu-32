//! Exercise the guest resolver ABI through Ethernet and the 9P resolver configuration.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_char, c_void, CStr}, ptr, slice};

    dcpu32_user::entry!(run);

    #[repr(C)]
    struct AddrInfo {
        flags: i32,
        family: i32,
        socket_type: i32,
        protocol: i32,
        length: u32,
        address: *mut u8,
        canonical: *mut c_char,
        next: *mut AddrInfo,
    }

    #[repr(C)]
    struct InterfaceEntry {
        index: u32,
        name: *mut c_char,
    }

    unsafe extern "C" {
        fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const AddrInfo, out: *mut *mut AddrInfo) -> i32;
        fn freeaddrinfo(list: *mut AddrInfo);
        fn getnameinfo(address: *const u8, len: u32, node: *mut c_char, nlen: u32,
            service: *mut c_char, slen: u32, flags: i32) -> i32;
        fn if_nameindex() -> *mut InterfaceEntry;
        fn if_freenameindex(list: *mut InterfaceEntry);
        fn if_nametoindex(name: *const c_char) -> u32;
        fn if_indextoname(index: u32, name: *mut c_char) -> *mut c_char;
    }

    fn hints(family: i32, flags: i32) -> AddrInfo {
        AddrInfo {
            flags, family, socket_type: 1, protocol: 0, length: 0,
            address: ptr::null_mut(), canonical: ptr::null_mut(), next: ptr::null_mut(),
        }
    }

    fn check(name: &CStr, family: i32, flags: i32, expected: &[u8], canonical: &CStr) {
        let mut list = ptr::null_mut();
        let hints = hints(family, flags);
        assert_eq!(unsafe { getaddrinfo(name.as_ptr(), c"80".as_ptr(), &hints, &mut list) }, 0);
        let info = unsafe { &*list };
        assert_eq!(info.family, if expected.len() == 4 { 2 } else { 10 });
        assert_eq!(info.socket_type, 1);
        assert_eq!(info.protocol, 6);
        assert!(info.next.is_null());
        let addr = unsafe { slice::from_raw_parts(info.address, info.length as usize) };
        let offset = if info.family == 2 { 4 } else { 8 };
        assert_eq!(&addr[2..4], &[0, 80]);
        assert_eq!(&addr[offset..offset + expected.len()], expected);
        assert_eq!(unsafe { CStr::from_ptr(info.canonical) }, canonical);
        unsafe { freeaddrinfo(list) };
    }

    extern "C" fn ipv6_lookup(_: *mut c_void) -> *mut c_void {
        check(c"v6.test.", 10, 2, &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9], c"v6.test");
        ptr::null_mut()
    }

    fn reverse(address: &[u8], flags: i32, expected: Result<&CStr, i32>) {
        let mut host = [0; 256];
        let status = unsafe {
            getnameinfo(address.as_ptr(), address.len() as u32, host.as_mut_ptr(), host.len() as u32,
                ptr::null_mut(), 0, flags)
        };
        assert_eq!(status, expected.err().unwrap_or(0));
        if let Ok(name) = expected {
            assert_eq!(unsafe { CStr::from_ptr(host.as_ptr()) }, name);
        }
    }

    fn ipv4(address: [u8; 4]) -> [u8; 16] {
        let mut socket = [0; 16];
        socket[0] = 2;
        socket[4..8].copy_from_slice(&address);
        socket
    }

    fn ipv6(address: [u8; 16]) -> [u8; 28] {
        let mut socket = [0; 28];
        socket[0] = 10;
        socket[8..24].copy_from_slice(&address);
        socket
    }

    fn interface_names() {
        let interface = dcpu32_user::socket::network_interface().unwrap().unwrap();
        assert_eq!(interface.name(), b"eth0");
        let index = interface.index();
        let list = unsafe { if_nameindex() };
        assert!(!list.is_null());
        unsafe {
            assert_eq!((*list).index, index);
            assert_eq!(CStr::from_ptr((*list).name), c"eth0");
            assert_eq!((*list.add(1)).index, 0);
            assert!((*list.add(1)).name.is_null());
            if_freenameindex(list);
            assert_eq!(if_nametoindex(c"eth0".as_ptr()), index);
            assert_eq!(if_nametoindex(c"unknown".as_ptr()), 0);
            let mut output = [0; 16];
            assert_eq!(if_indextoname(index, output.as_mut_ptr()), output.as_mut_ptr());
            assert_eq!(CStr::from_ptr(output.as_ptr()), c"eth0");
            assert!(if_indextoname(index + 1, output.as_mut_ptr()).is_null());
        }

        let hints = hints(10, 4);
        let mut list = ptr::null_mut();
        assert_eq!(unsafe { getaddrinfo(c"fe80::1%eth0".as_ptr(), ptr::null(), &hints, &mut list) }, 0);
        let address = unsafe { slice::from_raw_parts((*list).address, (*list).length as usize) };
        assert_eq!(address.len(), 28);
        assert_eq!(&address[24..28], &index.to_le_bytes());
        reverse(address, 1, Ok(c"fe80::1%eth0"));
        reverse(address, 1 | 32, Ok(c"fe80::1%1"));
        unsafe { freeaddrinfo(list) };
        assert_eq!(unsafe { getaddrinfo(c"fe80::1%unknown".as_ptr(), ptr::null(), &hints, &mut list) }, -2);
    }

    fn run() -> i32 {
        const CANONNAME: i32 = 2;
        const ADDRCONFIG: i32 = 32;
        check(c"files.test", 2, CANONNAME | ADDRCONFIG, &[10, 77, 0, 77], c"files.test");
        let mut missing = ptr::null_mut();
        interface_names();
        check(c"fd77::2", 10, CANONNAME | ADDRCONFIG, &[0xfd, 0x77, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2], c"fd77::2");
        dcpu32_user::write(1, b"POSIX DNS ready
").unwrap();

        check(c"Alias.TEST.", 2, CANONNAME, &[192, 0, 2, 5], c"node.test");
        let mut thread = 0;
        unsafe {
            assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), ipv6_lookup, ptr::null_mut()), 0);
            assert_eq!(dcpu32_user::ffi::pthread_join(thread, ptr::null_mut()), 0);
        }
        let ipv4_hints = hints(2, 0);
        assert_eq!(unsafe { getaddrinfo(c"missing.test.".as_ptr(), ptr::null(), &ipv4_hints, &mut missing) }, -2);
        assert!(missing.is_null());
        check(c"large.test.", 2, CANONNAME, &[192, 0, 2, 9], c"large.test");
        check(c"short", 0, CANONNAME, &[192, 0, 2, 11], c"short.first.test");
        check(c"low.dots", 2, CANONNAME, &[192, 0, 2, 12], c"low.dots.second.test");
        check(c"high.dot.count", 2, CANONNAME, &[192, 0, 2, 13], c"high.dot.count");
        check(c"bare", 2, CANONNAME, &[192, 0, 2, 14], c"bare");

        const NUMERICHOST: i32 = 1;
        const NAMEREQD: i32 = 8;
        reverse(&ipv4([10, 77, 0, 77]), NAMEREQD, Ok(c"files.test"));
        reverse(&ipv4([192, 0, 2, 5]), NUMERICHOST, Ok(c"192.0.2.5"));
        reverse(&ipv6([0; 16]), NAMEREQD, Err(-2));
        reverse(&ipv4([192, 0, 2, 5]), NAMEREQD, Ok(c"node.test"));
        reverse(&ipv6([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 192, 0, 2, 6]), NAMEREQD, Ok(c"mapped.test"));
        reverse(&ipv6([0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9]), NAMEREQD, Ok(c"v6.test"));
        reverse(&ipv4([192, 0, 2, 8]), 0, Ok(c"192.0.2.8"));
        reverse(&ipv4([192, 0, 2, 8]), NAMEREQD, Err(-2));
        reverse(&ipv4([192, 0, 2, 10]), NAMEREQD, Err(-3));

        dcpu32_user::write(1, b"POSIX DNS over 9P complete
").unwrap();
        0
    }
}
