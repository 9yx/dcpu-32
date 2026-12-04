//! ELF32 tables for the DCPU32 shared-object profile.
use super::{c_string, half, region, word, Symbol, PF_R, PF_W, PF_X, SHN_UNDEF, STB_GLOBAL, STB_WEAK};
use dcpu32_elf::{self as elf, Segment};
use std::{collections::HashMap, path::Path};

const DT_NULL: u32 = 0;
const DT_NEEDED: u32 = 1;
const DT_HASH: u32 = 4;
const DT_STRTAB: u32 = 5;
const DT_SYMTAB: u32 = 6;
const DT_RELA: u32 = 7;
const DT_RELASZ: u32 = 8;
const DT_RELAENT: u32 = 9;
const DT_STRSZ: u32 = 10;
const DT_SYMENT: u32 = 11;
const DT_SONAME: u32 = 14;
const DT_SYMBOLIC: u32 = 16;
const DT_TEXTREL: u32 = 22;
const R_RELATIVE: u32 = 6;
const R_RELATIVE_HI22: u32 = 7;
const R_RELATIVE_LO10: u32 = 8;
const SHF_ALLOC: u32 = 2;

pub(super) fn dependency_name(file: &[u8], path: &Path) -> Result<String, String> {
    let header = file.get(..52).ok_or("truncated shared ELF header")?;
    if &header[..9] != b"\x7fELF\x01\x01\x01\x00\x00"
        || half(header, 16) != 3
        || half(header, 18) != 0
        || word(header, 20) != 1
        || word(header, 36) != elf::SHARED_PROFILE_FLAGS
        || half(header, 40) != 52
        || half(header, 42) != 32
    {
        return Err("expected a DCPU32 ELF32 shared object".into());
    }

    let headers = region(file, word(header, 28), u32::from(half(header, 44)) * 32)?;
    let mut segments = headers.chunks_exact(32).filter(|ph| word(ph, 0) == 2);
    let dynamic = segments.next().ok_or("missing PT_DYNAMIC")?;
    if segments.next().is_some() || word(dynamic, 16) % 8 != 0 {
        return Err("invalid PT_DYNAMIC".into());
    }
    let tags = region(file, word(dynamic, 4), word(dynamic, 16))?;
    let mut soname = None;
    let mut strtab = None;
    let mut strsz = None;
    let mut entries = tags.chunks_exact(8);
    loop {
        let tag = entries.next().ok_or("unterminated PT_DYNAMIC")?;
        match word(tag, 0) {
            DT_NULL => break,
            DT_SONAME => soname = Some(word(tag, 4)),
            DT_STRTAB => strtab = Some(word(tag, 4)),
            DT_STRSZ => strsz = Some(word(tag, 4)),
            _ => {}
        }
    }
    let Some(offset) = soname else {
        return path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .ok_or_else(|| "shared library has no UTF-8 filename".into());
    };
    let address = strtab.ok_or("missing DT_STRTAB")?;
    let size = strsz.ok_or("missing DT_STRSZ")?;
    let strings = headers.chunks_exact(32).filter(|ph| word(ph, 0) == 1)
        .find_map(|ph| {
            let relative = address.checked_sub(word(ph, 8))?;
            if relative.checked_add(size)? > word(ph, 16) {
                return None;
            }
            word(ph, 4).checked_add(relative)
        })
        .ok_or("DT_STRTAB outside file-backed PT_LOAD")?;
    let name = c_string(region(file, strings, size)?, offset as usize, "DT_SONAME")?;
    if name.is_empty() {
        return Err("empty DT_SONAME".into());
    }
    Ok(name)
}

pub(super) fn exported(symbol: &Symbol) -> bool {
    matches!(symbol.bind, STB_GLOBAL | STB_WEAK) && matches!(symbol.visibility, 0 | 3)
}

struct DynamicSymbol {
    name: u32,
    value: u32,
    size: u32,
    info: u8,
    visibility: u8,
    section: u16,
}

pub(super) struct Tables {
    strings: Vec<u8>,
    symbols: Vec<DynamicSymbol>,
    indices: HashMap<String, u32>,
    relocations: Vec<u8>,
    textrel: bool,
    symbolic: bool,
}

