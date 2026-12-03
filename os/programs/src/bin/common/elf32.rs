//! Read symbols in 32-bit little-endian ELF objects linked for the guest.

pub(super) const ET_REL: u16 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_NOBITS: u32 = 8;
const SHT_DYNSYM: u32 = 11;
const SHT_SYMTAB_SHNDX: u32 = 18;

const SHN_UNDEF: u16 = 0;
const SHN_ABS: u16 = 0xfff1;
const SHN_COMMON: u16 = 0xfff2;
const SHN_XINDEX: u16 = 0xffff;

pub(super) struct Elf<'a> {
    data: &'a [u8],
    kind: u16,
    pub base: u32,
    pub stride: u32,
    pub count: u32,
    pub section_names: u32,
}

pub(super) struct Symbol<'a> {
    pub name: &'a [u8],
    pub value: u32,
    pub size: u32,
    pub binding: u8,
    pub kind: u8,
    section: SectionIndex,
}

#[derive(Clone, Copy)]
enum SectionIndex {
    Undefined,
    Absolute,
    Common,
    Real(u32),
    Reserved,
}

impl Symbol<'_> {
    pub fn external(&self) -> bool {
        matches!(self.binding, 1 | 2 | 10)
    }

    pub fn undefined(&self) -> bool {
        matches!(self.section, SectionIndex::Undefined)
    }

    pub fn definition(&self) -> bool {
        self.external() && !self.undefined() && !matches!(self.kind, 3 | 4) && !self.name.is_empty()
    }
}

impl<'a> Elf<'a> {
    pub fn parse_relocatable(data: &'a [u8]) -> Result<Option<Self>, ()> {
        if half(data, 16) != Some(ET_REL) {
            return Ok(None);
        }
        Self::parse(data)
    }

    pub fn parse(data: &'a [u8]) -> Result<Option<Self>, ()> {
        if !data.starts_with(b"\x7fELF\x01\x01\x01") {
            return Ok(None);
        }
        let kind = half(data, 16).ok_or(())?;
        if !matches!(kind, ET_REL | 2 | 3) {
            return Ok(None);
        }
        let base = word(data, 32).ok_or(())?;
        let stride = u32::from(half(data, 46).ok_or(())?);
        let mut count = u32::from(half(data, 48).ok_or(())?);
        let mut section_names = u32::from(half(data, 50).ok_or(())?);
        if base == 0 {
            if count != 0 || section_names != 0 || kind == ET_REL {
                return Err(());
            }
        } else {
            if stride < 40 { return Err(()); }
            let first = region(data, base, 40).ok_or(())?;
            if count == 0 { count = word(first, 20).ok_or(())?; }
            if section_names == u32::from(SHN_XINDEX) {
                section_names = word(first, 24).ok_or(())?;
            }
            if count == 0 || section_names >= count { return Err(()); }
            region(data, base, count.checked_mul(stride).ok_or(())?).ok_or(())?;
        }
        Ok(Some(Self { data, kind, base, stride, count, section_names }))
    }

    pub fn relocatable(&self) -> bool {
        self.kind == ET_REL
    }

