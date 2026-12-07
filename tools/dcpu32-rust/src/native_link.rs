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
//! `dcpu32_elf::{Segment, executable, Image, LoadOptions}`. With
//! `--profile-symbols`, static executables also describe their executable segment
//! in `.text` and carry non-loadable function symbol and string tables.
//! `--strip-all` suppresses these tables.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

use dcpu32_elf::{self as elf, Image, LoadOptions, Segment};
mod dynamic;
mod program_exports;
mod symbols;
mod profile_debug;

use dcpu32_elf::PROGRAM_BASE as BASE;
const PAGE: u32 = 4096;
use dcpu32_elf::PROFILE_FLAGS;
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

pub enum Input {
    File { path: PathBuf, whole_archive: bool },
    Needed(String),
}

impl Input {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File {
            path: path.into(),
            whole_archive: false,
        }
    }
}

pub struct LinkOptions {
    pub entry: String,
    pub gc_sections: bool,
    pub shared: bool,
    pub soname: Option<String>,
    pub forbid_text_relocations: bool,
    pub symbolic: bool,
    pub export_dynamic: bool,
    pub export_symbols: Vec<String>,
    pub undefined: Vec<String>,
    /// Emit non-allocatable `.symtab`/`.strtab` for static executables.
    pub profile_symbols: bool,
    pub strip: bool,
    pub strip_debug: bool,
    pub runtime: Option<PathBuf>,
}

impl Default for LinkOptions {
    fn default() -> Self {
        Self {
            entry: "_start".into(),
            gc_sections: false,
            shared: false,
            soname: None,
            forbid_text_relocations: false,
            symbolic: false,
            export_dynamic: false,
            export_symbols: Vec::new(),
            undefined: Vec::new(),
            profile_symbols: false,
            strip: false,
            strip_debug: false,
            runtime: None,
        }
    }
}

struct Member {
    object: Object,
    eager: bool,
}