impl Tables {
    pub(super) fn new(symbolic: bool) -> Self {
        Self {
            strings: vec![0],
            symbols: Vec::new(),
            indices: HashMap::new(),
            relocations: Vec::new(),
            textrel: false,
            symbolic,
        }
    }

    pub(super) fn has_text_relocations(&self) -> bool { self.textrel }

    fn string(&mut self, text: &str) -> Result<u32, String> {
        if text.as_bytes().contains(&0) {
            return Err("dynamic string contains NUL".into());
        }
        let offset = size(&self.strings)?;
        self.strings.extend(text.as_bytes());
        self.strings.push(0);
        Ok(offset)
    }

    pub(super) fn symbol(&mut self, symbol: &Symbol, value: u32, section: u16) -> Result<u32, String> {
        if let Some(&index) = self.indices.get(&symbol.name) {
            let previous = &mut self.symbols[index as usize - 1];
            if symbol.bind == STB_GLOBAL {
                previous.info = (STB_GLOBAL << 4) | (previous.info & 15);
            }
            return Ok(index);
        }
        if symbol.name.is_empty() || symbol.kind > 2 {
            return Err(format!("unsupported dynamic symbol {}", symbol.name));
        }
        let index = u32::try_from(self.symbols.len() + 1)
            .ok().filter(|i| *i <= 0x00ff_ffff)
            .ok_or("too many dynamic symbols")?;
        let name = self.string(&symbol.name)?;
        self.indices.insert(symbol.name.clone(), index);
        self.symbols.push(DynamicSymbol {
            name, value, size: symbol.size, info: (symbol.bind << 4) | symbol.kind,
            visibility: symbol.visibility, section,
        });
        Ok(index)
    }

    // True means the runtime linker must patch this field. Internal
    // PC-relative values are invariant under the load bias.
    pub(super) fn relocation(
        &mut self, symbol: &Symbol, defined: bool, relative: bool, place: u32,
        kind: u32, address: u32, addend: u32, flags: u32,
    ) -> Result<bool, String> {
        let preemptible = if defined && !self.symbolic && symbol.bind != super::STB_LOCAL && symbol.visibility == 0 {
            self.indices.get(&symbol.name).copied().filter(|&index| {
                let entry = &self.symbols[index as usize - 1];
                entry.section != SHN_UNDEF && entry.visibility == 0
            })
        } else {
            None
        };
        let value = address.wrapping_add(addend);
        let (index, kind, value) = match (defined, relative, kind, preemptible) {
            (true, _, 1..=5, Some(index)) => (index, kind, addend),
            (false, _, 1..=5, _) => {
                if symbol.visibility != 0 {
                    return Err(format!("undefined non-default symbol {}", symbol.name));
                }
                (self.symbol(symbol, 0, SHN_UNDEF)?, kind, addend)
            }
            (true, true, 1, None) => (0, R_RELATIVE, value),
            (true, true, 4, None) => (0, R_RELATIVE_HI22, value),
            (true, true, 5, None) => (0, R_RELATIVE_LO10, value),
            (true, false, 2 | 3, None) => (0, kind, value),
            (true, _, 1..=5, None) => return Ok(false),
            _ => return Err(format!("unsupported DCPU32 relocation {kind}")),
        };
        self.textrel |= flags & PF_W == 0;
        words(&mut self.relocations, [place, (index << 8) | kind, value]);
        Ok(true)
    }

    fn symbol_bytes(&self) -> Vec<u8> {
        let mut data = vec![0; 16]; // STN_UNDEF.
        for symbol in &self.symbols {
            words(&mut data, [symbol.name, symbol.value, symbol.size]);
            data.extend([symbol.info, symbol.visibility]);
            data.extend(symbol.section.to_le_bytes());
        }
        data
    }

    fn hash(&self) -> Vec<u8> {
        let mut buckets = vec![0; (self.symbols.len() / 4).max(1)];
        let mut chains = vec![0; self.symbols.len() + 1];
        for (i, symbol) in self.symbols.iter().enumerate() {
            let source = &self.strings[symbol.name as usize..];
            let end = source.iter().position(|b| *b == 0).unwrap();
            let bucket = elf_hash(&source[..end]) as usize % buckets.len();
            chains[i + 1] = buckets[bucket];
            buckets[bucket] = i as u32 + 1;
        }
        let mut output = Vec::new();
        words(&mut output, [buckets.len() as u32, chains.len() as u32]);
        words(&mut output, buckets);
        words(&mut output, chains);
        output
    }

