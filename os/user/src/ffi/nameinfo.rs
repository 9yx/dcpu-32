//! Reentrant reverse lookup in the guest namespace.
use core::{ffi::{c_char, c_int}, net::{IpAddr, Ipv4Addr, Ipv6Addr}, ptr};
use super::{
    inet::{AddressText, AF_INET, AF_INET6},
    netdb::{lookup, resolve_error, EAI_BADFLAGS, EAI_FAMILY, EAI_NONAME,},
    resolver::Resolver,
};
use crate::{hosts, services, EOVERFLOW};

const NUMERICHOST: i32 = 1;
const NUMERICSERV: i32 = 2;
const NOFQDN: i32 = 4;
const NAMEREQD: i32 = 8;
const DGRAM: i32 = 16;
const NUMERICSCOPE: i32 = 32;

struct Output { address: *mut c_char, size: u32 }

impl Output {
    fn requested(&self) -> bool { !self.address.is_null() && self.size != 0 }

    fn put(&self, bytes: &[u8]) -> Result<(), u32> {
        if bytes.len() >= self.size as usize { return Err(EOVERFLOW); }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), self.address.cast(), bytes.len());
            self.address.add(bytes.len()).write(0);
        }
        Ok(())
    }
}

fn put_name(name: &[u8], key: IpAddr, flags: i32, out: &Output) -> Result<(), u32> {
    if flags & NOFQDN != 0 && name.contains(&b'.') {
        let identity = crate::utsname::uname()?;
        return out.put(hosts::local_name(name, key, identity.nodename()));
    }
    out.put(name)
}

fn node_name(ip: IpAddr, scope: u32, flags: i32, out: &Output) -> Result<(), i32> {
    if flags & NUMERICHOST == 0 {
        if let Some(key) = hosts::lookup_address(ip) {
            let found = lookup(b"/etc/hosts", |line| {
                let Some(name) = hosts::name(line, key) else { return Ok(false); };
                put_name(name, key, flags, out)?;
                Ok(true)
            }).map_err(resolve_error)?;
            if found { return Ok(()); }
            match Resolver::configured()?.reverse(key) {
                Ok(name) => return put_name(name.to_text(&mut [0; 255]), key, flags, out).map_err(resolve_error),
                Err(EAI_NONAME) => (),
                Err(error) => return Err(error),
            }
        }
        if flags & NAMEREQD != 0 { return Err(EAI_NONAME); }
    }
    let text = if scope == 0 {
        AddressText::format(format_args!("{ip}"))
    } else {
        let interface = (flags & NUMERICSCOPE == 0 && matches!(ip, IpAddr::V6(ip) if ip.is_unicast_link_local()))
            .then(|| crate::socket::network_interface().ok().flatten()).flatten();
        match interface.filter(|info| info.index() == scope) {
            Some(info) => {
                let name = core::str::from_utf8(info.name()).unwrap();
                AddressText::format(format_args!("{ip}%{name}"))
            }
            None => AddressText::format(format_args!("{ip}%{scope}")),
        }
    };
    out.put(text.bytes()).map_err(resolve_error)
}

fn service_name(port: u16, flags: i32, out: &Output) -> Result<(), i32> {
    let transport = if flags & DGRAM != 0 { b"udp" } else { b"tcp" };
    if flags & NUMERICSERV == 0 && lookup(b"/etc/services", |line| {
        let Some(entry) = services::parse(line) else { return Ok(false); };
        if entry.port != port || entry.protocol != transport { return Ok(false); }
        out.put(entry.name)?;
        Ok(true)
    }).map_err(resolve_error)? { return Ok(()); }
    out.put(AddressText::format(format_args!("{port}")).bytes()).map_err(resolve_error)
}

/// # Safety
/// address must contain the indicated socket address and requested outputs must be writable.
#[no_mangle]
pub unsafe extern "C" fn getnameinfo(address: *const u8, len: u32, node: *mut c_char, nlen: u32,
    service: *mut c_char, slen: u32, flags: c_int) -> c_int {
    if flags & !(NUMERICHOST | NUMERICSERV | NOFQDN | NAMEREQD | DGRAM | NUMERICSCOPE) != 0 {
        return EAI_BADFLAGS;
    }
    if address.is_null() || len < 2 { return EAI_FAMILY; }
    let family = i32::from(unsafe { address.cast::<u16>().read_unaligned() });
    let (ip, scope) = match family {
        AF_INET if len >= 16 => (IpAddr::V4(Ipv4Addr::from(unsafe { address.add(4).cast::<[u8; 4]>().read() })), 0),
        AF_INET6 if len >= 28 => (IpAddr::V6(Ipv6Addr::from(unsafe { address.add(8).cast::<[u8; 16]>().read() })),
            unsafe { address.add(24).cast::<u32>().read_unaligned() }),
        _ => return EAI_FAMILY,
    };
    let port = u16::from_be(unsafe { address.add(2).cast::<u16>().read_unaligned() });
    let node = Output { address: node, size: nlen };
    let service = Output { address: service, size: slen };
    if !node.requested() && !service.requested() { return EAI_NONAME; }
    if node.requested() {
        if let Err(code) = node_name(ip, scope, flags, &node) { return code; }
    }
    if service.requested() {
        if let Err(code) = service_name(port, flags, &service) { return code; }
    }
    0
}
