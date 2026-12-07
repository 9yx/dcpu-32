//! Resolve relocatable DWARF while the linker still knows each input section's
//! final address. Guest executables only carry ranges for their live code.
use super::{align_up, half, region, word, Definitions, Kind, Object, Symbol, SHN_ABS, STB_LOCAL};
use gimli::{Dwarf, EndianSlice, LittleEndian};
use std::collections::{BTreeMap, HashMap};

type Result<T> = std::result::Result<T, String>;

fn offset(data: &[u8]) -> Result<u32> {
    u32::try_from(data.len()).map_err(|_| "profile section exceeds ELF32".into())
}

fn words(out: &mut Vec<u8>, values: impl IntoIterator<Item = u32>) {
    for value in values { out.extend(value.to_le_bytes()); }
}

// Appending preserves segment file offsets and existing section indices, which
// is important for shared-object dynamic tables and SHT_DYNSYM references.
fn section(file: &mut Vec<u8>, name: &str, data: &[u8], kind: u32,
           link: u32, info: u32, stride: u32) -> Result<u32> {
    let count = u32::from(half(file, 48));
    let names = u32::from(half(file, 50));
    let mut table = region(file, word(file, 32), count.checked_mul(40).ok_or("too many sections")?)?.to_vec();
    let nh = table.get_mut(names as usize * 40..).and_then(|v| v.get_mut(..40)).ok_or("bad section string index")?;
    let mut strings = region(file, word(nh, 16), word(nh, 20))?.to_vec();
    let label = offset(&strings)?;
    strings.extend(name.bytes());
    strings.push(0);
    nh[16..20].copy_from_slice(&offset(file)?.to_le_bytes());
    nh[20..24].copy_from_slice(&offset(&strings)?.to_le_bytes());
    file.extend(strings);
    file.resize(align_up(offset(file)?, 4)? as usize, 0);
    words(&mut table, [label, kind, 0, 0, offset(file)?, offset(data)?, link, info, 4, stride]);
    file.extend(data);
    file.resize(align_up(offset(file)?, 4)? as usize, 0);
    let at = offset(file)?;
    file.extend(table);
    file[32..36].copy_from_slice(&at.to_le_bytes());
    file[48..50].copy_from_slice(&u16::try_from(count + 1).map_err(|_| "too many sections")?.to_le_bytes());
    Ok(count)
}

pub(super) fn add_dynamic_functions(file: &mut Vec<u8>, functions: &[(&Symbol, u32)]) -> Result<()> {
    let mut symbols = vec![0; 16];
    let mut names = vec![0];
    for &(sym, pc) in functions {
        words(&mut symbols, [offset(&names)?, pc, sym.size]);
        symbols.extend([(sym.bind << 4) | 2, sym.visibility, 1, 0]);
        names.extend(sym.name.bytes());
        names.push(0);
    }
    let strings = section(file, ".strtab", &names, 3, 0, 0, 0)?;
    let global = 1 + functions.partition_point(|(s, _)| s.bind == STB_LOCAL) as u32;
    section(file, ".symtab", &symbols, 2, strings, global, 16)?;
    Ok(())
}

