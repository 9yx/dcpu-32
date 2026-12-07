//! Translate route netlink messages to the interface and route table used for packets.
use super::*;
use dcpu32_user::{netlink::*, EEXIST, ENODEV, EOPNOTSUPP, ESRCH};
use smoltcp::{iface::Route, wire::IpCidr};

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn align(n: usize) -> usize {
    (n + 3) & !3
}
fn family(ip: IpAddress) -> u8 {
    match ip {
        IpAddress::Ipv4(_) => 2,
        IpAddress::Ipv6(_) => 10,
    }
}
fn octets(ip: IpAddress) -> ([u8; 16], usize) {
    match ip {
        IpAddress::Ipv4(a) => {
            let mut b = [0; 16];
            b[..4].copy_from_slice(&a.octets());
            (b, 4)
        }
        IpAddress::Ipv6(a) => (a.octets(), 16),
    }
}
fn ip(fam: u8, b: &[u8]) -> Result<IpAddress, u32> {
    match (fam, b.len()) {
        (2, 4) => Ok(Ipv4Addr::new(b[0], b[1], b[2], b[3]).into()),
        (10, 16) => Ok(Ipv6Addr::from(<[u8; 16]>::try_from(b).unwrap()).into()),
        _ => Err(EINVAL),
    }
}
fn network(cidr: IpCidr) -> IpCidr {
    let (mut b, n) = octets(cidr.address());
    for (i, v) in b[..n].iter_mut().enumerate() {
        *v &= 0xffu8
            .checked_shl(8 - (usize::from(cidr.prefix_len()).saturating_sub(i * 8).min(8) as u32))
            .unwrap_or(0);
    }
    IpCidr::new(
        ip(family(cidr.address()), &b[..n]).unwrap(),
        cidr.prefix_len(),
    )
}
struct Reply<'a> {
    bytes: &'a mut [u8],
    end: usize,
    seq: u32,
    port: u32,
}
impl Reply<'_> {
    fn push(&mut self, data: &[u8]) -> Result<(), u32> {
        let end = self.end.checked_add(data.len()).ok_or(ENOBUFS)?;
        self.bytes
            .get_mut(self.end..end)
            .ok_or(ENOBUFS)?
            .copy_from_slice(data);
        self.end = end;
        Ok(())
    }
    fn attr(&mut self, id: u16, value: &[u8]) -> Result<(), u32> {
        let len = 4 + value.len();
        self.push(&(len as u16).to_le_bytes())?;
        self.push(&id.to_le_bytes())?;
        self.push(value)?;
        self.push(&[0; 3][..align(len) - len])
    }
    fn ip_attr(&mut self, id: u16, addr: IpAddress) -> Result<(), u32> {
        let (b, n) = octets(addr);
        self.attr(id, &b[..n])
    }
    fn msg(
        &mut self,
        t: u16,
        flags: u16,
        body: &[u8],
        attrs: impl FnOnce(&mut Self) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let start = self.end;
        self.push(&[0; 4])?;
        self.push(&t.to_le_bytes())?;
        self.push(&flags.to_le_bytes())?;
        self.push(&self.seq.to_le_bytes())?;
        self.push(&self.port.to_le_bytes())?;
        self.push(body)?;
        attrs(self)?;
        let len = self.end - start;
        self.bytes[start..start + 4].copy_from_slice(&(len as u32).to_le_bytes());
        self.push(&[0; 3][..align(len) - len])
    }
    fn link(&mut self, iface: &Interface, identity: InterfaceInfo, mtu: usize, loopback: Option<bool>, flags: u16) -> Result<(), u32> {
        let index = identity.index();
        let mut info = [0; 16];
        let (kind, state_flags): (u16, u32) = match loopback {
            Some(true) => (772, 0x10049), Some(false) => (772, 8), None => (1, 0x1043),
        };
        info[2..4].copy_from_slice(&kind.to_le_bytes());
        info[4..8].copy_from_slice(&index.to_le_bytes());
        info[8..12].copy_from_slice(&state_flags.to_le_bytes());
        let mut name = [0; 16];
        name[..identity.name().len()].copy_from_slice(identity.name());
        self.msg(RTM_NEWLINK, flags, &info, |r| {
            r.attr(3, &name[..identity.name().len() + 1])?;
            r.attr(4, &(mtu as u32).to_le_bytes())?;
            if loopback.is_some() { r.attr(1, &[0; 6])?; } else { r.attr(1, iface.hardware_addr().as_bytes())?; }
            r.attr(16, &[if loopback == Some(false) { 2 } else { 6 }])
        })
    }
    fn address(&mut self, kind: u16, index: u32, cidr: IpCidr, flags: u16) -> Result<(), u32> {
        let address = cidr.address();
        let mut info = [0; 8];
        info[0] = family(address);
        info[1] = cidr.prefix_len();
        info[2] = 0x80;
        info[3] = if matches!(address,IpAddress::Ipv6(a) if a.is_unicast_link_local()) {
            253
        } else {
            0
        };
        info[4..8].copy_from_slice(&index.to_le_bytes());
        self.msg(kind, flags, &info, |r| {
            r.ip_attr(1, address)?;
            r.ip_attr(2, address)
        })
    }
    fn route(
        &mut self,
        kind: u16,
        index: u32,
        cidr: IpCidr,
        gateway: Option<IpAddress>,
        flags: u16,
    ) -> Result<(), u32> {
        let mut body = [0; 12];
        body[0] = family(cidr.address());
        body[1] = cidr.prefix_len();
        body[4] = 254;
        body[5] = if gateway.is_some() { 4 } else { 2 };
        body[6] = if gateway.is_some() { 0 } else { 253 };
        body[7] = 1;
        self.msg(kind, flags, &body, |r| {
            if cidr.prefix_len() != 0 {
                r.ip_attr(1, cidr.address())?;
            }
            if let Some(g) = gateway {
                r.ip_attr(5, g)?;
            }
            r.attr(4, &index.to_le_bytes())
        })
    }
}
fn attr(mut b: &[u8], id: u16) -> Result<Option<&[u8]>, u32> {
    let mut found = None;
    while !b.is_empty() {
        if b.len() < 4 {
            return Err(EINVAL);
        }
        let n = usize::from(u16_at(b, 0));
        if n < 4 || n > b.len() {
            return Err(EINVAL);
        }
        if u16_at(b, 2) == id {
            if found.is_some() {
                return Err(EINVAL);
            }
            found = Some(&b[4..n]);
        }
        b = b.get(align(n)..).unwrap_or_default();
    }
    Ok(found)
}
fn supported_attrs(mut bytes: &[u8], allowed: &[u16]) -> Result<(), u32> {
    while !bytes.is_empty() {
        if bytes.len() < 4 {
            return Err(EINVAL);
        }
        let length = usize::from(u16_at(bytes, 0));
        if length < 4 || length > bytes.len() {
            return Err(EINVAL);
        }
        if !allowed.contains(&u16_at(bytes, 2)) {
            return Err(EOPNOTSUPP);
        }
        bytes = bytes.get(align(length)..).unwrap_or_default();
    }
    Ok(())
}
pub(super) fn exchange(
    iface: &mut Interface,
    sessions: &mut Sessions,
    identity: InterfaceInfo,
    mtu: usize,
    loopback: &mut Option<bool>,
    request: &[u8],
    reply: &mut [u8],
) -> Result<usize, u32> {
    // Prefix belongs to the authenticated POSIX broker. The sender's nlmsg_pid is opaque.
    if request.len() < 24 {
        return Err(EINVAL);
    }
    let mode = u32_at(request, 0);
    if mode & !(1 | ROUTE_NOTIFY) != 0 { return Err(EINVAL); }
    let admin = mode & 1 != 0;
    let (prefix, payload) = reply.split_at_mut_checked(if mode & ROUTE_NOTIFY != 0 { ROUTE_REPLY_PREFIX } else { 0 }).ok_or(ENOBUFS)?;
    let port = u32_at(request, 4);
    let h = &request[8..];
    let n = u32_at(h, 0) as usize;
    if n < 16 || n > h.len() || h.len() > align(n) {
        return Err(EINVAL);
    }
    let h = &h[..n];
    let kind = u16_at(h, 4);
    let flags = u16_at(h, 6);
    let body = &h[16..];
    let dump = matches!(kind, RTM_GETLINK | RTM_GETADDR | RTM_GETROUTE)
        && flags & NLM_F_DUMP == NLM_F_DUMP;
    let multi = if dump { NLM_F_MULTI } else { 0 };
    let index = identity.index();
    let mut r = Reply {
        bytes: payload,
        end: 0,
        seq: u32_at(h, 8),
        port,
    };
    enum Change { Link, Address(IpCidr), Route(IpCidr, IpAddress) }
    let mut change = None;
    let action = (|| {
        if flags & NLM_F_REQUEST == 0 {
            return Err(EINVAL);
        }
        let fam = *body.first().ok_or(EINVAL)?;
        match kind {
            RTM_GETLINK => {
                if !dump && (body.len() < 16 || u32_at(body, 4) != index) {
                    return Err(ENODEV);
                }
                r.link(iface, identity, mtu, *loopback, multi)?;
            }
            RTM_NEWLINK if loopback.is_some() => {
                if !admin { return Err(EPERM); }
                if body.len() < 16 { return Err(EINVAL); }
                if u32_at(body, 4) != index { return Err(ENODEV); }
                supported_attrs(&body[16..], &[])?;
                let change_mask = u32_at(body, 12);
                if change_mask & !1 != 0 { return Err(EOPNOTSUPP); }
                if change_mask & 1 != 0 {
                    let up = u32_at(body, 8) & 1 != 0;
                    if up && *loopback == Some(false) {
                        let defaults = [
                            IpCidr::new(Ipv4Addr::LOCALHOST.into(), 8),
                            IpCidr::new(Ipv6Addr::LOCALHOST.into(), 128),
                        ];
                        let mut result = Ok(());
                        iface.update_ip_addrs(|addresses| {
                            let missing = defaults.iter().filter(|cidr| !addresses.contains(cidr)).count();
                            if missing > addresses.capacity() - addresses.len() {
                                result = Err(dcpu32_user::ENOSPC);
                                return;
                            }
                            for cidr in defaults {
                                if !addresses.contains(&cidr) { addresses.push(cidr).unwrap(); }
                            }
                        });
                        result?;
                        sessions.set_listen_addresses(iface.ip_addrs());
                    }
                    if *loopback != Some(up) { change = Some(Change::Link); }
                    *loopback = Some(up);
                }
            }
            RTM_GETADDR if dump => {
                for cidr in iface.ip_addrs() {
                    let address = cidr.address();
                    if fam != 0 && fam != family(address) {
                        continue;
                    }
                    r.address(RTM_NEWADDR, index, *cidr, multi)?;
                }
            }
            RTM_NEWADDR | RTM_DELADDR => {
                if !admin {
                    return Err(EPERM);
                }
                if body.len() < 8
                    || !matches!(fam, 2 | 10)
                    || body[1] > if fam == 2 { 32 } else { 128 }
                {
                    return Err(EINVAL);
                }
                if u32_at(body, 4) != index {
                    return Err(ENODEV);
                }
                let a = &body[8..];
                supported_attrs(a, &[1, 2])?;
                let local = attr(a, 2)?;
                let peer = attr(a, 1)?;
                if local.is_some() && peer.is_some() && local != peer {
                    return Err(EOPNOTSUPP);
                }
                let address = ip(fam, local.or(peer).ok_or(EINVAL)?)?;
                if !address.is_unicast() {
                    return Err(EINVAL);
                }
                let cidr = IpCidr::new(address, body[1]);
                let existing = iface.ip_addrs().iter().position(|c| c.address() == address);
                if (existing.is_none() || kind == RTM_DELADDR) && sessions.has_listeners() {
                    return Err(dcpu32_user::EBUSY);
                }
                let mut result = Ok(());
                match (kind, existing) {
                    (RTM_DELADDR, Some(i)) if iface.ip_addrs()[i] == cidr => {
                        iface.update_ip_addrs(|rows| {
                            rows.remove(i);
                        })
                    }
                    (RTM_DELADDR, _) => return Err(dcpu32_user::EADDRNOTAVAIL),
                    (_, Some(i)) if flags & 0x100 != 0 && flags & 0x200 == 0 => {
                        iface.update_ip_addrs(|rows| rows[i] = cidr)
                    }
                    (_, Some(_)) => return Err(EEXIST),
                    (_, None) if flags & 0x400 != 0 => {
                        iface.update_ip_addrs(|rows| result = rows.push(cidr).map_err(|_| ENOBUFS))
                    }
                    _ => return Err(dcpu32_user::EADDRNOTAVAIL),
                }
                result?;
                change = Some(Change::Address(cidr));
                sessions.set_listen_addresses(iface.ip_addrs());
            }
            RTM_GETROUTE if !dump => {
                if body.len() < 12 || !matches!(fam, 2 | 10) {
                    return Err(EINVAL);
                }
                let dst = ip(fam, attr(&body[12..], 1)?.ok_or(EINVAL)?)?;
                let host = IpCidr::new(dst, if fam == 2 { 32 } else { 128 });
                let mut best = None;
                if !iface.ip_addrs().iter().any(|cidr| cidr.contains_addr(&dst)) {
                    iface.routes_mut().update(|rows| {
                        best = rows
                            .iter()
                            .filter(|row| row.cidr.contains_addr(&dst))
                            .max_by_key(|row| row.cidr.prefix_len())
                            .map(|r| r.via_router)
                    });
                    if best.is_none() {
                        return Err(dcpu32_user::ENETUNREACH);
                    }
                }
                r.route(RTM_NEWROUTE, index, host, best, 0)?;
            }
            RTM_GETROUTE if dump => {
                for cidr in iface.ip_addrs() {
                    if fam == 0 || fam == family(cidr.address()) {
                        r.route(RTM_NEWROUTE, index, network(*cidr), None, multi)?;
                    }
                }
                let mut result = Ok(());
                iface.routes_mut().update(|routes| {
                    for row in routes.iter() {
                        if fam == 0 || fam == family(row.cidr.address()) {
                            result = result.and_then(|_| {
                                r.route(RTM_NEWROUTE, index, row.cidr, Some(row.via_router), multi)
                            });
                        }
                    }
                });
                result?;
            }
            RTM_NEWROUTE | RTM_DELROUTE => {
                if !admin {
                    return Err(EPERM);
                }
                if body.len() < 12
                    || !matches!(fam, 2 | 10)
                    || body[1] > if fam == 2 { 32 } else { 128 }
                {
                    return Err(EINVAL);
                }
                if !matches!(body[4], 0 | 254)
                    || body[2] != 0
                    || body[3] != 0
                    || !matches!(body[7], 0 | 1)
                {
                    return Err(EOPNOTSUPP);
                }
                let a = &body[12..];
                supported_attrs(a, &[1, 4, 5, 15])?;
                if let Some(oif) = attr(a, 4)? {
                    if oif != index.to_le_bytes() {
                        return Err(ENODEV);
                    }
                }
                if let Some(table) = attr(a, 15)? {
                    if table != 254u32.to_le_bytes() {
                        return Err(EOPNOTSUPP);
                    }
                }
                let zero = [0; 16];
                let dst = ip(
                    fam,
                    attr(a, 1)?.unwrap_or(&zero[..if fam == 2 { 4 } else { 16 }]),
                )?;
                let cidr = IpCidr::new(dst, body[1]);
                if network(cidr) != cidr {
                    return Err(EINVAL);
                }
                let via = attr(a, 5)?.map(|b| ip(fam, b)).transpose()?;
                if via.is_some_and(|g| {
                    g.is_unspecified()
                        || g.is_multicast()
                        || !iface.ip_addrs().iter().any(|c| c.contains_addr(&g))
                }) {
                    return Err(EINVAL);
                }
                let mut res = Ok(());
                iface.routes_mut().update(|rows| {
                    let existing = rows.iter().position(|row| row.cidr == cidr);
                    res = (|| {
                        if kind == RTM_DELROUTE {
                            let i = existing.ok_or(ESRCH)?;
                            if via.is_some_and(|g| g != rows[i].via_router) {
                                return Err(ESRCH);
                            }
                            change = Some(Change::Route(cidr, rows[i].via_router));
                            rows.remove(i);
                            return Ok(());
                        }
                        let route = Route {
                            cidr,
                            via_router: via.ok_or(EOPNOTSUPP)?,
                            preferred_until: None,
                            expires_at: None,
                        };
                        if let Some(i) = existing {
                            if flags & 0x200 != 0 || flags & 0x100 == 0 {
                                return Err(EEXIST);
                            }
                            rows[i] = route;
                        } else {
                            if flags & 0x400 == 0 {
                                return Err(ESRCH);
                            }
                            rows.push(route).map_err(|_| ENOBUFS)?;
                        }
                        change = Some(Change::Route(cidr, route.via_router));
                        Ok(())
                    })();
                });
                res?;
            }
            _ => return Err(EOPNOTSUPP),
        }
        if dump {
            r.msg(NLMSG_DONE, multi, &0i32.to_le_bytes(), |_| Ok(()))?;
        }
        Ok(())
    })();
    let ack = action.err().map_or_else(
        || {
            if flags & NLM_F_ACK != 0 && !dump {
                Some(0)
            } else {
                None
            }
        },
        |e| Some(-(e as i32)),
    );
    if let Some(code) = ack {
        if code != 0 {
            r.end = 0;
        }
        r.msg(NLMSG_ERROR, 0, &code.to_le_bytes(), |r| {
            r.push(if code == 0 { &h[..16] } else { h })
        })?;
    }
    if !prefix.is_empty() {
        prefix[..4].copy_from_slice(&(r.end as u32).to_le_bytes());
        r.seq = 0;
        r.port = 0;
        let group = match change {
            Some(Change::Link) => {
                r.link(iface, identity, mtu, *loopback, 0)?;
                RTMGRP_LINK
            }
            Some(Change::Address(cidr)) => {
                r.address(kind, index, cidr, 0)?;
                if family(cidr.address()) == 2 { RTMGRP_IPV4_IFADDR } else { RTMGRP_IPV6_IFADDR }
            }
            Some(Change::Route(cidr, gateway)) => {
                r.route(kind, index, cidr, Some(gateway), 0)?;
                if family(cidr.address()) == 2 { RTMGRP_IPV4_ROUTE } else { RTMGRP_IPV6_ROUTE }
            }
            None => 0,
        };
        prefix[4..].copy_from_slice(&group.to_le_bytes());
    }
    Ok(prefix.len() + r.end)
}
