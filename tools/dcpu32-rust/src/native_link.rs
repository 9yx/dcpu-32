//! Static relocatable linker for DCPU32 native ELF32 objects.
//!
//! Inputs are little-endian ET_REL files with `EM_NONE` and the profile flags
//! `0x44430101`. Allocatable sections are grouped by permissions into RX text, R
//! rodata and RW data/bss segments, each starting on a fresh page. Relocations
//! are RELA with the standard `S + A` addend rule:
//!
//! | code | kind | field |
//! |---:|---|---|
//! | 1 | ABS32 | 32-bit absolute address |
//! | 2 | PC26 | `S + A - (P + 4)`, signed 26-bit, divided by 4 |
//! | 3 | PC18 | `S + A - (P + 4)`, signed 18-bit, divided by 4 |
//! | 4 | HI22 | `(S + A) >> 10`, low 22 bits |
//! | 5 | LO10 | `(S + A) & 0x3ff`, low 10 bits |
//!
//! The finished image is serialized and validated through
//! `dcpu32::elf::{Segment, executable, Image, LoadOptions}`.

use std::collections::HashMap;

use dcpu32::elf::{self, Image, LoadOptions, Segment};

use dcpu32::user::PROGRAM_BASE as BASE;
const PAGE: u32 = 4096;
use dcpu32::elf::PROFILE_FLAGS;
const SHT_NULL: u32 = 0;
const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHF_WRITE: u32 = 1;
const SHF_ALLOC: u32 = 2;
const SHF_EXECINSTR: u32 = 4;
const SHF_TLS: u32 = 0x400;
const SHN_UNDEF: u16 = 0;
const SHN_LORESERVE: u16 = 0xff00;
const SHN_ABS: u16 = 0xfff1;
const SHN_COMMON: u16 = 0xfff2;
const STB_LOCAL: u8 = 0;
const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;
const ET_REL: u16 = 1;
const PF_R: u32 = 4;
const PF_W: u32 = 2;
const PF_X: u32 = 1;

/// Link relocatable objects into a validated DCPU32-ELF1 executable.
pub(crate) fn link(objects: &[Vec<u8>], entry: &str) -> Result<Vec<u8>, String> {
    let mut parsed = Vec::new();
    for (index, bytes) in objects.iter().enumerate() {
        let object = Object::parse(bytes).map_err(|e| format!("object {index}: {e}"))?;
        parsed.push(object);
    }
    finish(&mut parsed, entry)
}

fn half(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}
fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

fn region(data: &[u8], offset: u32, size: u32) -> Result<&[u8], String> {
    let start = offset as usize;
    let end = start
        .checked_add(size as usize)
        .ok_or("table offset overflow")?;
    data.get(start..end)
        .ok_or_else(|| "table exceeds file".into())
}

fn align_up(value: u32, align: u32) -> Result<u32, String> {
    if align > 1 && !align.is_power_of_two() {
        return Err("invalid section alignment".into());
    }
    let align = align.max(1);
    value
        .checked_add(align - 1)
        .map(|v| v & !(align - 1))
        .ok_or_else(|| "address overflow".into())
}