pub(super) fn write(file: &mut Vec<u8>, objects: &[Object], defs: &Definitions) -> Result<()> {
    let mut strings = Vec::new();
    let mut ids = HashMap::<String, u32>::new();
    let mut rows = Vec::new();
    let mut cfi = Vec::new();
    for object in objects {
        let sections = object.sections.iter().enumerate();
        let mut debug: BTreeMap<_, _> = sections.clone().filter(|(_, s)| s.kind == Kind::Debug || s.name == ".eh_frame")
            .map(|(i, s)| (i, s.data.clone())).collect();
        if debug.is_empty() || !sections.clone().any(|(_, s)| s.live && s.kind == Kind::Text) { continue; }
        for r in &object.relocations {
            let Some(data) = debug.get_mut(&r.target) else { continue; };
            let sym = &object.symbols[r.sym];
            let (o, sym) = if sym.bind != STB_LOCAL && sym.shndx == 0 {
                let Some(&(o, n)) = defs.get(&sym.name) else { continue };
                (&objects[o], &objects[o].symbols[n])
            } else { (object, sym) };
            let base = if sym.shndx == SHN_ABS { sym.value } else {
                let Some(i) = o.section_map.get(sym.shndx as usize).copied().flatten() else { continue };
                let s = &o.sections[i];
                if s.kind == Kind::Debug { sym.value }
                else if s.live { s.addr.checked_add(sym.value).ok_or("DWARF address overflow")? }
                else { 0 }
            };
            let field = data.get_mut(r.offset as usize..).and_then(|s| s.get_mut(..4)).ok_or("invalid DWARF relocation")?;
            if r.kind != 1 { return Err(format!("unsupported DWARF relocation {}", r.kind)); }
            field.copy_from_slice(&base.wrapping_add_signed(r.addend).to_le_bytes());
        }
        let lookup = |name| debug.iter().find(|(i, _)| object.sections[**i].name == name)
            .map_or(&[][..], |(_, d)| d.as_slice());
        let dwarf = Dwarf::load(|id| Ok::<_, gimli::Error>(EndianSlice::new(lookup(id.name()), LittleEndian)))
            .map_err(|e| e.to_string())?;
        let ctx = addr2line::Context::from_dwarf(dwarf).map_err(|e| e.to_string())?;
        for (_, code) in sections.filter(|(_, s)| s.live && s.kind == Kind::Text) {
            for byte in (0..code.size).step_by(4) {
                let pc = code.addr + byte;
                let mut frames = ctx.find_frames(u64::from(pc)).skip_all_loads().map_err(|e| e.to_string())?;
                let mut chain = Vec::new();
                while let Some(frame) = frames.next().map_err(|e| e.to_string())? {
                    let Some(loc) = frame.location else { continue };
                    let (Some(path), Some(line)) = (loc.file, loc.line) else { continue };
                    if line == 0 { continue; }
                    let name = frame.function.and_then(|f| f.raw_name().ok().map(|n| n.into_owned())).unwrap_or_default();
                    chain.push(format!("{name}@{path}:{line}"));
                }
                if chain.is_empty() { continue; }
                chain.reverse();
                let path = chain.join("\0");
                let id = if let Some(id) = ids.get(&path) { *id } else {
                    let id = offset(&strings)?;
                    strings.extend(path.bytes());
                    strings.extend([0, 0]);
                    ids.insert(path, id);
                    id
                };
                if let Some((_, end, previous)) = rows.last_mut() {
                    if *end == pc && *previous == id { *end += 4; continue; }
                }
                rows.push((pc, pc + 4, id));
            }
        }
        let data = lookup(".debug_frame");
        if !data.is_empty() {
            let mut debug = gimli::DebugFrame::new(data, LittleEndian);
            debug.set_address_size(4);
            collect_cfi(&debug, &mut cfi)?;
        } else if !lookup(".eh_frame").is_empty() {
            let mut eh = gimli::EhFrame::new(lookup(".eh_frame"), LittleEndian);
            eh.set_address_size(4);
            collect_cfi(&eh, &mut cfi)?;
        }
    }
    if !rows.is_empty() {
        rows.sort_unstable();
        let mut table = Vec::new();
        words(&mut table, [u32::try_from(rows.len()).map_err(|_| "too many source ranges")?]);
        for (start, end, id) in rows { words(&mut table, [start, end, id]); }
        table.extend(strings);
        section(file, ".dcpu.source", &table, 1, 0, 0, 0)?;
    }
    if !cfi.is_empty() {
        cfi.sort_unstable();
        let mut table = Vec::new();
        for row in cfi { words(&mut table, row); }
        section(file, ".dcpu.unwind", &table, 1, 0, 0, 0)?;
    }
    Ok(())
}

// The guest needs CFA, return address and saved frame pointer. Rows using
// other CFI expressions fall back to the conservative instruction unwinder.
fn collect_cfi<'a, S: gimli::UnwindSection<EndianSlice<'a, LittleEndian>>>(
    debug: &S, out: &mut Vec<[u32; 6]>,
) -> Result<()> {
    use gimli::{BaseAddresses, CfaRule, CieOrFde, Register, RegisterRule, UnwindContext};
    let base = BaseAddresses::default();
    let mut entries = debug.entries(&base);
    let mut ctx = UnwindContext::new();
    while let Some(entry) = entries.next().map_err(|e| e.to_string())? {
        let CieOrFde::Fde(partial) = entry else { continue };
        let fde = partial.parse(S::cie_from_offset).map_err(|e| e.to_string())?;
        if fde.initial_address() == 0 || fde.cie().return_address_register() != Register(14) { continue; }
        let mut rows = fde.rows(debug, &base, &mut ctx).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next_row().map_err(|e| e.to_string())? {
            let CfaRule::RegisterAndOffset { register: Register(reg @ (10 | 15)), offset } = row.cfa() else { continue; };
            let rule = |reg| match row.register(Register(reg)) {
                RegisterRule::SameValue => Some(i32::MAX as u32),
                RegisterRule::Offset(n) => i32::try_from(n).ok().map(|v| v as u32),
                _ => None,
            };
            let (Some(link), Some(fp), Ok(off)) = (rule(14), rule(10), i32::try_from(*offset)) else { continue; };
            let (Ok(start), Ok(end)) = (u32::try_from(row.start_address()), u32::try_from(row.end_address())) else { continue; };
            if start < end { out.push([start, end, u32::from(*reg), off as u32, link, fp]); }
        }
    }
    Ok(())
}
