//! Compact non-loadable ELF data without renumbering sections or symbols.
use alloc::{vec, vec::Vec};

use super::elf32::{Elf, contents, half, word};

const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHT_DYNSYM: u32 = 11;
const SHT_GROUP: u32 = 17;
const SHT_SYMTAB_SHNDX: u32 = 18;

const SHF_ALLOC: u32 = 2;
const SHF_INFO_LINK: u32 = 0x40;

pub(super) fn remove(data: &[u8]) -> Result<Option<Vec<u8>>, &'static [u8]> {
    let elf = Elf::parse(data).map_err(|()| b"invalid ELF32 header".as_slice())?
        .ok_or(b"unsupported ELF input".as_slice())?;
    let protected = protected_bytes(data, &elf).ok_or(b"invalid ELF32 program headers".as_slice())?;
    if elf.count == 0 { return Ok(None); }
    // Validate symbol strings and section references before producing a replacement.
    elf.symbols(|_| {}).map_err(|()| b"invalid ELF32 symbol table".as_slice())?;
    compact(data, &elf, protected).ok_or(b"invalid or oversized ELF32 layout".as_slice())
}

#[derive(Clone, Copy)]
struct Section<'a> {
    kind: u32,
    flags: u32,
    offset: usize,
    link: usize,
    info: usize,
    alignment: usize,
    stride: usize,
    data: &'a [u8],
}

impl<'a> Section<'a> {
    fn read(data: &'a [u8], header: &[u8]) -> Option<Self> {
        let kind = word(header, 4)?;
        let alignment = (word(header, 32)? as usize).max(1);
        if !alignment.is_power_of_two() { return None; }
        Some(Self {
            kind, flags: word(header, 8)?, offset: word(header, 16)? as usize,
            link: word(header, 24)? as usize, info: word(header, 28)? as usize,
            alignment, stride: word(header, 36)? as usize,
            data: if matches!(kind, 0 | SHT_NOBITS) { &[] } else { contents(data, header)? },
        })
    }

    fn relocations(&self) -> bool {
        matches!(self.kind, SHT_REL | SHT_RELA)
    }

    fn symbols(&self) -> bool {
        matches!(self.kind, SHT_SYMTAB | SHT_DYNSYM)
    }
}

fn compact(data: &[u8], elf: &Elf<'_>, protected: usize) -> Option<Option<Vec<u8>>> {
    let mut sections = Vec::new();
    for index in 0..elf.count {
        sections.push(Section::read(data, elf.section(index)?)?);
    }
    let mut keep = vec![true; sections.len()];
    for (index, section) in sections.iter().enumerate().skip(1) {
        if section.flags & SHF_ALLOC != 0 || index == elf.section_names as usize { continue; }
        let name = elf.section_name(index as u32).unwrap_or_default();
        let debug = name.starts_with(b".debug") || name.starts_with(b".zdebug_")
            || name.starts_with(b".stab")
            || matches!(name, b".gdb_index" | b".gnu_debuglink" | b".gnu_debugaltlink" | b".comment");
        let executable_symbols = !elf.relocatable() && matches!(
            section.kind, SHT_SYMTAB | SHT_STRTAB | SHT_SYMTAB_SHNDX | SHT_REL | SHT_RELA
        );
        keep[index] = !debug && !executable_symbols;
    }
    // Relocations for a discarded debug section are themselves debug data.
    for (index, section) in sections.iter().enumerate().skip(1) {
        if section.relocations() && section.flags & SHF_ALLOC == 0 && !*keep.get(section.info)? {
            keep[index] = false;
        }
    }

    let mut extended = vec![None; sections.len()];
    for (index, section) in sections.iter().enumerate().skip(1) {
        if section.kind == SHT_SYMTAB_SHNDX {
            *extended.get_mut(section.link)? = Some(index);
        }
    }
    preserve_references(&sections, &extended, protected, &mut keep)?;

    if keep.iter().all(|&keep| keep) { return Some(None); }

    let mut output = data.get(..protected)?.to_vec();
    let mut table = data.get(elf.base as usize..)?
        .get(..(elf.stride as usize).checked_mul(sections.len())?)?.to_vec();

    // Preserve file order when compacting the sections outside the loader's range.
    let mut order: Vec<_> = (1..sections.len()).collect();
    order.sort_unstable_by_key(|&index| sections[index].offset);
    for index in order {
        let header = &mut table[index * elf.stride as usize..];
        if !keep[index] {
            header[..elf.stride as usize].fill(0);
            continue;
        }
        let section = sections[index];
        if section.data.is_empty() { continue; }
        let old_end = section.offset.checked_add(section.data.len())?;
        let offset = if section.offset < protected {
            // A section can overlap the protected bytes only if all of it was copied.
            if old_end > protected { return None; }
            section.offset
        } else {
            let offset = align(&mut output, section.alignment)?;
            append(&mut output, section.data)?;
            offset
        };
        put(&mut header[16..20], offset)?;
        if section.symbols() && offset >= protected {
            clear_debug_symbols(section, extended[index].map(|i| sections[i]), &keep, &mut output[offset..])?;
        }
    }

    let offset = align(&mut output, 4)?;
    append(&mut output, &table)?;
    put(&mut output[32..36], offset)?;
    Some(Some(output))
}