    pub fn symbols(&self, mut emit: impl FnMut(Symbol<'a>)) -> Result<(), ()> {
        let mut found = false;
        for kind in [SHT_SYMTAB, SHT_DYNSYM] {
            for index in 1..self.count {
                let header = self.section(index).ok_or(())?;
                if word(header, 4) != Some(kind) { continue; }
                found = true;
                self.table(index, header, &mut emit)?;
            }
            if found || self.relocatable() { break; }
        }
        Ok(())
    }

    fn table(
        &self, index: u32, header: &[u8], emit: &mut impl FnMut(Symbol<'a>),
    ) -> Result<(), ()> {
        let symbols = contents(self.data, header).ok_or(())?;
        let stride = word(header, 36).ok_or(())? as usize;
        if stride < 16 || symbols.len() % stride != 0 { return Err(()); }
        let strings = self.string_table(word(header, 24).ok_or(())?).ok_or(())?;
        let mut extra_indices = None;
        for (number, entry) in symbols.chunks_exact(stride).enumerate() {
            if number == 0 { continue; } // STN_UNDEF
            let name = string(strings, word(entry, 0).ok_or(())?).ok_or(())?;
            let section = match half(entry, 14).ok_or(())? {
                SHN_UNDEF => SectionIndex::Undefined,
                SHN_ABS => SectionIndex::Absolute,
                SHN_COMMON => SectionIndex::Common,
                SHN_XINDEX => {
                    let indices = match extra_indices {
                        Some(indices) => indices,
                        None => {
                            let indices = self.extended_indices(index).ok_or(())?;
                            extra_indices = Some(indices);
                            indices
                        }
                    };
                    SectionIndex::Real(word(indices, number.checked_mul(4).ok_or(())?).ok_or(())?)
                }
                index if index < 0xff00 => SectionIndex::Real(u32::from(index)),
                _ => SectionIndex::Reserved,
            };
            if let SectionIndex::Real(index) = section {
                if index == 0 || index >= self.count { return Err(()); }
            }
            emit(Symbol {
                name, section, value: word(entry, 4).ok_or(())?, size: word(entry, 8).ok_or(())?,
                binding: entry[12] >> 4, kind: entry[12] & 15,
            });
        }
        Ok(())
    }

    pub fn section(&self, index: u32) -> Option<&'a [u8]> {
        if index >= self.count { return None; }
        region(self.data, self.base.checked_add(index.checked_mul(self.stride)?)?, 40)
    }

    fn string_table(&self, index: u32) -> Option<&'a [u8]> {
        let header = self.section(index)?;
        if word(header, 4)? != SHT_STRTAB { return None; }
        contents(self.data, header)
    }

    fn extended_indices(&self, for_table: u32) -> Option<&'a [u8]> {
        for index in 1..self.count {
            let header = self.section(index)?;
            if word(header, 4)? == SHT_SYMTAB_SHNDX && word(header, 24)? == for_table {
                return contents(self.data, header);
            }
        }
        None
    }

    pub fn redundant_name(&self, symbol: &Symbol<'a>) -> Option<&'a [u8]> {
        let SectionIndex::Real(index) = symbol.section else { return None; };
        self.section_name(index)
    }

    pub fn section_name(&self, index: u32) -> Option<&'a [u8]> {
        let names = self.string_table(self.section_names)?;
        string(names, word(self.section(index)?, 0)?)
    }

    pub fn symbol_type(&self, symbol: &Symbol<'_>) -> u8 {
        let letter = match symbol.section {
            SectionIndex::Undefined => return b'U',
            SectionIndex::Absolute => b'A',
            SectionIndex::Common => b'C',
            SectionIndex::Reserved => b'?',
            SectionIndex::Real(index) => {
                let Some(header) = self.section(index) else { return b'?'; };
                let flags = word(header, 8).unwrap_or(0);
                if flags & 2 == 0 { b'N' }
                else if flags & 4 != 0 { b'T' }
                else if word(header, 4) == Some(SHT_NOBITS) { b'B' }
                else if flags & 1 != 0 { b'D' }
                else { b'R' }
            }
        };
        if symbol.external() { letter } else { letter.to_ascii_lowercase() }
    }
}

fn string(table: &[u8], offset: u32) -> Option<&[u8]> {
    let tail = table.get(offset as usize..)?;
    let end = tail.iter().position(|&byte| byte == 0)?;
    Some(&tail[..end])
}

pub(super) fn contents<'a>(data: &'a [u8], section: &[u8]) -> Option<&'a [u8]> {
    region(data, word(section, 16)?, word(section, 20)?)
}

fn region(data: &[u8], offset: u32, length: u32) -> Option<&[u8]> {
    let end = u64::from(offset) + u64::from(length);
    data.get(offset as usize..usize::try_from(end).ok()?)
}

pub(super) fn word(bytes: &[u8], index: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(index..index.checked_add(4)?)?.try_into().ok()?))
}

pub(super) fn half(bytes: &[u8], index: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(index..index.checked_add(2)?)?.try_into().ok()?))
}
