//! Terminfo $<...> delay markers between output bytes.

const MAX_DELAY_US: u32 = 30_000_000;

pub enum Part<'a> {
    Bytes(&'a [u8]),
    Delay { micros: u32, mandatory: bool },
}

pub fn parts(mut bytes: &[u8], lines: u32) -> impl Iterator<Item = Part<'_>> {
    core::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        let next = bytes.iter().enumerate().find_map(|(offset, &byte)| {
            if byte == b'$' {
                marker(&bytes[offset..], lines).map(|value| (offset, value))
            } else {
                None
            }
        });
        if let Some((0, (length, micros, mandatory))) = next {
            bytes = &bytes[length..];
            return Some(Part::Delay { micros, mandatory });
        }
        let end = next.map_or(bytes.len(), |(offset, _)| offset);
        let (text, rest) = bytes.split_at(end);
        bytes = rest;
        Some(Part::Bytes(text))
    })
}

fn marker(bytes: &[u8], lines: u32) -> Option<(usize, u32, bool)> {
    let rest = bytes.strip_prefix(b"$<")?;
    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let mut micros = rest[..digits].iter().fold(0u32, |value, &byte| {
        value.saturating_mul(10).saturating_add(u32::from(byte - b'0'))
    }).saturating_mul(1000);
    let mut tail = &rest[digits..];
    let mut fraction = 0;
    if let Some(rest) = tail.strip_prefix(b".") {
        fraction = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        for (&byte, place) in rest[..fraction].iter().zip([100, 10, 1]) {
            micros = micros.saturating_add(u32::from(byte - b'0') * place);
        }
        tail = &rest[fraction..];
    }
    if digits + fraction == 0 {
        return None;
    }
    let mut mandatory = false;
    let mut multiply = false;
    loop {
        match tail.first() {
            Some(b'/') if !mandatory => mandatory = true,
            Some(b'*') if !multiply => multiply = true,
            Some(b'>') => {
                let scale = if multiply { lines } else { 1 };
                return Some((bytes.len() - tail.len() + 1, micros.saturating_mul(scale).min(MAX_DELAY_US), mandatory));
            }
            _ => return None,
        }
        tail = &tail[1..];
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn splits_padding_and_preserves_malformed_markers() {
        let mut bytes = std::vec::Vec::new();
        let mut delays = std::vec::Vec::new();
        for part in parts(b"a$<1.234*/>b$<.2>c$<x>d$<4**>e", 3) {
            match part {
                Part::Bytes(text) => bytes.extend_from_slice(text),
                Part::Delay { micros, mandatory } => delays.push((micros, mandatory)),
            }
        }
        assert_eq!(bytes, b"abc$<x>d$<4**>e");
        assert_eq!(delays, [(3702, true), (200, false)]);
        assert_eq!(marker(b"$<999999999999*>", u32::MAX).unwrap().1, MAX_DELAY_US);
    }
}
