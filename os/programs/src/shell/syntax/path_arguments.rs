//! Replace expanded fields with sorted paths. The caller supplies the lookup.
use core::cmp::Ordering;

use super::{pattern::{Pattern, PatternLocale}, Error, Word};

pub(in crate::shell) type PathLookup =
    fn(Pattern<'_>, PatternLocale<'static>, &mut dyn FnMut(&[u8]) -> Result<(), Error>) -> Result<(), Error>;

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
        locale: PatternLocale<'static>,
    ) -> Result<(), Error> {
        for &word in words {
            let start = self.len;
            let pattern = pattern(text, quotes, word);
            if pattern.might_expand() {
                lookup(pattern, locale, &mut |path| self.push(path))?;
            }
            if self.len == start {
                self.push(pattern.bytes())?;
            } else if self.len > start + 1 {
                let paths = &mut self.words[start..self.len];
                if let Some((sort, codeset, order)) = locale.path_sort {
                    sort(self.text, paths, codeset, order)?;
                } else {
                    sort_paths(self.text, paths, |left, right| {
                        locale.collation.map_or_else(|| left.cmp(right), |record| {
                            record.compare_bytes(left, right).then_with(|| left.cmp(right))
                        })
                    });
                }
            }
        }
        Ok(())
    }
}

// Each group fits the shell's fixed argument table.
fn sort_paths(
    text: &[u8], paths: &mut [Word], mut compare: impl FnMut(&[u8], &[u8]) -> Ordering,
) {
    for index in 1..paths.len() {
        let path = paths[index];
        let mut slot = index;
        while slot > 0 && compare(paths[slot - 1].get(text), path.get(text)).is_gt() {
            paths[slot] = paths[slot - 1];
            slot -= 1;
        }
        paths[slot] = path;
    }
}
