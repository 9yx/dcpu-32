//! Fixed-address AArch64 ELF contract. Only two loadable segments are supported.
pub const LIMIT: usize = 0x200000;
pub const BLOCK: usize = 2048;
pub const ENTRY: usize = 0x42001000;
pub const TRAILER: usize = 56;
pub struct Image<'a> {
    pub name: &'a [u8],
    pub generation: u64,
    pub data: &'a [u8],
    pub text_len: usize,
}
pub fn valid_name(name: &[u8]) -> bool {
    (1..=16).contains(&name.len()) && name.iter().all(u8::is_ascii_lowercase)
}
pub fn parse(bytes: &[u8]) -> Option<Image<'_>> {
    if !(4097..=LIMIT).contains(&bytes.len()) || bytes.len() % BLOCK != 0 {
        return None;
    }
    let end = bytes.len() - TRAILER;
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    // ELF64 LE, ET_EXEC, EM_AARCH64. One RX segment including the header
    // and one non-overlapping RW segment. No interpreter or dynamic linker.
    if &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || u64_at(16) != 0x0000000100b70002
        || u64_at(24) != ENTRY as u64
        || u64_at(32) != 64
        || bytes[52..58] != [64, 0, 56, 0, 2, 0]
        || u64_at(64) != 0x500000001
        || u64_at(72) != 0
        || u64_at(80) != 0x42000000
        || u64_at(96) != u64_at(104)
        || u64_at(120) != 0x600000001
        || u64_at(136) != 0x42200000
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
        || u64_at(160) > LIMIT as u64
    {
        return None;
    }
    let data = bytes[..end].get(offset..offset.checked_add(size)?)?;
    let field = &bytes[end..end + 16];
    let len = field.iter().position(|&b| b == 0).unwrap_or(16);
    let name = &field[..len];
    if !valid_name(name) || field[len..].iter().any(|&b| b != 0) {
        return None;
    }
    Some(Image {
        name,
        generation: u64_at(end + 16),
        data,
        text_len,
    })
}
