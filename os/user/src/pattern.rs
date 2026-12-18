//! Byte-oriented pattern matching for POSIX fnmatch and the shell.

use crate::encoding::case::CaseMapping;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use crate::{encoding::Charmap, locale_data::classes::{Class, ClassRecord, NamedClass}};

pub(crate) mod collating;

pub const FNM_PATHNAME: u32 = 1 << 0;
pub const FNM_NOESCAPE: u32 = 1 << 1;
pub const FNM_PERIOD: u32 = 1 << 2;
pub const FNM_CASEFOLD: u32 = 1 << 4;
pub const FNM_IGNORECASE: u32 = FNM_CASEFOLD;
pub const FNM_NOMATCH: i32 = 1;

/// Match a POSIX pattern in the C locale. The slices omit any C terminators.
pub fn fnmatch(pattern: &[u8], string: &[u8], flags: u32) -> bool {
    fnmatch_with_classes(pattern, string, flags, portable_class)
}

pub fn fnmatch_with_classes(pattern: &[u8], string: &[u8], flags: u32, classes: ClassLookup) -> bool {
    Pattern::posix(pattern, flags).with_classes(classes).matches(string)
}

/// A shell pattern with one quote bit per byte. Slicing retains the quote offset.
#[derive(Clone, Copy)]
pub struct Pattern<'a> {
    text: &'a [u8],
    quoted: &'a [u8],
    offset: usize,
    flags: u32,
    classes: PatternClasses,
}

impl<'a> Pattern<'a> {
    pub(crate) fn posix(text: &'a [u8], flags: u32) -> Self {
        Self { text, quoted: &[], offset: 0, flags, classes: PatternClasses::Lookup(portable_class) }
    }

    #[inline]
    pub fn new(text: &'a [u8], quoted: &'a [u8]) -> Self {
        Self { text, quoted, offset: 0, flags: FNM_NOESCAPE, classes: PatternClasses::Lookup(portable_class) }
    }

    pub fn with_classes(self, classes: ClassLookup) -> Self {
        Self { classes: PatternClasses::Lookup(classes), ..self }
    }

    pub fn with_ctype(self, ctype: PatternCtype) -> Self {
        Self { classes: PatternClasses::Locale(ctype), ..self }
    }

    fn class(&self, name: &[u8]) -> Option<ByteClass> {
        match self.classes {
            PatternClasses::Lookup(lookup) => lookup(name),
            PatternClasses::Locale(ctype) => ctype.class(name),
        }
    }

    #[inline]
    pub fn unquoted(&self, at: usize) -> bool {
        let at = self.offset + at;
        self.quoted.get(at / 8).is_none_or(|bits| bits & (1 << (at % 8)) == 0)
    }

    #[inline]
    pub fn slice(self, start: usize, end: usize) -> Self {
        Self { text: &self.text[start..end], offset: self.offset + start, ..self }
    }

