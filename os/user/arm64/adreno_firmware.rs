//! Signed guest application and host checks for the TB128FU ZUI 15 reference.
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
    if mdt.len() != 6860 || zap.len() != 2096 || sqe.len() != 32264
        || !mdt.starts_with(b"\x7fELF\x01\x01\x01")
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

// A6xx CP_ME_INIT type 7, opcode 0x48, eight words with odd parity.
const INIT: [u32; 9] = [0x70c80008, 0x2f, 3, 0x20000000, 0, 0, 0, 0, 0];

#[repr(C, align(4096))]
struct Staging {
    metadata: [u8; 8192],
    zap: [u8; 8192],
    sqe: [u8; 32768],
    ring: [u32; 1024],
}

impl Staging {
    fn empty() -> Self {
        Self { metadata: [0; 8192], zap: [0; 8192], sqe: [0; 32768], ring: [0; 1024] }
    }

    fn stage(&mut self, p: &Payloads<'_>) {
        self.metadata[..p.metadata.len()].copy_from_slice(p.metadata);
        self.zap[..p.zap.len()].copy_from_slice(p.zap);
        self.sqe[..p.sqe.len()].copy_from_slice(p.sqe);
        self.ring[..INIT.len()].copy_from_slice(&INIT);
    }
}

#[cfg(not(test))]
fn main() {
    let mdt = include_bytes!(concat!(env!("ADRENO_DIR"), "/a610_zap.mdt"));
    let zap = include_bytes!(concat!(env!("ADRENO_DIR"), "/a610_zap.b02"));
    let sqe = include_bytes!(concat!(env!("ADRENO_DIR"), "/a630_sqe.fw"));
    let p = prepare(mdt, zap, sqe).expect("A610 firmware layout");
    // Process-private scratch only. No PAS call, device mapping or doorbell.
    let mut image = Box::new(Staging::empty());
    image.stage(&p);
    let staged = std::hint::black_box(&*image);
    assert_eq!(&staged.metadata[..p.metadata.len()], p.metadata);
    assert_eq!(&staged.zap[..p.zap.len()], p.zap);
    assert_eq!(&staged.sqe[..p.sqe.len()], p.sqe);
    assert_eq!(&staged.ring[..INIT.len()], &INIT);
    println!("MDT={} ZAP={} SQE={} PM4={:08X} staged only",
        p.metadata.len(), p.zap.len(), p.sqe.len(), staged.ring[0]);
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
    let mut stage = Staging::empty();
    stage.stage(&p);
    assert_eq!(&stage.sqe[..32260], &sqe[4..]);
    assert!(stage.sqe[32260..].iter().all(|&b| b == 0));
    assert_eq!(stage.ring[0] >> 28, 7);
    assert_eq!((stage.ring[0] >> 16) & 127, 0x48);
    assert_eq!(stage.ring[0] & 0x3fff, INIT.len() as u32 - 1);
    for field in [stage.ring[0] & 0xffff, (stage.ring[0] >> 16) & 255] {
        assert_eq!(field.count_ones() % 2, 1);
    }
    assert!(prepare(&mdt, &zap[1..], &sqe).is_none());
    assert!(prepare(&mdt, &zap, &sqe[..7]).is_none());
    assert!(prepare(&mdt[..147], &zap, &sqe).is_none());
    mdt[143] = 0;
    assert!(prepare(&mdt, &zap, &sqe).is_none());
}
