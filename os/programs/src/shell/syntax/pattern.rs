//! Selection of a prefix or suffix for shell parameter expansion.
pub(in crate::shell) use dcpu32_user::{locale_data::collation::CollationRecord, pattern::Pattern};
use dcpu32_user::{encoding::conversion::LocaleCodeset, locale_data::collation::UnicodeOrder, pattern::PatternCtype};
use super::{Error, Word};

pub(in crate::shell) type PathSort = fn(&[u8], &mut [Word], LocaleCodeset, UnicodeOrder) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub(in crate::shell) struct PatternLocale<'a> {
    pub collation: Option<CollationRecord<'a>>,
    pub ctype: PatternCtype,
    pub path_sort: Option<(PathSort, LocaleCodeset, UnicodeOrder)>,
}

impl<'a> PatternLocale<'a> {
    pub const PORTABLE: Self = Self { collation: None, ctype: PatternCtype::PORTABLE, path_sort: None };

    #[inline(never)]
    pub fn matching_record(&self) -> Option<CollationRecord<'a>> {
        self.collation.or_else(|| self.ctype.is_multibyte().then_some(CollationRecord::UTF8_IDENTITY))
    }
}

#[inline(never)]
pub(in crate::shell) fn matches(
    pattern: Pattern<'_>, value: &[u8], locale: &PatternLocale<'_>,
) -> Result<bool, Error> {
    let pattern = pattern.with_ctype(locale.ctype);
    if let Some(record) = locale.matching_record() {
        pattern.matches_with_collation(value, record).map_err(|_| Error::Limit)
    } else {
        Ok(pattern.matches(value))
    }
}

pub(super) fn remove<'b>(
    pattern: Pattern<'_>, value: &'b [u8], prefix: bool, longest: bool,
    locale: &PatternLocale<'_>,
) -> Result<&'b [u8], Error> {
    let pattern = pattern.with_ctype(locale.ctype);
    let collation = locale.matching_record();
    if !pattern.has_wildcard() && !(collation.is_some() && pattern.might_expand()) {
        return Ok(if prefix { value.strip_prefix(pattern.bytes()) } else { value.strip_suffix(pattern.bytes()) }
            .unwrap_or(value));
    }
    if let Some(record) = collation {
        let offset = pattern.collating_edge(value, record, prefix, longest).map_err(|_| Error::Limit)?;
        return Ok(match offset {
            Some(offset) if prefix => &value[offset..],
            Some(offset) => &value[..offset],
            None => value,
        });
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
            return Ok(rest);
        }
    }
    Ok(value)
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


#[cfg(test)]
mod collation_tests {
    use super::*;
    use dcpu32_user::{
        encoding::conversion::LocaleCodeset,
        locale_data::{RECORD_MAX, collation::{MAX_LEVELS, read_record, write_record}},
    };

    #[test]
    fn localized_removal_keeps_quoted_symbols_and_chooses_requested_length() {
        let mut bytes = [0; RECORD_MAX];
        let mut weight = [0; MAX_LEVELS];
        weight[0] = 1;
        let record = write_record(
            LocaleCodeset::UTF8, &[0], &[2], core::iter::once(('c', weight)),
            core::iter::once(("ch", weight)), &[], &[], &mut bytes,
        ).and_then(read_record);
        assert!(record.is_some());
        let locale = PatternLocale { collation: record, ..PatternLocale::PORTABLE };
        let pattern = Pattern::new(b"[[=c=]]", &[]);
        assert_eq!(remove(pattern, b"chtail", true, false, &locale).unwrap(), b"htail");
        assert_eq!(remove(pattern, b"chtail", true, true, &locale).unwrap(), b"tail");
        assert_eq!(remove(pattern, b"headch", false, false, &locale).unwrap(), b"head");
        let quoted = Pattern::new(b"[[.ch.]]", &[0xff]);
        assert!(!matches(quoted, b"ch", &locale).unwrap());
        assert!(matches(quoted, b"[[.ch.]]", &locale).unwrap());
    }
}
