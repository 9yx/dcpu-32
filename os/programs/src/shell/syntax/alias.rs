//! Alias definitions and source substitution before command expansion.
use core::{cell::Cell, ops::Range};
use super::{continued_prefix, joined_name, CommandList, Documents, Error, SourceLines, Vec};

pub(in crate::shell) struct Expanded {
    pub source: Vec<u8>,
    pub lines: SourceLines,
}

#[derive(Default)]
pub(in crate::shell) struct Aliases {
    entries: Vec<Alias>,
}

struct Alias {
    name: Vec<u8>,
    value: Vec<u8>,
}

impl Aliases {
    pub(in crate::shell) fn entries(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.entries.iter().map(|entry| (entry.name.as_slice(), entry.value.as_slice()))
    }

    fn find(&self, name: &[u8]) -> Result<usize, usize> {
        self.entries.binary_search_by(|entry| entry.name.as_slice().cmp(name))
    }

    pub(in crate::shell) fn value(&self, name: &[u8]) -> Option<&[u8]> {
        self.find(name).ok().map(|index| self.entries[index].value.as_slice())
    }

    pub(in crate::shell) fn define(&mut self, name: &[u8], value: &[u8]) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadValue);
        }
        let value = copy(value)?;
        match self.find(name) {
            Ok(index) => self.entries[index].value = value,
            Err(index) => {
                let name = copy(name)?;
                self.entries.try_reserve(1).map_err(|_| Error::Limit)?;
                self.entries.insert(index, Alias { name, value });
            }
        }
        Ok(())
    }

    pub(in crate::shell) fn remove(&mut self, name: &[u8]) -> bool {
        if let Ok(index) = self.find(name) {
            self.entries.remove(index);
            return true;
        }
        false
    }

    pub(in crate::shell) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(in crate::shell) fn expand(&self, source: &[u8], lines: &SourceLines) -> Result<Option<Expanded>, Error> {
        if self.entries.is_empty() {
            return Ok(None);
        }
        let mut output: Option<Expanded> = None;
        let mut origins: Vec<Origin> = Vec::new();
        loop {
            let input = output.as_ref().map_or(source, |expanded| &expanded.source);
            let probe = Probe { aliases: self, origins: &origins, hit: Cell::new(None) };
            let documents = Documents::with_alias_probe(input, &probe);
            let result = CommandList::new(input, Some(documents.root())).validate();
            let Some(hit) = probe.hit.get() else {
                result?;
                return Ok(output);
            };
            // Restart the existing grammar on the changed input. Each
            // inserted span records its alias so it cannot expand itself.
            if origins.len() == 1024 {
                return Err(Error::Limit);
            }
            let value = &self.entries[hit.alias].value;
            let inserted = value.len() + 1;
            let end = hit.start + inserted;
            let mut next = Vec::new();
            next.try_reserve_exact(input.len() - (hit.end - hit.start) + inserted).map_err(|_| Error::Limit)?;
            next.extend_from_slice(&input[..hit.start]);
            next.extend_from_slice(value);
            // POSIX permits a separating space after the replacement.
            next.push(b' ');
            next.extend_from_slice(&input[hit.end..]);
            for origin in &mut origins {
                origin.splice(hit, end);
            }
            origins.try_reserve(1).map_err(|_| Error::Limit)?;
            origins.push(Origin {
                bytes: hit.start..end, alias: hit.alias,
                trailing_blank: value.last().is_some_and(|byte| matches!(byte, b' ' | b'\t')),
            });
            let mut lines = match output.take() {
                Some(expanded) => expanded.lines,
                None => lines.copy()?,
            };
            lines.replace(hit.start..hit.end, inserted);
            output = Some(Expanded { source: next, lines });
        }
    }
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(bytes.len()).map_err(|_| Error::Limit)?;
    buffer.extend_from_slice(bytes);
    Ok(buffer)
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().copied().all(alias_byte)
}

fn alias_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'!' | b'%' | b',' | b'-' | b'@' | b'_')
}

struct Origin {
    bytes: Range<usize>,
    alias: usize,
    trailing_blank: bool,
}

impl Origin {
    fn splice(&mut self, hit: Hit, new_end: usize) {
        if self.bytes.end <= hit.start {
            return;
        }
        self.bytes.end = if self.bytes.end >= hit.end {
            new_end + (self.bytes.end - hit.end)
        } else {
            new_end
        };
        if self.bytes.start >= hit.end {
            self.bytes.start = new_end + (self.bytes.start - hit.end);
        } else if self.bytes.start > hit.start {
            self.bytes.start = hit.start;
        }
    }
}

#[derive(Clone, Copy)]
struct Hit {
    start: usize,
    end: usize,
    alias: usize,
}

pub(super) struct Probe<'a> {
    aliases: &'a Aliases,
    origins: &'a [Origin],
    hit: Cell<Option<Hit>>,
}

impl Probe<'_> {
    pub(super) fn token(&self, source: &[u8], bytes: Range<usize>, command: bool) -> Result<(), Error> {
        if !command && !self.origins.iter().any(|origin| {
            if !origin.trailing_blank || origin.bytes.end > bytes.start {
                return false;
            }
            let gap = &source[origin.bytes.end..bytes.start];
            continued_prefix(gap, |byte| matches!(byte, b' ' | b'\t')) == gap.len()
        }) {
            return Ok(());
        }
        let name = &source[bytes.clone()];
        if continued_prefix(name, alias_byte) != name.len() {
            return Ok(());
        }
        let name = joined_name(name)?;
        let Ok(alias) = self.aliases.find(&name) else { return Ok(()) };
        if self.origins.iter().any(|origin| origin.alias == alias && origin.bytes.contains(&bytes.start)) {
            return Ok(());
        }
        self.hit.set(Some(Hit { start: bytes.start, end: bytes.end, alias }));
        Err(Error::Alias)
    }
}
