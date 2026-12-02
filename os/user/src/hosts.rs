//! Reverse host lookup rules independent of the namespace transport.
use core::net::{IpAddr, Ipv6Addr};
use crate::protocols::words;

pub(crate) fn lookup_address(ip: IpAddr) -> Option<IpAddr> {
    match ip {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED) => None,
        IpAddr::V6(v6) if !v6.is_loopback() => Some(v6.to_ipv4().map(IpAddr::V4).unwrap_or(ip)),
        _ => Some(ip),
    }
}

pub(crate) fn name(line: &[u8], key: IpAddr) -> Option<&[u8]> {
    if line.contains(&0) { return None; }
    let mut fields = words(line);
    let ip = core::str::from_utf8(fields.next()?).ok()?.parse::<IpAddr>().ok()?;
    if ip == key { fields.next() } else { None }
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
