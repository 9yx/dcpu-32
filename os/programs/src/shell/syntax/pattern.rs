//! Shell pattern matching in the C locale. Quote bits mark literal bytes.
#[cfg_attr(not(target_arch = "dcpu32"), allow(dead_code))]
#[derive(Clone, Copy)]
pub(in crate::shell) struct Pattern<'a> {
    text: &'a [u8],
    quoted: &'a [u8],
    offset: usize,
}

impl<'a> Pattern<'a> {
    pub(in crate::shell) fn new(text: &'a [u8], quoted: &'a [u8]) -> Self {
        Self { text, quoted, offset: 0 }
    }

    pub(in crate::shell) fn unquoted(&self, at: usize) -> bool {
        let at = self.offset + at;
        self.quoted[at / 8] & (1 << (at % 8)) == 0
    }

    pub(in crate::shell) fn slice(self, start: usize, end: usize) -> Self {
        Self { text: &self.text[start..end], offset: self.offset + start, ..self }
    }

    pub(in crate::shell) fn bytes(self) -> &'a [u8] {
        self.text
    }

    pub(in crate::shell) fn might_expand(&self) -> bool {
        self.text.iter().enumerate().any(|(at, &byte)| {
            matches!(byte, b'*' | b'?' | b'[') && self.unquoted(at)
        })
    }

    pub(in crate::shell) fn has_wildcard(&self) -> bool {
        self.text.iter().enumerate().any(|(at, &byte)| {
            self.unquoted(at) && (matches!(byte, b'*' | b'?')
                || (byte == b'[' && self.bracket(at + 1, 0).is_some()))
        })
    }

    pub(super) fn remove<'b>(&self, value: &'b [u8], prefix: bool, longest: bool) -> &'b [u8] {
        if !self.has_wildcard() {
            return if prefix { value.strip_prefix(self.text) } else { value.strip_suffix(self.text) }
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
            if self.matches(matched) {
                return rest;
            }
        }
        value
    }

    fn special(&self, at: usize, byte: u8) -> bool {
        self.text.get(at) == Some(&byte) && self.unquoted(at)
    }

    pub(in crate::shell) fn matches(&self, input: &[u8]) -> bool {
        let (mut pattern, mut text) = (0, 0);
        let mut star = None;
        loop {
            if self.special(pattern, b'*') {
                pattern += 1;
                star = Some((pattern, text));
                continue;
            }
            if pattern == self.text.len() && text == input.len() {
                return true;
            }
            if let Some((&atom, &value)) = self.text.get(pattern).zip(input.get(text)) {
                let bracket = if self.special(pattern, b'[') {
                    self.bracket(pattern + 1, value)
                } else {
                    None
                };
                let (end, matched) = bracket.unwrap_or((pattern + 1,
                    self.special(pattern, b'?') || atom == value));
                if matched {
                    pattern = end;
                    text += 1;
                    continue;
                }
            }
            // Only the latest star needs to grow. Earlier stars can leave
            // the intervening literal segment at its first viable match.
            let Some((resume, consumed)) = star else { return false; };
            if consumed == input.len() {
                return false;
            }
            pattern = resume;
            text = consumed + 1;
            star = Some((pattern, text));
        }
    }

    fn bracket(&self, mut at: usize, value: u8) -> Option<(usize, bool)> {
        let negated = self.special(at, b'!');
        at += usize::from(negated);
        let mut matched = false;
        loop {
            let (start, found, next) = self.element(at, value)?;
            if let Some(start) = start.filter(|_| {
                self.special(next, b'-') && !self.special(next + 1, b']')
            }) {
                let (end, _, after) = self.element(next + 1, value)?;
                let end = end?;
                if start > end {
                    return None;
                }
                matched |= (start..=end).contains(&value);
                at = after;
            } else {
                matched |= found;
                at = next;
            }
            if self.special(at, b']') {
                return Some((at + 1, matched != negated));
            }
        }
    }

    // A single collating element can be a range endpoint. Classes and
    // equivalence expressions match elements but are not range endpoints.
    fn element(&self, at: usize, value: u8) -> Option<(Option<u8>, bool, usize)> {
        let byte = *self.text.get(at)?;
        if !self.special(at, b'[') {
            return Some((Some(byte), byte == value, at + 1));
        }
        let kind = self.text.get(at + 1).copied().filter(|kind| {
            matches!(kind, b':' | b'.' | b'=') && self.unquoted(at + 1)
        });
        let Some(kind) = kind else { return Some((Some(byte), byte == value, at + 1)); };
        let start = at + 2;
        let end = (start..self.text.len())
            .find(|&index| self.special(index, kind) && self.special(index + 1, b']'))?;
        let name = &self.text[start..end];
        if kind == b':' {
            return Some((None, character_class(name, value)?, end + 2));
        }
        let [symbol] = name else { return None; };
        Some(((kind == b'.').then_some(*symbol), *symbol == value, end + 2))
    }
}

fn character_class(name: &[u8], byte: u8) -> Option<bool> {
    Some(match name {
        b"alnum" => byte.is_ascii_alphanumeric(),
        b"alpha" => byte.is_ascii_alphabetic(),
        b"blank" => matches!(byte, b' ' | b'\t'),
        b"cntrl" => byte.is_ascii_control(),
        b"digit" => byte.is_ascii_digit(),
        b"graph" => byte.is_ascii_graphic(),
        b"lower" => byte.is_ascii_lowercase(),
        b"print" => byte.is_ascii_graphic() || byte == b' ',
        b"punct" => byte.is_ascii_punctuation(),
        b"space" => matches!(byte, b' ' | b'\t'..=b'\r'),
        b"upper" => byte.is_ascii_uppercase(),
        b"xdigit" => byte.is_ascii_hexdigit(),
        _ => return None,
    })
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