fn c_string(table: &[u8], offset: usize, what: &str) -> Result<String, String> {
    let tail = table
        .get(offset..)
        .ok_or_else(|| format!("{what} name outside string table"))?;
    let end = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| format!("unterminated {what} name"))?;
    std::str::from_utf8(&tail[..end])
        .map(str::to_owned)
        .map_err(|_| format!("{what} name is not UTF-8"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Rodata,
    Data,
    Bss,
}

impl Kind {
    fn flags(self) -> u32 {
        match self {
            Kind::Text => PF_R | PF_X,
            Kind::Rodata => PF_R,
            Kind::Data | Kind::Bss => PF_R | PF_W,
        }
    }
}

fn classify(name: &str, flags: u32, ty: u32) -> Result<Kind, String> {
    if flags & SHF_TLS != 0 {
        return Err(format!("unsupported TLS section {name}"));
    }
    if flags & (SHF_EXECINSTR | SHF_WRITE) == SHF_EXECINSTR | SHF_WRITE {
        return Err(format!("writable executable section {name}"));
    }
    if flags & 0x200 != 0 {
        return Err(format!("COMDAT section groups are unsupported: {name}"));
    }
    if ty == SHT_NOBITS && flags & SHF_WRITE == 0 {
        return Err(format!("unsupported read-only NOBITS section {name}"));
    }
    Ok(if flags & SHF_EXECINSTR != 0 {
        Kind::Text
    } else if flags & SHF_WRITE != 0 {
        if ty == SHT_NOBITS {
            Kind::Bss
        } else {
            Kind::Data
        }
    } else {
        Kind::Rodata
    })
}

struct Section {
    addr: u32,
    name: String,
    kind: Kind,
    align: u32,
    size: u32,
    data: Vec<u8>,
}

struct Symbol {
    name: String,
    bind: u8,
    shndx: u16,
    value: u32,
    size: u32,
}

struct Relocation {
    target: usize,
    offset: u32,
    sym: usize,
    kind: u32,
    addend: i32,
}

struct Object {
    sections: Vec<Section>,
    /// Maps original ELF section index to index in `sections`, when allocatable.
    section_map: Vec<Option<usize>>,
    symbols: Vec<Symbol>,
    relocations: Vec<Relocation>,
}

impl Object {
    fn parse(file: &[u8]) -> Result<Self, String> {
        let header = file.get(..52).ok_or("truncated ELF header")?;
        if &header[..9] != b"\x7fELF\x01\x01\x01\x00\x00" {
            return Err("expected a little-endian ELF32 object".into());
        }
        if half(header, 16) != ET_REL {
            return Err("expected an ET_REL object".into());
        }
        if half(header, 18) != 0 || word(header, 20) != 1 || word(header, 36) != PROFILE_FLAGS {
            return Err("unexpected ELF machine, version or profile flags".into());
        }
        if half(header, 40) != 52 || half(header, 46) != 40 {
            return Err("invalid ELF header sizes".into());
        }
        let shoff = word(header, 32);
        let shnum = half(header, 48) as usize;
        let shstrndx = half(header, 50) as usize;
        if shnum == 0 || shstrndx >= shnum {
            return Err("invalid section header table".into());
        }
        let table = region(file, shoff, (shnum * 40) as u32)?;
        let raw = |index: usize| -> [u32; 10] {
            let h = &table[index * 40..index * 40 + 40];
            std::array::from_fn(|i| word(h, i * 4))
        };
        let names = {
            let h = raw(shstrndx);
            if h[1] != SHT_STRTAB {
                return Err("section name table is not a string table".into());
            }
            region(file, h[4], h[5])?
        };

        let mut sections = Vec::new();
        let mut section_map = vec![None; shnum];
        let mut symtab = None;
        let mut rela_tables = Vec::new();
        for index in 0..shnum {
            let [name, ty, flags, addr, offset, size, link, info, align, entsize] = raw(index);
            let name = c_string(names, name as usize, "section")?;
            if index == 0 {
                if ty != SHT_NULL {
                    return Err("section zero is not SHT_NULL".into());
                }
                continue;
            }
            if addr != 0 {
                return Err(format!("relocatable section {name} has a non-zero address"));
            }
            match ty {
                SHT_NULL | SHT_STRTAB => {}
                SHT_NOBITS | SHT_PROGBITS => {
                    if flags & SHF_ALLOC == 0 {
                        continue;
                    }
                    if align > PAGE {
                        return Err(format!("section {name} alignment exceeds a page"));
                    }
                    let data = if ty == SHT_NOBITS {
                        Vec::new()
                    } else {
                        region(file, offset, size)?.to_vec()
                    };
                    section_map[index] = Some(sections.len());
                    sections.push(Section {
                        kind: classify(&name, flags, ty)?,
                        size,
                        name,
                        addr: 0,
                        align,
                        data,
                    });
                }
                SHT_SYMTAB => {
                    if symtab.replace(index).is_some() {
                        return Err("multiple symbol tables".into());
                    }
                    if entsize != 16 || link as usize >= shnum {
                        return Err("invalid symbol table".into());
                    }
                }
                SHT_RELA => {
                    if entsize != 12 || link as usize >= shnum || info as usize >= shnum {
                        return Err("invalid RELA table".into());
                    }
                    rela_tables.push(index);
                }
                SHT_REL => return Err("REL relocations are unsupported; use RELA".into()),
                _ if flags & SHF_ALLOC == 0 => {}
                _ => {
                    return Err(format!(
                        "unsupported allocatable section type {ty} in {name}"
                    ))
                }
            }
        }
        let symtab_index = symtab.ok_or("object has no symbol table")?;
        let [_, _, _, _, sym_off, sym_size, sym_link, sym_info, _, _] = raw(symtab_index);
        if sym_size % 16 != 0 {
            return Err("symbol table size is not a multiple of its entry size".into());
        }
        if sym_info as usize > (sym_size / 16) as usize {
            return Err("invalid symbol table info".into());
        }
        let sym_bytes = region(file, sym_off, sym_size)?;
        let strtab = {
            let h = raw(sym_link as usize);
            if h[1] != SHT_STRTAB {
                return Err("symbol string table is not a string table".into());
            }
            region(file, h[4], h[5])?
        };
        let mut symbols = Vec::with_capacity(sym_bytes.len() / 16);
        for (i, s) in sym_bytes.chunks_exact(16).enumerate() {
            let info = s[12];
            let bind = info >> 4;
            let name = c_string(strtab, word(s, 0) as usize, "symbol")?;
            if bind > STB_WEAK {
                return Err(format!("unsupported symbol binding {bind} for {name}"));
            }
            if i < sym_info as usize && bind != STB_LOCAL {
                return Err("global symbol before the first non-local symbol".into());
            }
            let symbol = Symbol {
                name,
                bind,
                shndx: half(s, 14),
                value: word(s, 4),
                size: word(s, 8),
            };
            let shndx = symbol.shndx;
            if shndx == SHN_COMMON {
                return Err(format!("common symbol {} is unsupported", symbol.name));
            }
            if shndx != SHN_ABS && (shndx as usize >= shnum || shndx >= SHN_LORESERVE) {
                return Err(format!("symbol {} has an invalid section", symbol.name));
            }
            if shndx != SHN_ABS {
                if let Some(sec) = section_map[shndx as usize] {
                    if symbol
                        .value
                        .checked_add(symbol.size)
                        .is_none_or(|end| end > sections[sec].size)
                    {
                        return Err(format!(
                            "symbol {} exceeds section {}",
                            symbol.name, sections[sec].name
                        ));
                    }
                }
            }
            symbols.push(symbol);
        }
        let mut relocations = Vec::new();
        for rela_index in rela_tables {
            let [name, _, _, _, offset, size, link, info, _, _] = raw(rela_index);
            if size % 12 != 0 || link as usize != symtab_index {
                return Err("invalid RELA section size or symbol table link".into());
            }
            let Some(target) = section_map[info as usize] else {
                continue;
            };
            for entry in region(file, offset, size)?.chunks_exact(12) {
                let r_info = word(entry, 4);
                let sym = (r_info >> 8) as usize;
                if sym >= symbols.len() {
                    return Err(format!("relocation in {name} names an unknown symbol"));
                }
                relocations.push(Relocation {
                    target,
                    offset: word(entry, 0),
                    sym,
                    kind: r_info & 0xff,
                    addend: word(entry, 8) as i32,
                });
            }
        }
        Ok(Self {
            sections,
            section_map,
            symbols,
            relocations,
        })
    }
}

struct Output {
    base: u32,
    size: u32,
    flags: u32,
    data: Vec<u8>,
}

fn patch(field: &mut [u8], kind: u32, value: u32, place: u32) -> Result<(), String> {
    let old = word(field, 0);
    let patched = match kind {
        1 => value,
        2 | 3 => {
            let bits = if kind == 2 { 26 } else { 18 };
            let displacement = i64::from(value) - i64::from(place) - 4;
            let limit = 1i64 << (bits - 1);
            if displacement % 4 != 0 || !(-limit..limit).contains(&(displacement / 4)) {
                return Err(format!(
                    "PC{bits} relocation at {place:#x} unaligned or out of range"
                ));
            }
            let mask = (1u32 << bits) - 1;
            (old & !mask) | ((displacement / 4) as u32 & mask)
        }
        4 => (old & !0x003f_ffff) | (value >> 10),
        5 => (old & !0x3ff) | (value & 0x3ff),
        _ => return Err(format!("unsupported DCPU32 relocation {kind}")),
    };
    field.copy_from_slice(&patched.to_le_bytes());
    Ok(())
}

fn finish(objects: &mut [Object], entry: &str) -> Result<Vec<u8>, String> {
    let mut cursor = BASE;
    let mut outputs = Vec::new();
    for flags in [PF_R | PF_X, PF_R, PF_R | PF_W] {
        let base = align_up(cursor, PAGE)?;
        let mut output = Output {
            base,
            size: 0,
            flags,
            data: Vec::new(),
        };
        // NOBITS occupies memory after the file-backed prefix of a PT_LOAD.
        for zero_fill in [false, true] {
            for sec in objects.iter_mut().flat_map(|o| &mut o.sections) {
                if sec.kind.flags() != flags || (sec.kind == Kind::Bss) != zero_fill {
                    continue;
                }
                let offset = align_up(output.size, sec.align)?;
                sec.addr = base.checked_add(offset).ok_or("section address overflow")?;
                output.size = offset
                    .checked_add(sec.size)
                    .ok_or("segment size overflow")?;
                if !sec.data.is_empty() {
                    output.data.resize(offset as usize, 0);
                    output.data.extend_from_slice(&sec.data);
                }
            }
        }
        cursor = base
            .checked_add(output.size)
            .ok_or("image exceeds address space")?;
        if output.size > 0 {
            outputs.push(output);
        }
    }

    // Keep the winning global definition across objects. Locals are always
    // resolved against their own symbol table, including anonymous sections.
    let mut globals = HashMap::<&str, (&Symbol, u32, bool)>::new();
    let address = |o: &Object, sym: &Symbol| -> Result<(u32, bool), String> {
        if sym.shndx == SHN_ABS {
            return Ok((sym.value, false));
        }
        let i = o.section_map[sym.shndx as usize]
            .ok_or_else(|| format!("symbol {} has no loadable section", sym.name))?;
        let section = &o.sections[i];
        Ok((
            section
                .addr
                .checked_add(sym.value)
                .ok_or("symbol address overflow")?,
            section.kind == Kind::Text && sym.value < section.size,
        ))
    };
    for object in objects.iter() {
        for sym in &object.symbols {
            if sym.bind == STB_LOCAL || sym.shndx == SHN_UNDEF {
                continue;
            }
            let (addr, executable) = address(object, sym)?;
            if let Some((previous, _, _)) = globals.get(sym.name.as_str()) {
                if sym.bind == STB_WEAK {
                    continue;
                }
                if previous.bind != STB_WEAK {
                    return Err(format!("duplicate definition of {}", sym.name));
                }
            }
            globals.insert(&sym.name, (sym, addr, executable));
        }
    }
    let &(_, start, executable) = globals
        .get(entry)
        .ok_or_else(|| format!("undefined entry symbol {entry}"))?;
    if !executable {
        return Err(format!("entry {entry} is outside executable code"));
    }

    for object in objects.iter() {
        for reloc in &object.relocations {
            let sym = &object.symbols[reloc.sym];
            let addr = if sym.bind == STB_LOCAL {
                address(object, sym)?.0
            } else if let Some(&(_, addr, _)) = globals.get(sym.name.as_str()) {
                addr
            } else if sym.bind == STB_WEAK {
                0
            } else {
                return Err(format!("undefined symbol {}", sym.name));
            };
            let sec = &object.sections[reloc.target];
            if reloc
                .offset
                .checked_add(4)
                .is_none_or(|end| end as usize > sec.data.len())
            {
                return Err(format!("relocation outside file data of {}", sec.name));
            }
            let place = sec.addr + reloc.offset;
            let output = outputs
                .iter_mut()
                .find(|s| s.flags == sec.kind.flags())
                .unwrap();
            let offset = (place - output.base) as usize;
            patch(
                &mut output.data[offset..offset + 4],
                reloc.kind,
                addr.wrapping_add(reloc.addend as u32),
                place,
            )?;
        }
    }
    let segments = outputs
        .iter()
        .map(|s| Segment {
            va: s.base,
            file: &s.data,
            mem_len: s.size,
            elf_flags: s.flags,
        })
        .collect::<Vec<_>>();
    let file = elf::executable(start, &segments)?;
    Image::parse(&file)
        .and_then(|i| i.validate(&LoadOptions::new(0x8000_0000)))
        .map_err(|e| format!("invalid linked image: {e}"))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_branches_use_next_pc_and_preserve_opcode() {
        for (kind, bits) in [(2, 26), (3, 18)] {
            let mut word = 0x9c00_0000u32.to_le_bytes();
            patch(&mut word, kind, BASE, BASE + 4).unwrap();
            assert_eq!(u32::from_le_bytes(word), 0x9c00_0000 | ((1 << bits) - 2));
            assert!(patch(&mut word, kind, BASE + 2, BASE).is_err());
            assert!(patch(&mut word, kind, BASE + 4 + (2 << bits), BASE).is_err());
        }
    }

    #[test]
    fn foreign_and_truncated_objects_are_rejected() {
        let executable = elf::executable(BASE, &[]).unwrap();
        assert!(link(&[executable], "_start")
            .unwrap_err()
            .contains("ET_REL"));
        assert!(link(&[vec![0; 16]], "_start").is_err());
    }
}
