//! Streaming byte and text counts for wc.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub lines: u64,
    pub words: u64,
    pub bytes: u64,
    pub chars: u64,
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
    pub fn push_bytes(&mut self, data: &[u8], fields: Fields) {
        self.counts.bytes += data.len() as u64;
        if fields.has(Fields::LINES) {
            self.counts.lines += count_lines(data) as u64;
        }
    }

    /// Count complete characters and return the consumed byte count. The decoder
    /// returns a width and whitespace flag, or None for an incomplete character.
    pub fn push_text(
        &mut self, data: &[u8], words: bool, eof: bool,
        decode: impl Fn(&[u8]) -> Option<(usize, bool)>,
    ) -> usize {
        let mut used = 0;
        while used < data.len() {
            let Some((width, space)) = decode(&data[used..]).or(eof.then_some((1, false))) else { break };
            used += width;
            self.counts.chars += 1;
            if words {
                self.counts.words += u64::from(!space && !self.in_word);
                self.in_word = !space;
            }
        }
        used
    }

    pub fn counts(self) -> Counts {
        self.counts
    }
}

fn count_lines(data: &[u8]) -> usize {
    const HIGH: u32 = 0x8080_8080;
    const ONES: u32 = 0x0101_0101;
    const NEWLINES: u32 = u32::from_ne_bytes([b'\n'; 4]);
    // At most four matches per word, so the sum of the lanes fits in a byte.
    const WORDS_PER_BATCH: usize = u8::MAX as usize / size_of::<u32>();

    // Every bit pattern is a valid u32. Only the aligned interior is read as words.
    let (prefix, words, suffix) = unsafe { data.align_to::<u32>() };
    let mut total = prefix.iter().chain(suffix).filter(|&&byte| byte == b'\n').count();
    for batch in words.chunks(WORDS_PER_BATCH) {
        let mut lanes = 0;
        for &word in batch {
            let difference = word ^ NEWLINES;
            // Set each high bit before subtracting so no byte borrows from its
            // neighbor. Its high bit then clears exactly when its low bits were zero.
            let adjusted = (difference | HIGH).wrapping_sub(ONES);
            lanes += !((adjusted | difference) >> 7) & ONES;
        }
        total += (lanes.wrapping_mul(ONES) >> 24) as usize;
    }
    total
}

impl Counts {
    pub fn add(&mut self, other: Self) {
        self.lines += other.lines;
        self.words += other.words;
        self.bytes += other.bytes;
        self.chars += other.chars;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_state_spans_buffers_and_only_lf_counts_as_newline() {
        let mut counter = Counter::default();
        for block in [b"ab".as_slice(), b"cd\x0bxy\r", b"z\nlast", b""] {
            counter.push_bytes(block, Fields::new(0));
            counter.push_text(block, true, false, |text| {
                Some((1, matches!(text[0], b'\t'..=b'\r' | b' ')))
            });
        }
        assert_eq!(counter.counts(), Counts { lines: 1, words: 4, bytes: 14, chars: 14 });
    }

    #[test]
    fn incomplete_character_remains_pending_without_ending_the_word() {
        let mut counter = Counter::default();
        let decode = |bytes: &[u8]| match bytes[0] {
            0xe2 if bytes.len() < 3 => None,
            0xe2 => Some((3, true)),
            _ => Some((1, false)),
        };
        assert_eq!(counter.push_text(b"a\xe2", true, false, decode), 1);
        assert_eq!(counter.push_text(b"\xe2\x80\x83b\xe2", true, false, decode), 4);
        assert_eq!(counter.push_text(b"\xe2", true, true, decode), 1);
        assert_eq!(counter.counts(), Counts { lines: 0, words: 2, bytes: 0, chars: 4 });
    }

    #[test]
    fn line_count_matches_scalar_at_each_alignment_and_batch_boundary() {
        #[repr(align(4))]
        struct Aligned([u8; 1024]);
        let all_lf = Aligned([b'\n'; 1024]);
        let mut mixed = Aligned(core::array::from_fn(|i| (i as u8).wrapping_mul(73)));
        for (index, word) in mixed.0.chunks_exact_mut(4).enumerate() {
            if index % 3 == 0 {
                word.copy_from_slice(b"\n\x0b\x8a\n");
            }
        }
        for data in [&all_lf.0, &mixed.0] {
            for offset in 0..4 {
                for end in offset..=data.len() {
                    let input = &data[offset..end];
                    let scalar = input.iter().filter(|&&byte| byte == b'\n').count();
                    assert_eq!(count_lines(input), scalar, "offset {offset}, end {end}");
                }
            }
        }
    }
}
