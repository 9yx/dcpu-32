//! Cyclic delimiters for POSIX paste.

use dcpu32_user::encoding::conversion::LocaleCodeset;

pub struct Delimiters<'a> {
    list: &'a [u8],
    codeset: LocaleCodeset,
}

impl<'a> Delimiters<'a> {
    pub fn parse(list: &'a [u8], codeset: LocaleCodeset) -> Option<Self> {
        let mut bytes = list.iter();
        while let Some(&byte) = bytes.next() {
            if byte == b'\\' && !matches!(bytes.next(), Some(b'n' | b't' | b'0' | b'\\')) {
                return None;
            }
        }
        Some(Self { list, codeset })
    }

    pub fn cycle(&self) -> impl Iterator<Item = &'a [u8]> {
        self.iter().cycle()
    }

    fn iter(&self) -> impl Iterator<Item = &'a [u8]> + Clone {
        // An empty option argument is equivalent to an empty delimiter.
        let mut remaining = if self.list.is_empty() { b"\\0" } else { self.list };
        let codeset = self.codeset;
        core::iter::from_fn(move || {
            let (&byte, rest) = remaining.split_first()?;
            let delimiter: &[u8] = if byte == b'\\' {
                remaining = &rest[1..];
                match rest[0] {
                    b'n' => b"\n",
                    b't' => b"\t",
                    b'0' => b"",
                    _ => b"\\",
                }
            } else {
                let width = codeset.first_character_width(remaining);
                let (delimiter, tail) = remaining.split_at(width);
                remaining = tail;
                delimiter
            };
            Some(delimiter)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiter_sequences_cycle_and_restart() {
        let codeset = LocaleCodeset::named(b"US-ASCII").unwrap();
        let delimiters = Delimiters::parse(br",\0\t\n\\", codeset).unwrap();
        let mut cycle = delimiters.cycle();
        for expected in [b",".as_slice(), b"", b"\t", b"\n", b"\\", b","] {
            assert_eq!(cycle.next(), Some(expected));
        }
        assert_eq!(delimiters.cycle().next(), Some(b",".as_slice()));
        assert_eq!(Delimiters::parse(b"", codeset).unwrap().cycle().next(), Some(b"".as_slice()));
    }

    #[test]
    fn rejects_incomplete_and_unknown_escapes() {
        assert!(Delimiters::parse(b"\\", LocaleCodeset::UTF8).is_none());
        assert!(Delimiters::parse(br"\a", LocaleCodeset::UTF8).is_none());
    }
}
