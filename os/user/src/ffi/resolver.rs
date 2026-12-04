//! DNS stub using guest sockets and the process's 9P-backed resolver configuration.

use core::net::{IpAddr, Ipv4Addr, SocketAddrV4};

use crate::{
    close,
    dns::{self, Addresses, Name, RecordType, Response, QUERY_MAX},
    poll::{poll, PollFd, POLLIN, POLLOUT},
    protocols::words,
    select::Timeval,
    socket::{bind_ipv4, connect_ipv4, recv, send, setsockopt_timeval, socket, AF_INET, IPV4_UDP_PAYLOAD_MAX,
        MSG_DONTWAIT, MSG_NOSIGNAL, SOCK_CLOEXEC, SOCK_CLOFORK, SOCK_DGRAM, SOCK_STREAM, SOL_SOCKET, SO_SNDTIMEO},
    time::monotonic_micros,
    EAFNOSUPPORT, EAGAIN, EMFILE, ENFILE, ENODEV, ENOMEM,
};

use super::netdb::{lookup, resolve_error, EAI_AGAIN, EAI_FAIL, EAI_NONAME};

const DNS_PORT: u16 = 53;
const ATTEMPT_US: u64 = 750_000;
const LOOKUP_US: u64 = 3_000_000;
const TCP_MESSAGE_MAX: usize = 4096;

pub(super) fn ipv4_configured() -> Result<bool, i32> {
    match Fd::open(SOCK_DGRAM) {
        Ok(_) | Err(EMFILE | ENFILE | ENOMEM) => Ok(true),
        Err(EAFNOSUPPORT | ENODEV) => Ok(false),
        Err(error) => Err(resolve_error(error)),
    }
}

struct Fd(i32);

impl Fd {
    fn open(kind: i32) -> Result<Self, u32> {
        socket(AF_INET, kind | SOCK_CLOEXEC | SOCK_CLOFORK, 0).map(Self)
    }
}

impl Drop for Fd {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

pub(super) struct Resolver {
    servers: [Option<Ipv4Addr>; 3],
}

impl Resolver {
    pub fn configured() -> Result<Self, i32> {
        let mut servers = [None; 3];
        let mut count = 0;
        lookup(b"/etc/resolv.conf", |line| {
            let mut fields = words(line);
            if fields.next() != Some(b"nameserver".as_slice()) {
                return Ok(false);
            }
            if let Some(address) = fields.next().and_then(|text| core::str::from_utf8(text).ok())
                .and_then(|text| text.parse::<Ipv4Addr>().ok())
                .filter(|address| !address.is_unspecified() && !address.is_broadcast() && !address.is_multicast())
            {
                if !servers.contains(&Some(address)) {
                    servers[count] = Some(address);
                    count += 1;
                }
            }
            Ok(count == servers.len())
        }).map_err(resolve_error)?;
        Ok(Self { servers })
    }

    pub fn resolve(&self, name: Name, kind: RecordType) -> Result<Addresses, i32> {
        match self.lookup(name, kind)? {
            Response::Addresses(addresses) => Ok(addresses),
            _ => Err(EAI_FAIL),
        }
    }

    pub fn reverse(&self, address: IpAddr) -> Result<Name, i32> {
        match self.lookup(Name::reverse(address), RecordType::Ptr)? {
            Response::Pointer(name) => Ok(name),
            _ => Err(EAI_FAIL),
        }
    }

    fn lookup(&self, mut name: Name, kind: RecordType) -> Result<Response, i32> {
        if self.servers[0].is_none() {
            return Err(EAI_NONAME);
        }
        let deadline = now()?.saturating_add(LOOKUP_US);
        for _ in 0..8 {
            match self.attempt(name, kind, deadline)? {
                answer @ (Response::Addresses(_) | Response::Pointer(_)) => return Ok(answer),
                Response::Alias(alias) => name = alias,
                _ => return Err(EAI_FAIL),
            }
        }
        Err(EAI_FAIL)
    }

