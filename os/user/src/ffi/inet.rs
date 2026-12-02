//! Text and network-byte representations for the guest Internet address families.
use core::{
    ffi::{c_char, c_int, c_void, CStr},
    fmt::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    ptr,
};

use super::failure;
use crate::{EAFNOSUPPORT, ENOSPC};

#[unsafe(export_name = "in6addr_any")]
pub static IN6ADDR_ANY: [u8; 16] = Ipv6Addr::UNSPECIFIED.octets();

#[unsafe(export_name = "in6addr_loopback")]
pub static IN6ADDR_LOOPBACK: [u8; 16] = Ipv6Addr::LOCALHOST.octets();

const AF_INET: c_int = 2;
const AF_INET6: c_int = 10;

/// # Safety
/// For a supported family, src is a C string and dst holds the family’s address.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_pton(family: c_int, src: *const c_char, dst: *mut c_void) -> c_int {
    if !matches!(family, AF_INET | AF_INET6) {
        return failure(EAFNOSUPPORT as c_int) as c_int;
    }
    let Ok(text) = unsafe { CStr::from_ptr(src) }.to_str() else { return 0 };
    match family {
        AF_INET => {
            let Ok(addr) = text.parse::<Ipv4Addr>() else { return 0 };
            unsafe { dst.cast::<[u8; 4]>().write(addr.octets()) };
        }
        _ => {
            let Ok(addr) = text.parse::<Ipv6Addr>() else { return 0 };
            unsafe { dst.cast::<[u8; 16]>().write(addr.octets()) };
        }
    }
    1
}

struct AddressText {
    bytes: [u8; 46],
    len: usize,
}

impl Write for AddressText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.len + text.len();
        self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// # Safety
/// For a supported family, src holds its address and dst has capacity writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_ntop(
    family: c_int, src: *const c_void, dst: *mut c_char, capacity: u32,
) -> *const c_char {
    let addr = match family {
        AF_INET => IpAddr::V4(Ipv4Addr::from(unsafe { src.cast::<[u8; 4]>().read() })),
        AF_INET6 => IpAddr::V6(Ipv6Addr::from(unsafe { src.cast::<[u8; 16]>().read() })),
        _ => {
            failure(EAFNOSUPPORT as c_int);
            return ptr::null();
        }
    };
    let mut text = AddressText { bytes: [0; 46], len: 0 };
    if write!(text, "{addr}").is_err() || text.len >= capacity as usize {
        failure(ENOSPC as c_int);
        return ptr::null();
    }
    unsafe {
        ptr::copy_nonoverlapping(text.bytes.as_ptr(), dst.cast(), text.len);
        dst.add(text.len).write(0);
    }
    dst
}