    pub(super) fn finish(
        mut self, segments: Vec<Segment<'_>>, base: u32, alignment: u32, soname: Option<&str>, needed: &[String],
    ) -> Result<Vec<u8>, String> {
        if segments.is_empty() {
            return Err("shared object has no loadable sections".into());
        }
        let soname = soname.map(|name| self.string(name)).transpose()?;
        let mut dependencies = Vec::new();
        for name in needed {
            if name.is_empty() { return Err("empty needed name".into()); }
            dependencies.push(self.string(name)?);
        }
        let symbols = self.symbol_bytes();
        let hash = self.hash();
        let strings = &self.strings;
        let mut data = Vec::new();
        let mut sections = Vec::new();
        let load_count = segments.len();
        for segment in &segments {
            let (name, flags) = if segment.elf_flags & PF_X != 0 {
                (".text", SHF_ALLOC | 4)
            } else if segment.elf_flags & PF_W != 0 {
                (".data", SHF_ALLOC | 1)
            } else {
                (".rodata", SHF_ALLOC)
            };
            sections.push(Section { name, kind: 1, flags, address: segment.va,
                offset: 0, length: size(segment.file)?, link: 0, info: 0, align: 1, entry: 0 });
        }
        // Only the writable segment can contain NOBITS. Its section number
        // follows the file-backed PT_LOAD sections.
        if let Some(segment) = segments.iter().find(|s| s.mem_len as usize > s.file.len()) {
            let backed = size(segment.file)?;
            sections.push(Section { name: ".bss", kind: 8, flags: SHF_ALLOC | 1,
                address: segment.va.checked_add(backed).ok_or("BSS address overflow")?,
                offset: 0, length: segment.mem_len - backed, link: 0, info: 0, align: 1, entry: 0 });
        }

        let str_index = sections.len() as u32 + 1;
        let sym_index = str_index + 1;
        let specs = [
            (".dynstr", 3, 0, 0, 1, 0, strings.as_slice()),
            (".dynsym", 11, str_index, 1, 4, 16, symbols.as_slice()),
            (".hash", 5, sym_index, 0, 4, 4, hash.as_slice()),
            (".rela.dyn", 4, sym_index, 0, 4, 12, self.relocations.as_slice()),
        ];
        for (name, kind, link, info, align, entry, bytes) in specs {
            let offset = append(&mut data, align, bytes)?;
            let address = base.checked_add(offset).ok_or("dynamic address overflow")?;
            sections.push(Section { name, kind, flags: SHF_ALLOC, address,
                offset, length: size(bytes)?, link, info, align, entry });
        }
        let start = str_index as usize - 1;
        let [strtab, symtab, hash, rela] = core::array::from_fn(|i| sections[start + i].address);
        let mut tags = Vec::new();
        for dependency in dependencies {
            words(&mut tags, [DT_NEEDED, dependency]);
        }
        for (tag, value) in [
            (DT_HASH, hash), (DT_STRTAB, strtab), (DT_SYMTAB, symtab),
            (DT_STRSZ, size(strings)?), (DT_SYMENT, 16),
        ] {
            words(&mut tags, [tag, value]);
        }
        if !self.relocations.is_empty() {
            words(&mut tags, [DT_RELA, rela, DT_RELASZ, size(&self.relocations)?, DT_RELAENT, 12]);
        }
        if let Some(soname) = soname {
            words(&mut tags, [DT_SONAME, soname]);
        }
        if self.symbolic {
            words(&mut tags, [DT_SYMBOLIC, 0]);
        }
        if self.textrel {
            words(&mut tags, [DT_TEXTREL, 0]);
        }
        words(&mut tags, [DT_NULL, 0]);
        let dynamic_offset = append(&mut data, 4, &tags)?;
        let dynamic_size = size(&tags)?;
        sections.push(Section { name: ".dynamic", kind: 6, flags: SHF_ALLOC,
            address: base.checked_add(dynamic_offset).ok_or("dynamic address overflow")?,
            offset: dynamic_offset, length: dynamic_size, link: str_index, info: 0, align: 4, entry: 8 });
        let mem_len = size(&data)?;
        base.checked_add(mem_len).ok_or("dynamic segment address overflow")?;
        let metadata = Segment { va: base, file: &data, mem_len, elf_flags: PF_R };
        let segments: Vec<_> = segments.into_iter().chain(std::iter::once(metadata)).collect();
        let mut file = elf::shared_object(&segments, alignment, dynamic_offset, dynamic_size)?;
        let file_offset = |file: &[u8], index: usize| super::word(file, 52 + 32 * index + 4);
        for (index, section) in sections[..load_count].iter_mut().enumerate() {
            section.offset = file_offset(&file, index);
        }
        if str_index as usize - 1 != load_count {
            let (index, segment) = segments.iter().enumerate().find(|(_, s)| s.mem_len as usize > s.file.len()).unwrap();
            sections[load_count].offset = file_offset(&file, index)
                .checked_add(size(segment.file)?).ok_or("BSS offset overflow")?;
        }
        let file_base = file_offset(&file, load_count);
        for item in &mut sections[start..] {
            item.offset = item.offset.checked_add(file_base).ok_or("section file offset overflow")?;
        }
        write_sections(&mut file, sections)?;
        Ok(file)
    }
}

