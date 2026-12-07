//! Physical line starts in shell source, including joins made by the reader.
use super::{Error, Vec};
use core::ops::Range;

pub(in crate::shell) struct SourceLines {
    first: u32,
    starts: Vec<usize>,
}

impl SourceLines {
    pub(in crate::shell) const fn new(first: u32) -> Self {
        Self { first, starts: Vec::new() }
    }

    pub(in crate::shell) fn reset(&mut self, first: u32) {
        self.first = first;
        self.starts.clear();
    }

    pub(in crate::shell) fn mark(&mut self, at: usize) -> Result<(), Error> {
        self.starts.try_reserve(1).map_err(|_| Error::Limit)?;
        self.starts.push(at);
        Ok(())
    }

    pub(in crate::shell) fn reach(&mut self, at: usize, number: u32) -> Result<(), Error> {
        self.starts.truncate(self.starts.partition_point(|&start| start <= at));
        for _ in self.number(at)..number {
            self.mark(at)?;
        }
        Ok(())
    }

    pub(in crate::shell) fn append(&mut self, input: &Self, raw: Range<usize>, output: usize) -> Result<(), Error> {
        let first = input.starts.partition_point(|&at| at <= raw.start);
        let end = input.starts.partition_point(|&at| at <= raw.end);
        self.starts.try_reserve(end - first).map_err(|_| Error::Limit)?;
        self.starts.extend(input.starts[first..end].iter().map(|&at| output + (at - raw.start)));
        Ok(())
    }

    pub(in crate::shell) fn number(&self, at: usize) -> u32 {
        self.first.saturating_add(self.starts.partition_point(|&start| start <= at) as u32)
    }

    pub(in crate::shell) fn slice(&self, range: Range<usize>) -> Result<Self, Error> {
        let mut lines = Self::new(self.number(range.start));
        let first = self.starts.partition_point(|&at| at <= range.start);
        let end = self.starts.partition_point(|&at| at < range.end).max(first);
        lines.starts.try_reserve_exact(end - first).map_err(|_| Error::Limit)?;
        lines.starts.extend(self.starts[first..end].iter().map(|&at| at - range.start));
        Ok(lines)
    }

    // Replacement text belongs to the line of the spelling it replaced.
    // A continuation within that spelling still counts for subsequent input.
    pub(super) fn replace(&mut self, range: Range<usize>, length: usize) {
        for at in &mut self.starts {
            if *at > range.start {
                *at = range.start + length + at.saturating_sub(range.end);
            }
        }
    }

    pub(in crate::shell) fn copy(&self) -> Result<Self, Error> {
        let mut copy = Self::new(self.first);
        copy.starts.try_reserve_exact(self.starts.len()).map_err(|_| Error::Limit)?;
        copy.starts.extend_from_slice(&self.starts);
        Ok(copy)
    }
}
