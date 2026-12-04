//! OS/2 1.x groups its resource segments at the end of the NE segment table.
use crate::{word, InvalidResource};

fn header(file: &[u8]) -> Result<&[u8], InvalidResource> {
    let mz = file
        .get(..64)
        .filter(|h| h.starts_with(b"MZ"))
        .ok_or(InvalidResource)?;
    let offset = u32::from_le_bytes(mz[60..64].try_into().unwrap()) as usize;
    let ne = file
        .get(offset..)
        .filter(|h| h.len() >= 64 && h.starts_with(b"NE") && h[54] == 1)
        .ok_or(InvalidResource)?;
    Ok(ne)
}

/// Borrowed resident and nonresident NE name tables. Names are counted bytes.
pub struct Exports<'a> {
    file: &'a [u8],
    ne: &'a [u8],
    pub module: &'a [u8],
    resident: &'a [u8],
    nonresident: &'a [u8],
}

/// Segment numbers in an NE entry table start at one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryPoint {
    pub ordinal: u16,
    pub segment: u8,
    pub offset: u16,
    pub flags: u8,
}

fn next_name<'a>(table: &mut &'a [u8]) -> Result<Option<(&'a [u8], u16)>, InvalidResource> {
    let (&len, rest) = table.split_first().ok_or(InvalidResource)?;
    if len == 0 {
        return Ok(None);
    }
    let n = usize::from(len);
    let record = rest.get(..n + 2).ok_or(InvalidResource)?;
    *table = &rest[n + 2..];
    Ok(Some((&record[..n], word(record, n))))
}

impl<'a> Exports<'a> {
    pub fn open(file: &'a [u8]) -> Result<Self, InvalidResource> {
        let ne = header(file)?;
        let mut resident = ne
            .get(usize::from(word(ne, 38))..usize::from(word(ne, 40)))
            .ok_or(InvalidResource)?;
        let (module, ordinal) = next_name(&mut resident)?.ok_or(InvalidResource)?;
        if ordinal != 0 {
            return Err(InvalidResource);
        }
        let size = usize::from(word(ne, 32));
        let offset = u32::from_le_bytes(ne[44..48].try_into().unwrap()) as usize;
        let nonresident = if size == 0 {
            &[]
        } else {
            file.get(offset..)
                .and_then(|b| b.get(..size))
                .ok_or(InvalidResource)?
        };
        Ok(Self {
            file,
            ne,
            module,
            resident,
            nonresident,
        })
    }

    pub fn named_entry(&self, name: &[u8]) -> Result<Option<EntryPoint>, InvalidResource> {
        match self.ordinal(name)? {
            Some(ordinal) => self.entry(ordinal),
            None => Ok(None),
        }
    }

    pub fn entry(&self, ordinal: u16) -> Result<Option<EntryPoint>, InvalidResource> {
        let Some(mut index) = ordinal.checked_sub(1).map(usize::from) else {
            return Ok(None);
        };
        let start = usize::from(word(self.ne, 4));
        let size = usize::from(word(self.ne, 6));
        let mut table = self.ne.get(start..start + size).ok_or(InvalidResource)?;
        while let Some((&count, rest)) = table.split_first() {
            if count == 0 {
                return Ok(None);
            }
            let (&bundle, rest) = rest.split_first().ok_or(InvalidResource)?;
            let width = match bundle {
                0 => 0,
                0xff => 6,
                _ => 3,
            };
            let count = usize::from(count);
            let records = rest.get(..count * width).ok_or(InvalidResource)?;
            if index < count {
                if bundle == 0 {
                    return Ok(None);
                }
                let record = &records[index * width..][..width];
                let (segment, offset) = if bundle == 0xff {
                    if record[1..3] != [0xcd, 0x3f] {
                        return Err(InvalidResource);
                    }
                    (record[3], word(record, 4))
                } else {
                    (bundle, word(record, 1))
                };
                if segment == 0 || u16::from(segment) > word(self.ne, 28) {
                    return Err(InvalidResource);
                }
                return Ok(Some(EntryPoint {
                    ordinal,
                    segment,
                    offset,
                    flags: record[0],
                }));
            }
            index -= count;
            table = &rest[records.len()..];
        }
        Err(InvalidResource)
    }

