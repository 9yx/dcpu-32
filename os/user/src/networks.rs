//! Named IPv4 network numbers, with one octet per dotted component.
use crate::protocols::{parse_numbered, Entry};

pub(crate) fn parse(text: &[u8]) -> Option<Entry<'_, u32>> {
    parse_numbered(text, |address| {
        let mut number = 0u32;
        for (index, octet) in address.split(|&b| b == b'.').enumerate() {
            if index >= 4 || !octet.iter().all(u8::is_ascii_digit) { return None; }
            let byte = core::str::from_utf8(octet).ok()?.parse::<u8>().ok()?;
            number = (number << 8) | u32::from(byte);
        }
        Some(number)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packs_dotted_components_as_a_host_order_number() {
        for (line, value) in [(b"n 127".as_slice(), 127), (b"n 172.16", 0xac10),
                              (b"n 192.0.2", 0xc00002), (b"n 255.255.255.255", u32::MAX)] {
            assert_eq!(parse(line).unwrap().number, value);
        }
        for line in [b"n 256".as_slice(), b"n 1..2", b"n 1.2.3.4.5", b"n +1", b"n 1."] {
            assert!(parse(line).is_none());
        }
    }
}
