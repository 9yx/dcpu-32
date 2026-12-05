//! Replace expanded fields with sorted paths. The caller supplies the lookup.
use super::{pattern::{CollationRecord, Pattern}, Error, Word};

pub(in crate::shell) type PathLookup =
    fn(Pattern<'_>, Option<CollationRecord<'static>>, &mut dyn FnMut(&[u8]) -> Result<(), Error>) -> Result<(), Error>;

fn pattern<'a>(text: &'a [u8], quotes: &'a [u8], word: Word) -> Pattern<'a> {
    Pattern::new(text, quotes).slice(usize::from(word.start), usize::from(word.end))
}

pub(super) fn has_patterns(text: &[u8], quotes: &[u8], words: &[Word]) -> bool {
    words.iter().any(|&word| pattern(text, quotes, word).might_expand())
}

pub(super) struct Output<'a> {
    text: &'a mut [u8],
    words: &'a mut [Word],
    used: usize,
    len: usize,
}

impl<'a> Output<'a> {
    pub(super) fn new(text: &'a mut [u8], words: &'a mut [Word]) -> Self {
        Self { text, words, used: 0, len: 0 }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn store(&mut self, value: &[u8]) -> Result<Word, Error> {
        let end = self.used + value.len();
        self.text.get_mut(self.used..end).ok_or(Error::Limit)?.copy_from_slice(value);
        let word = Word { start: self.used as u16, end: end as u16 };
        self.used = end;
        Ok(word)
    }

    fn push(&mut self, value: &[u8]) -> Result<(), Error> {
        let word = self.store(value)?;
        *self.words.get_mut(self.len).ok_or(Error::Limit)? = word;
        self.len += 1;
        Ok(())
    }

    pub(super) fn extend(
        &mut self, text: &[u8], quotes: &[u8], words: &[Word], lookup: PathLookup,
        collation: Option<CollationRecord<'static>>,
    ) -> Result<(), Error> {
        for &word in words {
            let start = self.len;
            let pattern = pattern(text, quotes, word);
            if pattern.might_expand() {
                lookup(pattern, collation, &mut |path| self.push(path))?;
            }
            if self.len == start {
                self.push(pattern.bytes())?;
            } else {
                // Each group fits the shell's fixed argument table.
                for index in start + 1..self.len {
                    let word = self.words[index];
                    let mut slot = index;
                    while slot > start {
                        let left = self.words[slot - 1].get(self.text);
                        let right = word.get(self.text);
                        let order = collation.map_or_else(|| left.cmp(right), |record| record.compare_bytes(left, right));
                        if !order.is_gt() { break; }
                        self.words[slot] = self.words[slot - 1];
                        slot -= 1;
                    }
                    self.words[slot] = word;
                }
            }
        }
        Ok(())
    }
}
