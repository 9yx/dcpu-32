//! Match bracket expressions that can consume a whole collating element.

#[cfg(target_arch = "dcpu32")]
use crate::allocator::Buffer as Scratch;
#[cfg(not(target_arch = "dcpu32"))]
extern crate alloc;
#[cfg(not(target_arch = "dcpu32"))]
use alloc::vec::Vec as Scratch;

use super::{ByteClass, FNM_CASEFOLD, FNM_NOESCAPE, FNM_PATHNAME, Pattern};
use crate::{ENOMEM, encoding::case::CaseMapping, locale_data::{RECORD_MAX, collation::{CollationRecord, Weights}}};

#[derive(Clone, Copy)]
pub(crate) enum Term<'a> {
    Character(char),
    Symbol { start: usize, end: usize },
    Equivalent { weights: Weights<'a>, start: usize, end: usize },
    Class(ByteClass),
    Range(char, char),
}

pub(crate) enum BracketError {
    Bracket,
    Class,
    Element,
    Range,
    Resource(u32),
}

struct Bracket<'a> {
    terms: Scratch<Term<'a>>,
    negated: bool,
    end: usize,
}

fn push<T: Copy>(storage: &mut Scratch<T>, value: T) -> Result<(), u32> {
    #[cfg(target_arch = "dcpu32")]
    { storage.extend(&[value]) }
    #[cfg(not(target_arch = "dcpu32"))]
    {
        storage.try_reserve(1).map_err(|_| ENOMEM)?;
        storage.push(value);
        Ok(())
    }
}

fn frontier(length: usize) -> Result<Scratch<usize>, u32> {
    let mut storage = Scratch::new();
    #[cfg(target_arch = "dcpu32")]
    {
        const ZEROS: [usize; 64] = [0; 64];
        while storage.len() < length {
            storage.extend(&ZEROS[..(length - storage.len()).min(ZEROS.len())])?;
        }
    }
    #[cfg(not(target_arch = "dcpu32"))]
    {
        storage.try_reserve_exact(length).map_err(|_| ENOMEM)?;
        storage.resize(length, 0);
    }
    Ok(storage)
}

#[derive(Clone, Copy)]
enum Starts {
    Anchored,
    Suffix { longest: bool },
}

fn character_width(record: CollationRecord<'_>, input: &[u8]) -> usize {
    record.character(input).map_or(1, |(_, width)| width)
}

