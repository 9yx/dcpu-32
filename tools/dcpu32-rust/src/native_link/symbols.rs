//! Optional ELF function symbols for statically linked guest programs.
use super::{align_up, Kind, Object, Symbol, STB_LOCAL};

pub(super) fn functions<'a>(
    objects: &'a [Object],
    address: impl Fn(&Object, &Symbol) -> Result<(u32, bool), String>,
) -> Result<Vec<(&'a Symbol, u32)>, String> {
    let mut functions = Vec::new();
    for object in objects {
        for symbol in &object.symbols {
            if symbol.kind != 2 || symbol.name.is_empty() || symbol.size == 0 { continue; }
            let Some(Some(i)) = object.section_map.get(symbol.shndx as usize) else { continue; };
            let section = &object.sections[*i];
            if section.live && section.kind == Kind::Text &&
                symbol.value.checked_add(symbol.size).is_some_and(|end| end <= section.size) {
                functions.push((symbol, address(object, symbol)?.0));
            }
        }
    }
    functions.sort_by_key(|(sym, address)| (sym.bind != STB_LOCAL, *address));
    Ok(functions)
}

pub(super) fn write(file: &mut Vec<u8>, base: u32, text_offset: u32, text_len: u32,
                    functions: &[(&Symbol, u32)]) -> Result<(), String> {
    fn offset(file: &[u8]) -> Result<u32, String> {
        u32::try_from(file.len()).map_err(|_| "symbol table exceeds 4 GiB".into())
    }
    fn align(file: &mut Vec<u8>) -> Result<u32, String> {
        let at = align_up(offset(file)?, 4)?;
        file.resize(at as usize, 0);
        Ok(at)
    }
    let mut strings = vec![0];
    let symtab = align(file)?;
    file.extend([0; 16]); // STN_UNDEF
    for &(symbol, address) in functions {
        for word in [offset(&strings)?, address, symbol.size] {
            file.extend(word.to_le_bytes());
        }
        file.extend([(symbol.bind << 4) | 2, symbol.visibility, 1, 0]);
        strings.extend(symbol.name.bytes());
        strings.push(0);
    }
    let first_global = 1 + functions.partition_point(|(s, _)| s.bind == STB_LOCAL) as u32;
    let strtab = offset(file)?;
    file.extend(&strings);
    let shstrtab = offset(file)?;
    let names = b"\0.text\0.symtab\0.strtab\0.shstrtab\0";
    file.extend(names);
    let headers = align(file)?;
    for header in [
        [0; 10],
        [1, 1, 6, base, text_offset, text_len, 0, 0, 4, 0],
        [7, 2, 0, 0, symtab, strtab - symtab, 3, first_global, 4, 16],
        [15, 3, 0, 0, strtab, offset(&strings)?, 0, 0, 1, 0],
        [23, 3, 0, 0, shstrtab, names.len() as u32, 0, 0, 1, 0],
    ] {
        for word in header { file.extend(word.to_le_bytes()); }
    }
    file[32..36].copy_from_slice(&headers.to_le_bytes());
    file[46..52].copy_from_slice(&[40, 0, 5, 0, 4, 0]);
    Ok(())
}