fn preserve_references(
    sections: &[Section<'_>], extended: &[Option<usize>], protected: usize, keep: &mut [bool],
) -> Option<()> {
    let mut queue: Vec<_> = (1..sections.len()).filter(|&index| keep[index]).collect();
    while let Some(index) = queue.pop() {
        let section = sections[index];
        mark(keep, &mut queue, section.link)?;
        if section.relocations() || section.flags & SHF_INFO_LINK != 0 {
            mark(keep, &mut queue, section.info)?;
        }
        if section.kind == SHT_GROUP {
            let members = section.data.get(4..)?;
            if members.len() % 4 != 0 { return None; }
            for member in members.chunks_exact(4) {
                mark(keep, &mut queue, word(member, 0)? as usize)?;
            }
            let symbols = *sections.get(section.link)?;
            let extra = extended[section.link].map(|i| sections[i]);
            if let Some(target) = symbol_section(symbols, extra, section.info)? {
                mark(keep, &mut queue, target)?;
            }
        }
        if section.symbols() {
            if let Some(extra) = extended[index] { mark(keep, &mut queue, extra)?; }
            let count = section.data.len().checked_div(section.stride)?;
            for symbol in 1..count {
                let entry = symbol.checked_mul(section.stride)?;
                let named_external = section.data.get(entry.checked_add(12)?)? >> 4 != 0
                    && word(section.data, entry)? != 0;
                // Keep external definitions and avoid changing mapped entries
                // or extended-index pairs.
                if named_external || section.offset < protected
                    || half(section.data, entry.checked_add(14)?)? == 0xffff
                {
                    if let Some(target) = symbol_section(section, extended[index].map(|i| sections[i]), symbol)? {
                        mark(keep, &mut queue, target)?;
                    }
                }
            }
        }
        if section.relocations() {
            let symbols = *sections.get(section.link)?;
            if !symbols.symbols() { return None; }
            let extra = extended[section.link].map(|i| sections[i]);
            let stride = if section.kind == SHT_RELA { 12 } else { 8 };
            if section.data.len() % stride != 0 { return None; }
            for relocation in section.data.chunks_exact(stride) {
                let symbol = (word(relocation, 4)? >> 8) as usize;
                if let Some(target) = symbol_section(symbols, extra, symbol)? {
                    mark(keep, &mut queue, target)?;
                }
            }
        }
    }
    Some(())
}

fn mark(keep: &mut [bool], queue: &mut Vec<usize>, index: usize) -> Option<()> {
    let keep = keep.get_mut(index)?;
    if !*keep {
        *keep = true;
        queue.push(index);
    }
    Some(())
}

fn symbol_section(symbols: Section<'_>, extra: Option<Section<'_>>, index: usize) -> Option<Option<usize>> {
    if symbols.stride < 16 { return None; }
    let base = index.checked_mul(symbols.stride)?;
    let entry = symbols.data.get(base..)?.get(..16)?;
    match half(entry, 14)? {
        0 => Some(None),
        0xffff => Some(Some(word(extra?.data, index.checked_mul(4)?)? as usize)),
        number if number < 0xff00 => Some(Some(number as usize)),
        _ => Some(None),
    }
}

fn clear_debug_symbols(
    section: Section<'_>, extra: Option<Section<'_>>, keep: &[bool], output: &mut [u8],
) -> Option<()> {
    let count = section.data.len().checked_div(section.stride)?;
    for index in 1..count {
        if let Some(target) = symbol_section(section, extra, index)? {
            if !*keep.get(target)? {
                let offset = index.checked_mul(section.stride)?;
                let entry = output.get_mut(offset..)?.get_mut(..section.stride)?;
                let binding = entry[12] & 0xf0;
                entry.fill(0);
                entry[12] = binding;
            }
        }
    }
    Some(())
}

fn protected_bytes(data: &[u8], elf: &Elf<'_>) -> Option<usize> {
    let mut end = half(data, 40)? as usize;
    if end < 52 { return None; }
    let offset = word(data, 28)? as usize;
    let stride = half(data, 42)? as usize;
    let count = match half(data, 44)? {
        0xffff => word(elf.section(0)?, 28)? as usize,
        count => count as usize,
    };
    if count != 0 {
        if offset == 0 || stride < 32 { return None; }
        let length = count.checked_mul(stride)?;
        let program = data.get(offset..)?.get(..length)?;
        end = end.max(offset.checked_add(length)?);
        for entry in program.chunks_exact(stride) {
            let size = word(entry, 16)? as usize;
            if size != 0 {
                end = end.max((word(entry, 4)? as usize).checked_add(size)?);
            }
        }
    }
    (end <= data.len()).then_some(end)
}

fn align(output: &mut Vec<u8>, alignment: usize) -> Option<usize> {
    let end = output.len().checked_add(alignment - 1)? & !(alignment - 1);
    output.try_reserve(end - output.len()).ok()?;
    output.resize(end, 0);
    Some(end)
}

fn append(output: &mut Vec<u8>, data: &[u8]) -> Option<()> {
    output.try_reserve(data.len()).ok()?;
    output.extend_from_slice(data);
    Some(())
}

fn put(destination: &mut [u8], value: usize) -> Option<()> {
    destination.copy_from_slice(&u32::try_from(value).ok()?.to_le_bytes());
    Some(())
}