impl Pattern<'_> {
    fn has_collating_syntax(&self) -> bool {
        let mut at = 0;
        while let Some((_, next)) = self.literal(at) {
            if self.special(at, b'[')
                && self.text.get(at + 1).is_some_and(|byte| matches!(byte, b'.' | b'='))
                && self.unquoted(at + 1)
            {
                return true;
            }
            at = next;
        }
        false
    }

    #[cfg(any(test, target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn has_collating_wildcard(&self, collation: CollationRecord<'_>) -> Result<bool, u32> {
        if collation.scalar_width() > 1 || self.has_collating_syntax() {
            let mut at = 0;
            while let Some((_, next)) = self.literal(at) {
                if self.special(at, b'[') && self.locale_bracket(at + 1, collation)?.is_some() {
                    return Ok(true);
                }
                at = next;
            }
        }
        Ok(false)
    }

    /// Match using the locale's characters, collating elements and classes.
    pub fn matches_with_collation(&self, input: &[u8], collation: CollationRecord<'_>) -> Result<bool, u32> {
        self.matches_with_locale(input, collation, None)
    }

    pub(crate) fn matches_with_locale(
        &self, input: &[u8], collation: CollationRecord<'_>, case: Option<CaseMapping>,
    ) -> Result<bool, u32> {
        let case = case.filter(|case| self.flags & FNM_CASEFOLD != 0 && case.has_local_case());
        let ascii = self.text.is_ascii() && input.is_ascii();
        let byte_case = case.is_none_or(|case| ascii && case.custom_pairs().is_none());
        if byte_case && !self.has_collating_syntax() && (collation.scalar_width() == 1 || ascii)
        {
            return Ok(self.matches(input));
        }
        Ok(self.match_frontier(input, collation, Starts::Anchored, case)?[input.len()] != 0)
    }

    /// Return the byte boundary of a matching prefix or suffix. If several
    /// boundaries match, select the shortest or longest requested span.
    pub fn collating_edge(
        &self, input: &[u8], collation: CollationRecord<'_>, prefix: bool, longest: bool,
    ) -> Result<Option<usize>, u32> {
        if prefix {
            let matches = self.match_frontier(input, collation, Starts::Anchored, None)?;
            Ok(if longest {
                matches.iter().rposition(|&score| score != 0)
            } else {
                matches.iter().position(|&score| score != 0)
            })
        } else {
            let matches = self.match_frontier(input, collation, Starts::Suffix { longest }, None)?;
            let score = matches[input.len()];
            Ok((score != 0).then(|| if longest { matches.len() - score } else { score - 1 }))
        }
    }

    fn match_frontier(
        &self, input: &[u8], collation: CollationRecord<'_>, starts: Starts, case: Option<CaseMapping>,
    ) -> Result<Scratch<usize>, u32> {
        let length = input.len().checked_add(1).ok_or(ENOMEM)?;
        let mut current = frontier(length)?;
        let mut next = frontier(length)?;
        match starts {
            Starts::Anchored => current[0] = 1,
            Starts::Suffix { longest } => {
                let mut offset = 0;
                loop {
                    // A larger score represents the preferred starting
                    // offset. At an identical state it dominates other paths.
                    current[offset] = if longest { length - offset } else { offset + 1 };
                    if offset == input.len() { break; }
                    offset += character_width(collation, &input[offset..]);
                }
            }
        }

        let mut at = 0;
        while let Some((literal, end)) = self.literal(at) {
            if self.special(at, b'*') {
                for position in 0..length {
                    let score = current[position];
                    if score == 0 { continue; }
                    if self.leading_period(input, position) {
                        current[position] = 0;
                    } else if self.wildcard(input, position) {
                        let after = position + character_width(collation, &input[position..]);
                        current[after] = current[after].max(score);
                    }
                }
                at = end;
                continue;
            }

            next.fill(0);
            let bracket = if self.special(at, b'[') { self.locale_bracket(at + 1, collation)? } else { None };
            if let Some(bracket) = bracket {
                for (offset, &score) in current[..input.len()].iter().enumerate() {
                    if score == 0 || !self.wildcard(input, offset) { continue; }
                    bracket.advance(self, collation, &input[offset..], case, |width| {
                        next[offset + width] = next[offset + width].max(score);
                    });
                }
                at = bracket.end;
            } else {
                let expected = case.and_then(|case| {
                    case.decode(&self.text[end - 1..]).map(|(ch, width)| (case, ch, width))
                });
                for (offset, (&value, &score)) in input.iter().zip(current.iter()).enumerate() {
                    if score == 0 { continue; }
                    let width = if self.special(at, b'?') {
                        if !self.wildcard(input, offset) { continue; }
                        character_width(collation, &input[offset..])
                    } else if let Some((case, expected, _)) = expected {
                        let Some((actual, width)) = case.decode(&input[offset..]) else { continue; };
                        if !case.equivalent(expected, actual) { continue; }
                        width
                    } else {
                        if !self.any_case(value, |byte| byte == literal) { continue; }
                        1
                    };
                    let after = offset + width;
                    next[after] = next[after].max(score);
                }
                at = expected.map_or(end, |(_, _, width)| end - 1 + width);
            }
            core::mem::swap(&mut current, &mut next);
            if current.iter().all(|&score| score == 0) { break; }
        }
        if at != self.text.len() { current.fill(0); }
        Ok(current)
    }

    fn locale_bracket<'a>(
        &self, at: usize, collation: CollationRecord<'a>,
    ) -> Result<Option<Bracket<'a>>, u32> {
        let mut terms = Scratch::new();
        let parsed = self.visit_bracket(at, b'!', collation, |term| push(&mut terms, term));
        match parsed {
            Ok((negated, end)) => Ok(Some(Bracket { terms, negated, end })),
            Err(BracketError::Resource(error)) => Err(error),
            Err(_) => Ok(None),
        }
    }

    pub(crate) fn visit_bracket<'a>(
        &self, mut at: usize, negation: u8, collation: CollationRecord<'a>,
        mut emit: impl FnMut(Term<'a>) -> Result<(), u32>,
    ) -> Result<(bool, usize), BracketError> {
        let start = at;
        let negated = self.special(at, negation);
        at += usize::from(negated);
        loop {
            let (mut term, next) = self.locale_term(at, collation)?;
            at = next;
            if (negation == b'^' || matches!(term, Term::Character(_)))
                && self.special(at, b'-') && !self.special(at + 1, b']')
            {
                let (end, next) = self.locale_term(at + 1, collation)?;
                if let (Term::Character(start), Term::Character(end)) = (term, end) {
                    if start > end { return Err(BracketError::Range); }
                    term = Term::Range(start, end);
                    at = next;
                } else {
                    return Err(BracketError::Range);
                }
            }
            emit(term).map_err(BracketError::Resource)?;
            if self.special(at, b']') {
                if self.flags & FNM_PATHNAME != 0 && self.text[start..at].contains(&b'/') {
                    return Err(BracketError::Bracket);
                }
                return Ok((negated, at + 1));
            }
        }
    }

    fn locale_term<'a>(&self, at: usize, collation: CollationRecord<'a>) -> Result<(Term<'a>, usize), BracketError> {
        let kind = self.text.get(at + 1).copied().filter(|kind| {
            self.special(at, b'[') && matches!(kind, b':' | b'.' | b'=') && self.unquoted(at + 1)
        });
        if let Some(kind) = kind {
            let start = at + 2;
            let mut end = start;
            while !(self.special(end, kind) && self.special(end + 1, b']')) {
                end = self.literal(end).ok_or(BracketError::Bracket)?.1;
            }
            let name = &self.text[start..end];
            let term = if kind == b':' {
                Term::Class(self.class(name).ok_or(BracketError::Class)?)
            } else {
                let mut decoded = [0; RECORD_MAX];
                let key = if self.flags & FNM_NOESCAPE == 0 && name.contains(&b'\\') {
                    let mut source = start;
                    let mut length = 0;
                    while source < end {
                        let (byte, next) = self.literal(source).ok_or(BracketError::Bracket)?;
                        *decoded.get_mut(length).ok_or(BracketError::Element)? = byte;
                        source = next;
                        length += 1;
                    }
                    &decoded[..length]
                } else {
                    name
                };
                let weights = collation.primary_element(key).ok_or(BracketError::Element)?;
                if kind == b'=' {
                    Term::Equivalent { weights, start, end }
                } else if let Some((character, _)) = collation.character(key).filter(|(_, width)| *width == key.len()) {
                    Term::Character(character)
                } else {
                    Term::Symbol { start, end }
                }
            };
            Ok((term, end + 2))
        } else {
            let (_, next) = self.literal(at).ok_or(BracketError::Bracket)?;
            let start = next - 1;
            let (character, length) = collation.character(&self.text[start..]).ok_or(BracketError::Element)?;
            Ok((Term::Character(character), start + length))
        }
    }

    fn symbol_prefix(&self, mut start: usize, end: usize, input: &[u8], case: Option<CaseMapping>) -> Option<usize> {
        let mut length = 0;
        while start < end {
            let (symbol, next) = self.literal(start)?;
            if let Some(case) = case {
                let (expected, bytes) = case.decode(self.text.get(next - 1..end)?)?;
                let (actual, consumed) = case.decode(&input[length..])?;
                if !case.equivalent(expected, actual) { return None; }
                start = next - 1 + bytes;
                length += consumed;
            } else {
                let byte = *input.get(length)?;
                if !self.any_case(byte, |value| value == symbol) { return None; }
                start = next;
                length += 1;
            }
        }
        Some(length)
    }

    fn scalar_matches(&self, value: char, test: impl Fn(char) -> bool) -> bool {
        test(value) || (self.flags & FNM_CASEFOLD != 0 && value.is_ascii_alphabetic()
            && test(char::from(value as u8 ^ 0x20)))
    }
}