    /// Imported module and ordinal for a 16:16 far-pointer fixup at a segment offset.
    pub fn far_import(
        &self,
        segment: u16,
        offset: u16,
    ) -> Result<Option<(&'a [u8], u16)>, InvalidResource> {
        if segment == 0 || segment > word(self.ne, 28) {
            return Err(InvalidResource);
        }
        let pos = usize::from(word(self.ne, 34)) + usize::from(segment - 1) * 8;
        let entry = self.ne.get(pos..pos + 8).ok_or(InvalidResource)?;
        if word(entry, 4) & 0x100 == 0 {
            return Ok(None);
        }
        let sector = u64::from(word(entry, 0));
        let shift = word(self.ne, 50);
        if sector == 0 || shift > 31 || word(entry, 4) & 8 != 0 {
            return Err(InvalidResource);
        }
        let start = usize::try_from(sector << shift).map_err(|_| InvalidResource)?;
        let tail = self.file.get(start..).ok_or(InvalidResource)?;
        let len = match word(entry, 2) {
            0 => 65536,
            n => usize::from(n),
        };
        let code = tail.get(..len).ok_or(InvalidResource)?;
        let records = tail
            .get(len..)
            .filter(|r| r.len() >= 2)
            .ok_or(InvalidResource)?;
        let records = records
            .get(2..2 + 8 * usize::from(word(records, 0)))
            .ok_or(InvalidResource)?;
        for fixup in records.chunks_exact(8) {
            if fixup[0] != 3 || !matches!(fixup[1], 1 | 5) {
                continue;
            }
            let mut source = word(fixup, 2);
            let mut remaining = code.len();
            while source != u16::MAX {
                let pos = usize::from(source);
                let pointer = code.get(pos..pos + 4).ok_or(InvalidResource)?;
                if source == offset {
                    let index = word(fixup, 4);
                    if index == 0 || index > word(self.ne, 30) {
                        return Err(InvalidResource);
                    }
                    let pos = usize::from(word(self.ne, 40)) + 2 * usize::from(index - 1);
                    let reference = self.ne.get(pos..pos + 2).ok_or(InvalidResource)?;
                    let pos = usize::from(word(self.ne, 42)) + usize::from(word(reference, 0));
                    let len = usize::from(*self.ne.get(pos).ok_or(InvalidResource)?);
                    let module = self.ne.get(pos + 1..pos + 1 + len).ok_or(InvalidResource)?;
                    return Ok(Some((module, word(fixup, 6))));
                }
                if fixup[1] == 5 {
                    break;
                } // Additive fixups have one source.
                remaining = remaining.checked_sub(1).ok_or(InvalidResource)?;
                source = word(pointer, 0);
            }
        }
        Ok(None)
    }

    pub fn ordinal(&self, name: &[u8]) -> Result<Option<u16>, InvalidResource> {
        for mut table in [self.resident, self.nonresident] {
            if table.is_empty() {
                continue;
            }
            while let Some((entry, ordinal)) = next_name(&mut table)? {
                if ordinal != 0 && entry == name {
                    return Ok(Some(ordinal));
                }
            }
        }
        Ok(None)
    }
}

struct Directory<'a> {
    file: &'a [u8],
    dir: &'a [u8],
    entries: &'a [u8],
    shift: u16,
}
impl<'a> Directory<'a> {
    fn open(file: &'a [u8]) -> Result<Self, InvalidResource> {
        let ne = header(file)?;
        let segments = usize::from(word(ne, 28));
        let count = usize::from(word(ne, 52));
        let first = segments.checked_sub(count).ok_or(InvalidResource)?;
        let dir = ne
            .get(usize::from(word(ne, 36))..usize::from(word(ne, 38)))
            .ok_or(InvalidResource)?;
        if dir.len() != 4 * count {
            return Err(InvalidResource);
        }
        let table = usize::from(word(ne, 34));
        let entries = ne.get(table..table + 8 * segments).ok_or(InvalidResource)?;
        Ok(Self {
            file,
            dir,
            entries: &entries[first * 8..],
            shift: word(ne, 50),
        })
    }

    fn entries(&self, kind: u16) -> impl Iterator<Item = (u16, &[u8])> {
        self.dir
            .chunks_exact(4)
            .zip(self.entries.chunks_exact(8))
            .filter(move |(pair, _)| word(pair, 0) == kind)
            .map(|(pair, entry)| (word(pair, 2), entry))
    }
    fn data(&self, entry: &[u8]) -> Result<&'a [u8], InvalidResource> {
        let sector = u64::from(word(entry, 0));
        let shift = self.shift;
        if sector == 0 || shift > 31 {
            return Err(InvalidResource);
        }
        let size = match word(entry, 2) {
            0 => 65536,
            n => u64::from(n),
        };
        let start = sector << shift;
        let end = usize::try_from(start + size).map_err(|_| InvalidResource)?;
        self.file.get(start as usize..end).ok_or(InvalidResource)
    }
}

pub fn resource(file: &[u8], kind: u16, id: u16) -> Result<Option<&[u8]>, InvalidResource> {
    let dir = Directory::open(file)?;
    let mut matches = dir.entries(kind).filter(|(entry_id, _)| *entry_id == id);
    let Some((_, entry)) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err(InvalidResource);
    }
    dir.data(entry).map(Some)
}

/// Enumerate resource segments of a given type in module order.
pub fn visit_resources<'a>(
    file: &'a [u8],
    kind: u16,
    mut visit: impl FnMut(u16, &'a [u8]) -> Result<(), InvalidResource>,
) -> Result<(), InvalidResource> {
    let dir = Directory::open(file)?;
    for (id, entry) in dir.entries(kind) {
        visit(id, dir.data(entry)?)?;
    }
    Ok(())
}
