//! Replace expanded fields with sorted paths. The caller supplies the lookup.
use core::cmp::Ordering;

use super::{pattern::{Pattern, PatternLocale}, Error, Vec, Word};

pub(in crate::shell) type PathLookup =
    fn(Pattern<'_>, PatternLocale<'static>, &mut dyn FnMut(&[u8]) -> Result<(), Error>) -> Result<(), Error>;

pub(super) fn pattern<'a>(text: &'a [u8], quotes: &'a [u8], word: Word) -> Pattern<'a> {
    Pattern::new(text, quotes).slice(word.start, word.end)
}

pub(super) fn has_patterns(text: &[u8], quotes: &[u8], words: &[Word]) -> bool {
    words.iter().any(|&word| pattern(text, quotes, word).might_expand())
}

pub(super) struct Output<'a> {
    text: super::Output<'a>,
    words: &'a mut Vec<Word>,
    used: usize,
}

impl<'a> Output<'a> {
    pub(super) fn new(text: super::Output<'a>, words: &'a mut Vec<Word>) -> Self {
        Self { text, words, used: 0 }
    }

    pub(super) fn len(&self) -> usize {
        self.words.len()
    }

    pub(super) fn store(&mut self, value: &[u8]) -> Result<Word, Error> {
        let end = self.used + value.len();
        self.text.write(self.used, value)?;
        let word = Word { start: self.used, end };
        self.used = end;
        Ok(word)
    }

    fn push(&mut self, value: &[u8]) -> Result<(), Error> {
        let word = self.store(value)?;
        self.words.try_reserve(1).map_err(|_| Error::Limit)?;
        self.words.push(word);
        Ok(())
    }

    pub(super) fn extend(
        &mut self, text: &[u8], quotes: &[u8], words: &[Word], lookup: PathLookup,
        locale: PatternLocale<'static>,
    ) -> Result<(), Error> {
        for &word in words {
            let pattern = pattern(text, quotes, word);
            if !pattern.might_expand() || !self.collect(pattern, lookup, locale)? {
                self.push(pattern.bytes())?;
            }
        }
        Ok(())
    }

    pub(super) fn collect(
        &mut self, pattern: Pattern<'_>, lookup: PathLookup, locale: PatternLocale<'static>,
    ) -> Result<bool, Error> {
        let start = self.len();
        lookup(pattern, locale, &mut |path| self.push(path))?;
        if self.len() > start + 1 {
            let paths = &mut self.words[start..];
            if let Some((sort, codeset, order)) = locale.path_sort {
                sort(self.text.bytes(), paths, codeset, order)?;
            } else {
                sort_paths(self.text.bytes(), paths, |left, right| {
                    locale.collation.map_or_else(|| left.cmp(right), |record| {
                        record.compare_bytes(left, right).then_with(|| left.cmp(right))
                    })
                });
            }
        }
        Ok(self.len() != start)
    }
}

fn sort_paths(
    text: &[u8], paths: &mut [Word], mut compare: impl FnMut(&[u8], &[u8]) -> Ordering,
) {
    paths.sort_unstable_by(|left, right| compare(left.get(text), right.get(text)));
}