impl Term<'_> {
    pub(crate) fn matches(
        self, pattern: &Pattern<'_>, collation: CollationRecord<'_>, input: &[u8],
        single: Option<char>, primary: Option<Weights<'_>>,
    ) -> bool {
        match self {
            Self::Character(character) => single.is_some_and(|ch| pattern.scalar_matches(ch, |ch| ch == character)),
            Self::Range(start, end) => single.is_some_and(|ch| pattern.scalar_matches(ch, |ch| (start..=end).contains(&ch))),
            Self::Class(class) => single.is_some_and(|ch| pattern.scalar_matches(ch, |ch| class.contains_scalar(ch))),
            Self::Symbol { start, end } => pattern.symbol_prefix(start, end, input, None) == Some(input.len()),
            Self::Equivalent { weights, .. } => primary.is_some_and(|primary| primary.eq(weights)) || single.is_some_and(|ch| {
                pattern.flags & FNM_CASEFOLD != 0 && ch.is_ascii_alphabetic()
                    && collation.primary_element(&[ch as u8 ^ 0x20]).is_some_and(|other| other.eq(weights))
            }),
        }
    }

    pub(crate) fn matches_with_case(
        self, pattern: &Pattern<'_>, collation: CollationRecord<'_>, input: &[u8],
        single: Option<char>, primary: Option<Weights<'_>>, case: crate::encoding::case::CaseMapping,
    ) -> bool {
        let equal_symbol = |start, end| pattern.symbol_prefix(start, end, input, Some(case)) == Some(input.len());
        match self {
            Self::Character(character) => single.is_some_and(|ch| case.equivalent(ch, character)),
            Self::Range(start, end) => single.is_some_and(|ch| case.variants(ch).any(|ch| (start..=end).contains(&ch))),
            Self::Class(class) => single.is_some_and(|ch| case.variants(ch).any(|ch| class.contains_scalar(ch))),
            Self::Symbol { start, end } => equal_symbol(start, end),
            Self::Equivalent { weights, start, end } => primary.is_some_and(|primary| primary.eq(weights))
                || equal_symbol(start, end)
                || single.is_some_and(|ch| case.variants(ch).any(|ch| {
                    let mut encoded = [0; 4];
                    collation.encoded_character(ch, &mut encoded).and_then(|bytes| collation.primary_element(bytes))
                        .is_some_and(|other| other.eq(weights))
                })),
        }
    }

}