pub fn link_files(inputs: &[Input], options: &LinkOptions, output: &Path) -> Result<(), String> {
    if options.shared && (options.export_dynamic || !options.export_symbols.is_empty()) {
        return Err("program export options require an executable".into());
    }
    let debug = options.profile_symbols && !options.strip && !options.strip_debug;
    let runtime = options
        .runtime
        .as_ref()
        .map(|path| {
            let file = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Object::parse(&file, debug).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    // Older runtimes use byte loops in the shared .text section.
    let optimized: HashSet<_> = runtime
        .iter()
        .flat_map(|object| {
            object.definitions().filter_map(|sym| {
                let index = object.section_map.get(sym.shndx as usize).copied().flatten()?;
                matches!(
                    (sym.name.as_str(), object.sections[index].name.as_str()),
                    ("memcpy", ".text.memcpy") | ("memset", ".text.memset")
                        | ("memcmp" | "bcmp", ".text.memcmp")
                )
                .then_some(sym.name.as_str())
            })
        })
        .collect();
    let mut members = Vec::new();
    let mut needed = Vec::new();
    let mut seen_dependencies = HashSet::new();
    for input in inputs {
        let (path, whole_archive) = match input {
            Input::File { path, whole_archive } => (path, *whole_archive),
            Input::Needed(name) => {
                if !options.shared {
                    return Err("needed entries require -shared".into());
                }
                if seen_dependencies.insert(name.clone()) {
                    needed.push(name.clone());
                }
                continue;
            }
        };
        let file = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if file.starts_with(b"\x7fELF") && file.get(16..18) == Some(&[3, 0]) {
            if !options.shared {
                return Err(format!("{}: shared library inputs require -shared", path.display()));
            }
            let name = dynamic::dependency_name(&file, path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if seen_dependencies.insert(name.clone()) {
                needed.push(name);
            }
        } else if file.starts_with(b"!<arch>\n") {
            let compiler_builtins = path.file_name().and_then(|name| name.to_str()).is_some_and(
                |name| name.starts_with("libcompiler_builtins-") && name.ends_with(".rlib"),
            );
            for (name, bytes) in
                crate::archive::members(&file).map_err(|e| format!("{}: {e}", path.display()))?
            {
                let mut object =
                    Object::parse(bytes, debug).map_err(|e| format!("{}({name}): {e}", path.display()))?;
                if compiler_builtins && !optimized.is_empty() {
                    // Keep the normal provider search for application symbols.
                    // Treat a portable weak definition as a reference instead.
                    for sym in &mut object.symbols {
                        if sym.bind == STB_WEAK
                            && sym.shndx != SHN_UNDEF
                            && optimized.contains(sym.name.as_str())
                        {
                            sym.bind = STB_GLOBAL;
                            sym.shndx = SHN_UNDEF;
                        }
                    }
                }
                members.push(Member {
                    object,
                    eager: whole_archive,
                });
            }
        } else {
            let object = Object::parse(&file, debug).map_err(|e| format!("{}: {e}", path.display()))?;
            members.push(Member {
                object,
                eager: true,
            });
        }
    }
    if let Some(mut object) = runtime {
        // Application definitions and compiler_builtins take precedence over the
        // remaining fallbacks even if one of the runtime symbols is needed.
        for sym in &mut object.symbols {
            if sym.bind == STB_GLOBAL && sym.shndx != SHN_UNDEF {
                sym.bind = STB_WEAK;
            }
        }
        members.push(Member {
            object,
            eager: false,
        });
    }
    let mut objects = extract(members, options);
    let mut signatures = HashSet::new();
    for obj in &mut objects {
        for (signature, indices) in &obj.groups {
            if !signatures.insert(signature.as_str()) {
                for &i in indices {
                    obj.sections[i].live = false;
                }
            }
        }
    }
    let definitions = resolve_globals(&objects)?;
    collect_sections(&mut objects, options, &definitions)?;
    let bytes = finish(&mut objects, options, &definitions, &needed)?;
    fs::write(output, bytes).map_err(|e| format!("{}: {e}", output.display()))
}

fn extract(members: Vec<Member>, options: &LinkOptions) -> Vec<Object> {
    // Like LLD, retain archive definitions for later references, including
    // cycles across archives. Select members in deterministic input order.
    let mut providers: HashMap<&str, usize> = HashMap::new();
    for (i, member) in members.iter().enumerate().filter(|(_, m)| !m.eager) {
        for sym in member.object.definitions() {
            providers.entry(&sym.name).or_insert(i);
        }
    }
    let mut loaded = vec![false; members.len()];
    let mut defined = HashSet::new();
    let mut needed = VecDeque::new();
    if !options.shared {
        needed.push_back(options.entry.as_str());
    }
    needed.extend(options.undefined.iter().map(String::as_str));
    needed.extend(options.export_symbols.iter().map(String::as_str));
    fn activate<'a>(
        object: &'a Object,
        needed: &mut VecDeque<&'a str>,
        defined: &mut HashSet<&'a str>,
    ) {
        for sym in object.definitions() {
            defined.insert(&sym.name);
        }
        needed.extend(
            object
                .symbols
                .iter()
                .filter(|s| s.bind == STB_GLOBAL && s.shndx == SHN_UNDEF)
                .map(|s| s.name.as_str()),
        );
    }
    for (i, _) in members.iter().enumerate().filter(|(_, m)| m.eager) {
        activate(&members[i].object, &mut needed, &mut defined);
        loaded[i] = true;
    }
    while let Some(name) = needed.pop_front() {
        if !defined.contains(name) {
            if let Some(&index) = providers.get(name) {
                // Activating the provider also defines this exact name.
                activate(&members[index].object, &mut needed, &mut defined);
                loaded[index] = true;
            }
        }
    }
    members
        .into_iter()
        .zip(loaded)
        .filter_map(|(m, selected)| selected.then_some(m.object))
        .collect()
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
    Debug,
    Text,
    Rodata,
    Data,
    Bss,
}

impl Kind {
    fn flags(self) -> u32 {
        match self {
            Kind::Debug => 0,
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
    live: bool,
    retain: bool,
    group: Option<usize>,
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
    kind: u8,
    visibility: u8,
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
    groups: Vec<(String, Vec<usize>)>,
    /// Maps original ELF section index to index in `sections`, when allocatable.
    section_map: Vec<Option<usize>>,
    symbols: Vec<Symbol>,
    relocations: Vec<Relocation>,
}

impl Object {
    fn defines(&self, sym: &Symbol) -> bool {
        sym.bind != STB_LOCAL
            && (sym.shndx == SHN_ABS
                || self.section_map[sym.shndx as usize].is_some_and(|s| self.sections[s].live))
    }

    fn definitions(&self) -> impl Iterator<Item = &Symbol> {
        self.symbols.iter().filter(|sym| self.defines(sym))
    }

    fn parse(file: &[u8], keep_debug: bool) -> Result<Self, String> {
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
        let mut group_tables = Vec::new();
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
                    let debug = keep_debug && flags & SHF_ALLOC == 0 && name.starts_with(".debug_") && ty == SHT_PROGBITS;
                    if flags & SHF_ALLOC == 0 && !debug { continue; }
                    if align > 1 && !align.is_power_of_two() {
                        return Err(format!("section {name} has invalid alignment {align}"));
                    }
                    let data = if ty == SHT_NOBITS {
                        Vec::new()
                    } else {
                        region(file, offset, size)?.to_vec()
                    };
                    section_map[index] = Some(sections.len());
                    sections.push(Section {
                        live: !debug,
                        retain: flags & 0x200000 != 0,
                        group: None,
                        kind: if debug { Kind::Debug } else { classify(&name, flags, ty)? },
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
                17 => group_tables.push(index), // SHT_GROUP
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
                kind: info & 0x0f,
                visibility: s[13] & 3,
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
        let mut groups = Vec::new();
        for index in group_tables {
            let [_, _, _, _, offset, size, link, info, _, entsize] = raw(index);
            if link as usize != symtab_index || size < 4 || size % 4 != 0 || entsize != 4 {
                return Err("invalid ELF group table".into());
            }
            let data = region(file, offset, size)?;
            if word(data, 0) != 1 {
                return Err("unsupported ELF section group flags".into());
            }
            let signature = symbols
                .get(info as usize)
                .ok_or("invalid COMDAT signature")?
                .name
                .clone();
            let mut items = Vec::new();
            for member in data[4..].chunks_exact(4) {
                let original = word(member, 0) as usize;
                if let Some(section) = *section_map
                    .get(original)
                    .ok_or("invalid group section index")?
                {
                    if sections[section].group.replace(groups.len()).is_some() {
                        return Err("section belongs to multiple groups".into());
                    }
                    items.push(section);
                }
            }
            groups.push((signature, items));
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
            groups,
            symbols,
            relocations,
        })
    }
}

type Definitions = HashMap<String, (usize, usize)>;

fn resolve_globals(objects: &[Object]) -> Result<Definitions, String> {
    let mut defs = Definitions::new();
    for (i, obj) in objects.iter().enumerate() {
        for (j, sym) in obj
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| obj.defines(s))
        {
            if let Some(&(previous_obj, previous_sym)) = defs.get(&sym.name) {
                if sym.bind == STB_WEAK {
                    continue;
                }
                if objects[previous_obj].symbols[previous_sym].bind != STB_WEAK {
                    return Err(format!("duplicate definition of {}", sym.name));
                }
            }
            defs.insert(sym.name.clone(), (i, j));
        }
    }
    Ok(defs)
}

/// Walk relocation edges from the entry, explicit -u roots and
/// SHF_GNU_RETAIN sections. Rust emits one section per function.
fn collect_sections(
    objects: &mut [Object],
    options: &LinkOptions,
    defs: &Definitions,
) -> Result<(), String> {
    let section_of = |i: usize, s: &Symbol| {
        if s.shndx == SHN_ABS {
            return None;
        }
        objects[i].section_map[s.shndx as usize].map(|section| (i, section))
    };
    let mut queue = VecDeque::new();
    if options.shared || options.export_dynamic || !options.export_symbols.is_empty() {
        for &(object, index) in defs.values() {
            let symbol = &objects[object].symbols[index];
            if (options.shared && dynamic::exported(symbol)) || program_exports::selected(options, symbol) {
                queue.extend(section_of(object, symbol));
            }
        }
    }
    for name in &options.export_symbols {
        let export = defs.get(name.as_str()).map(|&(object, index)| &objects[object].symbols[index]);
        if !export.is_some_and(program_exports::eligible) {
            return Err(format!("cannot export program symbol {name}"));
        }
    }
    for name in (!options.shared).then_some(&options.entry).into_iter().chain(&options.undefined) {
        let &(i, sym) = defs
            .get(name.as_str())
            .ok_or_else(|| format!("undefined root symbol {name}"))?;
        queue.extend(section_of(i, &objects[i].symbols[sym]));
    }
    if !options.gc_sections {
        return Ok(());
    }
    let mut visited: Vec<_> = objects
        .iter()
        .map(|o| vec![false; o.sections.len()])
        .collect();
    let mut edges = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        let mut by_section = vec![Vec::new(); obj.sections.len()];
        for rel in &obj.relocations {
            by_section[rel.target].push(rel.sym);
        }
        edges.push(by_section);
        for (j, section) in obj.sections.iter().enumerate() {
            if section.retain && section.live {
                queue.push_back((i, j));
            }
        }
    }
    while let Some((i, j)) = queue.pop_front() {
        let obj = &objects[i];
        if std::mem::replace(&mut visited[i][j], true) || !obj.sections[j].live {
            continue;
        }
        if let Some(group) = obj.sections[j].group {
            queue.extend(obj.groups[group].1.iter().map(|&s| (i, s)));
        }
        for &index in &edges[i][j] {
            let sym = &obj.symbols[index];
            let target = if sym.bind == STB_LOCAL {
                section_of(i, sym)
            } else {
                defs.get(sym.name.as_str())
                    .and_then(|&(o, s)| section_of(o, &objects[o].symbols[s]))
            };
            queue.extend(target);
        }
    }
    for (object, reached) in objects.iter_mut().zip(visited) {
        for (sec, live) in object.sections.iter_mut().zip(reached) {
            sec.live &= live;
        }
    }
    Ok(())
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
            let displacement = value.wrapping_sub(place.wrapping_add(4)) as i32;
            let limit = 1i32 << (bits - 1);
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

fn finish(
    objects: &mut [Object], options: &LinkOptions, defs: &Definitions, needed: &[String],
) -> Result<Vec<u8>, String> {
    let mut cursor = if options.shared { PAGE } else { BASE };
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
                if !sec.live || sec.kind.flags() != flags || (sec.kind == Kind::Bss) != zero_fill {
                    continue;
                }
                let end = output.base.checked_add(output.size).ok_or("section address overflow")?;
                sec.addr = align_up(end, sec.align)?;
                if output.size == 0 {
                    // Leave leading alignment gaps unmapped in a fixed-address ELF.
                    output.base = sec.addr;
                }
                let offset = sec.addr - output.base;
                output.size = offset
                    .checked_add(sec.size)
                    .ok_or("segment size overflow")?;
                if !sec.data.is_empty() {
                    output.data.resize(offset as usize, 0);
                    output.data.extend_from_slice(&sec.data);
                }
            }
        }
        cursor = output.base
            .checked_add(output.size)
            .ok_or("image exceeds address space")?;
        if output.size > 0 {
            outputs.push(output);
        }
    }

    // Keep the winning global definition across objects. Locals are always
    // resolved against their own symbol table, including anonymous sections.
    let address = |o: &Object, sym: &Symbol| -> Result<(u32, bool), String> {
        if sym.shndx == SHN_ABS {
            return Ok((sym.value, false));
        }
        let i = o.section_map[sym.shndx as usize]
            .ok_or_else(|| format!("symbol {} has no loadable section", sym.name))?;
        let section = &o.sections[i];
        if !section.live {
            return Err(format!(
                "symbol {} refers to discarded section {}",
                sym.name, section.name
            ));
        }
        Ok((
            section
                .addr
                .checked_add(sym.value)
                .ok_or("symbol address overflow")?,
            section.kind == Kind::Text && sym.value < section.size,
        ))
    };
    let start = if options.shared {
        0
    } else {
        let entry = &options.entry;
        let &(entry_object, entry_symbol) = defs
            .get(entry)
            .ok_or_else(|| format!("undefined entry symbol {entry}"))?;
        let (start, executable) = address(&objects[entry_object], &objects[entry_object].symbols[entry_symbol])?;
        if !executable {
            return Err(format!("entry {entry} is outside executable code"));
        }
        start
    };
    let mut dynamic = options.shared.then(|| dynamic::Tables::new(options.symbolic));
    let program_exports = if options.shared {
        None
    } else {
        program_exports::layout(objects, defs, options, cursor, |object, symbol| {
            address(object, symbol).map(|(value, _)| value)
        })?
    };
    if let Some(tables) = dynamic.as_mut() {
        let mut exports: Vec<_> = defs.values().copied().collect();
        exports.sort_by_key(|&(o, s)| &objects[o].symbols[s].name);
        for (index, sym_index) in exports {
            let object = &objects[index];
            let symbol = &object.symbols[sym_index];
            if !dynamic::exported(symbol) {
                continue;
            }
            let section = if symbol.shndx == SHN_ABS {
                SHN_ABS
            } else {
                let input_section = &object.sections[object.section_map[symbol.shndx as usize].unwrap()];
                let index = outputs.iter().position(|o| o.flags == input_section.kind.flags())
                    .ok_or_else(|| format!("export {} has no loadable segment", symbol.name))?;
                if input_section.kind == Kind::Bss && outputs[index].size as usize > outputs[index].data.len() {
                    (outputs.len() + 1) as u16
                } else {
                    (index + 1) as u16
                }
            };
            tables.symbol(symbol, address(object, symbol)?.0, section)?;
        }
    }

    for object in objects.iter() {
        for reloc in &object.relocations {
            if !object.sections[reloc.target].live {
                continue;
            }
            let sym = &object.symbols[reloc.sym];
            let definition = if sym.bind == STB_LOCAL {
                Some((object, sym))
            } else {
                defs.get(&sym.name).map(|&(o, s)| (&objects[o], &objects[o].symbols[s]))
            };
            let (addr, relative) = match definition {
                Some((object, symbol)) => (address(object, symbol)?.0, symbol.shndx != SHN_ABS),
                None if sym.name == program_exports::ANCHOR && program_exports.is_some() => {
                    (program_exports.as_ref().unwrap().base, false)
                }
                None if sym.bind == STB_WEAK || dynamic.is_some() => (0, false),
                None => return Err(format!("undefined symbol {}", sym.name)),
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
            if let Some(tables) = dynamic.as_mut() {
                if tables.relocation(sym, definition.is_some(), relative, place, reloc.kind, addr, reloc.addend as u32, output.flags)? {
                    continue;
                }
            }
            patch(
                &mut output.data[offset..offset + 4],
                reloc.kind,
                addr.wrapping_add(reloc.addend as u32),
                place,
            )?;
        }
    }
    outputs.extend(program_exports);
    let segments = outputs
        .iter()
        .map(|s| Segment {
            va: s.base,
            file: &s.data,
            mem_len: s.size,
            elf_flags: s.flags,
        })
        .collect::<Vec<_>>();
    if let Some(tables) = dynamic {
        let alignment = objects.iter().flat_map(|o| &o.sections).filter(|s| s.live)
            .map(|s| s.align).max().unwrap_or(PAGE).max(PAGE);
        if options.forbid_text_relocations && tables.has_text_relocations() {
            return Err("read-only dynamic relocations are forbidden by -z text".into());
        }
        let mut file = tables.finish(segments, align_up(cursor, PAGE)?, alignment, options.soname.as_deref(), needed)?;
        if options.profile_symbols && !options.strip {
            let functions = symbols::functions(objects, address)?;
            profile_debug::add_dynamic_functions(&mut file, &functions)?;
            if !options.strip_debug { profile_debug::write(&mut file, objects, defs)?; }
        }
        return Ok(file);
    }
    let mut file = elf::executable(start, &segments)?;
    if options.profile_symbols && !options.strip {
        let functions = symbols::functions(objects, address)?;
        let text = &segments[0]; // Entry validation requires executable text.
        let offset = word(&file, 52 + 4);
        symbols::write(&mut file, text.va, offset, text.file.len() as u32, &functions)?;
        if !options.strip_debug { profile_debug::write(&mut file, objects, defs)?; }
    }
    Image::parse(&file)
        .and_then(|i| i.validate(&LoadOptions::new(0x8000_0000)))
        .map_err(|e| format!("invalid linked image: {e}"))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_members_follow_transitive_references_including_backreferences() {
        fn member(eager: bool, defined: &str, imports: &[(&str, u8)]) -> Member {
            let symbol = |name: &str, bind, shndx| Symbol {
                name: name.into(),
                bind,
                kind: 0,
                visibility: 0,
                shndx,
                value: 0,
                size: 0,
            };
            let mut symbols = vec![symbol(defined, STB_GLOBAL, SHN_ABS)];
            symbols.extend(
                imports
                    .iter()
                    .map(|&(name, bind)| symbol(name, bind, SHN_UNDEF)),
            );
            Member {
                eager,
                object: Object {
                    sections: vec![],
                    groups: vec![],
                    section_map: vec![None],
                    symbols,
                    relocations: vec![],
                },
            }
        }
        let inputs = vec![
            member(
                true,
                "_start",
                &[("core_fn", STB_GLOBAL), ("optional_hook", STB_WEAK)],
            ),
            member(false, "compiler_builtin", &[("core_fn", STB_GLOBAL)]),
            member(false, "optional_hook", &[]),
            member(false, "unrelated", &[("missing", STB_GLOBAL)]),
            member(false, "core_fn", &[("compiler_builtin", STB_GLOBAL)]),
        ];
        let objects = extract(inputs, &LinkOptions::default());
        let names: Vec<_> = objects
            .iter()
            .flat_map(Object::definitions)
            .map(|sym| sym.name.as_str())
            .collect();
        assert_eq!(names, ["_start", "compiler_builtin", "core_fn"]);
    }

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
    fn relative_relocations_wrap_addresses_before_checking_field_width() {
        for (kind, bits) in [(2, 26), (3, 18)] {
            let span = 1u32 << (bits + 1);
            let mask = (1u32 << bits) - 1;
            for place in [0u32, 0xffff_fffc] {
                let next = place.wrapping_add(4);
                for delta in [0u32, 4, u32::MAX - 3, span.wrapping_neg(), span - 4] {
                    let mut word = 0xa5a5_a5a5u32.to_le_bytes();
                    patch(&mut word, kind, next.wrapping_add(delta), place).unwrap();
                    let encoded = u32::from_le_bytes(word);
                    assert_eq!(encoded & mask, (delta >> 2) & mask);
                    assert_eq!(encoded & !mask, 0xa5a5_a5a5 & !mask);
                }
                for delta in [span, span.wrapping_neg().wrapping_sub(4), 2] {
                    let mut word = [0xa5; 4];
                    assert!(patch(&mut word, kind, next.wrapping_add(delta), place).is_err());
                    assert_eq!(word, [0xa5; 4]);
                }
            }
        }
    }

    #[test]
    fn profile_symbols_add_function_symtab_and_keep_segments() {
        let function = |name: &str, value: u32, size: u32| Symbol {
            name: name.into(), bind: STB_GLOBAL, kind: 2, visibility: 0,
            shndx: 1, value, size,
        };
        let mut objects = vec![Object {
            sections: vec![Section {
                live: true, retain: false, group: None, addr: 0, name: ".text".into(),
                kind: Kind::Text, align: 4, size: 8, data: vec![0; 8],
            }],
            groups: vec![],
            section_map: vec![None, Some(0)],
            symbols: vec![function("_start", 0, 4), function("helper", 4, 4)],
            relocations: vec![],
        }];
        let defs = resolve_globals(&objects).unwrap();
        let plain = finish(&mut objects, &LinkOptions::default(), &defs, &[]).unwrap();
        let mut options = LinkOptions::default();
        options.profile_symbols = true;
        let profiled = finish(&mut objects, &options, &defs, &[]).unwrap();
        assert_eq!(half(&plain, 48), 0);
        assert_eq!(&profiled[52 + 32..plain.len()], &plain[52 + 32..]);
        let image = Image::parse(&profiled).unwrap();
        image.validate(&LoadOptions::new(0x8000_0000)).unwrap();
        let shnum = half(&profiled, 48) as usize;
        let shoff = word(&profiled, 32) as usize;
        let header = |i: usize| -> [u32; 10] {
            std::array::from_fn(|f| word(&profiled, shoff + i * 40 + f * 4))
        };
        let names = region(&profiled, header(half(&profiled, 50) as usize)[4],
            header(half(&profiled, 50) as usize)[5]).unwrap();
        let symtab = (1..shnum).find(|&i| header(i)[1] == SHT_SYMTAB).unwrap();
        let [name, _, flags, addr, offset, size, link, info, align, entsize] = header(symtab);
        assert_eq!(c_string(names, name as usize, "section").unwrap(), ".symtab");
        assert_eq!((flags, addr, align, entsize), (0, 0, 4, 16));
        assert_eq!(header(link as usize)[1], SHT_STRTAB);
        assert_eq!(info, 1);
        let strtab = region(&profiled, header(link as usize)[4], header(link as usize)[5]).unwrap();
        let entries: Vec<_> = region(&profiled, offset, size).unwrap().chunks_exact(16).collect();
        assert_eq!(entries.len(), 3);
        for (entry, expected) in entries[1..].iter().zip([("_start", 0), ("helper", 4)]) {
            assert_eq!(c_string(strtab, word(entry, 0) as usize, "symbol").unwrap(), expected.0);
            assert_eq!(word(entry, 4), BASE + expected.1);
            assert_eq!(word(entry, 8), 4);
            assert_eq!(entry[12], (STB_GLOBAL << 4) | 2);
            assert_eq!(half(entry, 14), 1);
        }
        let text = header(1);
        assert_eq!((text[1], text[3], text[5]), (SHT_PROGBITS, BASE, 8));
        options.strip = true;
        let stripped = finish(&mut objects, &options, &defs, &[]).unwrap();
        assert_eq!(stripped, plain);
    }

    #[test]
    fn foreign_and_truncated_objects_are_rejected() {
        let executable = elf::executable(BASE, &[]).unwrap();
        assert!(Object::parse(&executable, false).err().unwrap().contains("ET_REL"));
        assert!(Object::parse(&[0; 16], false).is_err());
    }
}
