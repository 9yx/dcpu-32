//! Terminfo $<...> delay markers between output bytes.

const MAX_DELAY_US: u32 = 30_000_000;

pub fn emit<E>(
    mut bytes: &[u8], lines: u32, mut output: impl FnMut(u8), mut delay: impl FnMut(u32, bool) -> Result<(), E>,
) -> Result<(), E> {
    while let Some((&byte, rest)) = bytes.split_first() {
        if let Some((consumed, micros, mandatory)) = marker(bytes, lines) {
            delay(micros, mandatory)?;
            bytes = &bytes[consumed..];
        } else {
            output(byte);
            bytes = rest;
        }
    }
    Ok(())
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
        emit(b"a$<1.234*/>b$<.2>c$<x>d$<4**>e", 3, |byte| bytes.push(byte), |us, required| {
            delays.push((us, required));
            Ok::<_, ()>(())
        }).unwrap();
        assert_eq!(bytes, b"abc$<x>d$<4**>e");
        assert_eq!(delays, [(3702, true), (200, false)]);
        assert_eq!(marker(b"$<999999999999*>", u32::MAX).unwrap().1, MAX_DELAY_US);
    }
}
