//! Records from the guest /etc/protocols database.
pub(crate) struct Entry<'a> {
    pub name: &'a [u8],
    pub number: i32,
    pub aliases: &'a [u8],
}

pub(crate) fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty())
}

pub(crate) fn parse(text: &[u8]) -> Option<Entry<'_>> {
    if text.contains(&0) { return None; }
    let mut fields = words(text);
    let name = fields.next()?;
    let digits = fields.next()?;
    if !digits.iter().all(u8::is_ascii_digit) { return None; }
    let number = core::str::from_utf8(digits).ok()?.parse().ok()?;
    let after_number = digits.as_ptr() as usize - text.as_ptr() as usize + digits.len();
    Some(Entry { name, number, aliases: &text[after_number..] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_decimal_numbers_and_optional_aliases() {
        let entry = parse(b"  tcp\t006  TCP  tcp-v4 ").unwrap();
        assert_eq!((entry.name, entry.number), (&b"tcp"[..], 6));
        assert!(words(entry.aliases).eq([&b"TCP"[..], b"tcp-v4"]));
        assert!(words(parse(b"ip 0").unwrap().aliases).next().is_none());
        for invalid in [b"".as_slice(), b"only-name", b"name -1", b"name 2147483648", b"a\0b 6"] {
            assert!(parse(invalid).is_none());
        }
    }
}
