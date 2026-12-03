//! POSIX message formatting, independent of the output destinations.

pub(crate) const ALL: u8 = 0b11111;

pub(crate) fn selection(verbosity: &[u8]) -> u8 {
    let mut mask = 0;
    for name in verbosity.split(|&byte| byte == b':') {
        mask |= match name {
            b"label" => 1 << 0,
            b"severity" => 1 << 1,
            b"text" => 1 << 2,
            b"action" => 1 << 3,
            b"tag" => 1 << 4,
            _ => return ALL,
        };
    }
    mask
}

pub(crate) fn valid_label(label: &[u8]) -> bool {
    let Some(separator) = label.iter().position(|&b| b == b':') else { return false; };
    let second = &label[separator + 1..];
    separator <= 10 && second.len() <= 14 && !second.contains(&b':')
}

/// Build a message without allocating or limiting the length of its text.
pub(crate) fn format(components: [Option<&[u8]>; 5], mask: u8) -> [&[u8]; 11] {
    let [label, severity, text, action, tag] =
        core::array::from_fn(|index| components[index].filter(|_| mask & (1 << index) != 0));
    let tail = action.is_some() || tag.is_some();
    let any = label.is_some() || severity.is_some() || text.is_some() || tail;
    [
        label.unwrap_or_default(),
        if label.is_some() && (severity.is_some() || text.is_some() || tail) { b": " } else { b"" },
        severity.unwrap_or_default(),
        if severity.is_some() && (text.is_some() || tail) { b": " } else { b"" },
        text.unwrap_or_default(),
        if text.is_some() && tail { b"\n" } else { b"" },
        if action.is_some() { b"TO FIX: " } else { b"" },
        action.unwrap_or_default(),
        if action.is_some() && tag.is_some() { b" " } else { b"" },
        tag.unwrap_or_default(),
        if any { b"\n" } else { b"" },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbosity_selects_components_in_display_order_and_rejects_malformed_lists() {
        let message = [
            Some(b"XSI:cat".as_slice()), Some(b"ERROR"), Some(b"illegal option"),
            Some(b"retry"), Some(b"XSI:cat:001"),
        ];
        assert_eq!(
            format(message, ALL).concat(),
            b"XSI:cat: ERROR: illegal option\nTO FIX: retry XSI:cat:001\n",
        );
        assert_eq!(
            format(message, selection(b"action:text:severity")).concat(),
            b"ERROR: illegal option\nTO FIX: retry\n",
        );
        for malformed in [b"".as_slice(), b"text:", b":text", b"text::tag", b"text:unknown"] {
            assert_eq!(selection(malformed), ALL);
        }
        assert_eq!(format([None; 5], ALL).concat(), b"");
        assert!(valid_label(b"1234567890:12345678901234"));
        assert!(!valid_label(b"12345678901:src"));
        assert!(!valid_label(b"src:123456789012345"));
        assert!(!valid_label(b"src:other:field"));
    }
}
