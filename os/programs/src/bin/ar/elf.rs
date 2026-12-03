//! Defined external symbols in a little-endian ELF32 relocatable object.

pub(super) fn symbols(data: &[u8], mut emit: impl FnMut(&[u8])) -> Result<bool, ()> {
    if !data.starts_with(b"\x7fELF\x01\x01\x01") || half(data, 16) != Some(1) {
        return Ok(false);
    }
    let base = word(data, 32).ok_or(())?;
    let stride = u32::from(half(data, 46).ok_or(())?);
    if base == 0 || stride < 40 {
        return Err(());
    }
    let section = |index: u32| -> Option<&[u8]> {
        region(data, base.checked_add(index.checked_mul(stride)?)?, 40)
    };
    let count = match half(data, 48).ok_or(())? {
        0 => word(section(0).ok_or(())?, 20).ok_or(())?,
        count => u32::from(count),
    };
    if count == 0 { return Err(()); }
    section(count - 1).ok_or(())?;
    for index in 1..count {
        let header = section(index).ok_or(())?;
        if word(header, 4) != Some(2) { continue; } // SHT_SYMTAB
        let symbol_data = contents(data, header).ok_or(())?;
        let size = word(header, 36).ok_or(())? as usize;
        if size < 16 || symbol_data.len() % size != 0 { return Err(()); }
        let link = word(header, 24).ok_or(())?;
        if link >= count { return Err(()); }
        let strings = section(link).ok_or(())?;
        if word(strings, 4) != Some(3) { return Err(()); } // SHT_STRTAB
        let strings = contents(data, strings).ok_or(())?;
        for entry in symbol_data.chunks_exact(size) {
            let info = entry[12];
            if !matches!(info >> 4, 1 | 2 | 10) || matches!(info & 15, 3 | 4)
                || half(entry, 14) == Some(0)
            {
                continue;
            }
            let start = word(entry, 0).ok_or(())? as usize;
            let name = strings.get(start..).ok_or(())?;
            let end = name.iter().position(|&byte| byte == 0).ok_or(())?;
            if end != 0 {
                emit(&name[..end]);
            }
        }
    }
    Ok(true)
}

fn contents<'a>(data: &'a [u8], section: &[u8]) -> Option<&'a [u8]> {
    region(data, word(section, 16)?, word(section, 20)?)
}

fn region(data: &[u8], offset: u32, length: u32) -> Option<&[u8]> {
    let end = u64::from(offset) + u64::from(length);
    data.get(offset as usize..usize::try_from(end).ok()?)
}

fn word(bytes: &[u8], index: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(index..index + 4)?.try_into().ok()?))
}

fn half(bytes: &[u8], index: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(index..index + 2)?.try_into().ok()?))
}