fn size(data: &[u8]) -> Result<u32, String> {
    u32::try_from(data.len()).map_err(|_| "dynamic table exceeds 4 GiB".into())
}

fn append(out: &mut Vec<u8>, alignment: u32, data: &[u8]) -> Result<u32, String> {
    let start = super::align_up(size(out)?, alignment)?;
    out.resize(start as usize, 0);
    out.extend(data);
    Ok(start)
}

fn words(out: &mut Vec<u8>, values: impl IntoIterator<Item = u32>) {
    for word in values {
        out.extend(word.to_le_bytes());
    }
}

fn elf_hash(name: &[u8]) -> u32 {
    let mut hash = 0u32;
    for &byte in name {
        hash = (hash << 4).wrapping_add(u32::from(byte));
        let high = hash & 0xf000_0000;
        hash = (hash ^ (high >> 24)) & !high;
    }
    hash
}

struct Section {
    name: &'static str,
    kind: u32,
    flags: u32,
    address: u32,
    offset: u32,
    length: u32,
    link: u32,
    info: u32,
    align: u32,
    entry: u32,
}

fn write_sections(file: &mut Vec<u8>, sections: Vec<Section>) -> Result<(), String> {
    let mut names = b"\0.shstrtab\0".to_vec();
    let mut headers = vec![0; 40];
    let section_strings = sections.len() as u16 + 1;
    for section in sections {
        let name = size(&names)?;
        names.extend(section.name.bytes());
        names.push(0);
        words(&mut headers, [name, section.kind, section.flags, section.address,
            section.offset, section.length, section.link, section.info, section.align, section.entry]);
    }
    let names_at = append(file, 1, &names)?;
    words(&mut headers, [1, 3, 0, 0, names_at, size(&names)?, 0, 0, 1, 0]);
    let headers_at = append(file, 4, &headers)?;
    file[32..36].copy_from_slice(&headers_at.to_le_bytes());
    file[46..48].copy_from_slice(&40u16.to_le_bytes());
    file[48..50].copy_from_slice(&(section_strings + 1).to_le_bytes());
    file[50..52].copy_from_slice(&section_strings.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_exports_keep_named_relocations_and_protected_exports_bind_locally() {
        let mut symbol = Symbol {
            name: "hook".into(), bind: STB_GLOBAL, kind: 2, visibility: 0,
            shndx: 1, value: 0, size: 4,
        };
        let mut tables = Tables::new(false);
        assert_eq!(tables.symbol(&symbol, 0x1000, 1).unwrap(), 1);
        assert!(tables.relocation(&symbol, true, true, 0x2000, 1, 0x1000, 4, PF_W).unwrap());
        assert_eq!(word(&tables.relocations, 4), (1 << 8) | 1);
        assert_eq!(word(&tables.relocations, 8), 4);

        symbol.name = "protected_hook".into();
        symbol.visibility = 3;
        tables.symbol(&symbol, 0x1000, 1).unwrap();
        assert!(tables.relocation(&symbol, true, true, 0x2004, 1, 0x1000, 4, PF_W).unwrap());
        assert_eq!(word(&tables.relocations, 16), R_RELATIVE);
        assert_eq!(word(&tables.relocations, 20), 0x1004);
    }

    #[test]
    fn dependency_name_uses_program_headers_and_checks_soname_bounds() {
        let path = Path::new("build/libinput.so");
        let build = |soname| {
            let code = Segment { va: 0x1000, file: &[0; 4], mem_len: 4, elf_flags: PF_R | PF_X };
            Tables::new(false).finish(vec![code], 0x2000, 0x1000, soname, &[]).unwrap()
        };
        assert_eq!(dependency_name(&build(None), path).unwrap(), "libinput.so");

        let mut file = build(Some("libguest.so"));
        file[32..36].fill(0);
        file[46..52].fill(0);
        assert_eq!(dependency_name(&file, path).unwrap(), "libguest.so");
        let ph = 52 + 2 * 32;
        let offset = word(&file, ph + 4);
        let size = word(&file, ph + 16);
        let tags = &mut file[offset as usize..(offset + size) as usize];
        let name = tags.chunks_exact_mut(8).find(|tag| word(tag, 0) == DT_SONAME).unwrap();
        name[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(dependency_name(&file, path).is_err());
    }

    #[test]
    fn relative_relocations_and_imports_are_indexed_without_moving_local_branches() {
        let local = Symbol {
            name: "local".into(), bind: STB_GLOBAL, kind: 2, visibility: 0,
            shndx: 1, value: 0, size: 4,
        };
        let mut import = Symbol {
            name: "external".into(), bind: STB_WEAK, kind: 0, visibility: 0,
            shndx: SHN_UNDEF, value: 0, size: 0,
        };
        let mut tables = Tables::new(true);
        assert_eq!(tables.symbol(&local, 0x1000, 1).unwrap(), 1);
        assert!(!tables.relocation(&local, true, true, 0x1000, 2, 0x1000, 0, PF_X).unwrap());
        for (place, original, expected) in [(0x1004, 4, 7), (0x1008, 5, 8), (0x2000, 1, 6)] {
            let flags = if place < 0x2000 { PF_R | PF_X } else { PF_R | PF_W };
            assert!(tables.relocation(&local, true, true, place, original, 0x1000, 0, flags).unwrap());
            let record = &tables.relocations[tables.relocations.len() - 12..];
            assert_eq!([word(record, 0), word(record, 4), word(record, 8)], [place, expected, 0x1000]);
        }
        assert!(tables.relocation(&import, false, false, 0x2004, 1, 0, 0, PF_R | PF_W).unwrap());
        import.bind = STB_GLOBAL;
        assert!(tables.relocation(&import, false, false, 0x2008, 1, 0, 4, PF_R | PF_W).unwrap());
        assert_eq!(word(&tables.relocations, 40), (2 << 8) | 1);
        assert_eq!(word(&tables.relocations, 52), (2 << 8) | 1);
        assert_eq!(tables.symbols[1].info >> 4, STB_GLOBAL);

        let file = tables.finish(vec![
            Segment { va: 0x1000, file: &[0; 12], mem_len: 12, elf_flags: PF_R | PF_X },
            Segment { va: 0x2000, file: &[0; 12], mem_len: 16, elf_flags: PF_R | PF_W },
        ], 0x3000, 0x1000, Some("libfixture.so"), &[]).unwrap();
        assert_eq!(half(&file, 16), 3);
        assert_eq!(half(&file, 44), 4);
        assert_eq!(word(&file, 36), elf::SHARED_PROFILE_FLAGS);
        let dynamic = 52 + 3 * 32;
        assert_eq!(word(&file, dynamic), 2);
        let offset = word(&file, dynamic + 4) as usize;
        let size = word(&file, dynamic + 16) as usize;
        let tags = &file[offset..offset+size];
        assert!(tags.chunks_exact(8).any(|tag| word(tag, 0) == DT_TEXTREL));
        assert_eq!(&tags[tags.len()-8..], &[0; 8]);
    }
}
