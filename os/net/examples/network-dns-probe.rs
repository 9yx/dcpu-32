//! Exercise the guest getaddrinfo ABI through Ethernet and the 9P resolver configuration.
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

    unsafe extern "C" {
        fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const AddrInfo, out: *mut *mut AddrInfo) -> i32;
        fn freeaddrinfo(list: *mut AddrInfo);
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
        assert_eq!(info.family, family);
        assert_eq!(info.socket_type, 1);
        assert_eq!(info.protocol, 6);
        assert!(info.next.is_null());
        let addr = unsafe { slice::from_raw_parts(info.address, info.length as usize) };
        let offset = if family == 2 { 4 } else { 8 };
        assert_eq!(&addr[2..4], &[0, 80]);
        assert_eq!(&addr[offset..offset + expected.len()], expected);
        assert_eq!(unsafe { CStr::from_ptr(info.canonical) }, canonical);
        unsafe { freeaddrinfo(list) };
    }

    extern "C" fn ipv6_lookup(_: *mut c_void) -> *mut c_void {
        check(c"v6.test", 10, 2, &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9], c"v6.test");
        ptr::null_mut()
    }

    fn run() -> i32 {
        const CANONNAME: i32 = 2;
        const ADDRCONFIG: i32 = 32;
        check(c"files.test", 2, CANONNAME | ADDRCONFIG, &[10, 77, 0, 77], c"files.test");
        let mut missing = ptr::null_mut();
        let unsuited = hints(10, ADDRCONFIG);
        assert_eq!(unsafe { getaddrinfo(c"files.test".as_ptr(), ptr::null(), &unsuited, &mut missing) }, -2);
        dcpu32_user::write(1, b"POSIX DNS ready
").unwrap();

        check(c"Alias.TEST.", 2, CANONNAME, &[192, 0, 2, 5], c"node.test");
        let mut thread = 0;
        unsafe {
            assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), ipv6_lookup, ptr::null_mut()), 0);
            assert_eq!(dcpu32_user::ffi::pthread_join(thread, ptr::null_mut()), 0);
        }
        let ipv4 = hints(2, 0);
        assert_eq!(unsafe { getaddrinfo(c"missing.test".as_ptr(), ptr::null(), &ipv4, &mut missing) }, -2);
        assert!(missing.is_null());
        check(c"large.test", 2, CANONNAME, &[192, 0, 2, 9], c"large.test");

        dcpu32_user::write(1, b"POSIX DNS over 9P complete
").unwrap();
        0
    }
}
