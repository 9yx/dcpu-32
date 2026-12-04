//! Read-only resource directory of a segmented Windows NE module.
#![no_std]
#![forbid(unsafe_code)]
pub mod os2;

const TYPE_BYTES: usize = 8;
const RECORD_BYTES: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidResource;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceId<'a> {
    Number(u32),
    Name(&'a [u8]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModuleIdentity {
    pub device: u32,
    pub inode: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceKey {
    module: ModuleIdentity,
    record_offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Resources<'a> {
    file: &'a [u8],
    table: &'a [u8],
    names_start: usize,
    unit: usize,
    module: Option<ModuleIdentity>,
}

impl<'a> Resources<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, InvalidResource> {
        let offset = u32::from_le_bytes(
            file.get(0x3c..0x40)
                .ok_or(InvalidResource)?
                .try_into()
                .unwrap(),
        ) as usize;
        let ne = file.get(offset..).ok_or(InvalidResource)?;
        if !file.starts_with(b"MZ") || !ne.starts_with(b"NE") || ne.len() < 0x28 || offset < 0x40 {
            return Err(InvalidResource);
        }
        let start = usize::from(word(ne, 0x24));
        let end = usize::from(word(ne, 0x26));
        if start == end {
            return Ok(Self {
                file,
                table: &[],
                names_start: 0,
                unit: 1,
                module: None,
            });
        }
        let table = ne.get(start..end).ok_or(InvalidResource)?;
        if start < 0x28 || table.len() < 4 {
            return Err(InvalidResource);
        }
        let shift = u32::from(word(table, 0));
        if shift >= 32 {
            return Err(InvalidResource);
        }
        let mut remaining = &table[2..];
        while let Some((_, _, rest)) = next_group(remaining)? {
            remaining = rest;
        }
        Ok(Self {
            file,
            table,
            names_start: table.len() - remaining.len() + 2,
            unit: 1usize << shift,
            module: None,
        })
    }

    pub fn with_module_identity(mut self, module: ModuleIdentity) -> Self {
        self.module = Some(module);
        self
    }

    pub fn group(&self, kind: ResourceId<'_>) -> Result<ResourceGroup<'a>, InvalidResource> {
        let mut remaining = self.table.get(2..).unwrap_or(b"\0\0");
        let mut selected = None;
        while let Some((id, records, rest)) = next_group(remaining)? {
            if self.matches(id, kind)? && selected.replace(records).is_some() {
                return Err(InvalidResource);
            }
            remaining = rest;
        }
        Ok(ResourceGroup {
            resources: *self,
            records: selected.unwrap_or(&[]),
        })
    }

    pub fn find(
        &self,
        kind: ResourceId<'_>,
        id: ResourceId<'_>,
    ) -> Result<Option<&'a [u8]>, InvalidResource> {
        self.find_entry(kind, id)?.map(|entry| entry.data()).transpose()
    }

    pub fn find_entry(
        &self,
        kind: ResourceId<'_>,
        id: ResourceId<'_>,
    ) -> Result<Option<Resource<'a>>, InvalidResource> {
        let mut found = None;
        for resource in self.group(kind)?.iter() {
            if self.matches(word(resource.record, 6), id)? {
                if found.is_some() {
                    return Err(InvalidResource);
                }
                found = Some(resource);
            }
        }
        Ok(found)
    }

    fn matches(&self, actual: u16, desired: ResourceId<'_>) -> Result<bool, InvalidResource> {
        Ok(match desired {
            ResourceId::Number(number) => numeric_id(actual) == Some(number),
            ResourceId::Name(name) if numeric_id(actual).is_none() => {
                let offset = usize::from(actual);
                if offset < self.names_start {
                    return Err(InvalidResource);
                }
                let tail = self.table.get(offset..).ok_or(InvalidResource)?;
                let (&length, tail) = tail.split_first().ok_or(InvalidResource)?;
                let candidate = tail.get(..usize::from(length)).ok_or(InvalidResource)?;
                candidate.eq_ignore_ascii_case(name)
            }
            ResourceId::Name(_) => false,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceGroup<'a> {
    resources: Resources<'a>,
    records: &'a [u8],
}

impl<'a> ResourceGroup<'a> {
    pub fn iter(self) -> impl ExactSizeIterator<Item = Resource<'a>> + 'a {
        let resources = self.resources;
        self.records
            .chunks_exact(RECORD_BYTES)
            .map(move |record| Resource { resources, record })
    }
}

pub struct Resource<'a> {
    resources: Resources<'a>,
    record: &'a [u8],
}

impl<'a> Resource<'a> {
    /// Identify this resource table entry, including aliases of the same payload.
    pub fn key(&self) -> Option<ResourceKey> {
        let module = self.resources.module?;
        // The parser constructs record from a subslice of this exact module.
        let record_offset = self.record.as_ptr() as usize - self.resources.file.as_ptr() as usize;
        Some(ResourceKey { module, record_offset })
    }

    pub fn number(&self) -> Option<u32> {
        numeric_id(word(self.record, 6))
    }

    pub fn data(&self) -> Result<&'a [u8], InvalidResource> {
        let scaled = |field| usize::from(word(self.record, field)).checked_mul(self.resources.unit);
        let start = scaled(0).ok_or(InvalidResource)?;
        let end = start
            .checked_add(scaled(2).ok_or(InvalidResource)?)
            .ok_or(InvalidResource)?;
        self.resources.file.get(start..end).ok_or(InvalidResource)
    }
}

fn next_group(table: &[u8]) -> Result<Option<(u16, &[u8], &[u8])>, InvalidResource> {
    if table.len() < 2 {
        return Err(InvalidResource);
    }
    let id = word(table, 0);
    if id == 0 {
        return Ok(None);
    }
    let header = table.get(..TYPE_BYTES).ok_or(InvalidResource)?;
    let count = usize::from(word(header, 2));
    let (records, rest) = table[TYPE_BYTES..]
        .split_at_checked(count * RECORD_BYTES)
        .ok_or(InvalidResource)?;
    Ok(Some((id, records, rest)))
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn numeric_id(id: u16) -> Option<u32> {
    (id & 0x8000 != 0).then_some(u32::from(id & 0x7fff))
}
