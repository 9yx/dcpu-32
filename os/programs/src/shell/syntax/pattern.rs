//! Selection of a prefix or suffix for shell parameter expansion.
pub(in crate::shell) use dcpu32_user::pattern::Pattern;

pub(super) fn shell_pattern<'a>(text: &'a [u8], quoted: &'a [u8]) -> Pattern<'a> {
    let pattern = Pattern::new(text, quoted);
    #[cfg(target_arch = "dcpu32")]
    let pattern = pattern.with_classes(dcpu32_user::ffi::locale_byte_class);
    pattern
}

pub(super) fn remove<'b>(pattern: Pattern<'_>, value: &'b [u8], prefix: bool, longest: bool) -> &'b [u8] {
    if !pattern.has_wildcard() {
        return if prefix { value.strip_prefix(pattern.bytes()) } else { value.strip_suffix(pattern.bytes()) }
            .unwrap_or(value);
    }
    for index in 0..=value.len() {
        let len = if longest { value.len() - index } else { index };
        let (matched, rest) = if prefix {
            value.split_at(len)
        } else {
            let (rest, matched) = value.split_at(value.len() - len);
            (matched, rest)
        };
        if pattern.matches(matched) {
            return rest;
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_uses_quote_bits_and_c_locale_bracket_elements() {
        let plain = [0; 16];
        assert!(Pattern::new(b"a*?z", &plain).matches(b"a/bcz"));
        assert!(!Pattern::new(b"a*?z", &plain).matches(b"az"));
        assert!(Pattern::new(b"a*", &[0b10]).matches(b"a*"));
        assert!(!Pattern::new(b"a*", &[0b10]).matches(b"abc"));
        assert!(Pattern::new(b"[", &plain).matches(b"["));
        assert!(Pattern::new(b"[]]", &plain).matches(b"]"));
        assert!(Pattern::new(b"[a-z]", &plain).matches(b"q"));
        assert!(!Pattern::new(b"[a-z]", &plain).matches(b"A"));
        assert!(Pattern::new(b"[a-z]", &[0b00100]).matches(b"-"));
        assert!(Pattern::new(b"[!a-z]", &plain).matches(b"/"));
        assert!(Pattern::new(b"[[:digit:]]", &plain).matches(b"7"));
        assert!(!Pattern::new(b"[[:digit:]]", &plain).matches(b"x"));
        assert!(Pattern::new(b"[[=x=]]", &plain).matches(b"x"));
        assert!(Pattern::new(b"[[.a.]-[.c.]]", &plain).matches(b"b"));
    }

    #[test]
    fn many_stars_do_not_create_exponential_backtracking() {
        let mut text = [b'a'; 160];
        for index in (0..text.len()).step_by(2) {
            text[index] = b'*';
        }
        text[159] = b'b';
        assert!(!Pattern::new(&text, &[0; 20]).matches(&[b'a'; 300]));
    }
}
