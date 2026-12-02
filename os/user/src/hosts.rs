//! Internet address parsing and host database rules independent of the namespace transport.
use core::net::{IpAddr, Ipv6Addr};
use crate::protocols::words;

pub(crate) fn lookup_address(ip: IpAddr) -> Option<IpAddr> {
    match ip {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED) => None,
        IpAddr::V6(v6) if !v6.is_loopback() => Some(v6.to_ipv4().map(IpAddr::V4).unwrap_or(ip)),
        _ => Some(ip),
    }
}

pub(crate) fn record(line: &[u8]) -> Option<(IpAddr, &[u8], impl Iterator<Item = &[u8]>)> {
    if line.contains(&0) { return None; }
    let mut fields = words(line);
    let ip = core::str::from_utf8(fields.next()?).ok()?.parse::<IpAddr>().ok()?;
    Some((ip, fields.next()?, fields))
}

pub(crate) fn numeric(node: &[u8]) -> Option<(IpAddr, u32)> {
    let text = core::str::from_utf8(node).ok()?;
    if let Some((ip, zone)) = text.split_once('%') {
        if !zone.bytes().all(|b| b.is_ascii_digit()) { return None; }
        Some((IpAddr::V6(ip.parse().ok()?), zone.parse().ok()?))
    } else { Some((text.parse().ok()?, 0)) }
}

pub(crate) fn by_name<'a>(line: &'a [u8], node: &[u8]) -> Option<(IpAddr, &'a [u8])> {
    let (ip, canonical, mut aliases) = record(line)?;
    let matches = canonical.eq_ignore_ascii_case(node) || aliases.any(|s| s.eq_ignore_ascii_case(node));
    matches.then_some((ip, canonical))
}

pub(crate) fn name(line: &[u8], key: IpAddr) -> Option<&[u8]> {
    let (ip, name, _) = record(line)?;
    (ip == key).then_some(name)
}

pub(crate) fn local_name<'a>(name: &'a [u8], key: IpAddr, hostname: &[u8]) -> &'a [u8] {
    let Some(dot) = name.iter().position(|&b| b == b'.') else { return name; };
    let local_domain = hostname.iter().position(|&b| b == b'.')
        .is_some_and(|p| hostname[p..].eq_ignore_ascii_case(&name[dot..]));
    if key.is_loopback() || local_domain || hostname.eq_ignore_ascii_case(name) {
        &name[..dot]
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_aliases_and_numeric_ipv6_zones() {
        let v6 = "fe80::a".parse().unwrap();
        assert_eq!(numeric(b"fe80::a%42"), Some((v6, 42)));
        for input in [b"fe80::a%-1".as_slice(), b"::1%", b"127.0.0.1%2", b"::%4294967296"] {
            assert!(numeric(input).is_none());
        }
        let line = b"fe80::a host.example first second";
        assert_eq!(by_name(line, b"SECOND"), Some((v6, b"host.example".as_slice())));
        assert!(by_name(line, b"third").is_none());
    }

    #[test]
    fn shortens_only_local_names_and_normalizes_embedded_addresses() {
        let v4 = "192.0.2.1".parse().unwrap();
        for text in ["::ffff:192.0.2.1", "::192.0.2.1"] {
            assert_eq!(lookup_address(text.parse().unwrap()), Some(v4));
        }
        assert_eq!(lookup_address("::".parse().unwrap()), None);
        let canonical = name(b"192.0.2.1 node.local alias", v4).unwrap();
        assert_eq!(local_name(canonical, v4, b"other.LOCAL"), b"node");
        assert_eq!(local_name(canonical, v4, b"other.example"), canonical);
        assert!(name(b"invalid host", v4).is_none());
    }
}
