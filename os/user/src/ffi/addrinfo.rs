//! Forward address resolution over the guest file namespace.
use core::{ffi::{c_char, CStr}, mem, net::{IpAddr, Ipv4Addr, Ipv6Addr}, ptr};
use super::{
    inet::{AF_INET, AF_INET6},
    netdb::{lookup, resolve_error, EAI_BADFLAGS, EAI_FAMILY, EAI_NONAME, EAI_SERVICE, EAI_SOCKTYPE},
    resolver::{self, Resolver},
};
use crate::{allocator::{allocate, release, ALIGN}, dns::RecordType, hosts, protocols::words, services, socket::{SOCK_DGRAM, SOCK_STREAM}, ENOMEM};

const PASSIVE: i32 = 1;
const CANONNAME: i32 = 2;
const NUMERICHOST: i32 = 4;
const V4MAPPED: i32 = 8;
const ALL: i32 = 16;
const ADDRCONFIG: i32 = 32;
const NUMERICSERV: i32 = 1024;

#[repr(C)]
pub struct AddrInfo {
    flags: i32, family: i32, kind: i32, protocol: i32,
    len: u32, address: *mut u8, canonical: *mut c_char, next: *mut AddrInfo,
}

#[derive(Default)]
struct List { head: *mut AddrInfo, tail: *mut AddrInfo }

impl Drop for List {
    fn drop(&mut self) { unsafe { freeaddrinfo(self.head) }; }
}

impl List {
    fn append(&mut self, ip: IpAddr, scope: u32, port: u16, kind: i32, protocol: i32, canonical: Option<&[u8]>) -> Result<(), u32> {
        let canonical = canonical.filter(|_| self.head.is_null());
        let (family, len) = if ip.is_ipv4() { (AF_INET, 16) } else { (AF_INET6, 28) };
        let size = mem::size_of::<AddrInfo>() + len + canonical.map_or(0, |s| s.len() + 1);
        let entry = allocate(size, ALIGN).cast::<AddrInfo>();
        if entry.is_null() { return Err(ENOMEM); }
        // Keep the address and optional canonical name in the individually freeable node.
        unsafe {
            let address = entry.add(1).cast::<u8>();
            address.write_bytes(0, len);
            address.cast::<u16>().write(family as u16);
            address.add(2).cast::<u16>().write(port.to_be());
            match ip {
                IpAddr::V4(v4) => address.add(4).cast::<[u8; 4]>().write(v4.octets()),
                IpAddr::V6(v6) => {
                    address.add(8).cast::<[u8; 16]>().write(v6.octets());
                    address.add(24).cast::<u32>().write(scope);
                }
            }
            let name = canonical.map_or(ptr::null_mut(), |s| {
                let p = address.add(len);
                p.copy_from_nonoverlapping(s.as_ptr(), s.len());
                p.add(s.len()).write(0);
                p.cast()
            });
            entry.write(AddrInfo { flags: 0, family, kind, protocol, len: len as u32, address, canonical: name, next: ptr::null_mut() });
            if self.tail.is_null() { self.head = entry; } else { (*self.tail).next = entry; }
            self.tail = entry;
        }
        Ok(())
    }
}

/// # Safety
/// list must be null or a valid sublist returned by getaddrinfo.
#[no_mangle]
pub unsafe extern "C" fn freeaddrinfo(mut list: *mut AddrInfo) {
    while !list.is_null() {
        let next = unsafe { (*list).next };
        unsafe { release(list.cast()) };
        list = next;
    }
}

