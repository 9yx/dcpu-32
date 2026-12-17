//! Signed AArch64 ELF contract. One RX and one RW segment per image.
#[path = "../src/dynamic/elf64.rs"]
mod elf64;
pub const SPLIT: usize = 0x180000;
const BASE: usize = 0x42000000;
pub const LIMIT: usize = 0x200000;
pub const BLOCK: usize = 2048;
pub const ENTRY: usize = 0x42001000;
pub const TRAILER: usize = 56;
pub struct Image<'a> {
    pub dynamic: Option<elf64::Dynamic<'a>>,
    pub size: usize,
    pub memory: usize,
    pub name: &'a [u8],
    pub generation: u64,
    pub data: &'a [u8],
    pub text_len: usize,
}
pub fn valid_name(name: &[u8]) -> bool {
    (1..=16).contains(&name.len()) && name.iter().all(u8::is_ascii_lowercase)
}
pub fn library_name(name: &[u8]) -> bool {
    name.len() <= 16
        && name
            .strip_prefix(b"lib")
            .and_then(|s| s.strip_suffix(b".so"))
            .is_some_and(valid_name)
}
pub fn parse(bytes: &[u8]) -> Option<Image<'_>> {
    if !(4097..=LIMIT).contains(&bytes.len()) || bytes.len() % BLOCK != 0 {
        return None;
    }
    let end = bytes.len() - TRAILER;
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    let library = u64_at(16) == 0x0000000100b70003;
    let base = if library { 0 } else { BASE };
    let dynamic = bytes[56] == 3;
    let capacity = match (library, dynamic) {
        (true, false) => return None,
        (true, true) => LIMIT - SPLIT,
        (false, true) => SPLIT,
        (false, false) => LIMIT,
    };
    if bytes.len() > capacity
        || &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || (!library && u64_at(16) != 0x0000000100b70002)
        || u64_at(24) != if library { 0 } else { ENTRY as u64 }
        || u64_at(32) != 64
        || bytes[52..58] != [64, 0, 56, 0, if dynamic { 3 } else { 2 }, 0]
        || u64_at(64) != 0x500000001
        || u64_at(72) != 0
        || u64_at(80) != base as u64
        || u64_at(96) != u64_at(104)
        || u64_at(120) != 0x600000001
        || u64_at(136) != (base + LIMIT) as u64
    {
        return None;
    }
    let text_len = u64_at(96) as usize;
    let offset = u64_at(128) as usize;
    let size = u64_at(152) as usize;
    if text_len < 4100
        || text_len > offset
        || offset % 4096 != 0
        || size > u64_at(160) as usize
        || u64_at(160) > capacity as u64
    {
        return None;
    }
    let data = bytes[..end].get(offset..offset.checked_add(size)?)?;
    let field = &bytes[end..end + 16];
    let len = field.iter().position(|&b| b == 0).unwrap_or(16);
    let name = &field[..len];
    if !(if library {
        library_name(name)
    } else {
        valid_name(name)
    }) || field[len..].iter().any(|&b| b != 0)
    {
        return None;
    }
    let dynamic = if dynamic {
        let d = elf64::Dynamic::parse(
            &bytes[..text_len],
            data,
            u64_at(160) as usize,
            base,
            if library { BASE + SPLIT } else { 0 },
            name,
        )?;
        if (!library && d.needed().next().is_none()) || d.needed().any(|s| !library_name(s)) {
            return None;
        }
        Some(d)
    } else {
        None
    };
    Some(Image {
        dynamic,
        size: bytes.len(),
        memory: u64_at(160) as usize,
        name,
        generation: u64_at(end + 16),
        data,
        text_len,
    })
}

// Both windows advance by the same page-aligned distance so a shared
// object's PC-relative references retain the link-time RX/RW separation.
const MAX_LIBRARIES: usize = 8;
pub fn link(
    app: &Image<'_>,
    staging: &mut [u8],
    data: &mut [u8],
    mut fetch: impl FnMut(&[u8], &mut [u8]) -> Option<(usize, usize)>,
) -> Option<()> {
    let root = app.dynamic.as_ref()?;
    let (app_data, lib_data) = data.split_at_mut_checked(SPLIT)?;
    let mut modules: [Option<(Image<'_>, usize)>; MAX_LIBRARIES] = [const { None }; MAX_LIBRARIES];
    let mut len = 0;
    let mut code = [(0, 0); MAX_LIBRARIES];
    let mut free = &mut *staging;
    let mut used = 0usize;
    let mut parent = 0;
    // The loaded list doubles as the breadth-first work queue. A cycle
    // terminates at the first already authenticated SONAME.
    while parent <= len {
        let edges = if parent == 0 {
            root.needed()
        } else {
            modules[parent - 1].as_ref()?.0.dynamic.as_ref()?.needed()
        };
        for name in edges {
            if modules[..len].iter().flatten().any(|(m, _)| m.name == name) {
                continue;
            }
            let slot = modules.get_mut(len)?;
            let (n, memory) = fetch(name, free)?;
            if n.max(memory) > free.len() {
                return None;
            }
            let reserved = n.max(memory).next_multiple_of(4096);
            let (file, rest) = free.split_at_mut_checked(reserved)?;
            free = rest;
            let mut image = parse(&file[..n])?;
            if image.name != name || image.memory != memory {
                return None;
            }
            image.dynamic.as_mut()?.rebase(used);
            lib_data
                .get_mut(used..used + image.data.len())?
                .copy_from_slice(image.data);
            code[len] = (used + image.text_len, used + reserved);
            *slot = Some((image, used));
            used += reserved;
            len += 1;
        }
        parent += 1;
    }
    let resolve = |key: &[u8]| {
        root.lookup(key).or_else(|| {
            modules[..len]
                .iter()
                .flatten()
                .find_map(|(m, _)| m.dynamic.as_ref()?.lookup(key))
        })
    };
    root.relocate(app_data, resolve)?;
    for (m, offset) in modules[..len].iter().flatten() {
        m.dynamic
            .as_ref()?
            .relocate(lib_data.get_mut(*offset..*offset + m.memory)?, resolve)?;
    }
    // Publish only the validated text segments. Remove data, trailers and stale bytes.
    for &(start, end) in &code[..len] {
        staging[start..end].fill(0)
    }
    staging[used..].fill(0);
    Some(())
}
