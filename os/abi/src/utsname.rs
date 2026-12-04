//! Fixed-size system identification record shared by the kernel and C ABI.

/// A points to a writable `Utsname` in the calling address space.
pub const SYSTEM_IDENTITY: u32 = 83;
pub const DEFAULT_HOSTNAME: &[u8] = b"dcpu32";
const FIELD_BYTES: usize = 65;

#[repr(transparent)]
pub struct Utsname([[u8; FIELD_BYTES]; 5]);

impl Utsname {
    pub const BYTES: usize = 5 * FIELD_BYTES;

    /// Encode system name, node name, release, version and machine in ABI order.
    pub const fn new(fields: [&[u8]; 5]) -> Self {
        let mut bytes = [[0; FIELD_BYTES]; 5];
        let mut field = 0;
        while field < fields.len() {
            let value = fields[field];
            assert!(value.len() < FIELD_BYTES);
            let mut index = 0;
            while index < value.len() {
                assert!(value[index] != 0);
                bytes[field][index] = value[index];
                index += 1;
            }
            field += 1;
        }
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_flattened()
    }

    pub fn set_nodename(&mut self, name: &[u8; 64]) {
        self.0[1][..64].copy_from_slice(name);
        self.0[1][64] = 0;
    }

    pub fn sysname(&self) -> &[u8] {
        self.field(0)
    }

    pub fn nodename(&self) -> &[u8] {
        self.field(1)
    }

    pub fn release(&self) -> &[u8] {
        self.field(2)
    }

    pub fn version(&self) -> &[u8] {
        self.field(3)
    }

    pub fn machine(&self) -> &[u8] {
        self.field(4)
    }

    fn field(&self, index: usize) -> &[u8] {
        let bytes = &self.0[index][..FIELD_BYTES - 1];
        let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
        &bytes[..end]
    }
}
