//! Read-only name and address table for a statically linked process.

use super::{align_up, dynamic, Definitions, LinkOptions, Object, Output, Symbol, PAGE, PF_R};

pub(super) const ANCHOR: &str = "__dcpu32_program_exports";

pub(super) fn eligible(symbol: &Symbol) -> bool {
    dynamic::exported(symbol) && symbol.kind <= 2 && !symbol.name.is_empty() && symbol.name != ANCHOR
}

pub(super) fn selected(options: &LinkOptions, symbol: &Symbol) -> bool {
    (options.export_dynamic || options.export_symbols.contains(&symbol.name)) && eligible(symbol)
}

pub(super) fn layout(
    objects: &[Object],
    definitions: &Definitions,
    options: &LinkOptions,
    end: u32,
    address: impl Fn(&Object, &Symbol) -> Result<u32, String>,
) -> Result<Option<Output>, String> {
    if definitions.contains_key(ANCHOR) {
        return Err(format!("{ANCHOR} is reserved for the linker"));
    }
    let requested = options.export_dynamic || !options.export_symbols.is_empty();
    let referenced = objects.iter().any(|object| {
        object.relocations.iter().any(|relocation| {
            object.sections[relocation.target].live && object.symbols[relocation.sym].name == ANCHOR
        })
    });
    if !requested && !referenced {
        return Ok(None);
    }
    let mut exports = Vec::new();
    if requested {
        for &(object, index) in definitions.values() {
            let object = &objects[object];
            let symbol = &object.symbols[index];
            if selected(options, symbol) {
                exports.push((symbol.name.as_str(), address(object, symbol)?));
            }
        }
        exports.sort_unstable_by_key(|&(name, _)| name);
    }
    let count = u32::try_from(exports.len()).map_err(|_| "too many program exports")?;
    let header = count.checked_mul(8).and_then(|bytes| bytes.checked_add(8))
        .ok_or("program export table too large")?;
    let mut data = vec![0; header as usize];
    data[4..8].copy_from_slice(&count.to_le_bytes());
    for (record, (name, value)) in exports.into_iter().enumerate() {
        let offset = u32::try_from(data.len()).map_err(|_| "program export table too large")?;
        let at = 8 + record * 8;
        data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        data[at + 4..at + 8].copy_from_slice(&value.to_le_bytes());
        data.extend_from_slice(name.as_bytes());
        data.push(0);
    }
    let size = u32::try_from(data.len()).map_err(|_| "program export table too large")?;
    data[..4].copy_from_slice(&size.to_le_bytes());
    Ok(Some(Output { base: align_up(end, PAGE)?, size, flags: PF_R, data }))
}
