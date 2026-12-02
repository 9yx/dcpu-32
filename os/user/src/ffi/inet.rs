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

pub(super) const AF_INET: c_int = 2;
pub(super) const AF_INET6: c_int = 10;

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

pub(super) struct AddressText {
    bytes: [u8; 64],
    len: usize,
}

impl AddressText {
    pub(super) fn format(args: fmt::Arguments<'_>) -> Self {
        let mut text = Self { bytes: [0; 64], len: 0 };
        text.write_fmt(args).expect("numeric address and scope fit in 64 bytes");
        text
    }

    pub(super) fn bytes(&self) -> &[u8] { &self.bytes[..self.len] }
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
    let text = AddressText::format(format_args!("{addr}"));
    if text.len >= capacity as usize {
        failure(ENOSPC as c_int);
        return ptr::null();
    }
    unsafe {
        ptr::copy_nonoverlapping(text.bytes.as_ptr(), dst.cast(), text.len);
        dst.add(text.len).write(0);
    }
    dst
}

fn network_number(text: &str) -> Option<u32> {
    let mut parts = text.split('.').peekable();
    let mut result = 0;
    let mut bits_left = 32;
    while let Some(part) = parts.next() {
        let (digits, radix) = if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (hex, 16)
        } else if part.starts_with('0') {
            (part, 8)
        } else {
            (part, 10)
        };
        if !digits.as_bytes().first()?.is_ascii_hexdigit() {
            return None;
        }
        let value = u32::from_str_radix(digits, radix).ok()?;
        if parts.peek().is_none() {
            return (value <= (u32::MAX >> (32 - bits_left))).then_some(result | value);
        }
        if bits_left == 8 || value > 255 {
            return None;
        }
        bits_left -= 8;
        result |= value << bits_left;
    }
    None
}

/// # Safety
/// src must point to a readable NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_addr(src: *const c_char) -> u32 {
    unsafe { CStr::from_ptr(src) }.to_str().ok()
        .and_then(network_number).map(u32::to_be).unwrap_or(u32::MAX)
}

#[repr(C)]
pub struct InAddr {
    pub s_addr: u32,
}

static mut IPV4_TEXT: [c_char; 16] = [0; 16];

/// # Safety
/// Callers must serialize access to the shared result buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_ntoa(address: InAddr) -> *mut c_char {
    unsafe { __dcpu32_inet_ntoa_word(address.s_addr) }
}

/// # Safety
/// Callers must serialize access to the shared result buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __dcpu32_inet_ntoa_word(address: u32) -> *mut c_char {
    let text = ptr::addr_of_mut!(IPV4_TEXT).cast();
    unsafe { inet_ntop(AF_INET, ptr::addr_of!(address).cast(), text, 16).cast_mut() }
}