struct Transport { kind: i32, protocol: i32, name: &'static [u8], port: Option<u16> }

fn transports(kind: i32, proto: i32, service: Option<&[u8]>, flags: i32) -> Result<[Transport; 2], i32> {
    let mut choices = [
        Transport { kind: SOCK_STREAM, protocol: 6, name: b"tcp", port: None },
        Transport { kind: SOCK_DGRAM, protocol: 17, name: b"udp", port: None },
    ];
    let allowed = |t: &Transport| (kind == 0 || kind == t.kind) && (proto == 0 || proto == t.protocol);
    if !choices.iter().any(allowed) { return Err(EAI_SOCKTYPE); }
    let numeric = match service {
        None => Some(0),
        Some(s) if !s.is_empty() && s.iter().all(u8::is_ascii_digit) =>
            Some(core::str::from_utf8(s).unwrap().parse().map_err(|_| EAI_SERVICE)?),
        _ if flags & NUMERICSERV != 0 => return Err(EAI_NONAME),
        _ => None,
    };
    if let Some(port) = numeric {
        for t in choices.iter_mut().filter(|t| allowed(t)) { t.port = Some(port); }
    } else {
        let service = service.unwrap();
        lookup(b"/etc/services", |line| {
            if let Some(entry) = services::parse(line) {
                if entry.name == service || words(entry.aliases).any(|s| s == service) {
                    for t in choices.iter_mut().filter(|t| allowed(t) && t.name == entry.protocol) {
                        t.port.get_or_insert(entry.port);
                    }
                }
            }
            Ok(choices.iter().filter(|t| allowed(t)).all(|t| t.port.is_some()))
        }).map_err(resolve_error)?;
        if choices.iter().all(|t| t.port.is_none()) { return Err(EAI_SERVICE); }
    }
    Ok(choices)
}

fn numeric_node(node: &[u8]) -> Result<Option<(IpAddr, u32)>, i32> {
    if let Some(address) = hosts::numeric(node) {
        return Ok(Some(address));
    }
    let Some(percent) = node.iter().position(|&byte| byte == b'%') else { return Ok(None); };
    let (IpAddr::V6(address), 0) = hosts::numeric(&node[..percent]).ok_or(EAI_NONAME)? else {
        return Err(EAI_NONAME);
    };
    if !address.is_unicast_link_local() {
        return Err(EAI_NONAME);
    }
    let interface = crate::socket::network_interface().map_err(resolve_error)?
        .filter(|info| info.name() == &node[percent + 1..]).ok_or(EAI_NONAME)?;
    Ok(Some((address.into(), interface.index())))
}

fn resolve(node: Option<&[u8]>, service: Option<&[u8]>, hints: Option<&AddrInfo>) -> Result<List, i32> {
    let (mut family, kind, proto, flags) = hints.map_or((0,0,0,0), |h| (h.family,h.kind,h.protocol,h.flags));
    if flags & !(PASSIVE|CANONNAME|NUMERICHOST|V4MAPPED|ALL|ADDRCONFIG|NUMERICSERV) != 0 { return Err(EAI_BADFLAGS); }
    if !matches!(family, 0 | AF_INET | AF_INET6) { return Err(EAI_FAMILY); }
    if node.is_none() && service.is_none() { return Err(EAI_NONAME); }
    let ipv4 = flags & ADDRCONFIG == 0 || (family != AF_INET6 || flags & V4MAPPED != 0)
        && resolver::family_configured(AF_INET)?;
    let ipv6 = flags & ADDRCONFIG == 0 || family != AF_INET && resolver::family_configured(AF_INET6)?;
    family = match (family, ipv4, ipv6) {
        (AF_INET, false, _) | (AF_INET6, _, false) | (0, false, false) => return Err(EAI_NONAME),
        (0, true, false) => AF_INET,
        (0, false, true) => AF_INET6,
        _ => family,
    };
    let choices = transports(kind, proto, service, flags)?;
    let mapped = family == AF_INET6 && flags & V4MAPPED != 0 && ipv4;
    let mut list = List::default();
    let mut emit = |ip: IpAddr, scope: u32, name: Option<&[u8]>| {
        for t in &choices {
            if let Some(port) = t.port {
                list.append(ip, scope, port, t.kind, t.protocol, name.filter(|_| flags & CANONNAME != 0))?;
            }
        }
        Ok::<(), u32>(())
    };
    match node {
        None => {
            if family != AF_INET {
                let ip = if flags & PASSIVE != 0 { Ipv6Addr::UNSPECIFIED } else { Ipv6Addr::LOCALHOST };
                emit(ip.into(), 0, None).map_err(resolve_error)?;
            }
            if family != AF_INET6 {
                let ip = if flags & PASSIVE != 0 { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
                emit(ip.into(), 0, None).map_err(resolve_error)?;
            }
        }
        Some(node) => if let Some((ip, scope)) = numeric_node(node)? {
            let ip = match ip {
                IpAddr::V4(v4) if mapped => IpAddr::V6(v4.to_ipv6_mapped()),
                IpAddr::V4(_) if family == AF_INET6 => return Err(EAI_NONAME),
                IpAddr::V6(_) if family == AF_INET => return Err(EAI_NONAME),
                ip => ip,
            };
            emit(ip, scope, Some(node)).map_err(resolve_error)?;
        } else {
            if flags & NUMERICHOST != 0 { return Err(EAI_NONAME); }
            let mut found = false;
            for map_v4 in [false, true] {
                if map_v4 && (!mapped || (found && flags & ALL == 0)) { break; }
                lookup(b"/etc/hosts", |line| {
                    let Some((ip, canonical)) = hosts::by_name(line, node) else { return Ok(false); };
                    let ip = match ip {
                        IpAddr::V4(v4) if map_v4 => IpAddr::V6(v4.to_ipv6_mapped()),
                        IpAddr::V4(_) if family == AF_INET6 => return Ok(false),
                        IpAddr::V6(_) if map_v4 || family == AF_INET => return Ok(false),
                        ip => ip,
                    };
                    emit(ip, 0, Some(canonical))?;
                    found = true;
                    Ok(false)
                }).map_err(resolve_error)?;
            }
            if !found {
                let dns = Resolver::configured()?;
                dns.search(node, |name, deadline| {
                    let mut found = false;
                    let mut failure = EAI_NONAME;
                    // Resolve both address families for this candidate before advancing the search.
                    for (kind, enabled) in [(RecordType::Aaaa, family != AF_INET), (RecordType::A, family != AF_INET6 || mapped)] {
                        if !enabled || matches!(kind, RecordType::A) && mapped && found && flags & ALL == 0 {
                            continue;
                        }
                        match dns.resolve(name, kind, deadline) {
                            Ok(addresses) => {
                                let mut canonical = [0; 255];
                                let canonical = addresses.canonical.to_text(&mut canonical);
                                for ip in addresses.iter() {
                                    let ip = match ip {
                                        IpAddr::V4(v4) if mapped => IpAddr::V6(v4.to_ipv6_mapped()),
                                        ip => ip,
                                    };
                                    emit(ip, 0, Some(canonical)).map_err(resolve_error)?;
                                    found = true;
                                }
                            }
                            Err(EAI_NONAME) => (),
                            Err(error) => failure = error,
                        }
                    }
                    if found { Ok(()) } else { Err(failure) }
                })?;
            }
        },
    }
    if list.head.is_null() { Err(EAI_NONAME) } else { Ok(list) }
}

/// # Safety
/// Optional strings must be NUL-terminated, hints initialized, and result writable.
#[no_mangle]
pub unsafe extern "C" fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const AddrInfo, result: *mut *mut AddrInfo) -> i32 {
    if result.is_null() { return EAI_NONAME; }
    unsafe { result.write(ptr::null_mut()) };
    let text = |p: *const c_char| (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_bytes());
    match resolve(text(node), text(service), unsafe { hints.as_ref() }) {
        Ok(mut list) => { unsafe { result.write(mem::take(&mut list.head)) }; 0 }
        Err(e) => e,
    }
}
