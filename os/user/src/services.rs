//! Records from the guest /etc/services database.
use crate::protocols::words;

pub(crate) struct Entry<'a> {
    pub name: &'a [u8],
    pub port: u16,
    pub protocol: &'a [u8],
    pub aliases: &'a [u8],
}

pub(crate) fn parse(text: &[u8]) -> Option<Entry<'_>> {
    if text.contains(&0) { return None; }
    let mut fields = words(text);
    let name = fields.next()?;
    let endpoint = fields.next()?;
    let slash = endpoint.iter().position(|&b| b == b'/')?;
    let digits = &endpoint[..slash];
    let protocol = &endpoint[slash + 1..];
    if !digits.iter().all(u8::is_ascii_digit) || protocol.is_empty() || protocol.contains(&b'/') {
        return None;
    }
    let port = core::str::from_utf8(digits).ok()?.parse().ok()?;
    let end = endpoint.as_ptr() as usize - text.as_ptr() as usize + endpoint.len();
    Some(Entry { name, port, protocol, aliases: &text[end..] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_full_port_range_and_preserves_aliases() {
        for (text, port) in [(b"svc 0/tcp".as_slice(), 0), (b"svc 65535/tcp a b", 65535)] {
            let entry = parse(text).unwrap();
            assert_eq!(entry.port, port);
            assert_eq!((entry.name, entry.protocol), (b"svc".as_slice(), b"tcp".as_slice()));
        }
        let entry = parse(b" svc\t00053/udp\talias another").unwrap();
        assert_eq!(entry.port, 53);
        assert!(words(entry.aliases).eq([b"alias".as_slice(), b"another"]));
        for text in [b"svc".as_slice(), b"s /tcp", b"s 1/", b"s +1/tcp", b"s 65536/tcp",
                     b"s 2/udp/tcp", b"s 3/tcp\0extra"] {
            assert!(parse(text).is_none());
        }
    }
}