impl Bracket<'_> {
    fn advance(
        &self, pattern: &Pattern<'_>, collation: CollationRecord<'_>, input: &[u8],
        case: Option<CaseMapping>, mut reach: impl FnMut(usize),
    ) {
        let Some((scalar, width)) = collation.character(input) else { return };
        collation.primary_prefixes(input, |len, primary| {
            if self.negated && len != width { return; }
            if pattern.flags & FNM_PATHNAME != 0 && input[..len].contains(&b'/') { return; }
            let single = (len == width).then_some(scalar);
            let matched = self.terms.iter().any(|term| match case {
                Some(case) => term.matches_with_case(pattern, collation, &input[..len], single, Some(primary), case),
                None => term.matches(pattern, collation, &input[..len], single, Some(primary)),
            });
            if matched != self.negated { reach(len); }
        });
        if !self.negated && pattern.flags & FNM_CASEFOLD != 0 {
            for term in self.terms.iter() {
                if let Term::Symbol { start, end } = *term {
                    if let Some(len) = pattern.symbol_prefix(start, end, input, case) {
                        if pattern.flags & FNM_PATHNAME == 0 || !input[..len].contains(&b'/') {
                            reach(len);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encoding::conversion::LocaleCodeset, locale_data::collation::{MAX_LEVELS, write_record},
                pattern::{FNM_PERIOD, fnmatch}};

    fn weights(rank: u16) -> [u16; MAX_LEVELS] {
        let mut weights = [0; MAX_LEVELS];
        weights[0] = rank;
        weights
    }

    #[test]
    fn utf8_wildcards_and_edge_matches_keep_character_boundaries() {
        let locale = CollationRecord::UTF8_IDENTITY;
        for (pat, input, expected) in [
            ("?", "🙂", true),
            ("??", "🙂", false),
            ("?β", "äβ", true),
            ("[α-ω]", "β", true),
            ("[!ä]", "🙂", true),
            ("[!ä]", "ä", false),
            ("*?β", "🙂äβ", true),
        ] {
            assert_eq!(Pattern::posix(pat.as_bytes(), 0).matches_with_collation(input.as_bytes(), locale).unwrap(),
                       expected, "{pat:?} on {input:?}");
        }
        let input = "ä🙂β".as_bytes();
        let prefix = Pattern::posix(b"*?", 0);
        let suffix = Pattern::posix(b"?*", 0);
        assert_eq!(prefix.collating_edge(input, locale, true, false).unwrap(), Some(2));
        assert_eq!(prefix.collating_edge(input, locale, true, true).unwrap(), Some(8));
        assert_eq!(suffix.collating_edge(input, locale, false, false).unwrap(), Some(6));
        assert_eq!(suffix.collating_edge(input, locale, false, true).unwrap(), Some(0));
        assert!(Pattern::posix(b"?", 0).matches_with_collation(b"\xff", locale).unwrap());
        assert!(!Pattern::posix(b"*", FNM_PERIOD).matches_with_collation(".ä".as_bytes(), locale).unwrap());
        assert!(!Pattern::posix(b"*", FNM_PATHNAME).matches_with_collation("ä/β".as_bytes(), locale).unwrap());
    }

    #[test]
    fn casefold_consumes_scalars_of_different_byte_lengths() {
        for (pattern, name, matches) in [
            ("k?.txt", "Kж.txt", true),
            ("K?.txt", "Kж.txt", true),
            (r"\ж*.txt", "Журнал.TXT", true),
            ("[ж].txt", "Ж.txt", true),
            ("[!ж].txt", "Ж.txt", false),
            ("[!ж].txt", "Я.txt", true),
        ] {
            let actual = Pattern::posix(pattern.as_bytes(), FNM_CASEFOLD).matches_with_locale(
                name.as_bytes(), CollationRecord::UTF8_IDENTITY, Some(CaseMapping::UTF8),
            ).unwrap();
            assert_eq!(actual, matches, "{pattern:?} on {name:?}");
        }
    }

    #[test]
    fn named_elements_keep_both_widths_and_compare_primary_weights() {
        let mut bytes = [0; RECORD_MAX];
        let locale = write_record(
            LocaleCodeset::UTF8, &[0], &[8],
            [('a', weights(1)), ('c', weights(2)), ('h', weights(3)), ('ä', weights(1))].into_iter(),
            [(".h", weights(4)), ("c/h", weights(5)), ("ch", weights(2))].into_iter(),
            &[], &[], &mut bytes,
        ).and_then(crate::locale_data::collation::read_record).unwrap();

        for (pat, name, flags, expected) in [
            ("[[.ch.]]", "ch", 0, true),
            ("[[.ch.]]", "c", 0, false),
            ("[ch]", "ch", 0, false),
            ("[c[.ch.]]h", "ch", 0, true),
            ("[c[.ch.]]h", "chh", 0, true),
            ("[[=c=]]h", "ch", 0, true),
            ("[[=c=]]h", "chh", 0, true),
            ("*[[=a=]]", "fileä", 0, true),
            ("[[=a=]]", "Ä", 0, false),
            ("[![.ch.]]*", "cd", 0, true),
            ("[![.ch.]]*", "ch", 0, true),
            ("[!c[.ch.]]*", "ch", 0, false),
            ("[[.ch.]]?", "chä", 0, true),
            ("[[.ch.]]", "Ch", FNM_CASEFOLD, true),
            ("[[.c/h.]]", "[[.c/h.]]", FNM_PATHNAME, true),
            ("[[.c/h.]]", "c/h", 0, true),
            ("[[.c/h.]]", "c/h", FNM_PATHNAME, false),
            ("[[..h.]]", ".h", 0, true),
            ("[[..h.]]", ".h", FNM_PERIOD, false),
            ("[[.c\\h.]]", "ch", 0, true),
            ("[[.unknown.]]", "unknown", 0, false),
        ] {
            let actual = Pattern::posix(pat.as_bytes(), flags)
                .matches_with_collation(name.as_bytes(), locale).unwrap();
            assert_eq!(actual, expected, "{pat:?} against {name:?}");
        }
        let escaped = Pattern::posix(br"\[\[.ch.\]\]", 0);
        assert!(!escaped.has_collating_wildcard(locale).unwrap());
        assert!(escaped.matches_with_collation(b"[[.ch.]]", locale).unwrap());
        assert!(!fnmatch(b"[[.ch.]]", b"ch", 0));
    }

    #[test]
    fn equivalence_in_a_single_byte_locale_uses_its_encoding() {
        let mut record = [0; RECORD_MAX];
        let locale = write_record(
            LocaleCodeset::named(b"CP1251").unwrap(), &[0], &[5],
            [('А', weights(2)), ('а', weights(2))].into_iter(), core::iter::empty(),
            &[], &[], &mut record,
        ).and_then(crate::locale_data::collation::read_record).unwrap();
        let pattern = Pattern::posix(b"[[=\xc0=]]", 0);
        assert!(pattern.matches_with_collation(b"\xe0", locale).unwrap());
        assert!(!pattern.matches_with_collation(b"\xe1", locale).unwrap());
    }
}
