//! POSIX split byte/line boundaries and base-26 suffixes.

use core::num::NonZeroU64;

#[derive(Clone, Copy)]
pub enum Size {
    Bytes(NonZeroU64),
    Lines(NonZeroU64),
}

impl Size {
    pub fn parse(text: &[u8], bytes: bool) -> Option<Self> {
        let (digits, scale) = if bytes {
            match text.last() {
                Some(b'k') => (&text[..text.len() - 1], 1024),
                Some(b'm') => (&text[..text.len() - 1], 1024 * 1024),
                _ => (text, 1),
            }
        } else {
            (text, 1)
        };
        let limit = NonZeroU64::new(decimal(digits)?.get().checked_mul(scale)?)?;
        Some(if bytes { Self::Bytes(limit) } else { Self::Lines(limit) })
    }

    fn limit(self) -> u64 {
        match self {
            Self::Bytes(limit) | Self::Lines(limit) => limit.get(),
        }
    }
}

pub fn decimal(digits: &[u8]) -> Option<NonZeroU64> {
    NonZeroU64::new(digits.iter().try_fold(0u64, |value, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))
    })?)
}

pub struct Pieces {
    size: Size,
    remaining: u64,
}

impl Pieces {
    pub fn new(size: Size) -> Self {
        Self { size, remaining: size.limit() }
    }

    /// Return the prefix belonging to this piece and whether it fills the piece.
    pub fn take<'a>(&mut self, data: &'a [u8]) -> (&'a [u8], bool) {
        let length = match self.size {
            Size::Bytes(_) => {
                let length = self.remaining.min(data.len() as u64) as usize;
                self.remaining -= length as u64;
                length
            }
            Size::Lines(_) => {
                let mut end = data.len();
                for (index, &byte) in data.iter().enumerate() {
                    if byte == b'\n' {
                        self.remaining -= 1;
                        if self.remaining == 0 {
                            end = index + 1;
                            break;
                        }
                    }
                }
                end
            }
        };
        let complete = self.remaining == 0;
        if complete {
            self.remaining = self.size.limit();
        }
        (&data[..length], complete)
    }
}

/// Advance an initialized lowercase suffix without wrapping the last name.
pub fn next_suffix(suffix: &mut [u8]) -> bool {
    let Some(place) = suffix.iter().rposition(|&digit| digit < b'z') else {
        return false;
    };
    suffix[place] += 1;
    suffix[place + 1..].fill(b'a');
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_carries_and_stops_at_the_last_name() {
        let mut suffix = *b"az";
        assert!(next_suffix(&mut suffix));
        assert_eq!(&suffix, b"ba");
        let mut suffix = *b"aa";
        for _ in 1..676 {
            assert!(next_suffix(&mut suffix));
        }
        assert!(!next_suffix(&mut suffix));
        assert_eq!(&suffix, b"zz");
    }

    #[test]
    fn long_lines_continue_across_blocks_and_keep_the_final_fragment() {
        let mut split = Pieces::new(Size::parse(b"2", false).unwrap());
        assert_eq!(split.take(b"one\nlo"), (b"one\nlo".as_slice(), false));
        assert_eq!(split.take(b"ng\nlast"), (b"ng\n".as_slice(), true));
        assert_eq!(split.take(b"last"), (b"last".as_slice(), false));
    }

    #[test]
    fn byte_limits_and_scales_are_checked() {
        let mut split = Pieces::new(Size::parse(b"3", true).unwrap());
        assert_eq!(split.take(b"a"), (b"a".as_slice(), false));
        assert_eq!(split.take(b"bcde"), (b"bc".as_slice(), true));
        assert_eq!(split.take(b"de"), (b"de".as_slice(), false));
        assert_eq!(Size::parse(b"2k", true).unwrap().limit(), 2048);
        assert!(Size::parse(b"1m", false).is_none());
        assert!(Size::parse(b"18446744073709551615k", true).is_none());
        assert!(Size::parse(b"0", false).is_none());
    }
}