    fn attempt(&self, name: Name, kind: RecordType, deadline: u64) -> Result<Response, i32> {
        let mut failure = EAI_AGAIN;
        for _ in 0..2 {
            for address in self.servers.iter().flatten() {
                let attempt_deadline = now()?.saturating_add(ATTEMPT_US).min(deadline);
                remaining(attempt_deadline)?;
                match exchange(SocketAddrV4::new(*address, DNS_PORT), name, kind, attempt_deadline) {
                    Ok(Response::NoName) => return Err(EAI_NONAME),
                    Ok(answer @ (Response::Addresses(_) | Response::Pointer(_) | Response::Alias(_))) => return Ok(answer),
                    Ok(Response::Failure) | Err(EAI_FAIL) => failure = EAI_FAIL,
                    Ok(Response::Retry | Response::Truncated) | Err(EAI_AGAIN) => (),
                    Err(error) => return Err(error),
                }
            }
        }
        Err(failure)
    }
}

fn now() -> Result<u64, i32> {
    monotonic_micros().map_err(resolve_error)
}

fn remaining(deadline: u64) -> Result<u64, i32> {
    let micros = deadline.saturating_sub(now()?);
    if micros == 0 { Err(EAI_AGAIN) } else { Ok(micros) }
}

fn wait(fd: i32, events: i16, deadline: u64) -> Result<(), i32> {
    let micros = remaining(deadline)?;
    let mut entry = [PollFd::new(fd, events)];
    match poll(&mut entry, micros.div_ceil(1000) as i32).map_err(socket_error)? {
        0 => Err(EAI_AGAIN),
        _ => Ok(()),
    }
}

fn socket_error(error: u32) -> i32 {
    match error {
        EMFILE | ENFILE | ENOMEM => resolve_error(error),
        _ => EAI_AGAIN,
    }
}

fn exchange(peer: SocketAddrV4, name: Name, kind: RecordType, deadline: u64) -> Result<Response, i32> {
    let mut random = [0; 4];
    let length = unsafe {
        crate::transport::call_buffer(crate::protocol::GETENTROPY_BUFFER, 0, random.as_mut_ptr(), random.len())
    }.map_err(resolve_error)?;
    if length != random.len() {
        return Err(EAI_FAIL);
    }
    let id = u16::from_be_bytes([random[0], random[1]]);
    let source_port = 49152 | (u16::from_be_bytes([random[2], random[3]]) & 0x3fff);
    let mut output = [0; QUERY_MAX];
    let request = dns::query(id, name, kind, &mut output);
    let answer = udp(peer, source_port, request, deadline, |packet| dns::response(packet, id, name, kind))?;
    if matches!(answer, Response::Truncated) {
        return tcp(peer, request, deadline, |packet| dns::response(packet, id, name, kind));
    }
    Ok(answer)
}

fn udp(
    peer: SocketAddrV4, source_port: u16, request: &[u8], deadline: u64, validate: impl Fn(&[u8]) -> Option<Response>,
) -> Result<Response, i32> {
    let fd = Fd::open(SOCK_DGRAM).map_err(socket_error)?;
    bind_ipv4(fd.0, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, source_port)).map_err(socket_error)?;
    connect_ipv4(fd.0, peer).map_err(socket_error)?;
    send_bytes(fd.0, request, deadline, true)?;
    let mut packet = [0; IPV4_UDP_PAYLOAD_MAX];
    loop {
        wait(fd.0, POLLIN, deadline)?;
        let count = match recv(fd.0, &mut packet, MSG_DONTWAIT) {
            Err(EAGAIN) => continue,
            result => result.map_err(socket_error)?,
        };
        if let Some(response) = validate(&packet[..count]) {
            return Ok(response);
        }
    }
}

fn tcp(
    peer: SocketAddrV4, request: &[u8], deadline: u64, validate: impl FnOnce(&[u8]) -> Option<Response>,
) -> Result<Response, i32> {
    let fd = Fd::open(SOCK_STREAM).map_err(socket_error)?;
    let micros = remaining(deadline)?;
    setsockopt_timeval(fd.0, SOL_SOCKET, SO_SNDTIMEO, Timeval {
        tv_sec: (micros / 1_000_000) as i64,
        tv_usec: (micros % 1_000_000) as i32,
    }).map_err(socket_error)?;
    connect_ipv4(fd.0, peer).map_err(socket_error)?;
    let mut frame = [0; QUERY_MAX + 2];
    frame[..2].copy_from_slice(&(request.len() as u16).to_be_bytes());
    frame[2..2 + request.len()].copy_from_slice(request);
    send_bytes(fd.0, &frame[..request.len() + 2], deadline, false)?;
    let mut length = [0; 2];
    read_exact(fd.0, &mut length, deadline)?;
    let count = u16::from_be_bytes(length) as usize;
    let mut packet = [0; TCP_MESSAGE_MAX];
    let packet = packet.get_mut(..count).ok_or(EAI_FAIL)?;
    read_exact(fd.0, packet, deadline)?;
    match validate(packet) {
        Some(Response::Truncated) | None => Err(EAI_FAIL),
        Some(response) => Ok(response),
    }
}

fn send_bytes(fd: i32, mut bytes: &[u8], deadline: u64, packet: bool) -> Result<(), i32> {
    while !bytes.is_empty() {
        wait(fd, POLLOUT, deadline)?;
        match send(fd, bytes, MSG_DONTWAIT | MSG_NOSIGNAL) {
            Ok(0) => return Err(EAI_AGAIN),
            Ok(count) if !packet || count == bytes.len() => bytes = &bytes[count..],
            Ok(_) => return Err(EAI_FAIL),
            Err(EAGAIN) => (),
            Err(error) => return Err(socket_error(error)),
        }
    }
    Ok(())
}

fn read_exact(fd: i32, mut bytes: &mut [u8], deadline: u64) -> Result<(), i32> {
    while !bytes.is_empty() {
        wait(fd, POLLIN, deadline)?;
        match recv(fd, bytes, MSG_DONTWAIT) {
            Ok(0) => return Err(EAI_AGAIN),
            Ok(count) => bytes = &mut bytes[count..],
            Err(EAGAIN) => (),
            Err(error) => return Err(socket_error(error)),
        }
    }
    Ok(())
}
