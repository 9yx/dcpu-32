//! Offline preparation for the TB128FU ZUI 15 reference only.
//! The caller verifies the pinned digests. Only secure firmware can authenticate ZAP.
struct Payloads<'a> {
    metadata: &'a [u8],
    zap: &'a [u8],
    sqe: &'a [u8],
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn prepare<'a>(mdt: &'a [u8], zap: &'a [u8], sqe: &'a [u8]) -> Option<Payloads<'a>> {
    // ELF32 LE, three program headers: header, hash table, relocatable code.
    if !mdt.starts_with(b"\x7fELF\x01\x01\x01")
        || word(mdt, 28)? != 52
        || word(mdt, 42)? != 0x00030020
    {
        return None;
    }
    let headers = mdt.get(52..148)?;
    let hash = &headers[32..64];
    let load = &headers[64..];
    if word(headers, 0)? != 0
        || word(headers, 16)? != 148
        || word(hash, 0)? != 0
        || word(hash, 16)? as usize != mdt.len() - 148
        || word(load, 0)? != 1
        || word(load, 24)? & (1 << 27) == 0
        || word(load, 12)? != word(mdt, 24)?
        || word(load, 16)? as usize != zap.len()
        || zap.is_empty()
        || word(load, 20)? as usize != zap.len()
        || zap.len() > 0x2000
    {
        return None;
    }
    // The SQE object starts after the transport header (adreno_fw_create_bo).
    let code = sqe.get(4..)?;
    if word(sqe, 0)? != 0 || code.len() % 4 != 0 || word(code, 0)? != 0x016ee197 {
        return None;
    }
    Some(Payloads {
        metadata: mdt,
        zap,
        sqe: code,
    })
}

#[test]
fn reference_segments() {
    let dir = std::path::PathBuf::from(std::env::var_os("ADRENO_DIR").unwrap());
    let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
    let mut mdt = read("a610_zap.mdt");
    let zap = read("a610_zap.b02");
    let sqe = read("a630_sqe.fw");
    let elf = read("a610_zap.elf");
    let p = prepare(&mdt, &zap, &sqe).unwrap();
    assert_eq!(
        p.metadata,
        [read("a610_zap.b00"), read("a610_zap.b01")].concat()
    );
    assert_eq!(&p.metadata[..148], &elf[..148]);
    assert_eq!(&p.metadata[148..], &elf[0x1000..0x1000 + mdt.len() - 148]);
    assert_eq!(p.zap, &elf[0x3000..]);
    assert_eq!(p.sqe.len(), 32260);
    assert!(prepare(&mdt, &zap[1..], &sqe).is_none());
    assert!(prepare(&mdt, &zap, &sqe[..7]).is_none());
    assert!(prepare(&mdt[..147], &zap, &sqe).is_none());
    mdt[143] = 0;
    assert!(prepare(&mdt, &zap, &sqe).is_none());
}
