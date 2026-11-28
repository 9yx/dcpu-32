//! Streaming counts in the guest's current single-byte locale.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub lines: u64,
    pub words: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy)]
pub struct Fields(u8);

impl Fields {
    pub const LINES: u8 = 1;
    pub const WORDS: u8 = 2;
    pub const BYTES: u8 = 4;
    pub const CHARS: u8 = 8;

    pub fn new(bits: u8) -> Self {
        Self(if bits == 0 { Self::LINES | Self::WORDS | Self::BYTES } else { bits })
    }

    pub fn has(self, field: u8) -> bool {
        self.0 & field != 0
    }
}

#[derive(Default)]
pub struct Counter {
    counts: Counts,
    in_word: bool,
}

impl Counter {
    pub fn push(&mut self, data: &[u8], fields: Fields) {
        self.counts.bytes += data.len() as u64;
        if fields.has(Fields::LINES) {
            self.counts.lines += data.iter().filter(|&&byte| byte == b'\n').count() as u64;
        }
        if fields.has(Fields::WORDS) {
            let mut starts = 0;
            for &byte in data {
                let word = !matches!(byte, b'\t'..=b'\r' | b' ');
                starts += usize::from(word && !self.in_word);
                self.in_word = word;
            }
            self.counts.words += starts as u64;
        }
    }

    pub fn counts(self) -> Counts {
        self.counts
    }
}

impl Counts {
    pub fn add(&mut self, other: Self) {
        self.lines += other.lines;
        self.words += other.words;
        self.bytes += other.bytes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_state_spans_buffers_and_only_lf_counts_as_newline() {
        let mut counter = Counter::default();
        for block in [b"ab".as_slice(), b"cd\x0bxy\r", b"z\nlast", b""] {
            counter.push(block, Fields::new(0));
        }
        assert_eq!(counter.counts(), Counts { lines: 1, words: 4, bytes: 14 });
    }
}
