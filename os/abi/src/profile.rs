//! Sampling a guest process. Kernel-visible addresses and IDs are guest words.
pub const ARM: u32 = 272;
pub const READ_V1: u32 = 273;
pub const READ: u32 = 279;
pub const READ_BATCH: u32 = 280;
pub const ATTACH: u32 = 274;
pub const STOP: u32 = 275;
pub const MODULE_LOAD: u32 = 276;
pub const MODULE_UNLOAD: u32 = 277;
pub const MODULE_INFO: u32 = 278;
pub const EVENT_CPU: u32 = 0;
pub const EVENT_TRAP: u32 = 1;
pub const EVENT_POSIX: u32 = 2;
pub const EVENT_PREEMPT: u32 = 3;
pub const EVENT_IN_PROGRESS: u32 = 4;
/// Set on timing records whose beginning or end falls outside this session.
pub const PARTIAL: u32 = 1 << 31;
pub const FOLLOW: u32 = 1;
pub const TIMING: u32 = 2;
/// Select a live FIFO for an armed child. ARM with all arguments zero is
/// the original post-exit reservoir ABI. ATTACH always selects a FIFO.
pub const STREAM: u32 = 4;
pub const DEFAULT_STACK_WORDS: usize = 64;
pub const STACK_WORDS: usize = 512;
pub const V1_BYTES: usize = (6 + DEFAULT_STACK_WORDS) * 4;
pub const MODULES: usize = 32;
pub const RING: crate::shared_ring::Layout =
    match crate::shared_ring::Layout::new(16, core::mem::size_of::<Sample>()) {
        Some(layout) => layout,
        None => panic!("invalid profile ring geometry"),
    };

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Module {
    pub start: u32,
    pub end: u32,
    pub bias: u32,
    pub image_hash: [u32; 2],
    pub path: [u8; 1024],
}
impl Module {
    pub const EMPTY: Self = Self { start: 0, end: 0, bias: 0, image_hash: [0; 2], path: [0; 1024] };
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sample {
    pub pc: u32,
    pub link: u32,
    pub sp: u32,
    pub tid: u32,
    pub stack_len: u32,
    pub user_us: u32,
    pub stack: [u32; STACK_WORDS],
    pub fp: u32,
    pub event: u32,
    pub operation: u32,
    pub system_us: [u32; 2],
    pub ipc_us: [u32; 2],
    pub ready_us: [u32; 2],
    pub blocked_us: [u32; 2],
    pub pid: u32,
    pub image_id: u32,
    pub image_hash: [u32; 2],
    pub command: [u8; 32],
    /// Immutable keys for the mappings present at observation time.
    pub modules: [u32; MODULES],
    pub modules_lost: u32,
}

impl Sample {
    pub const EMPTY: Self = Self {
        pc: 0, link: 0, sp: 0, tid: 0, stack_len: 0, user_us: 0, stack: [0; STACK_WORDS],
        fp: 0, event: 0, operation: 0, system_us: [0; 2], ipc_us: [0; 2], ready_us: [0; 2], blocked_us: [0; 2],
        pid: 0, image_id: 0, image_hash: [0; 2], command: [0; 32], modules: [0; MODULES], modules_lost: 0,
    };
}
macro_rules! record_bytes {
    ($record:ty, $size:expr) => {
        const _: () = assert!(core::mem::size_of::<$record>() == $size);
        impl $record {
            pub fn as_bytes(&self) -> &[u8] {
                // Both records contain only initialized words and bytes without padding.
                unsafe { core::slice::from_raw_parts((self as *const Self).cast(), core::mem::size_of::<Self>()) }
            }
            pub fn as_bytes_mut(&mut self) -> &mut [u8] {
                unsafe { core::slice::from_raw_parts_mut((self as *mut Self).cast(), core::mem::size_of::<Self>()) }
            }
        }
    };
}
record_bytes!(Module, 20 + 1024);
record_bytes!(Sample, (6 + STACK_WORDS + 11 + 4 + 8 + MODULES + 1) * 4);

/// Executable segment fingerprint used to match symbol files (never for access control).
/// Executable PT_LOAD VA, length, then file bytes in program-header order.
pub struct ImageHash([u32; 2]);
impl ImageHash {
    pub const fn new() -> Self { Self([0x811c9dc5, 5381]) }
    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0[0] = (self.0[0] ^ u32::from(byte)).wrapping_mul(0x01000193);
            self.0[1] = self.0[1].wrapping_mul(33) ^ u32::from(byte);
        }
    }
    pub fn segment(&mut self, va: u32, length: u32) {
        self.update(&va.to_le_bytes());
        self.update(&length.to_le_bytes());
    }
    pub fn finish(self) -> [u32; 2] { self.0 }
}

pub fn image_hash(elf: &[u8]) -> Option<[u32; 2]> {
    fn number<const N: usize>(elf: &[u8], at: usize) -> Option<[u8; N]> {
        elf.get(at..)?.get(..N)?.try_into().ok()
    }
    if !elf.starts_with(b"\x7fELF\x01\x01\x01") { return None; }
    let base = u32::from_le_bytes(number(elf, 28)?) as usize;
    let stride = u16::from_le_bytes(number(elf, 42)?) as usize;
    let count = u16::from_le_bytes(number(elf, 44)?) as usize;
    if stride < 32 { return None; }
    let mut hash = ImageHash::new();
    let mut found = false;
    for i in 0..count {
        let header = elf.get(base.checked_add(i.checked_mul(stride)?)?..)?;
        let word = |at| number(header, at).map(u32::from_le_bytes);
        if word(0)? != 1 || word(24)? & 1 == 0 || word(20)? == 0 { continue; }
        let length = word(16)?;
        hash.segment(word(8)?, length);
        hash.update(elf.get(word(4)? as usize..)?.get(..length as usize)?);
        found = true;
    }
    found.then(|| hash.finish())
}