    #[inline]
    pub fn bytes(self) -> &'a [u8] {
        self.text
    }

    #[inline]
    pub fn might_expand(&self) -> bool {
        self.text.iter().enumerate().any(|(at, &byte)| {
            matches!(byte, b'*' | b'?' | b'[') && self.unquoted(at)
        })
    }

    #[inline]
    pub fn has_wildcard(&self) -> bool {
        self.text.iter().enumerate().any(|(at, &byte)| {
            self.unquoted(at) && (matches!(byte, b'*' | b'?')
                || (byte == b'[' && self.bracket(at + 1, 0).is_some()))
        })
    }

    fn special(&self, at: usize, byte: u8) -> bool {
        self.text.get(at) == Some(&byte) && self.unquoted(at)
    }

    fn literal(&self, at: usize) -> Option<(u8, usize)> {
        let byte = *self.text.get(at)?;
        if byte == b'\\' && self.flags & FNM_NOESCAPE == 0 {
            Some((*self.text.get(at + 1)?, at + 2))
        } else {
            Some((byte, at + 1))
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn filename(self) -> Self {
        Self { flags: self.flags | FNM_PERIOD, ..self }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn pathname_component(self, start: usize, end: usize) -> Self {
        let component = self.slice(start, end);
        // A quoted slash still separates pathname components.
        if self.text.get(end) == Some(&b'/') && self.flags & FNM_NOESCAPE == 0
            && component.text.iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1
        {
            return self.slice(start, end - 1);
        }
        component
    }

    /// Return the literal bytes of a path component if it has no active wildcard.
    /// An incomplete escape represents a pattern that cannot match a name.
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn component(self, dest: &mut [u8]) -> Component<'a> {
        let (mut at, mut len) = (0, 0);
        while at < self.text.len() {
            if self.unquoted(at) && (matches!(self.text[at], b'*' | b'?')
                || (self.text[at] == b'[' && self.bracket(at + 1, 0).is_some()))
            {
                return Component::Wildcard(self);
            }
            let Some((byte, next)) = self.literal(at) else { return Component::NoMatch; };
            if let Some(slot) = dest.get_mut(len) {
                *slot = byte;
            }
            len += 1;
            at = next;
        }
        if len <= dest.len() { Component::Literal(len) } else { Component::LongLiteral(self, len) }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn literal_bytes(self) -> impl Iterator<Item = u8> + 'a {
        let mut at = 0;
        core::iter::from_fn(move || {
            let (byte, next) = self.literal(at)?;
            at = next;
            Some(byte)
        })
    }

    fn leading_period(&self, input: &[u8], at: usize) -> bool {
        self.flags & FNM_PERIOD != 0 && input.get(at) == Some(&b'.')
            && (at == 0 || (self.flags & FNM_PATHNAME != 0 && input[at - 1] == b'/'))
    }

    fn wildcard(&self, input: &[u8], at: usize) -> bool {
        input.get(at).is_some_and(|&byte| byte != b'/' || self.flags & FNM_PATHNAME == 0)
            && !self.leading_period(input, at)
    }

    fn any_case(&self, value: u8, accepts: impl Fn(u8) -> bool) -> bool {
        accepts(value) || (self.flags & FNM_CASEFOLD != 0 && value.is_ascii_alphabetic()
            && accepts(value ^ 0x20))
    }

    pub fn matches(&self, input: &[u8]) -> bool {
        let (mut pattern, mut text) = (0, 0);
        let mut star = None;
        loop {
            if self.special(pattern, b'*') && !self.leading_period(input, text) {
                pattern += 1;
                star = Some((pattern, text));
                continue;
            }
            if pattern == self.text.len() && text == input.len() {
                return true;
            }
            if let Some(((atom, next), &value)) = self.literal(pattern).zip(input.get(text)) {
                let wildcard = self.wildcard(input, text);
                let bracket = if self.special(pattern, b'[') {
                    self.bracket(pattern + 1, value).map(|(end, hit)| (end, hit && wildcard))
                } else {
                    None
                };
                let (end, matched) = bracket.unwrap_or_else(|| {
                    let hit = if self.special(pattern, b'?') {
                        wildcard
                    } else {
                        self.any_case(value, |value| atom == value)
                    };
                    (next, hit)
                });
                if matched {
                    pattern = end;
                    text += 1;
                    continue;
                }
            }
            // Only the latest star needs to grow. Earlier stars can leave
            // the intervening literal segment at its first viable match.
            let Some((resume, consumed)) = star else { return false; };
            if !self.wildcard(input, consumed) {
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
                matched |= self.any_case(value, |value| (start..=end).contains(&value));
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
        let (byte, next) = self.literal(at)?;
        let literal = || Some((Some(byte), self.any_case(value, |value| byte == value), next));
        if !self.special(at, b'[') {
            return literal();
        }
        let kind = self.text.get(at + 1).copied().filter(|kind| {
            matches!(kind, b':' | b'.' | b'=') && self.unquoted(at + 1)
        });
        let Some(kind) = kind else { return literal(); };
        let start = at + 2;
        let mut end = start;
        while !(self.special(end, kind) && self.special(end + 1, b']')) {
            end = self.literal(end)?.1;
        }
        if kind == b':' {
            let class = self.class(&self.text[start..end])?;
            return Some((None, self.any_case(value, |byte| class.contains(byte)), end + 2));
        }
        let (symbol, after) = self.literal(start)?;
        (after == end).then(|| {
            ((kind == b'.').then_some(symbol), self.any_case(value, |value| symbol == value), end + 2)
        })
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) enum Component<'a> {
    Literal(usize),
    LongLiteral(Pattern<'a>, usize),
    Wildcard(Pattern<'a>),
    NoMatch,
}

pub type ClassLookup = fn(&[u8]) -> Option<ByteClass>;

#[derive(Clone, Copy)]
enum PatternClasses {
    Lookup(ClassLookup),
    Locale(PatternCtype),
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) type WideClass = fn(u32, bool) -> i32;

/// Character classes and encoding selected for an individual expansion.
#[derive(Clone, Copy)]
pub struct PatternCtype(CtypeKind);

#[derive(Clone, Copy)]
enum CtypeKind {
    Portable,
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Builtin(Charmap, fn(&[u8]) -> Option<WideClass>),
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Installed(Charmap, &'static ClassRecord<'static>),
}

impl PatternCtype {
    pub const PORTABLE: Self = Self(CtypeKind::Portable);

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn new(
        map: Charmap, record: Option<&'static ClassRecord<'static>>, builtin: fn(&[u8]) -> Option<WideClass>,
    ) -> Self {
        match record {
            Some(record) => Self(CtypeKind::Installed(map, record)),
            None if matches!(map, Charmap::Latin1 | Charmap::Ascii) => Self::PORTABLE,
            None => Self(CtypeKind::Builtin(map, builtin)),
        }
    }

    pub fn is_multibyte(self) -> bool {
        match self.0 {
            CtypeKind::Portable => false,
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            CtypeKind::Builtin(map, _) | CtypeKind::Installed(map, _) => map == Charmap::Utf8,
        }
    }

    pub fn case_mapping(self) -> CaseMapping {
        match self.0 {
            CtypeKind::Portable => CaseMapping::PORTABLE,
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            CtypeKind::Builtin(map, _) => CaseMapping::new(map, None),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            CtypeKind::Installed(map, record) => CaseMapping::new(map, Some(*record)),
        }
    }

    pub(crate) fn class(self, name: &[u8]) -> Option<ByteClass> {
        match self.0 {
            CtypeKind::Portable => portable_class(name),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            CtypeKind::Builtin(map, lookup) => Some(ByteClass(ByteClassKind::Wide(map, lookup(name)?))),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            CtypeKind::Installed(map, record) => ByteClass::installed(name, map, *record),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ByteClass(ByteClassKind);

#[derive(Clone, Copy)]
enum ByteClassKind {
    Portable(fn(u8) -> bool),
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Wide(Charmap, WideClass),
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Installed(Charmap, ClassRecord<'static>, Class),
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Named(Charmap, NamedClass<'static>),
}

impl ByteClass {
    pub fn contains(self, byte: u8) -> bool {
        match self.0 {
            ByteClassKind::Portable(class) => class(byte),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Wide(map, class) => map.decode_byte(byte).is_some_and(|ch| wide_contains(map, class, ch)),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Installed(map, record, class) =>
                map.decode_byte(byte).is_some_and(|ch| record.contains(ch as u32, class)),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Named(map, class) =>
                map.decode_byte(byte).is_some_and(|ch| class.contains(ch as u32)),
        }
    }

    pub fn contains_scalar(self, character: char) -> bool {
        match self.0 {
            ByteClassKind::Portable(class) => u8::try_from(character as u32).is_ok_and(class),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Wide(map, class) => wide_contains(map, class, character),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Installed(_, record, class) => record.contains(character as u32, class),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Named(_, class) => class.contains(character as u32),
        }
    }

    /// Visit the characters in this class once in codeset order.
    pub fn try_for_each_scalar<E>(self, visit: impl FnMut(char) -> Result<(), E>) -> Result<(), E> {
        match self.0 {
            ByteClassKind::Portable(class) => (0..=u8::MAX).filter(|&value| class(value))
                .map(char::from).try_for_each(visit),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Wide(Charmap::Utf8, _) => {
                let mut visit = visit;
                (0..=127).map(char::from).filter(|&ch| self.contains_scalar(ch)).try_for_each(&mut visit)?;
                for (start, end) in crate::encoding::case::property_ranges() {
                    if char::from_u32(start).is_some_and(|ch| self.contains_scalar(ch)) {
                        (start..=end).filter_map(char::from_u32).try_for_each(&mut visit)?;
                    }
                }
                Ok(())
            }
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Wide(charmap, _) => (0..=u8::MAX).filter_map(|byte| charmap.decode_byte(byte))
                .filter(|&ch| self.contains_scalar(ch)).try_for_each(visit),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Installed(_, record, class) => record.members(class).try_for_each(visit),
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            ByteClassKind::Named(_, class) => class.members().try_for_each(visit),
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn installed(name: &[u8], map: Charmap, record: ClassRecord<'static>) -> Option<Self> {
        if let Some(class) = Class::named(name) {
            Some(Self(ByteClassKind::Installed(map, record, class)))
        } else {
            record.named.iter().find(|class| class.name == name)
                .map(|class| Self(ByteClassKind::Named(map, class)))
        }
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn wide_contains(map: Charmap, class: WideClass, character: char) -> bool {
    let code = character as u32;
    class(code, !character.is_ascii() && map.unicode(code)) != 0
}

pub fn portable_class(name: &[u8]) -> Option<ByteClass> {
    character_class(name).map(|test| ByteClass(ByteClassKind::Portable(test)))
}

/// Look up a single-byte POSIX character class in the C locale.
pub fn character_class(name: &[u8]) -> Option<fn(u8) -> bool> {
    Some(match name {
        b"alnum" => |byte| byte.is_ascii_alphanumeric(),
        b"alpha" => |byte| byte.is_ascii_alphabetic(),
        b"blank" => |byte| matches!(byte, b' ' | b'\t'),
        b"cntrl" => |byte| byte.is_ascii_control(),
        b"digit" => |byte| byte.is_ascii_digit(),
        b"graph" => |byte| byte.is_ascii_graphic(),
        b"lower" => |byte| byte.is_ascii_lowercase(),
        b"print" => |byte| byte.is_ascii_graphic() || byte == b' ',
        b"punct" => |byte| byte.is_ascii_punctuation(),
        b"space" => |byte| matches!(byte, b' ' | b'\t'..=b'\r'),
        b"upper" => |byte| byte.is_ascii_uppercase(),
        b"xdigit" => |byte| byte.is_ascii_hexdigit(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pathname_and_period_restrict_wildcards() {
        let both = FNM_PATHNAME | FNM_PERIOD;
        assert!(fnmatch(b"*", b"a/b", 0));
        assert!(!fnmatch(b"*", b"a/b", FNM_PATHNAME));
        assert!(!fnmatch(b"a?b", b"a/b", FNM_PATHNAME));
        assert!(!fnmatch(b"a[/]b", b"a/b", FNM_PATHNAME));
        assert!(fnmatch(b"*/?", b"a/b", FNM_PATHNAME));
        assert!(fnmatch(b"*/*", b"dir/.name", FNM_PERIOD));
        assert!(!fnmatch(b"*/*", b"dir/.name", both));
        assert!(!fnmatch(b"*.*", b".name", both));
        assert!(!fnmatch(b"[!a]*", b".name", both));
        assert!(fnmatch(b"*?[!a]", b"a.", both));
        assert!(!fnmatch(b"*?[!a]", b".a", both));
        assert!(fnmatch(br"*/\.*", b"dir/.name", both));
        assert!(fnmatch(b"*/.*", b"dir/.name", both));
    }

    #[test]
    fn quoting_applies_inside_and_outside_brackets() {
        assert!(fnmatch(br"a\*", b"a*", 0));
        assert!(!fnmatch(br"a\*", b"a*", FNM_NOESCAPE));
        assert!(fnmatch(br"a\*", br"a\bc", FNM_NOESCAPE));
        assert!(fnmatch(br"[\]]", b"]", 0));
        assert!(fnmatch(br"[!\-]", b"a", 0));
        assert!(!fnmatch(br"[!\-]", b"-", 0));
        assert!(fnmatch(b"[a", b"[a", 0));
        assert!(fnmatch(br"a\/b", b"a/b", FNM_PATHNAME));
    }

    #[test]
    fn casefold_tries_both_cases_without_rewriting_ranges() {
        assert!(fnmatch(b"FILE.[a-z]", b"file.Q", FNM_CASEFOLD));
        assert!(!fnmatch(b"FILE.[a-z]", b"file.Q", 0));
        assert!(fnmatch(b"[Z-a]", b"z", FNM_IGNORECASE));
        assert!(fnmatch(b"[Z-a]", b"_", FNM_IGNORECASE));
        assert!(fnmatch(b"[[:upper:]]", b"x", FNM_CASEFOLD));
        assert!(fnmatch(b"[[=X=]]", b"x", FNM_CASEFOLD));
        assert!(!fnmatch(b"[!A]", b"a", FNM_CASEFOLD));
    }
}
