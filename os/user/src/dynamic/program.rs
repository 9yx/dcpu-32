//! Lookup in the immutable export table of the main executable.

use core::cmp::Ordering;

unsafe extern "C" {
    static __dcpu32_program_exports: u8;
}

pub(super) fn symbol(name: &[u8]) -> Option<u32> {
    // The static linker resolves this symbol to a dedicated readable ELF segment.
    // Recover the address as a raw pointer covering the complete linker allocation.
    let address = (&raw const __dcpu32_program_exports) as usize;
    let start = core::ptr::with_exposed_provenance::<u8>(address);
    let size = unsafe { start.cast::<u32>().read() } as usize;
    if !(8..=isize::MAX as usize).contains(&size) {
        return None;
    }
    let table = unsafe { core::slice::from_raw_parts(start, size) };
    lookup(table, name)
}

fn lookup(table: &[u8], name: &[u8]) -> Option<u32> {
    let word = |at: usize| {
        let bytes = table.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let mut low = 0;
    let mut high = word(4)? as usize;
    let strings = high.checked_mul(8)?.checked_add(8)?;
    if strings > table.len() {
        return None;
    }
    while low < high {
        let middle = low + (high - low) / 2;
        let at = 8 + middle * 8;
        let offset = word(at)? as usize;
        if offset < strings {
            return None;
        }
        let bytes = table.get(offset..)?;
        let end = bytes.iter().position(|&byte| byte == 0)?;
        match bytes[..end].cmp(name) {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return word(at + 4),
        }
    }
    None
}
